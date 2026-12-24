//! The parts of Cargo's own configuration cargo-fc plans with.
//!
//! Stable Cargo has no command that prints its effective configuration, so
//! cargo-fc reads the files itself.

use crate::config::ResolvedEnv;
use crate::print_warning;
use crate::target::{EffectiveTarget, TargetSource, TargetTriple};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

/// The config files Cargo discovers from a directory, from lowest to highest precedence.
#[derive(Debug)]
pub(crate) struct CargoConfig {
    files: Vec<Source>,
}

/// What one TOML source defines: a config file or a `--config` argument.
#[derive(Debug, Default, Deserialize)]
struct Source {
    #[serde(default)]
    alias: BTreeMap<String, StringList>,
    #[serde(default)]
    build: BuildConfig,
}

#[derive(Debug, Default, Deserialize)]
struct BuildConfig {
    target: Option<StringList>,
}

/// A config value that is one string or an array of them.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub(crate) enum StringList {
    List(Vec<String>),
    Str(String),
}

/// A value with every source that defines it applied.
pub(crate) struct Resolved {
    pub(crate) value: StringList,
    /// Whether the environment variable replaces what the other sources define.
    pub(crate) from_variable: bool,
}

impl StringList {
    /// Splits a string on whitespace without shell quoting, as Cargo does for
    /// an alias, so `cargo fc <alias>` runs exactly the argv `cargo <alias>`
    /// would.
    pub(crate) fn into_tokens(self) -> Vec<String> {
        match self {
            StringList::List(list) => list,
            StringList::Str(s) => s.split_whitespace().map(str::to_owned).collect(),
        }
    }

    /// The value once `later`, the next TOML source in Cargo's order, defines it too.
    ///
    /// An array extends an array, and a string replaces a string.
    /// Cargo rejects a mix of the two.
    fn merged(self, later: Self) -> Self {
        match (self, later) {
            (StringList::List(mut list), StringList::List(more)) => {
                list.extend(more);
                StringList::List(list)
            }
            (_, later) => later,
        }
    }

    /// Resolves a value as Cargo does from what its config files, its `--config` arguments and
    /// the value's environment variable define, or returns `None` if nothing defines it.
    ///
    /// `files` and `args` are each in the order Cargo reads them.
    /// Cargo merges the files, then the arguments, and applies the variable to the result, so
    /// the variable is not one more source in that order.
    pub(crate) fn resolve(
        files: impl Iterator<Item = Self>,
        args: impl Iterator<Item = Self>,
        variable: Option<String>,
    ) -> Option<Resolved> {
        let args = args.reduce(Self::merged);
        let from_arg = args.is_some();
        let toml = files.chain(args).reduce(Self::merged);
        // An empty variable adds nothing to an array, and Cargo rejects one in place of a string.
        let variable = variable.filter(|variable| !variable.trim().is_empty());
        let (value, from_variable) = match (toml, variable) {
            // The variable's words extend an array, wherever that comes from.
            (Some(StringList::List(mut list)), Some(variable)) => {
                list.extend(variable.split_whitespace().map(str::to_owned));
                (StringList::List(list), false)
            }
            // The variable replaces a string of the files, but not one of an argument.
            (Some(StringList::Str(_)) | None, Some(variable)) if !from_arg => {
                (StringList::Str(variable), true)
            }
            (toml, _) => (toml?, false),
        };
        Some(Resolved {
            value,
            from_variable,
        })
    }
}

impl CargoConfig {
    /// Loads the config files Cargo discovers from `cwd`.
    pub(crate) fn load(cwd: &Path) -> Self {
        let files = config_paths(cwd)
            .iter()
            .map(|path| Source::read(path))
            .collect();
        Self { files }
    }

    /// What each config file that defines the alias `name` says, in Cargo's order.
    pub(crate) fn alias(&self, name: &str) -> impl Iterator<Item = StringList> {
        self.files
            .iter()
            .filter_map(move |file| file.alias.get(name).cloned())
    }

