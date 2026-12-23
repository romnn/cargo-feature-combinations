//! The Cargo process every child of one package-target starts from.

use crate::config::{ResolvedEnv, ResolvedFlags};
use crate::implication::FeatureImplications;
use crate::toolchain::ToolchainOverride;
use color_eyre::eyre::{self, WrapErr as _};
use std::collections::HashSet;
use std::ffi::OsString;
use std::process::Command;

/// Creates the command for one package-target with the environment that decides
/// what Cargo builds.
///
/// Without a `driver`, the program is the Cargo of the active toolchain.
pub(crate) fn cargo_command(
    driver: Option<&str>,
    toolchain: Option<&ToolchainOverride>,
    env: &ResolvedEnv,
    flags: ResolvedFlags,
) -> Command {
    let program: OsString = match (driver, toolchain) {
        (Some(driver), _) => OsString::from(driver),
        // `$CARGO` is the binary of whatever toolchain launched cargo-fc, so it
        // would silently ignore the requested override.
        (None, Some(toolchain)) => toolchain.cargo().as_os_str().to_owned(),
        (None, None) => std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()),
    };
    let mut cmd = Command::new(program);
    env.apply_to(&mut cmd);
    if let Some(toolchain) = toolchain {
        toolchain.apply_to(&mut cmd, env);
    }
    if flags.errors_only {
        apply_errors_only_rustflags(&mut cmd, env);
    }
    cmd
}

/// The package's fully qualified ID spec, which unlike its bare name cannot
/// also match a dependency of the same name.
///
/// Cargo before 1.77 reports IDs in a format `-p` does not accept, so those fall
/// back to the bare name.
pub(crate) fn package_id_spec(package: &cargo_metadata::Package) -> &str {
    let id = package.id.repr.as_str();
    if id.contains(' ') {
        package.name.as_str()
    } else {
        id
    }
}

/// Builds the package's feature implications for the target `cargo` builds.
///
/// Whether a target-specific dependency applies depends on the resolver version, the compiler
/// flags, and Cargo's target and host, so Cargo itself is asked through `cargo tree`, which
/// compiles nothing.
/// `cargo` creates the command of the package-target, and `args` holds the `--target` and
/// locking flags its builds get.
pub(crate) fn target_implications<'a>(
    package: &'a cargo_metadata::Package,
    cargo: impl Fn() -> Command,
    args: &[String],
) -> eyre::Result<FeatureImplications<'a>> {
    FeatureImplications::for_target(package, |feature| {
        let output = cargo()
            .args(["tree", "--depth", "0", "--edges", "normal"])
            .args(["--format", "{f}"])
            .args(["--manifest-path", package.manifest_path.as_str()])
            .args(["--package", package_id_spec(package)])
            .args(["--no-default-features", "--features", feature])
            .args(args)
            .output()
            .wrap_err("failed to run `cargo tree`")?;
        if !output.status.success() {
            eyre::bail!(
                "`cargo tree` could not tell which features `{feature}` enables in package `{}`: {}",
                package.name,
                String::from_utf8_lossy(&output.stderr).trim(),
            );
        }
        Ok(String::from_utf8_lossy(&output.stdout)
            .trim()
            .split(',')
            .map(String::from)
            .collect::<HashSet<_>>())
    })
}

fn apply_errors_only_rustflags(cmd: &mut Command, env: &ResolvedEnv) {
    let (key, value) = errors_only_rustflags_env(
        env.effective_var("CARGO_ENCODED_RUSTFLAGS"),
        env.effective_var("RUSTFLAGS"),
    );
    cmd.env(key, value);
}

fn errors_only_rustflags_env(
    encoded: Option<OsString>,
    rustflags: Option<OsString>,
) -> (&'static str, OsString) {
    const ALLOW_WARNINGS: &str = "-Awarnings";
    if let Some(mut value) = encoded {
        if !value.is_empty() {
            value.push("\x1f");
        }
        value.push(ALLOW_WARNINGS);
        return ("CARGO_ENCODED_RUSTFLAGS", value);
    }

    let mut value = rustflags.unwrap_or_default();
    if !value.is_empty() {
        value.push(" ");
    }
    value.push(ALLOW_WARNINGS);
    ("RUSTFLAGS", value)
}

#[cfg(test)]
mod test {
    use super::{apply_errors_only_rustflags, errors_only_rustflags_env};
    use crate::config::{EnvValue, ResolvedEnv};
    use similar_asserts::assert_eq as sim_assert_eq;
    use std::ffi::OsString;
    use std::process::Command;

    #[test_util::test]
    fn errors_only_appends_after_plain_rustflags() {
        let (key, value) =
            errors_only_rustflags_env(None, Some(OsString::from("-Dwarnings --cfg ci")));

        sim_assert_eq!(key, "RUSTFLAGS");
        sim_assert_eq!(value, OsString::from("-Dwarnings --cfg ci -Awarnings"));
    }

    #[test_util::test]
    fn errors_only_extends_encoded_rustflags_when_present() {
        let (key, value) = errors_only_rustflags_env(
            Some(OsString::from("-Dwarnings\x1f--cfg=ci")),
            Some(OsString::from("-Dwarnings")),
        );

        sim_assert_eq!(key, "CARGO_ENCODED_RUSTFLAGS");
        sim_assert_eq!(
            value,
            OsString::from("-Dwarnings\x1f--cfg=ci\x1f-Awarnings")
        );
    }

    #[test_util::test]
    fn errors_only_handles_empty_encoded_rustflags() {
        let (key, value) = errors_only_rustflags_env(Some(OsString::new()), None);

        sim_assert_eq!(key, "CARGO_ENCODED_RUSTFLAGS");
        sim_assert_eq!(value, OsString::from("-Awarnings"));
    }

    #[test_util::test]
    fn errors_only_composes_with_resolved_rustflags() {
        let mut env = ResolvedEnv::default();
        env.remove("CARGO_ENCODED_RUSTFLAGS");
        env.set(
            "RUSTFLAGS".to_string(),
            EnvValue::from_validated("-Dwarnings --cfg ci".to_string()),
        );
        let mut command = Command::new("cargo");
        env.apply_to(&mut command);

        apply_errors_only_rustflags(&mut command, &env);

        let rustflags = command
            .get_envs()
            .find(|(key, _)| *key == "RUSTFLAGS")
            .and_then(|(_, value)| value);
        sim_assert_eq!(
            rustflags,
            Some(std::ffi::OsStr::new("-Dwarnings --cfg ci -Awarnings"))
        );
    }
}
