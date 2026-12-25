use super::{
    Config, FeatureMatrixPatch, FlagConfig, ScopeConfig, SectionConfig, TargetOverride,
    WorkspaceConfig, WorkspaceTargetOverride,
};
use crate::config::EnvPatch;
use crate::config::patch::{StringSetPatch, TargetListPatch};

/// One position in the config precedence chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum ScopeId {
    WorkspaceBase,
    WorkspaceCommand,
    WorkspaceTarget,
    WorkspaceTargetCommand,
    PackageBase,
    PackageCommand,
    PackageTarget,
    PackageTargetCommand,
}

impl ScopeId {
    #[must_use]
    pub(crate) const fn is_command(self) -> bool {
        matches!(
            self,
            Self::WorkspaceCommand
                | Self::WorkspaceTargetCommand
                | Self::PackageCommand
                | Self::PackageTargetCommand
        )
    }

    #[must_use]
    pub(crate) const fn is_package(self) -> bool {
        matches!(
            self,
            Self::PackageBase
                | Self::PackageCommand
                | Self::PackageTarget
                | Self::PackageTargetCommand
        )
    }

    #[must_use]
    pub(crate) const fn source_kind(self) -> &'static str {
        match self {
            Self::WorkspaceBase => "workspace config",
            Self::WorkspaceCommand => "workspace subcommand override",
            Self::WorkspaceTarget => "workspace target override",
            Self::WorkspaceTargetCommand => "workspace target subcommand override",
            Self::PackageBase => "package config",
            Self::PackageCommand => "package subcommand override",
            Self::PackageTarget => "target override",
            Self::PackageTargetCommand => "target subcommand override",
        }
    }
}

/// Uniform borrowed view of one scope's payload.
#[derive(Clone, Copy, Default)]
pub(crate) struct ScopeView<'a> {
    pub(crate) inherits: bool,
    pub(crate) driver: Option<&'a str>,
    pub(crate) env: Option<&'a EnvPatch>,
    pub(crate) expand_targets: Option<bool>,
    pub(crate) targets: Option<&'a TargetListPatch>,
    pub(crate) exclude_packages: Option<&'a StringSetPatch>,
    pub(crate) features: Option<&'a FeatureMatrixPatch>,
    pub(crate) flags: FlagConfig,
}

pub(crate) struct Layer<'a> {
    pub(crate) scope: ScopeId,
    pub(crate) command: Option<&'a str>,
    pub(crate) entries: Vec<(&'a str, ScopeView<'a>)>,
}

pub(crate) struct Chain<'a> {
    pub(crate) layers: Vec<Layer<'a>>,
}

impl<'a> Chain<'a> {
    #[must_use]
    pub(crate) fn base(
        ws: &'a WorkspaceConfig,
        pkg: Option<&'a Config>,
        raw: Option<&'a str>,
        resolved: Option<&'a str>,
    ) -> Self {
        let mut layers = vec![Layer {
            scope: ScopeId::WorkspaceBase,
            command: None,
            entries: vec![("", workspace_base_view(ws))],
        }];
        if let Some((name, scope)) = selected_command_entry(raw, resolved, &ws.base.subcommands) {
            layers.push(command_layer(ScopeId::WorkspaceCommand, name, "", scope));
        }
        if let Some(pkg) = pkg {
            layers.push(Layer {
                scope: ScopeId::PackageBase,
                command: None,
                entries: vec![("", package_base_view(pkg))],
            });
            if let Some((name, scope)) =
                selected_command_entry(raw, resolved, &pkg.base.subcommands)
            {
                layers.push(command_layer(ScopeId::PackageCommand, name, "", scope));
            }
        }
        Self { layers }
    }