    /// The targets Cargo builds for when a command names none, or an empty list
    /// if that is the host.
    ///
    /// `config_args` holds the values of Cargo's `--config` flags, each a TOML `key = value` or
    /// the path of a file, and `env` resolves `CARGO_BUILD_TARGET`.
    pub(crate) fn default_targets(
        &self,
        config_args: &[String],
        cwd: &Path,
        env: &ResolvedEnv,
    ) -> Vec<EffectiveTarget> {
        let files = self
            .files
            .iter()
            .filter_map(|file| file.build.target.clone());
        let args = config_args.iter().filter_map(|arg| {
            let file = cwd.join(arg);
            let source = if file.is_file() {
                Source::read(&file)
            } else {
                // Cargo reports a malformed argument once it runs.
                toml::from_str(arg).unwrap_or_default()
            };
            source.build.target
        });
        let variable = env
            .effective_var("CARGO_BUILD_TARGET")
            .and_then(|variable| variable.into_string().ok());
        let Some(resolved) = StringList::resolve(files, args, variable) else {
            return Vec::new();
        };

        let source = if resolved.from_variable {
            TargetSource::CargoBuildTargetEnv
        } else {
            TargetSource::CargoConfig
        };
        let targets = match resolved.value {
            StringList::List(targets) => targets,
            StringList::Str(target) => vec![target],
        };
        let mut effective = Vec::<EffectiveTarget>::new();
        for target in targets {
            let triple = TargetTriple(target.trim().to_string());
            if !triple.as_str().is_empty()
                && !effective.iter().any(|target| target.triple == triple)
            {
                effective.push(EffectiveTarget { triple, source });
            }
        }
        effective
    }
}

impl Source {
    /// Reads one config file, warning about one that cannot be used.
    fn read(path: &Path) -> Self {
        let contents = match std::fs::read_to_string(path) {
            Ok(contents) => contents,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Self::default(),
            Err(err) => {
                print_warning!("failed to read cargo config {}: {err}", path.display());
                return Self::default();
            }
        };
        let mut source: Self = match toml::from_str(&contents) {
            Ok(source) => source,
            Err(err) => {
                print_warning!("failed to parse cargo config {}: {err}", path.display());
                return Self::default();
            }
        };
        // Cargo resolves the path of a custom target from the parent of the file's directory,
        // which holds `.cargo` for a file it discovers.
        let root = path.parent().and_then(Path::parent);
        let targets = match &mut source.build.target {
            Some(StringList::List(targets)) => targets.as_mut_slice(),
            Some(StringList::Str(target)) => std::slice::from_mut(target),
            None => &mut [],
        };
        for target in targets.iter_mut().filter(|target| is_target_file(target)) {
            if let Some(root) = root {
                *target = root.join(&target).to_string_lossy().into_owned();
            }
        }
        source
    }
}

/// Whether a target is a custom target specification rather than a triple.
pub(crate) fn is_target_file(target: &str) -> bool {
    Path::new(target)
        .extension()
        .is_some_and(|extension| extension == "json")
}

/// Cargo config files from lowest to highest precedence, mirroring Cargo's
/// discovery from `cwd`.
///
/// Every ancestor of `cwd` contributes its `.cargo` directory from the
/// filesystem root down, so the nearest config wins.
/// `$CARGO_HOME` comes first unless it already is one of those directories, in
/// which case it keeps its ancestor position.
fn config_paths(cwd: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = cwd.ancestors().map(|dir| dir.join(".cargo")).collect();
    dirs.reverse();
    if let Some(home) = cargo_home()
        && !dirs.contains(&home)
    {
        dirs.insert(0, home);
    }
    dirs.iter().filter_map(|dir| config_file(dir)).collect()
}

/// The config file Cargo reads in `dir`: the legacy extensionless `config`
/// wins over `config.toml` when both exist.
fn config_file(dir: &Path) -> Option<PathBuf> {
    ["config", "config.toml"]
        .into_iter()
        .map(|name| dir.join(name))
        .find(|path| path.exists())
}

fn cargo_home() -> Option<PathBuf> {
    if let Some(home) = std::env::var_os("CARGO_HOME") {
        return Some(PathBuf::from(home));
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".cargo"))
}

#[cfg(test)]
mod tests {
    use super::CargoConfig;
    use crate::config::{EnvValue, ResolvedEnv};
    use crate::target::TargetSource;
    use assert_fs::TempDir;
    use assert_fs::prelude::*;
    use color_eyre::eyre;
    use similar_asserts::assert_eq as sim_assert_eq;

