//! Resolve cargo command aliases (`.cargo/config.toml` `[alias]`) so cargo-fc
//! sees the underlying built-in subcommand.
//!
//! cargo-fc forwards the subcommand it is given to the build driver. A cargo
//! alias such as `lint = "clippy --all-targets --no-deps"` is meaningful to
//! cargo, but a driver like `cargo-zigbuild` only recognizes the *built-in*
//! subcommand (`clippy`) when deciding whether to configure the zig
//! cross-compiler — and cargo-fc's own target-capability registry only knows
//! built-ins accept `--target`. Expanding the alias up front makes the built-in
//! subcommand visible to both, so `cargo fc lint` behaves like `cargo fc clippy`
//! by default.

use crate::cargo_config::{CargoConfig, StringList};
use crate::cli;
use crate::config::ResolvedEnv;
use color_eyre::eyre;

pub(crate) struct AliasExpansion {
    pub(crate) args: Vec<String>,
    /// Whether a resolved alias body, not the user's trailing args, contributed
    /// a `--` separator. This is true for
    /// `lint = "run --package wrapper -- lint"` and false for
    /// `serve = "run --package app"` invoked as `cargo fc serve -- arg`.
    pub(crate) alias_provided_double_dash: bool,
    /// The lockfile flags Cargo gets once every alias is expanded, also an alias
    /// left for Cargo to expand.
    pub(crate) locking_flags: Vec<String>,
    /// The values of the `--config` flags that configure the builds of that same command line.
    pub(crate) config_args: Vec<String>,
}

/// The command line at one step of alias expansion.
///
/// Each alias builds the next one from it, and a step is kept or dropped as a
/// whole, so nothing of a dropped step stays behind.
#[derive(Clone)]
struct CommandLine {
    /// The words in front that no alias replaces: the user's toolchain and
    /// global flags, behind a toolchain that an alias body starts with.
    leading: Vec<String>,
    /// The command and its arguments, behind the global flags of the alias
    /// that named it.
    command: Vec<String>,
    /// Whether an alias body contributed a `--`.
    alias_provided_double_dash: bool,
}

/// Built-in cargo subcommands that an alias can never shadow — cargo always
/// resolves these to the built-in, so cargo-fc must too.
///
/// The short forms and `clippy` are left out; see [`is_shadowable_builtin`].
fn is_builtin(token: &str) -> bool {
    matches!(
        token,
        "add"
            | "bench"
            | "build"
            | "check"
            | "clean"
            | "config"
            | "doc"
            | "fetch"
            | "fix"
            | "generate-lockfile"
            | "git-checkout"
            | "help"
            | "info"
            | "init"
            | "install"
            | "locate-project"
            | "login"
            | "logout"
            | "metadata"
            | "new"
            | "owner"
            | "package"
            | "pkgid"
            | "publish"
            | "read-manifest"
            | "remove"
            | "report"
            | "run"
            | "rustc"
            | "rustdoc"
            | "search"
            | "test"
            | "tree"
            | "uninstall"
            | "update"
            | "vendor"
            | "verify-project"
            | "version"
            | "yank"
    )
}

/// Built-in short forms, which are built-in aliases, and the external `clippy`,
/// all of which a user alias of the same name shadows in Cargo.
///
/// cargo-fc follows such an alias only when it resolves to a command cargo-fc
/// has a policy for; otherwise the name keeps its built-in meaning, as it did
/// before cargo-fc followed these aliases, and Cargo expands it.
fn is_shadowable_builtin(token: &str) -> bool {
    matches!(token, "b" | "c" | "d" | "r" | "t" | "rm" | "clippy")
}

/// Expand a leading cargo command alias in `args` the way Cargo would with
/// `config`.
///
/// A `CARGO_ALIAS_<NAME>` environment variable, as `env` resolves it, wins over
/// the `[alias]` table of the config.
///
/// Expansion is iterative, since an alias may name another alias.
///
/// # Errors
///
/// Returns an error, as Cargo does, for an alias that names itself again
/// through a chain.
pub(crate) fn expand_aliases_with_info(
    args: Vec<String>,
    config: &CargoConfig,
    env: &ResolvedEnv,
) -> eyre::Result<AliasExpansion> {
    expand_aliases_with_env(args, config, |key| {
        env.effective_var(key)
            .and_then(|value| value.into_string().ok())
    })
}