    #[must_use]
    pub(crate) fn workspace(
        ws: &'a WorkspaceConfig,
        ws_matched: &'a [(String, &'a WorkspaceTargetOverride)],
        raw: Option<&'a str>,
        resolved: Option<&'a str>,
    ) -> Self {
        let mut chain = Self::base(ws, None, raw, resolved);
        if !ws_matched.is_empty() {
            chain.layers.push(Layer {
                scope: ScopeId::WorkspaceTarget,
                command: None,
                entries: ws_matched
                    .iter()
                    .map(|(expr, section)| (expr.as_str(), scope_view(&section.settings)))
                    .collect(),
            });
            let (command, entries) =
                target_command_entries(ws_matched.iter().map(|(expr, section)| {
                    (
                        expr.as_str(),
                        selected_command_entry(raw, resolved, &section.subcommands),
                    )
                }));
            if !entries.is_empty() {
                chain.layers.push(Layer {
                    scope: ScopeId::WorkspaceTargetCommand,
                    command,
                    entries,
                });
            }
        }
        chain
    }

    #[must_use]
    pub(crate) fn full(
        ws: &'a WorkspaceConfig,
        ws_matched: &'a [(String, &'a WorkspaceTargetOverride)],
        pkg: &'a Config,
        pkg_matched: Vec<(&'a str, &'a TargetOverride)>,
        raw: Option<&'a str>,
        resolved: Option<&'a str>,
    ) -> Self {
        let mut layers = Vec::new();
        let workspace = Self::workspace(ws, ws_matched, raw, resolved);
        layers.extend(workspace.layers);
        layers.push(Layer {
            scope: ScopeId::PackageBase,
            command: None,
            entries: vec![("", package_base_view(pkg))],
        });
        if let Some((name, scope)) = selected_command_entry(raw, resolved, &pkg.base.subcommands) {
            layers.push(command_layer(ScopeId::PackageCommand, name, "", scope));
        }
        if !pkg_matched.is_empty() {
            layers.push(Layer {
                scope: ScopeId::PackageTarget,
                command: None,
                entries: pkg_matched
                    .iter()
                    .map(|(expr, section)| (*expr, scope_view(&section.settings)))
                    .collect(),
            });
            let (command, entries) =
                target_command_entries(pkg_matched.into_iter().map(|(expr, section)| {
                    (
                        expr,
                        selected_command_entry(raw, resolved, &section.subcommands),
                    )
                }));
            if !entries.is_empty() {
                layers.push(Layer {
                    scope: ScopeId::PackageTargetCommand,
                    command,
                    entries,
                });
            }
        }
        Self { layers }
    }
}

fn workspace_base_view(ws: &WorkspaceConfig) -> ScopeView<'_> {
    scope_view(&ws.base.settings)
}

fn package_base_view(pkg: &Config) -> ScopeView<'_> {
    scope_view(&pkg.base.settings)
}

fn scope_view(scope: &ScopeConfig) -> ScopeView<'_> {
    ScopeView {
        inherits: scope.should_inherit(),
        driver: scope.driver.as_deref(),
        env: scope.env.as_ref(),
        expand_targets: scope.expand_targets,
        targets: scope.targets.as_ref(),
        exclude_packages: scope.exclude_packages.as_ref(),
        features: Some(&scope.features),
        flags: scope.flags,
    }
}

fn command_layer<'a>(
    scope: ScopeId,
    command: &'a str,
    label: &'a str,
    command_scope: &'a ScopeConfig,
) -> Layer<'a> {
    Layer {
        scope,
        command: Some(command),
        entries: vec![(label, scope_view(command_scope))],
    }
}

fn target_command_entries<'a>(
    commands: impl IntoIterator<Item = (&'a str, Option<(&'a str, &'a ScopeConfig)>)>,
) -> (Option<&'a str>, Vec<(&'a str, ScopeView<'a>)>) {
    let mut command_name = None;
    let mut entries = Vec::new();
    for (expr, command) in commands {
        if let Some((name, scope)) = command {
            command_name.get_or_insert(name);
            entries.push((expr, scope_view(scope)));
        }
    }
    (command_name, entries)
}

/// The `subcommands` entry for the command the user typed (`raw`) or the one
/// its aliases resolved to (`resolved`).
///
/// An exact entry for `raw` wins.
/// A built-in short form such as `b` falls back to its full command's entry
/// only when no alias replaced it; once `b = "test"` expands, the resolved
/// `test` supplies the policy, since that is the command Cargo runs.
impl SectionConfig {
    /// Whether the section can change which targets the command is expanded to.
    pub(crate) fn decides_expansion(&self, raw: Option<&str>, resolved: Option<&str>) -> bool {
        let command = selected_command_entry(raw, resolved, &self.subcommands);
        let decides = |scope: &ScopeConfig| {
            !scope.should_inherit()
                || scope.expand_targets.is_some()
                || scope.flags.no_targets.is_some()
        };
        decides(&self.settings) || command.is_some_and(|(_, scope)| decides(scope))
    }
}