    /// What defines `build.target` for a command run in `outer/inner`, and what Cargo makes of it.
    struct Case {
        /// The config file of `outer`.
        outer: &'static str,
        /// The config file of `outer/inner`.
        inner: &'static str,
        /// The values of the `--config` flags.
        args: &'static [&'static str],
        /// `CARGO_BUILD_TARGET`.
        variable: Option<&'static str>,
        /// The targets, with paths below the directory that holds `outer` starting at `/outer`.
        targets: &'static [&'static str],
        /// The source of every target.
        source: TargetSource,
    }

    /// Nothing defines a target, so Cargo builds for the host.
    const HOST: Case = Case {
        outer: "",
        inner: "",
        args: &[],
        variable: None,
        targets: &[],
        source: TargetSource::CargoConfig,
    };

    #[test_util::test]
    fn default_targets_follow_cargo_for_every_mix_of_sources() -> eyre::Result<()> {
        let temp = TempDir::new()?;
        let cwd = temp.child("outer/inner");
        cwd.child("extra/ci.toml")
            .write_str(r#"build.target = "specs/ci.json""#)?;
        let root = temp.path().to_string_lossy().into_owned();

        let cases = [
            HOST,
            // The nearest file's string replaces the others.
            Case {
                outer: r#"build.target = "outer""#,
                inner: r#"build.target = "inner""#,
                targets: &["inner"],
                ..HOST
            },
            // The variable replaces a string of the files, and stands alone without one.
            Case {
                outer: r#"build.target = "outer""#,
                variable: Some("variable"),
                targets: &["variable"],
                source: TargetSource::CargoBuildTargetEnv,
                ..HOST
            },
            Case {
                variable: Some("variable"),
                targets: &["variable"],
                source: TargetSource::CargoBuildTargetEnv,
                ..HOST
            },
            // An empty variable counts as not set.
            Case {
                outer: r#"build.target = "outer""#,
                variable: Some(""),
                targets: &["outer"],
                ..HOST
            },
            // A string argument wins over the variable, and the last one over the others.
            Case {
                outer: r#"build.target = "outer""#,
                args: &[r#"build.target = "first""#],
                variable: Some("variable"),
                targets: &["first"],
                ..HOST
            },
            Case {
                args: &[r#"build.target = "first""#, r#"build.target = "second""#],
                variable: Some("variable"),
                targets: &["second"],
                ..HOST
            },
            // Arrays join from the farthest file to the last argument, each target once.
            // The variable's words extend them.
            Case {
                outer: r#"build.target = ["a", "b"]"#,
                inner: r#"build.target = ["b", "c"]"#,
                args: &[r#"build.target = ["d"]"#, r#"build.target = ["e"]"#],
                variable: Some("f a g"),
                targets: &["a", "b", "c", "d", "e", "f", "g"],
                ..HOST
            },
            // The variable extends an array that only an argument defines.
            Case {
                args: &[r#"build.target = ["arg"]"#],
                variable: Some("variable"),
                targets: &["arg", "variable"],
                ..HOST
            },
            // Cargo reports a malformed argument when it runs.
            Case {
                outer: r#"build.target = "outer""#,
                args: &["build.target ="],
                targets: &["outer"],
                ..HOST
            },
            // A custom target of a file is relative to the parent of the file's directory.
            Case {
                outer: r#"build.target = "specs/board.json""#,
                targets: &["/outer/specs/board.json"],
                ..HOST
            },
            Case {
                args: &["extra/ci.toml"],
                targets: &["/outer/inner/specs/ci.json"],
                ..HOST
            },
            // Any other one stays relative to the working directory.
            Case {
                args: &[r#"build.target = "specs/board.json""#],
                targets: &["specs/board.json"],
                ..HOST
            },
            Case {
                variable: Some("specs/board.json"),
                targets: &["specs/board.json"],
                source: TargetSource::CargoBuildTargetEnv,
                ..HOST
            },
        ];

        for case in cases {
            temp.child("outer/.cargo/config.toml")
                .write_str(case.outer)?;
            cwd.child(".cargo/config.toml").write_str(case.inner)?;
            let args: Vec<String> = case.args.iter().map(ToString::to_string).collect();
            let mut env = ResolvedEnv::default();
            // Removing the variable keeps the one of the test process out.
            match case.variable {
                Some(variable) => env.set(
                    "CARGO_BUILD_TARGET".to_string(),
                    EnvValue::from_validated(variable.to_string()),
                ),
                None => env.remove("CARGO_BUILD_TARGET"),
            }

            let targets = CargoConfig::load(&cwd).default_targets(&args, &cwd, &env);

            let sources = format!(
                "{} / {} / {args:?} / {:?}",
                case.outer, case.inner, case.variable
            );
            let triples: Vec<String> = targets
                .iter()
                .map(|target| target.triple.as_str().replace(&root, "").replace('\\', "/"))
                .collect();
            sim_assert_eq!(triples, case.targets, "{sources}");
            assert!(
                targets.iter().all(|target| target.source == case.source),
                "{sources}"
            );
        }
        Ok(())
    }
}
