use crate::print_warning;
use color_eyre::eyre::{self, WrapErr};
use std::process::Command;

/// Resolve the host triple for a run, warning once when it cannot be detected.
///
/// Called a single time at startup; every consumer receives the result as
/// data. On `None`, each degrades to its conservative choice: the driver
/// default and `--target` injection treat every target as cross, target
/// installation skips itself, and evaluating `cfg(cross)` reports an error at
/// the expression that needs the host.
pub fn detect_host(env: &impl TargetEnvironment) -> Option<TargetTriple> {
    match env.host_target() {
        Ok(host) => Some(host),
        Err(err) => {
            print_warning!(
                "could not detect the host target: {err}; no target will be treated as native"
            );
            None
        }
    }
}

/// A Rust target triple.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TargetTriple(pub String);

impl TargetTriple {
    /// Borrow this target triple as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for TargetTriple {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a package's effective target came from in the precedence chain.
///
/// Carried per package-target assignment so that injection and output
/// decisions stay local to the assignment instead of relying on plan-wide
/// boolean drift (`is_configured`, `should_inject`, `is_multi_target`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TargetSource {
    /// Explicit Cargo CLI `--target <triple>` (already forwarded to Cargo).
    Cli,
    /// Package-level `targets` list (cargo-fc must inject `--target`).
    PackageConfig,
    /// Workspace-level `targets` list (cargo-fc must inject `--target`).
    WorkspaceConfig,
    /// `CARGO_BUILD_TARGET` (Cargo sees the env var; no injection needed).
    CargoBuildTargetEnv,
    /// `build.target` in Cargo's configuration (Cargo sees it; no injection needed).
    CargoConfig,
    /// One of several targets in `build.target`, where a run without `--target`
    /// would build them all (cargo-fc must inject `--target`).
    CargoConfigList,
    /// Host target from `rustc -vV` (keep current no-`--target` behavior).
    Host,
}

impl TargetSource {
    /// Whether cargo-fc must inject a `--target <triple>` flag for this source.
    #[must_use]
    pub fn should_inject_target_arg(self) -> bool {
        matches!(
            self,
            Self::PackageConfig | Self::WorkspaceConfig | Self::CargoConfigList
        )
    }

    /// Whether Cargo's own configuration names the target.
    ///
    /// Such a project already builds with plain Cargo, so cargo-fc must not pick
    /// a cross driver for it.
    #[must_use]
    pub fn is_cargo_config(self) -> bool {
        matches!(self, Self::CargoConfig | Self::CargoConfigList)
    }
}

/// A concrete target together with where it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveTarget {
    /// The concrete target triple.
    pub triple: TargetTriple,
    /// Where this target was selected from.
    pub source: TargetSource,
}

/// Adapter providing the ambient target environment for planning.
///
/// Abstracted behind a trait so that target planning is unit-testable without
/// reading the real environment or invoking `rustc`.
pub trait TargetEnvironment {
    /// The targets Cargo builds for when a command names none, or an empty list
    /// if that is the host.
    fn cargo_targets(&self) -> Vec<EffectiveTarget>;
    /// The host target triple from `rustc -vV`.
    ///
    /// # Errors
    ///
    /// Returns an error if the host target cannot be determined.
    fn host_target(&self) -> eyre::Result<TargetTriple>;
}

/// Production [`TargetEnvironment`] backed by Cargo's configuration and
/// `rustc -vV`.
#[derive(Debug)]
pub(crate) struct RustcTargetEnvironment {
    pub(crate) cargo_targets: Vec<EffectiveTarget>,
}

impl TargetEnvironment for RustcTargetEnvironment {
    fn cargo_targets(&self) -> Vec<EffectiveTarget> {
        self.cargo_targets.clone()
    }

    fn host_target(&self) -> eyre::Result<TargetTriple> {
        host_triple()
    }
}