fn expand_aliases_with_env(
    mut args: Vec<String>,
    config: &CargoConfig,
    env_var: impl Fn(&str) -> Option<String>,
) -> eyre::Result<AliasExpansion> {
    // An empty alias (`x = ""` / `x = []`) cannot stand in for the command, so
    // its name stays.
    let alias = |name: &str| {
        resolve_alias(name, config.alias(name), &env_var).filter(|body| !body.is_empty())
    };

    let command = cli::subcommand_token_index(&args).unwrap_or(args.len());
    let mut line = CommandLine {
        command: args.split_off(command),
        leading: args,
        alias_provided_double_dash: false,
    };
    let mut chain: Vec<String> = Vec::new();
    // The line before the chain first expanded a shadowable name.
    let mut before_shadowing = None;
    while let Some(index) = cli::subcommand_token_index(&line.command)
        && let Some(name) = line.command.get(index).cloned()
        && !is_builtin(&name)
    {
        let Some(mut body) = alias(&name) else {
            break;
        };
        // Cargo drops the global flags in front of an alias it expands, so only
        // those of the last alias apply.
        line.command.drain(..index);
        if let Some(first) = chain.first().filter(|_| chain.contains(&name)) {
            eyre::bail!(
                "alias {first} has unresolvable recursive definition: {} -> {name}",
                chain.join(" -> ")
            );
        }
        if is_shadowable_builtin(&name) && before_shadowing.is_none() {
            before_shadowing = Some(line.clone());
        }
        chain.push(name);
        // Only cargo-fc knows a toolchain in an alias body, and it reads one
        // from the first argument, so it moves to the front.
        let toolchain = cli::rustup_toolchain(&body).map(|_| body.remove(0));
        line = CommandLine {
            leading: toolchain.into_iter().chain(line.leading).collect(),
            alias_provided_double_dash: line.alias_provided_double_dash
                || body.iter().any(|arg| arg == "--"),
            command: body
                .into_iter()
                .chain(line.command.into_iter().skip(1))
                .collect(),
        };
    }

    // Cargo runs this line, also when cargo-fc hands it a shadowed alias instead.
    let cargo_line = [line.leading.as_slice(), &line.command].concat();
    let locking_flags = cargo_line
        .iter()
        .take_while(|arg| *arg != "--")
        .filter(|arg| cli::is_locking_flag(arg))
        .cloned()
        .collect();
    let config_args = config_args(&cargo_line);

    // A shadowed built-in keeps its built-in meaning unless its alias resolves
    // to a command cargo-fc plans for, so `t = "nextest run"` still plans as
    // `test` while `c = "clippy"` plans as `clippy`.
    let ends_at_known_command = cli::cargo_subcommand_token(&line.command)
        .is_some_and(|command| cli::builtin_canonical_command(&command).is_some());
    let line = match before_shadowing {
        Some(before) if !ends_at_known_command => before,
        _ => line,
    };
    Ok(AliasExpansion {
        args: [line.leading, line.command].concat(),
        alias_provided_double_dash: line.alias_provided_double_dash,
        locking_flags,
        config_args,
    })
}

/// The values of the `--config` flags that configure the builds of the command line Cargo runs.
///
/// Which of them count depends on the program that builds for the command.
fn config_args(line: &[String]) -> Vec<String> {
    let command = cli::subcommand_token_index(line).unwrap_or(line.len());
    let (front, behind) = line.split_at(command);
    let front = config_values(front);
    let name = behind.first().map(String::as_str);
    let behind = config_values(behind);
    match name {
        None => front,
        // For a command of its own, Cargo drops the flags in front once there is one behind.
        Some(name) if is_builtin(name) && behind.is_empty() => front,
        Some(name) if is_builtin(name) => behind,
        // These start a Cargo that gets the flags behind them, but not those in front.
        Some("clippy" | "nextest") => behind,
        // A short form is an alias to Cargo, which keeps the flags in front of one.
        Some(name) if is_shadowable_builtin(name) => [front, behind].concat(),
        // Any other external command has a `--config` of its own and builds without Cargo's.
        Some(_) => Vec::new(),
    }
}