fn selected_command_entry<'a>(
    raw: Option<&str>,
    resolved: Option<&str>,
    subcommands: &'a std::collections::BTreeMap<String, ScopeConfig>,
) -> Option<(&'a str, &'a ScopeConfig)> {
    if resolved == raw {
        return raw.and_then(|token| command_entry_for_token(token, subcommands));
    }
    raw.and_then(|raw| subcommands.get_key_value(raw))
        .map(|(name, scope)| (name.as_str(), scope))
        .or_else(|| resolved.and_then(|token| command_entry_for_token(token, subcommands)))
}

fn command_entry_for_token<'a>(
    token: &str,
    subcommands: &'a std::collections::BTreeMap<String, ScopeConfig>,
) -> Option<(&'a str, &'a ScopeConfig)> {
    if let Some((name, scope)) = subcommands.get_key_value(token) {
        return Some((name.as_str(), scope));
    }
    let canonical = crate::cli::builtin_canonical_command(token)?;
    subcommands
        .get_key_value(canonical)
        .map(|(name, scope)| (name.as_str(), scope))
}

#[cfg(test)]
mod tests {
    use super::{command_entry_for_token, selected_command_entry};
    use crate::config::ScopeConfig;
    use color_eyre::eyre;
    use color_eyre::eyre::OptionExt as _;
    use std::collections::BTreeMap;

    #[test_util::test]
    fn builtin_short_alias_inherits_long_command_policy() {
        let subcommands = BTreeMap::from([(
            "build".to_string(),
            ScopeConfig {
                expand_targets: Some(false),
                ..ScopeConfig::default()
            },
        )]);

        let override_config = command_entry_for_token("b", &subcommands);

        assert_eq!(
            override_config.and_then(|(_name, config)| config.expand_targets),
            Some(false)
        );
    }

    #[test_util::test]
    fn builtin_short_alias_exact_policy_wins_over_long_command_policy() {
        let subcommands = BTreeMap::from([
            (
                "build".to_string(),
                ScopeConfig {
                    expand_targets: Some(false),
                    ..ScopeConfig::default()
                },
            ),
            (
                "b".to_string(),
                ScopeConfig {
                    expand_targets: Some(true),
                    ..ScopeConfig::default()
                },
            ),
        ]);

        let override_config = command_entry_for_token("b", &subcommands);

        assert_eq!(
            override_config.and_then(|(_name, config)| config.expand_targets),
            Some(true)
        );
    }

    /// A short form an alias replaced takes the policy of the command it runs,
    /// not of the built-in it shadows, unless it has an exact entry.
    #[test_util::test]
    fn expanded_short_form_takes_the_resolved_command_policy() {
        let scope = |expand_targets| ScopeConfig {
            expand_targets: Some(expand_targets),
            ..ScopeConfig::default()
        };
        let mut subcommands = BTreeMap::from([
            ("build".to_string(), scope(false)),
            ("test".to_string(), scope(true)),
        ]);
        let selected = |subcommands: &BTreeMap<String, ScopeConfig>, raw, resolved| {
            selected_command_entry(Some(raw), Some(resolved), subcommands)
                .map(|(name, _config)| name.to_string())
        };

        // `b = "test"` and a plain `b`
        assert_eq!(selected(&subcommands, "b", "test").as_deref(), Some("test"));
        assert_eq!(selected(&subcommands, "b", "b").as_deref(), Some("build"));

        // An exact entry for the typed name still wins.
        subcommands.insert("b".to_string(), scope(false));
        assert_eq!(selected(&subcommands, "b", "test").as_deref(), Some("b"));
    }

    #[test_util::test]
    fn command_entry_returns_matched_name() -> eyre::Result<()> {
        let subcommands = BTreeMap::from([("test".to_string(), ScopeConfig::default())]);

        let (name, _config) =
            command_entry_for_token("t", &subcommands).ok_or_eyre("alias match")?;

        assert_eq!(name, "test");
        Ok(())
    }
}