/// Detect the host target triple via `rustc -vV`.
///
/// # Errors
///
/// Returns an error if `rustc` cannot be invoked or its output cannot be
/// parsed.
pub fn host_triple() -> eyre::Result<TargetTriple> {
    let output = Command::new("rustc")
        .arg("-vV")
        .output()
        .wrap_err("failed to invoke rustc to detect host target")?;

    if !output.status.success() {
        eyre::bail!("rustc -vV failed with exit code {:?}", output.status.code());
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    for line in stdout.lines() {
        if let Some(host) = line.strip_prefix("host: ") {
            let host = host.trim();
            if host.is_empty() {
                continue;
            }
            return Ok(TargetTriple(host.to_string()));
        }
    }

    eyre::bail!("could not parse host target triple from `rustc -vV`")
}

/// Whether a planned target is cross-compiled from the given host.
///
/// This is the single definition of "cross", shared by the automatic
/// per-target driver default and the `cfg(cross)` predicate in target
/// overrides, so the two cannot drift apart. Any triple mismatch counts,
/// including same-arch changes such as gnu -> musl: those rows do not build
/// like an ordinary host `cargo` invocation either.
#[must_use]
pub fn is_cross(host: &TargetTriple, target: &TargetTriple) -> bool {
    host != target
}

/// Parse an explicit Cargo `--target <triple>` / `--target=<triple>` flag from
/// forwarded args, considering only arguments **before** `--`.
///
/// Arguments after `--` belong to the test binary or run target and must not
/// affect cargo-fc target planning, e.g. `cargo fc run -- --target value`.
/// # Errors
///
/// Returns an error when two different targets are present.
/// Cargo accepts that for some commands, but cargo-fc currently plans one
/// explicit target; silently choosing one would make summaries misleading.
pub fn parse_cli_target(cargo_args: &[String]) -> eyre::Result<Option<String>> {
    let mut target = None;
    let mut it = cargo_args.iter();
    while let Some(arg) = it.next() {
        if arg == "--" {
            break;
        }
        if arg == "--target"
            && let Some(v) = it.next()
        {
            if v == "--" {
                break;
            }
            set_cli_target(&mut target, v.clone())?;
            continue;
        }
        if let Some(v) = arg.strip_prefix("--target=")
            && !v.is_empty()
        {
            set_cli_target(&mut target, v.to_string())?;
        }
    }
    Ok(target)
}

/// Records an explicit `--target`, which may be repeated but not contradicted.
pub(crate) fn set_cli_target(target: &mut Option<String>, value: String) -> eyre::Result<()> {
    if let Some(existing) = target.as_ref().filter(|existing| **existing != value) {
        eyre::bail!(
            "cargo-fc supports only one explicit --target at a time; got `{existing}` and `{value}`"
        );
    }
    *target = Some(value);
    Ok(())
}

#[cfg(test)]
mod test {
    use super::parse_cli_target;

    fn owned(values: &[&str]) -> Vec<String> {
        values.iter().copied().map(String::from).collect()
    }

    #[test_util::test]
    fn parse_cli_target_separate_value() {
        assert_eq!(
            parse_cli_target(&owned(&["check", "--target", "wasm32-unknown-unknown"])).unwrap(),
            Some("wasm32-unknown-unknown".to_string())
        );
    }

    #[test_util::test]
    fn parse_cli_target_equals_form() {
        assert_eq!(
            parse_cli_target(&owned(&["check", "--target=wasm32-unknown-unknown"])).unwrap(),
            Some("wasm32-unknown-unknown".to_string())
        );
    }

    #[test_util::test]
    fn parse_cli_target_ignores_value_after_double_dash() {
        // `cargo fc run -- --target value-for-the-binary` must not be treated as
        // cargo's target triple.
        assert_eq!(
            parse_cli_target(&owned(&["run", "--", "--target", "binary-arg"])).unwrap(),
            None
        );
    }

    #[test_util::test]
    fn parse_cli_target_does_not_consume_double_dash_as_value() {
        assert_eq!(
            parse_cli_target(&owned(&["check", "--target", "--"])).unwrap(),
            None
        );
    }

    #[test_util::test]
    fn parse_cli_target_before_double_dash_still_parsed() {
        assert_eq!(
            parse_cli_target(&owned(&[
                "run",
                "--target",
                "x86_64-unknown-linux-gnu",
                "--",
                "--target",
                "binary-arg",
            ]))
            .unwrap(),
            Some("x86_64-unknown-linux-gnu".to_string())
        );
    }

    #[test_util::test]
    fn parse_cli_target_absent() {
        assert_eq!(
            parse_cli_target(&owned(&["check", "--all-features"])).unwrap(),
            None
        );
    }

    #[test_util::test]
    fn parse_cli_target_rejects_different_targets() {
        let err = parse_cli_target(&owned(&["check", "--target=a", "--target", "b"]))
            .expect_err("different targets should fail");

        assert!(err.to_string().contains("only one explicit --target"));
    }

    /// An alias and the command line may name the same target, which Cargo builds once.
    #[test_util::test]
    fn parse_cli_target_accepts_the_same_target_twice() {
        assert_eq!(
            parse_cli_target(&owned(&["check", "--target=a", "--target", "a"])).unwrap(),
            Some("a".to_string())
        );
    }
}