/// The values of the `--config` flags in `args`, which end at `--`.
fn config_values(args: &[String]) -> Vec<String> {
    let mut args = args.iter().take_while(|arg| *arg != "--");
    let mut values = Vec::new();
    while let Some(arg) = args.next() {
        if arg == "--config" {
            values.extend(args.next().cloned());
        } else if let Some(value) = arg.strip_prefix("--config=") {
            values.push(value.to_string());
        }
    }
    values
}

/// Combine what the config files say of an alias with its `CARGO_ALIAS_<NAME>`
/// variable, which Cargo derives from the config key `alias.<name>`.
fn resolve_alias(
    name: &str,
    files: impl Iterator<Item = StringList>,
    env_var: impl Fn(&str) -> Option<String>,
) -> Option<Vec<String>> {
    let key = format!("CARGO_ALIAS_{}", name.to_uppercase().replace('-', "_"));
    // cargo-fc reads no alias from a `--config` argument.
    let alias = StringList::resolve(files, std::iter::empty(), env_var(&key))?;
    Some(alias.value.into_tokens())
}

#[cfg(test)]
mod tests {
    use super::*;
    use assert_fs::TempDir;
    use assert_fs::prelude::*;
    use color_eyre::eyre;
    use indoc::indoc;
    use std::path::Path;

    fn write(dir: &TempDir, body: &str) -> eyre::Result<()> {
        dir.child(".cargo").create_dir_all()?;
        dir.child(".cargo/config.toml").write_str(body)?;
        Ok(())
    }

    fn expand_aliases(args: Vec<String>, cwd: &Path) -> Vec<String> {
        expand_aliases_with_env(args, &CargoConfig::load(cwd), |_| None)
            .expect("alias expansion without cycles")
            .args
    }

