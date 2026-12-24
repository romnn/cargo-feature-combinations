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

#[derive(Debug, Default, Deserialize)]
pub(crate) struct CargoConfig {
    #[serde(default)]
    pub(crate) alias: BTreeMap<String, StringList>,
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

    /// The value once `nearer`, a definition of higher precedence, applies:
    /// like Cargo, it replaces a string but extends an array.
    pub(crate) fn overlaid(self, nearer: Self) -> Self {
        match self {
            StringList::Str(_) => nearer,
            StringList::List(mut farther) => {
                farther.extend(nearer.into_tokens());
                StringList::List(farther)
            }
        }
    }
}

impl CargoConfig {
    /// Loads and merges the config files Cargo discovers from `cwd`.
    pub(crate) fn load(cwd: &Path) -> Self {
        let mut config = Self::default();
        for path in config_paths(cwd) {
            config.overlay(Self::read(&path));
        }
        config
    }

    /// The targets Cargo builds for when a command names none, or an empty list
    /// if that is the host.
    ///
    /// `config_args` holds the values of Cargo's `--config` flags, which win over
    /// `CARGO_BUILD_TARGET` as `env` resolves it, which wins over the files.
    pub(crate) fn default_targets(
        mut self,
        config_args: &[String],
        cwd: &Path,
        env: &ResolvedEnv,
    ) -> Vec<EffectiveTarget> {
        let mut source = TargetSource::CargoConfig;
        let variable = env
            .effective_var("CARGO_BUILD_TARGET")
            .and_then(|triple| triple.into_string().ok())
            .filter(|triple| !triple.trim().is_empty());
        if let Some(triple) = variable {
            if !matches!(self.build.target, Some(StringList::List(_))) {
                source = TargetSource::CargoBuildTargetEnv;
            }
            self.overlay_target(StringList::Str(triple));
        }
        for arg in config_args {
            let file = cwd.join(arg);
            let config: Self = if file.is_file() {
                Self::read(&file)
            } else {
                // Cargo reports a malformed argument once it runs.
                toml::from_str(arg).unwrap_or_default()
            };
            if let Some(target) = config.build.target {
                source = TargetSource::CargoConfig;
                self.overlay_target(target);
            }
        }

        let targets = match self.build.target {
            Some(StringList::List(targets)) => targets,
            Some(StringList::Str(target)) => vec![target],
            None => Vec::new(),
        };
        let mut effective = Vec::<EffectiveTarget>::new();
        for target in targets {
            let triple = TargetTriple(target.trim().to_string());
            if !triple.0.is_empty() && !effective.iter().any(|target| target.triple == triple) {
                effective.push(EffectiveTarget { triple, source });
            }
        }
        effective
    }

    fn overlay(&mut self, nearer: Self) {
        for (name, value) in nearer.alias {
            let value = match self.alias.remove(&name) {
                Some(farther) => farther.overlaid(value),
                None => value,
            };
            self.alias.insert(name, value);
        }
        if let Some(target) = nearer.build.target {
            self.overlay_target(target);
        }
    }

    fn overlay_target(&mut self, nearer: StringList) {
        self.build.target = Some(match self.build.target.take() {
            Some(farther) => farther.overlaid(nearer),
            None => nearer,
        });
    }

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
        let mut config: Self = match toml::from_str(&contents) {
            Ok(config) => config,
            Err(err) => {
                print_warning!("failed to parse cargo config {}: {err}", path.display());
                return Self::default();
            }
        };
        // Cargo resolves the path of a custom target from the directory that
        // holds `.cargo`.
        let root = path.parent().and_then(Path::parent);
        let targets = match &mut config.build.target {
            Some(StringList::List(targets)) => targets.as_mut_slice(),
            Some(StringList::Str(target)) => std::slice::from_mut(target),
            None => &mut [],
        };
        for target in targets.iter_mut().filter(|target| is_target_file(target)) {
            if let Some(root) = root {
                *target = root.join(&target).to_string_lossy().into_owned();
            }
        }
        config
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

    /// The default targets below `outer/inner`, which has a config file at each level.
    fn default_targets(
        outer: &str,
        inner: &str,
        env: Option<&str>,
        args: &[&str],
    ) -> eyre::Result<Vec<(String, TargetSource)>> {
        let temp = TempDir::new()?;
        temp.child("outer/.cargo/config.toml").write_str(outer)?;
        temp.child("outer/inner/.cargo/config.toml")
            .write_str(inner)?;
        temp.child("outer/inner/extra/ci.toml")
            .write_str(r#"build.target = "from-file""#)?;
        let cwd = temp.child("outer/inner").to_path_buf();
        let mut resolved = ResolvedEnv::default();
        // An empty value keeps the caller's own variable out, and Cargo ignores one.
        resolved.set(
            "CARGO_BUILD_TARGET".to_string(),
            EnvValue::from_validated(env.unwrap_or_default().to_string()),
        );
        let args: Vec<String> = args.iter().map(ToString::to_string).collect();
        let root = temp.path().to_string_lossy().into_owned();
        Ok(CargoConfig::load(&cwd)
            .default_targets(&args, &cwd, &resolved)
            .into_iter()
            .map(|target| (target.triple.0.replace(&root, ""), target.source))
            .collect())
    }

    #[test_util::test]
    fn the_target_of_highest_precedence_wins() -> eyre::Result<()> {
        let outer = r#"build.target = "outer""#;
        let inner = r#"build.target = "inner""#;
        let config = |triple: &str| vec![(triple.to_string(), TargetSource::CargoConfig)];

        sim_assert_eq!(default_targets("", "", None, &[])?, vec![]);
        sim_assert_eq!(default_targets(outer, "", None, &[])?, config("outer"));
        sim_assert_eq!(default_targets(outer, inner, None, &[])?, config("inner"));
        sim_assert_eq!(
            default_targets(outer, inner, Some("env"), &[])?,
            vec![("env".to_string(), TargetSource::CargoBuildTargetEnv)]
        );
        let first = r#"build.target = "first""#;
        sim_assert_eq!(
            default_targets(outer, inner, Some("env"), &[first, "extra/ci.toml"])?,
            config("from-file")
        );
        Ok(())
    }

    #[test_util::test]
    fn lists_from_several_places_are_joined() -> eyre::Result<()> {
        let targets = default_targets(
            r#"build.target = ["a", "b"]"#,
            r#"build.target = ["b", "c"]"#,
            Some("d"),
            &[r#"build.target = ["e"]"#],
        )?;

        let triples: Vec<_> = targets.iter().map(|(triple, _)| triple.as_str()).collect();
        sim_assert_eq!(triples, ["a", "b", "c", "d", "e"]);
        Ok(())
    }

    /// Cargo resolves a custom target from the directory that holds `.cargo`.
    #[cfg(unix)]
    #[test_util::test]
    fn a_custom_target_is_relative_to_its_config_file() -> eyre::Result<()> {
        let targets = default_targets(r#"build.target = "targets/board.json""#, "", None, &[])?;

        sim_assert_eq!(
            targets,
            vec![(
                "/outer/targets/board.json".to_string(),
                TargetSource::CargoConfig
            )]
        );
        Ok(())
    }
}