    #[test_util::test]
    fn expands_string_alias_in_place() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "clippy --all-targets --no-deps"
            "#},
        )?;
        let args = vec!["lint".to_string(), "--workspace".to_string()];

        let out = expand_aliases(args, tmp.path());

        assert_eq!(out, ["clippy", "--all-targets", "--no-deps", "--workspace"]);
        Ok(())
    }

    #[test_util::test]
    fn expands_nested_aliases_until_builtin() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "ci --all-targets"
                ci = "clippy --no-deps"
            "#},
        )?;
        let args = vec!["lint".to_string(), "--workspace".to_string()];

        let out = expand_aliases(args, tmp.path());

        assert_eq!(out, ["clippy", "--no-deps", "--all-targets", "--workspace"]);
        Ok(())
    }

    #[test_util::test]
    fn splits_string_alias_on_whitespace_like_cargo() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "clippy --features 'foo bar' --target-dir C:\\fc"
            "#},
        )?;

        let out = expand_aliases(vec!["lint".to_string()], tmp.path());

        // Cargo applies no shell quoting or escaping to string aliases; an
        // argument containing spaces needs the array form.
        assert_eq!(
            out,
            [
                "clippy",
                "--features",
                "'foo",
                "bar'",
                "--target-dir",
                r"C:\fc"
            ]
        );
        Ok(())
    }

    #[test_util::test]
    fn keeps_array_alias_elements_verbatim() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = ["clippy", "--features", "foo bar"]
            "#},
        )?;

        let out = expand_aliases(vec!["lint".to_string()], tmp.path());

        assert_eq!(out, ["clippy", "--features", "foo bar"]);
        Ok(())
    }

    #[test_util::test]
    fn legacy_config_wins_over_config_toml_in_one_directory() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "build"
                only-toml = "check"
            "#},
        )?;
        tmp.child(".cargo/config").write_str(indoc! {r#"
            [alias]
            lint = "clippy"
        "#})?;

        // Cargo reads only the extensionless file when both exist, so aliases
        // defined only in `config.toml` are not visible either.
        assert_eq!(
            expand_aliases(vec!["lint".to_string()], tmp.path()),
            ["clippy"]
        );
        assert_eq!(
            expand_aliases(vec!["only-toml".to_string()], tmp.path()),
            ["only-toml"]
        );
        Ok(())
    }

    #[test_util::test]
    fn tracks_only_alias_provided_double_dash() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                wrapper = "run --package wrapper -- lint"
                serve = "run --package app"
            "#},
        )?;

        let wrapper = expand_aliases_with_info(
            vec!["wrapper".to_string()],
            &CargoConfig::load(tmp.path()),
            &ResolvedEnv::default(),
        )?;
        let serve = expand_aliases_with_info(
            vec![
                "serve".to_string(),
                "--".to_string(),
                "program-arg".to_string(),
            ],
            &CargoConfig::load(tmp.path()),
            &ResolvedEnv::default(),
        )?;

        // Only separators from alias bodies select after-separator placement;
        // user-provided trailing args stay program argv for a normal run alias.
        assert!(wrapper.alias_provided_double_dash);
        assert!(!serve.alias_provided_double_dash);
        Ok(())
    }

    #[test_util::test]
    fn user_alias_shadows_short_forms_and_clippy() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                clippy = "build"
                c = "test --no-run"
                check = "test"
                report = "version"
                t = "nextest run"
                lint = "t"
            "#},
        )?;
        let expand = |name: &str| expand_aliases(vec![name.to_string()], tmp.path());

        // Cargo lets a user alias shadow an external subcommand and a built-in
        // short form, warning about the first.
        assert_eq!(expand("clippy"), ["build"]);
        assert_eq!(expand("c"), ["test", "--no-run"]);
        // A shadowing alias to a command cargo-fc plans no policy for keeps the
        // built-in meaning, also when reached through another alias.
        assert_eq!(expand("t"), ["t"]);
        assert_eq!(expand("lint"), ["t"]);
        // Without an alias, a short form stays as it is.
        assert_eq!(expand("b"), ["b"]);
        // A full built-in name always wins, as in Cargo.
        assert_eq!(expand("check"), ["check"]);
        assert_eq!(expand("report"), ["report"]);
        Ok(())
    }

    /// Global flags in front of an alias's command do not hide that the command
    /// is another alias.
    /// As in Cargo, those of the last alias apply, beside the user's own.
    #[test_util::test]
    fn chain_goes_on_behind_global_flags() -> eyre::Result<()> {
        struct Case {
            typed: &'static [&'static str],
            args: &'static [&'static str],
            locking_flags: &'static [&'static str],
        }

        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                outer = "--quiet inner"
                inner = "--quiet check"
                nightly = "+nightly lint"
                lint = "--quiet clippy"
                check-ci = ["--config", "+ci.toml", "check"]
                deep = "+nightly --offline locked"
                locked = "--locked check"
                wrapper = "run --package wrapper -- lint --offline"
                c = "--frozen lint"
                t = "+nightly nextest run"
                r = "--quiet step"
                step = "--locked runner"
                runner = "nextest run"
                left = "--locked t"
                manual = "--help outer"
                short = "--locked b"
            "#},
        )?;

        for case in [
            // Cargo rejects a repeated `--quiet`, so the outer one must go.
            Case {
                typed: &["outer"],
                args: &["--quiet", "check"],
                locking_flags: &[],
            },
            // The toolchain of an earlier alias stays, unlike its flags.
            Case {
                typed: &["nightly"],
                args: &["+nightly", "--quiet", "clippy"],
                locking_flags: &[],
            },
            // The value of a flag is no toolchain.
            Case {
                typed: &["check-ci"],
                args: &["--config", "+ci.toml", "check"],
                locking_flags: &[],
            },
            // Cargo prints its help and never gets to `outer`.
            Case {
                typed: &["manual"],
                args: &["--help", "outer"],
                locking_flags: &[],
            },
            // The user's own flags stay, behind the toolchain.
            Case {
                typed: &["-v", "deep", "--workspace"],
                args: &["+nightly", "-v", "--locked", "check", "--workspace"],
                locking_flags: &["--locked"],
            },
            // Behind `--`, a flag belongs to the program.
            Case {
                typed: &["wrapper"],
                args: &["run", "--package", "wrapper", "--", "lint", "--offline"],
                locking_flags: &[],
            },
            // A shadowed short form is followed to the command it ends at.
            Case {
                typed: &["c"],
                args: &["--quiet", "clippy"],
                locking_flags: &[],
            },
            // Left to Cargo, it brings nothing from the aliases behind it, and
            // Cargo drops the `--locked` of `step`.
            Case {
                typed: &["t"],
                args: &["t"],
                locking_flags: &[],
            },
            Case {
                typed: &["r"],
                args: &["r"],
                locking_flags: &[],
            },
            // The same goes for a flag in front of the shadowed alias.
            Case {
                typed: &["left"],
                args: &["t"],
                locking_flags: &[],
            },
            // A short form without an alias is a command.
            Case {
                typed: &["short"],
                args: &["--locked", "b"],
                locking_flags: &["--locked"],
            },
        ] {
            let typed = case.typed.iter().map(ToString::to_string).collect();

            let expansion =
                expand_aliases_with_env(typed, &CargoConfig::load(tmp.path()), |_| None)?;

            assert_eq!(expansion.args, case.args, "{:?}", case.typed);
            assert_eq!(
                expansion.locking_flags, case.locking_flags,
                "{:?}",
                case.typed
            );
        }
        Ok(())
    }

    /// The plan follows the `--config` flags that configure the builds, on the line Cargo runs.
    #[test_util::test]
    fn config_args_are_the_flags_the_builds_get() -> eyre::Result<()> {
        struct Case {
            typed: &'static str,
            config_args: &'static [&'static str],
        }

        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                ci = "--config ci.toml check"
                nightly-ci = "--config nightly.toml ci"
                t = "nextest run"
            "#},
        )?;

        for case in [
            // In front of a command of Cargo's own, in both spellings, or with no command.
            Case {
                typed: "--config a.toml --config=b.toml check",
                config_args: &["a.toml", "b.toml"],
            },
            Case {
                typed: "--config a.toml",
                config_args: &["a.toml"],
            },
            // Behind one, also one cargo-fc has no policy for.
            Case {
                typed: "bench --config a.toml --config=b.toml",
                config_args: &["a.toml", "b.toml"],
            },
            // Cargo drops those in front once there is one behind.
            Case {
                typed: "--config a.toml rustc --config b.toml",
                config_args: &["b.toml"],
            },
            // Behind `--`, the flag is the program's.
            Case {
                typed: "--config a.toml run -- --config program.toml",
                config_args: &["a.toml"],
            },
            // A short form is an alias to Cargo, which keeps those in front of one.
            Case {
                typed: "--config a.toml b --config b.toml",
                config_args: &["a.toml", "b.toml"],
            },
            // `clippy` passes on those behind it, up to `--`, and keeps Cargo's own from the
            // builds.
            Case {
                typed: "--config a.toml clippy",
                config_args: &[],
            },
            Case {
                typed: "--config a.toml clippy --config b.toml -- --config clippy.toml",
                config_args: &["b.toml"],
            },
            // Any other external command has a `--config` of its own.
            Case {
                typed: "--config a.toml deny --config deny.toml",
                config_args: &[],
            },
            // `nextest` does the same as `clippy`, here behind a shadowed short form.
            Case {
                typed: "--config a.toml t --config b.toml",
                config_args: &["b.toml"],
            },
            // An alias cargo-fc expands leaves the last alias's flags in front of the command.
            Case {
                typed: "--config a.toml nightly-ci",
                config_args: &["a.toml", "ci.toml"],
            },
            Case {
                typed: "--config a.toml nightly-ci --config b.toml",
                config_args: &["b.toml"],
            },
        ] {
            let typed = case.typed.split(' ').map(String::from).collect();

            let expansion =
                expand_aliases_with_env(typed, &CargoConfig::load(tmp.path()), |_| None)?;

            assert_eq!(expansion.config_args, case.config_args, "{}", case.typed);
        }
        Ok(())
    }

    /// A `+toolchain` in an alias body stays in front of the command, where
    /// cargo-fc applies it as the toolchain override, although Cargo itself
    /// rejects one there.
    #[test_util::test]
    fn keeps_a_toolchain_from_an_alias_body() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                unused = "+nightly udeps --all-targets"
            "#},
        )?;

        let out = expand_aliases(vec!["unused".to_string()], tmp.path());

        assert_eq!(out, ["+nightly", "udeps", "--all-targets"]);
        Ok(())
    }

    #[test_util::test]
    fn leaves_non_target_builtin_subcommand_untouched() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                clean = "clippy"
            "#},
        )?;
        let args = vec!["clean".to_string()];

        assert_eq!(expand_aliases(args.clone(), tmp.path()), args);
        Ok(())
    }

    #[test_util::test]
    fn preserves_toolchain_prefix() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "clippy"
            "#},
        )?;
        let args = vec!["+nightly".to_string(), "lint".to_string()];

        assert_eq!(expand_aliases(args, tmp.path()), ["+nightly", "clippy"]);
        Ok(())
    }

    #[test_util::test]
    fn empty_alias_keeps_subcommand_token() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = ""
            "#},
        )?;

        let out = expand_aliases(
            vec!["lint".to_string(), "--workspace".to_string()],
            tmp.path(),
        );

        assert_eq!(out, ["lint", "--workspace"]);
        Ok(())
    }

    #[test_util::test]
    fn env_alias_overrides_config_alias() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                my-tool = "run --manifest-path ../tool/Cargo.toml --"
            "#},
        )?;
        let env_var = |key: &str| {
            (key == "CARGO_ALIAS_MY_TOOL")
                .then(|| "run --manifest-path /abs/tool/Cargo.toml --".to_string())
        };

        let out = expand_aliases_with_env(
            vec!["my-tool".to_string()],
            &CargoConfig::load(tmp.path()),
            env_var,
        )?
        .args;

        // Cargo maps `alias.my-tool` to `CARGO_ALIAS_MY_TOOL` and lets the
        // environment win over config files.
        assert_eq!(
            out,
            ["run", "--manifest-path", "/abs/tool/Cargo.toml", "--"]
        );
        Ok(())
    }

    #[test_util::test]
    fn env_alias_expands_without_config_files() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        let env_var =
            |key: &str| (key == "CARGO_ALIAS_LINT").then(|| "clippy --no-deps".to_string());

        let out = expand_aliases_with_env(
            vec!["lint".to_string()],
            &CargoConfig::load(tmp.path()),
            env_var,
        )?
        .args;

        assert_eq!(out, ["clippy", "--no-deps"]);
        Ok(())
    }

    #[test_util::test]
    fn env_alias_extends_array_alias() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = ["check"]
            "#},
        )?;
        let env_var =
            |key: &str| (key == "CARGO_ALIAS_LINT").then(|| "--all-targets --locked".to_string());

        let out = expand_aliases_with_env(
            vec!["lint".to_string()],
            &CargoConfig::load(tmp.path()),
            env_var,
        )?
        .args;

        // Cargo merges an environment value into a list instead of replacing it.
        assert_eq!(out, ["check", "--all-targets", "--locked"]);
        Ok(())
    }

    #[test_util::test]
    fn array_aliases_join_across_config_levels() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = ["clippy"]
            "#},
        )?;
        let nested = tmp.child("ws");
        nested.child(".cargo").create_dir_all()?;
        nested.child(".cargo/config.toml").write_str(indoc! {r#"
            [alias]
            lint = ["--no-deps"]
        "#})?;

        // Cargo joins arrays from every config level, nearer elements last.
        assert_eq!(
            expand_aliases(vec!["lint".to_string()], nested.path()),
            ["clippy", "--no-deps"]
        );
        Ok(())
    }

    #[test_util::test]
    fn nearest_config_to_cwd_wins() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                lint = "clippy"
            "#},
        )?;
        let nested = tmp.child("ws");
        nested.child(".cargo").create_dir_all()?;
        nested.child(".cargo/config.toml").write_str(indoc! {r#"
            [alias]
            lint = "check"
        "#})?;

        // Running from the nested directory sees its config over the parent's,
        // while the parent directory only sees its own.
        assert_eq!(
            expand_aliases(vec!["lint".to_string()], nested.path()),
            ["check"]
        );
        assert_eq!(
            expand_aliases(vec!["lint".to_string()], tmp.path()),
            ["clippy"]
        );
        Ok(())
    }

    #[test_util::test]
    fn cyclic_alias_is_an_error_like_cargo() -> eyre::Result<()> {
        let tmp = TempDir::new()?;
        write(
            &tmp,
            indoc! {r#"
                [alias]
                alpha = "beta"
                beta = "alpha"
                c = "c --locked"
            "#},
        )?;
        let expand = |name: &str| {
            expand_aliases_with_env(
                vec![name.to_string()],
                &CargoConfig::load(tmp.path()),
                |_| None,
            )
            .err()
            .map(|err| err.to_string())
        };

        assert_eq!(
            expand("alpha").as_deref(),
            Some("alias alpha has unresolvable recursive definition: alpha -> beta -> alpha")
        );
        assert_eq!(
            expand("c").as_deref(),
            Some("alias c has unresolvable recursive definition: c -> c")
        );
        Ok(())
    }
}
