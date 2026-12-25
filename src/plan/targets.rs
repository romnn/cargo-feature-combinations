//! Target selection and target-plan construction.
//!
//! This is the outer execution axis: it decides which target triples each
//! selected package is visited for, deduplicated by triple for stable
//! scheduling and output, while every package-target assignment carries its
//! [`TargetSource`] so injection and output decisions stay local to the
//! assignment.
//!
//! Target *selection* (this module) is kept separate from target-specific
//! *config resolution* ([`crate::config::resolve`]): target lists choose the
//! outer axis, from which `target.'cfg(...)'` overrides can remove a target or
//! add one that the command leaves out in general. Everything else in an
//! override shapes the feature matrix of one already-selected target.

use crate::cfg_eval::CfgEvaluator;
use crate::config::resolve::{TargetExpansionDecision, TargetListResolution, matching_overrides};
use crate::config::{Chain, Config, FlagConfig, WorkspaceConfig, WorkspaceTargetOverride};
use crate::target::{EffectiveTarget, TargetEnvironment, TargetSource, TargetTriple};
use crate::{print_note, print_warning};
use color_eyre::eyre::{self, OptionExt as _, WrapErr as _};
use std::collections::HashSet;

/// A package selected for processing together with its cached base config.
///
/// Configs are loaded once before planning so neither planning nor
/// execution-plan construction re-reads the manifest (which would duplicate
/// deprecation warnings).
pub struct SelectedPackage<'a> {
    /// The selected package.
    pub package: &'a cargo_metadata::Package,
    /// The cached base cargo-fc config for this package.
    pub config: &'a Config,
}

/// A package assigned to one concrete target.
pub struct PlannedPackage<'a> {
    /// The package.
    pub package: &'a cargo_metadata::Package,
    /// The cached base cargo-fc config for this package.
    pub config: &'a Config,
    /// The concrete target and where it came from.
    pub target: EffectiveTarget,
    /// Whether surviving output for this package-target should show target
    /// attribution.
    pub show_target: bool,
}

/// All package assignments for one concrete target triple.
pub struct TargetPlan<'a> {
    /// The concrete target triple this plan is for.
    pub target: TargetTriple,
    /// Workspace target override sections whose cfg matched this triple.
    pub(crate) ws_matched: Vec<(String, &'a WorkspaceTargetOverride)>,
    /// The package assignments for this target, in selected-package order.
    pub packages: Vec<PlannedPackage<'a>>,
}

/// The full set of target plans for an invocation.
pub struct TargetPlans<'a> {
    /// Target plans in deterministic order (workspace target order, then
    /// package-only targets, then the fallback target).
    pub plans: Vec<TargetPlan<'a>>,
    /// The workspace base exclude set (workspace + deprecated root
    /// `exclude_packages`), threaded to execution for command-aware resolution.
    pub base_exclude: HashSet<String>,
    /// Whether a package has configured targets that are all left out because the
    /// command is not known to take a `--target` flag, and not by a setting.
    pub ignores_configured_targets: bool,
}

/// One assignment per target Cargo builds for without a `--target` flag.
///
/// A run without the flag builds all of them, so each of several names its target to Cargo.
fn fallback_assignments(
    env: &TargetEnvironment,
    show_target: bool,
) -> eyre::Result<Vec<PackageTargetAssignment>> {
    let targets = env.default_targets()?;
    let several = targets.len() > 1;
    Ok(targets
        .into_iter()
        .map(|mut target| {
            if several {
                target.source = TargetSource::CargoConfigList;
            }
            PackageTargetAssignment {
                target,
                show_target: show_target || several,
            }
        })
        .collect())
}

/// The only assignment of a package for which the command passes no `--target` flag.
///
/// Of several targets, all of which Cargo then builds at once, the plan follows
/// the first.
/// Next to another assignment, this run could build the target of that one as well.
fn single_fallback_assignment(env: &TargetEnvironment) -> eyre::Result<PackageTargetAssignment> {
    let target = env
        .default_targets()?
        .into_iter()
        .next()
        .ok_or_eyre("no default target")?;
    Ok(PackageTargetAssignment {
        target,
        show_target: false,
    })
}

/// Per-package resolved effective target list.
struct PackageTargets<'a> {
    package: &'a cargo_metadata::Package,
    config: &'a Config,
    targets: Vec<PackageTargetAssignment>,
    /// See [`TargetPlans::ignores_configured_targets`].
    ignores_configured_targets: bool,
}

/// One selected target for one package before workspace exclusions run.
#[derive(Clone)]
struct PackageTargetAssignment {
    target: EffectiveTarget,
    show_target: bool,
}

/// The config-chain inputs shared by every per-package `targets` resolution:
/// the workspace config and the cargo subcommand tokens that drive
/// command-aware patches.
#[derive(Clone, Copy)]
struct TargetsChainContext<'a> {
    workspace: &'a WorkspaceConfig,
    raw_command: Option<&'a str>,
    resolved_command: Option<&'a str>,
    cli_flags: FlagConfig,
    /// Whether the command takes a `--target` flag, unless its settings say otherwise.
    expands_by_default: bool,
}

impl TargetsChainContext<'_> {
    /// Resolve the command-aware `targets` list of one package, or of the workspace.
    fn targets_list(
        &self,
        config: Option<&Config>,
        env: &TargetEnvironment,
    ) -> eyre::Result<TargetListResolution> {
        Chain::base(
            self.workspace,
            config,
            self.raw_command,
            self.resolved_command,
        )
        .targets_list(env)
    }

    /// Whether the command builds the configured targets of a package, by the
    /// settings outside of target sections.
    fn expansion(&self, config: &Config) -> eyre::Result<TargetExpansionDecision> {
        Chain::base(
            self.workspace,
            Some(config),
            self.raw_command,
            self.resolved_command,
        )
        .target_expansion(self.cli_flags, self.expands_by_default)
    }

    /// Whether the command builds `target` for a package, by all settings that apply there.
    fn expansion_for(
        &self,
        config: &Config,
        target: &TargetTriple,
        evaluator: &mut impl CfgEvaluator,
    ) -> eyre::Result<TargetExpansionDecision> {
        let ws_matched = matching_workspace_overrides(self.workspace, target, evaluator)?;
        let pkg_matched = matching_overrides(&config.targets, target, evaluator)?;
        Chain::full(
            self.workspace,
            &ws_matched,
            config,
            pkg_matched,
            self.raw_command,
            self.resolved_command,
        )
        .target_expansion(self.cli_flags, self.expands_by_default)
    }
}

fn matching_workspace_overrides<'a>(
    workspace: &'a WorkspaceConfig,
    target: &TargetTriple,
    evaluator: &mut impl CfgEvaluator,
) -> eyre::Result<Vec<(String, &'a WorkspaceTargetOverride)>> {
    Ok(matching_overrides(&workspace.targets, target, evaluator)?
        .into_iter()
        .map(|(expr, ov)| (expr.to_string(), ov))
        .collect())
}

/// Resolve the targets the command builds one selected package for. CLI
/// `--target` is a global override handled by the caller.
///
/// In general, the command either builds every configured target, or runs as it
/// would without them, for the targets Cargo builds by default.
/// A target section can then remove a target or add one.
///
/// No run may build the target of another assignment.
/// So the default targets get an assignment each wherever the command passes
/// `--target` for a target of the package.
/// Elsewhere they share the one run of the package, which cannot be split.
fn configured_targets<'a>(
    selected: &SelectedPackage<'a>,
    chain: TargetsChainContext<'_>,
    env: &TargetEnvironment,
    evaluator: &mut impl CfgEvaluator,
) -> eyre::Result<PackageTargets<'a>> {
    let resolution = chain.targets_list(Some(selected.config), env)?;
    let source = if resolution.package_touched {
        TargetSource::PackageConfig
    } else {
        TargetSource::WorkspaceConfig
    };
    let general = chain.expansion(selected.config)?;
    // Matching a section asks `rustc` about the target, which it may not even know
    // when the command never builds it.
    let sections_decide = chain
        .workspace
        .targets
        .values()
        .chain(selected.config.targets.values())
        .any(|section| section.decides_expansion(chain.raw_command, chain.resolved_command));
    let mut configured = Vec::new();
    let mut ignores_configured_targets = false;
    for triple in resolution.targets {
        let decision = if sections_decide {
            chain.expansion_for(selected.config, &triple, evaluator)?
        } else {
            general
        };
        if decision.enabled {
            configured.push(PackageTargetAssignment {
                target: EffectiveTarget { triple, source },
                show_target: true,
            });
        } else {
            ignores_configured_targets |= !decision.explicit;
        }
    }
    ignores_configured_targets &= configured.is_empty();

    let defaults = match (general.enabled, configured.is_empty()) {
        // The command runs for its configured targets alone.
        (true, false) => Vec::new(),
        // The command passes `--target` for no target of the package.
        (false, true) => vec![single_fallback_assignment(env)?],
        // No configured targets, or none left.
        // `show_target` is `patched` — true when any configured `targets` patch
        // applied, such as an explicit `targets = []` opt-out — so the fallback is
        // attributed as configured rather than as the implicit host default.
        (true, true) => fallback_assignments(env, resolution.patched)?,
        // A target section adds its target to a command that ignores the list in general.
        (false, false) => fallback_assignments(env, false)?,
    };
    let is_configured = |default: &PackageTargetAssignment| {
        let mut triples = configured.iter().map(|planned| &planned.target.triple);
        triples.any(|triple| triple == &default.target.triple)
    };
    let mut targets: Vec<PackageTargetAssignment> = defaults
        .into_iter()
        .filter(|default| !is_configured(default))
        .collect();
    targets.extend(configured);
    Ok(PackageTargets {
        package: selected.package,
        config: selected.config,
        targets,
        ignores_configured_targets,
    })
}

/// Render a package's configured `targets` list the way it appears in the
/// manifest, for skip warnings and force notes.
fn configured_targets_display(targets: &[TargetTriple]) -> String {
    let quoted: Vec<String> = targets
        .iter()
        .map(|triple| format!(r#""{triple}""#))
        .collect();
    format!("targets = [{}]", quoted.join(", "))
}

/// The package-level `targets` constraint that excludes `triple`, if any.
///
/// `None` when the package's own config does not shape its target list, or
/// when the constraint admits the triple. For a `targets = []` opt-out the
/// constraint is the empty list, and the triple is admitted only when Cargo
/// builds for it by default.
///
/// # Errors
///
/// Returns an error if the opt-out leaves the package to the host, which could
/// not be detected.
fn excluding_package_constraint<'r>(
    resolution: &'r TargetListResolution,
    triple: &TargetTriple,
    env: &TargetEnvironment,
) -> eyre::Result<Option<&'r [TargetTriple]>> {
    if !resolution.package_touched {
        return Ok(None);
    }
    let admits = if resolution.targets.is_empty() {
        env.default_targets()?
            .iter()
            .any(|target| &target.triple == triple)
    } else {
        resolution.targets.contains(triple)
    };
    Ok((!admits).then_some(resolution.targets.as_slice()))
}

/// Resolve the package set for an explicit CLI `--target <triple>`.
///
/// The CLI target replaces workspace-level target lists for this run: it is
/// the one triple visited. Package-level `targets` config is a capability
/// statement rather than a sweep default, so it keeps filtering membership: a
/// package whose own config shaped its target list is skipped, with a warning
/// and a `--no-targets` hint, when the requested triple is not in the resolved
/// list — for a `targets = []` opt-out, when Cargo does not build for it by
/// default.
///
/// `force` — the CLI `--no-targets` flag — lifts that filter: `--no-targets`
/// means "ignore configured target lists", so combined with an explicit
/// `--target` every selected package runs for the requested triple, with a
/// note for each overridden constraint. Only the command-line flag forces.
/// Config-scoped `no_targets` and a command without the targets capability
/// govern how configured lists *expand* the target axis, not whether a
/// package's capability statement holds, so neither lifts the filter.
fn cli_package_targets<'a>(
    selected: &[SelectedPackage<'a>],
    cli: &str,
    force: bool,
    chain: TargetsChainContext<'_>,
    env: &TargetEnvironment,
) -> eyre::Result<Vec<PackageTargets<'a>>> {
    let triple = env.target(cli).wrap_err("invalid `--target` value")?;
    // Cargo already received the flag from the user, so the source is `Cli`
    // (no injection).
    let cli_assignment = PackageTargetAssignment {
        target: EffectiveTarget {
            triple: triple.clone(),
            source: TargetSource::Cli,
        },
        show_target: true,
    };
    let mut out = Vec::with_capacity(selected.len());
    let mut skipped_any = false;
    for s in selected {
        let resolution = chain.targets_list(Some(s.config), env)?;
        if let Some(constraint) = excluding_package_constraint(&resolution, &triple, env)? {
            if force {
                print_note!(
                    "running package `{}` for `--target {triple}` although the package configures `{}`: `--no-targets` ignores configured target lists",
                    s.package.name,
                    configured_targets_display(constraint),
                );
            } else {
                skipped_any = true;
                if constraint.is_empty() {
                    print_warning!(
                        "not running package `{}` for `--target {triple}` because the package configures `targets = []` (default target `{}` only)",
                        s.package.name,
                        env.default_targets()?
                            .iter()
                            .map(|target| target.triple.as_str())
                            .collect::<Vec<_>>()
                            .join("`, `"),
                    );
                } else {
                    print_warning!(
                        "not running package `{}` for `--target {triple}` because the package configures `{}`",
                        s.package.name,
                        configured_targets_display(constraint),
                    );
                }
                continue;
            }
        }
        out.push(PackageTargets {
            package: s.package,
            config: s.config,
            targets: vec![cli_assignment.clone()],
            ignores_configured_targets: false,
        });
    }
    if skipped_any {
        eprintln!(
            "hint: pass --no-targets to ignore configured target lists and run every selected package for `--target {triple}`"
        );
    }
    Ok(out)
}

fn target_order(
    workspace_targets: &[TargetTriple],
    package_targets: &[PackageTargets<'_>],
) -> Vec<TargetTriple> {
    let mut order = Vec::new();
    let mut seen = HashSet::new();
    let used: HashSet<TargetTriple> = package_targets
        .iter()
        .flat_map(|pt| {
            pt.targets
                .iter()
                .map(|assignment| assignment.target.triple.clone())
        })
        .collect();

    for triple in workspace_targets {
        if used.contains(triple) && seen.insert(triple.clone()) {
            order.push(triple.clone());
        }
    }
    for pt in package_targets {
        for assignment in &pt.targets {
            if seen.insert(assignment.target.triple.clone()) {
                order.push(assignment.target.triple.clone());
            }
        }
    }

    order
}

/// How one invocation expands the outer target axis.
#[derive(Clone, Copy, Default)]
pub enum TargetExpansion<'a> {
    /// Expand configured workspace/package target lists, for a command that takes
    /// a `--target` flag unless its settings say otherwise.
    #[default]
    Configured,
    /// An explicit `--target <triple>` overrides workspace-level target
    /// lists. Package-level `targets` config still filters membership unless
    /// `force` is set: a package whose own list does not admit the triple is
    /// skipped with a warning and a `--no-targets` hint.
    Explicit {
        /// The explicit target triple, as typed after `--target`.
        triple: &'a str,
        /// Lift the package-level `targets` filter (the CLI `--no-targets`
        /// flag): every selected package runs for the triple, with a note for
        /// each overridden constraint.
        force: bool,
    },
    /// Expand configured target lists only where an `expand_targets` setting says
    /// that the command takes a `--target` flag.
    OptIn,
}

/// Per-invocation target-planning parameters: how the outer target axis is
/// expanded, plus the cargo subcommand tokens that drive command-aware
/// `targets` patches.
#[derive(Clone, Copy, Default)]
pub struct TargetPlanRequest<'a> {
    /// How the outer target axis is expanded for this invocation.
    pub expansion: TargetExpansion<'a>,
    /// Raw cargo subcommand token (e.g. the alias the user typed).
    pub raw_command: Option<&'a str>,
    /// Alias-resolved cargo subcommand token.
    pub resolved_command: Option<&'a str>,
    /// Flags from the command line.
    pub cli_flags: FlagConfig,
}

/// Build the target plans for an invocation.
///
/// Each configured target is kept or dropped by the settings that apply to it.
/// A package also gets the targets Cargo builds for by default when the command
/// is not expanded in general, or when no configured target is left.
/// Several of them get a row each, unless the command passes `--target` for no
/// target of the package: it then runs once, and the plan follows the first.
/// Workspace target overrides (`exclude_packages` patches) still apply to every
/// concrete target, including single-target invocations.
///
/// When `request.expansion` is [`TargetExpansion::Explicit`], the CLI triple
/// replaces workspace-level target lists, but a package whose own config
/// constrains `targets` keeps that constraint: it is skipped, with a warning,
/// when the triple is not in its resolved list (for a `targets = []` opt-out,
/// when Cargo does not build for it by default). Setting
/// `force` — the CLI `--no-targets` flag — lifts the filter and notes each
/// overridden constraint instead.
///
/// # Errors
///
/// Returns an error if a target's name is empty or stands for a host that could
/// not be detected, if workspace target overrides conflict, or if cfg evaluation
/// fails.
#[expect(
    clippy::implicit_hasher,
    reason = "callers always pass the std default-hasher HashSet from base_workspace_exclude_packages"
)]
pub fn build_target_plans<'a>(
    selected: &[SelectedPackage<'a>],
    workspace_config: &'a WorkspaceConfig,
    base_exclude: &HashSet<String>,
    request: TargetPlanRequest<'_>,
    env: &TargetEnvironment,
    evaluator: &mut impl CfgEvaluator,
) -> eyre::Result<TargetPlans<'a>> {
    if selected.is_empty() {
        return Ok(TargetPlans {
            plans: Vec::new(),
            base_exclude: base_exclude.clone(),
            ignores_configured_targets: false,
        });
    }

    let chain = TargetsChainContext {
        workspace: workspace_config,
        raw_command: request.raw_command,
        resolved_command: request.resolved_command,
        cli_flags: request.cli_flags,
        expands_by_default: matches!(request.expansion, TargetExpansion::Configured),
    };
    let mut workspace_targets = Vec::new();
    let package_targets = match request.expansion {
        // Explicit `--target` replaces workspace lists, but package-level
        // `targets` config still filters which packages run unless the CLI
        // `--no-targets` flag forces them.
        TargetExpansion::Explicit { triple, force } => {
            cli_package_targets(selected, triple, force, chain, env)?
        }
        // No setting can bring back what the command line turns off.
        TargetExpansion::Configured | TargetExpansion::OptIn
            if request.cli_flags.no_targets == Some(true) =>
        {
            let default = single_fallback_assignment(env)?;
            selected
                .iter()
                .map(|s| PackageTargets {
                    package: s.package,
                    config: s.config,
                    targets: vec![default.clone()],
                    ignores_configured_targets: false,
                })
                .collect()
        }
        TargetExpansion::Configured | TargetExpansion::OptIn => {
            workspace_targets = chain.targets_list(None, env)?.targets;
            selected
                .iter()
                .map(|s| configured_targets(s, chain, env, evaluator))
                .collect::<eyre::Result<Vec<_>>>()?
        }
    };
    let ignores_configured_targets = package_targets
        .iter()
        .any(|package| package.ignores_configured_targets);

    // Build the global target order: workspace target order first, then
    // package-only targets in selected-package order, then the fallback target
    // (which appears via the packages that use it).
    let order = target_order(&workspace_targets, &package_targets);

    // For each target in order, attach packages whose effective list contains
    // it (preserving each package's source). Package *exclusion* is not applied
    // here: it is resolved command-aware at execution time so a per-subcommand
    // `remove` can re-include a package excluded by a broader scope.
    let mut plans = Vec::new();
    for triple in &order {
        let ws_matched = matching_workspace_overrides(workspace_config, triple, evaluator)?;
        let mut packages = Vec::new();
        for pt in &package_targets {
            if let Some(assignment) = pt
                .targets
                .iter()
                .find(|assignment| &assignment.target.triple == triple)
            {
                packages.push(PlannedPackage {
                    package: pt.package,
                    config: pt.config,
                    target: assignment.target.clone(),
                    show_target: assignment.show_target,
                });
            }
        }
        if !packages.is_empty() {
            plans.push(TargetPlan {
                target: triple.clone(),
                ws_matched,
                packages,
            });
        }
    }

    Ok(TargetPlans {
        plans,
        base_exclude: base_exclude.clone(),
        ignores_configured_targets,
    })
}

#[cfg(test)]
mod test {
    use super::{
        SelectedPackage, TargetExpansion, TargetPlanRequest, TargetPlans, build_target_plans,
    };
    use crate::cfg_eval::CfgEvaluator;
    use crate::config::patch::{StringSetPatch, TargetListPatch};
    use crate::config::{
        Chain, CommandCapabilities, Config, FlagConfig, ScopeConfig, WorkspaceConfig,
        WorkspaceTargetOverride,
    };
    use crate::package::test::package;
    use crate::target::{CargoTargets, TargetEnvironment, TargetSource, TargetTriple};
    use color_eyre::eyre;
    use color_eyre::eyre::{OptionExt as _, WrapErr as _};
    use std::collections::{BTreeMap, HashSet};

    #[derive(Default)]
    struct StubEval {
        matches: HashSet<String>,
    }

    impl CfgEvaluator for StubEval {
        fn matches(&mut self, cfg_expr: &str, _target: &TargetTriple) -> eyre::Result<bool> {
            Ok(self.matches.contains(cfg_expr))
        }
    }

    struct FailIfUsedEval;

    impl CfgEvaluator for FailIfUsedEval {
        fn matches(&mut self, _cfg_expr: &str, _target: &TargetTriple) -> eyre::Result<bool> {
            eyre::bail!("empty selection should not evaluate target overrides");
        }
    }

    struct FailOnTargetEval(&'static str);

    impl CfgEvaluator for FailOnTargetEval {
        fn matches(&mut self, _cfg_expr: &str, target: &TargetTriple) -> eyre::Result<bool> {
            let Self(unexpected) = self;
            assert_ne!(target.as_str(), *unexpected, "unexpected cfg evaluation");
            Ok(false)
        }
    }

    /// Evaluator that matches a different cfg per target triple, for the
    /// target-specific workspace exclude test.
    struct PerTargetEval;

    impl CfgEvaluator for PerTargetEval {
        fn matches(&mut self, cfg_expr: &str, target: &TargetTriple) -> eyre::Result<bool> {
            Ok(match target.as_str() {
                "linux" => cfg_expr == r#"cfg(target_os = "linux")"#,
                "wasm" => cfg_expr == r#"cfg(target_arch = "wasm32")"#,
                _ => false,
            })
        }
    }

    fn config_with_targets(targets: Option<&[&str]>) -> Config {
        let mut config = Config::default();
        config.base.settings.targets = targets
            .map(|t| TargetListPatch::Override(t.iter().map(|s| (*s).to_string()).collect()));
        config
    }

    fn workspace_targets(targets: &[&str]) -> WorkspaceConfig {
        let mut config = WorkspaceConfig::default();
        config.base.settings.targets = Some(TargetListPatch::Override(
            targets.iter().map(|s| (*s).to_string()).collect(),
        ));
        config
    }

    /// An environment in which Cargo's configuration names targets.
    fn cargo_env(host: &str, names: &[&str], from_variable: bool) -> TargetEnvironment {
        TargetEnvironment {
            cargo_targets: CargoTargets {
                names: names.iter().map(ToString::to_string).collect(),
                from_variable,
            },
            ..TargetEnvironment::with_host(host)
        }
    }

    fn selected<'a>(
        package: &'a cargo_metadata::Package,
        config: &'a Config,
    ) -> SelectedPackage<'a> {
        SelectedPackage { package, config }
    }

    fn triples(plan_targets: &[&super::TargetPlan<'_>]) -> Vec<String> {
        plan_targets.iter().map(|p| p.target.to_string()).collect()
    }

    fn excluded_for_plan(
        base: &HashSet<String>,
        ws: &WorkspaceConfig,
        plan: &super::TargetPlan<'_>,
        raw: Option<&str>,
        resolved: Option<&str>,
    ) -> eyre::Result<HashSet<String>> {
        Chain::workspace(ws, &plan.ws_matched, raw, resolved).exclude_packages(base)
    }

    fn shows_target(plans: &TargetPlans<'_>) -> bool {
        let mut packages = plans.plans.iter().flat_map(|plan| &plan.packages);
        packages.any(|package| package.show_target)
    }

    #[test_util::test]
    fn empty_selection_skips_target_resolution() -> eyre::Result<()> {
        let mut ws = workspace_targets(&["linux"]);
        ws.targets.insert(
            r#"cfg(target_os = "linux")"#.to_string(),
            WorkspaceTargetOverride::default(),
        );
        // The host is unknown, so resolving a target would fail.
        let env = TargetEnvironment {
            host: None,
            cargo_targets: CargoTargets::default(),
        };
        let mut eval = FailIfUsedEval;

        let plans = build_target_plans(
            &[],
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert!(plans.plans.is_empty());
        assert!(!shows_target(&plans));
        Ok(())
    }

    #[test_util::test]
    fn no_config_falls_back_to_host_single_target() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert!(!shows_target(&plans));
        assert_eq!(plans.plans.len(), 1);
        let plan = &plans.plans[0];
        assert_eq!(plan.target.as_str(), "host-triple");
        assert_eq!(plan.packages.len(), 1);
        assert_eq!(plan.packages[0].target.source, TargetSource::Host);
        Ok(())
    }

    #[test_util::test]
    fn workspace_targets_expand_in_order() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert!(shows_target(&plans));
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string(), "windows".to_string()]
        );
        for plan in &plans.plans {
            assert_eq!(
                plan.packages[0].target.source,
                TargetSource::WorkspaceConfig
            );
        }
        Ok(())
    }

    #[test_util::test]
    fn package_targets_override_workspace_and_keep_order_after() -> eyre::Result<()> {
        // `web` opts into wasm only; `core` inherits the workspace list.
        let web = package("web")?;
        let core = package("core")?;
        let web_cfg = config_with_targets(Some(&["wasm32-unknown-unknown"]));
        let core_cfg = config_with_targets(None);
        let selected = vec![selected(&web, &web_cfg), selected(&core, &core_cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        // Workspace targets first, then the package-only wasm target.
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec![
                "linux".to_string(),
                "windows".to_string(),
                "wasm32-unknown-unknown".to_string()
            ]
        );

        let names = |plan: &super::TargetPlan<'_>| {
            plan.packages
                .iter()
                .map(|p| p.package.name.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&plans.plans[0]), vec!["core".to_string()]);
        assert_eq!(names(&plans.plans[1]), vec!["core".to_string()]);
        assert_eq!(names(&plans.plans[2]), vec!["web".to_string()]);
        Ok(())
    }

    /// A `{ add = [...] }` / `{ remove = [...] }` patch, as opposed to an
    /// override.
    fn targets_patch(add: &[&str], remove: &[&str]) -> TargetListPatch {
        TargetListPatch::Patch {
            r#override: None,
            add: add.iter().map(|s| (*s).to_string()).collect(),
            remove: remove.iter().map(|s| (*s).to_string()).collect(),
        }
    }

    fn config_with_targets_patch(patch: TargetListPatch) -> Config {
        let mut config = Config::default();
        config.base.settings.targets = Some(patch);
        config
    }

    fn config_with_subcommand_targets(command: &str, patch: TargetListPatch) -> Config {
        let mut config = Config::default();
        config.base.subcommands.insert(
            command.to_string(),
            CommandCapabilities {
                targets: Some(patch),
                ..CommandCapabilities::default()
            },
        );
        config
    }

    #[test_util::test]
    fn package_targets_add_patch_extends_workspace_list() -> eyre::Result<()> {
        // `targets = { add = ["extra"] }` keeps the inherited workspace targets
        // and appends the extra one in declaration order.
        let pkg = package("a")?;
        let cfg = config_with_targets_patch(targets_patch(&["extra"], &[]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec![
                "linux".to_string(),
                "windows".to_string(),
                "extra".to_string()
            ]
        );
        // The package's own patch influenced the list, so every assignment in it
        // is attributed to the package (the source is per-list, not per-target).
        for plan in &plans.plans {
            assert_eq!(plan.packages[0].target.source, TargetSource::PackageConfig);
        }
        Ok(())
    }

    #[test_util::test]
    fn package_targets_remove_patch_drops_workspace_target() -> eyre::Result<()> {
        // `targets = { remove = ["windows"] }` prunes one inherited target.
        let pkg = package("a")?;
        let cfg = config_with_targets_patch(targets_patch(&[], &["windows"]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn subcommand_targets_override_restricts_to_host() -> eyre::Result<()> {
        // "test only on host": `subcommands.test.targets = ["only-host"]` applies
        // for `cargo fc test` but leaves other commands on the workspace list.
        let pkg = package("a")?;
        let cfg = config_with_subcommand_targets(
            "test",
            TargetListPatch::Override(vec!["only-host".to_string()]),
        );
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");

        let mut eval = StubEval::default();
        let test_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                raw_command: Some("test"),
                resolved_command: Some("test"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&test_plans.plans.iter().collect::<Vec<_>>()),
            vec!["only-host".to_string()]
        );
        assert_eq!(
            test_plans.plans[0].packages[0].target.source,
            TargetSource::PackageConfig
        );

        // `build` is unaffected: the inherited workspace list stands.
        let mut eval = StubEval::default();
        let build_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                raw_command: Some("build"),
                resolved_command: Some("build"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&build_plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string(), "windows".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn workspace_subcommand_targets_patch_is_command_aware() -> eyre::Result<()> {
        // A workspace `subcommands.test.targets = { remove = ["windows"] }` prunes
        // a target for `test` only; other commands keep the full workspace list.
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let mut ws = workspace_targets(&["linux", "windows"]);
        ws.base.subcommands.insert(
            "test".to_string(),
            CommandCapabilities {
                targets: Some(targets_patch(&[], &["windows"])),
                ..CommandCapabilities::default()
            },
        );
        let env = TargetEnvironment::with_host("host");

        let mut eval = StubEval::default();
        let test_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                raw_command: Some("test"),
                resolved_command: Some("test"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&test_plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string()]
        );

        let mut eval = StubEval::default();
        let build_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                raw_command: Some("build"),
                resolved_command: Some("build"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&build_plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string(), "windows".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn unused_workspace_target_does_not_evaluate_overrides() -> eyre::Result<()> {
        let pkg = package("web")?;
        let cfg = config_with_targets(Some(&["wasm"]));
        let selected = vec![selected(&pkg, &cfg)];
        let mut ws = workspace_targets(&["linux"]);
        ws.targets.insert(
            r#"cfg(target_os = "linux")"#.to_string(),
            WorkspaceTargetOverride::default(),
        );
        let env = TargetEnvironment::with_host("host");
        let mut eval = FailOnTargetEval("linux");

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["wasm".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn package_opt_out_uses_fallback() -> eyre::Result<()> {
        let pkg = package("native")?;
        let cfg = config_with_targets(Some(&[]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        // Opt-out package uses the host fallback, not the workspace list. But
        // because a configured list exists in the workspace, the host target
        // plan is still produced for this package only.
        assert!(shows_target(&plans));
        // The workspace `linux` target has no participating package (the only
        // package opted out), so it is dropped.
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["host-triple".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Host);
        Ok(())
    }

    #[test_util::test]
    fn package_replace_discards_inherited_workspace_targets() -> eyre::Result<()> {
        let pkg = package("native")?;
        let mut cfg = Config::default();
        cfg.base.settings.deprecated.replace = true;
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert!(shows_target(&plans));
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["host-triple".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Host);
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_overrides_workspace_lists() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert!(shows_target(&plans));
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Cli);
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_skips_package_constrained_to_other_targets() -> eyre::Result<()> {
        // `web` can only build for wasm; `core` inherits the workspace list.
        // The CLI target overrides the workspace list but not the package's
        // own capability statement.
        let web = package("web")?;
        let core = package("core")?;
        let web_cfg = config_with_targets(Some(&["wasm32-unknown-unknown"]));
        let core_cfg = config_with_targets(None);
        let selected = vec![selected(&web, &web_cfg), selected(&core, &core_cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        let names: Vec<_> = plans.plans[0]
            .packages
            .iter()
            .map(|p| p.package.name.to_string())
            .collect();
        assert_eq!(names, vec!["core".to_string()]);
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_keeps_package_listing_that_target() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&["wasm32-unknown-unknown", "aarch64-apple-darwin"]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Cli);
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_skips_host_only_package_for_foreign_target() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&[]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert!(plans.plans.is_empty());
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_keeps_host_only_package_for_default_target() -> eyre::Result<()> {
        // `--target <host>` runs the host slice of the configured plan, which
        // includes the `targets = []` opt-out packages.
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&[]));
        let selected_packages = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected_packages,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "host-triple",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["host-triple".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Cli);

        // With `CARGO_BUILD_TARGET` set, the opt-out package's single default
        // target is that triple, so the matching explicit `--target` keeps it.
        let env = cargo_env("host-triple", &["build-target"], true);
        let mut eval = StubEval::default();
        let plans = build_target_plans(
            &selected_packages,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "build-target",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["build-target".to_string()]
        );
        Ok(())
    }

    /// The host has two names, and a target that is named twice is still one target.
    #[test_util::test]
    fn every_name_of_a_target_plans_the_same_row() -> eyre::Result<()> {
        struct Case {
            /// The package's `targets` list.
            targets: Option<&'static [&'static str]>,
            /// The targets Cargo's configuration names.
            cargo_targets: &'static [&'static str],
            /// The value of `--target`.
            cli: Option<&'static str>,
            /// The targets of the planned rows.
            rows: &'static [&'static str],
        }
        const HOST: Case = Case {
            targets: None,
            cargo_targets: &[],
            cli: None,
            rows: &["host"],
        };
        let cases = [
            // The list and `--target` each name the host in one way or the other.
            Case {
                targets: Some(&["host-tuple"]),
                cli: Some("host-tuple"),
                ..HOST
            },
            Case {
                targets: Some(&["host-tuple"]),
                cli: Some("host"),
                ..HOST
            },
            Case {
                targets: Some(&["host"]),
                cli: Some("host-tuple"),
                ..HOST
            },
            // One list names the host in both ways.
            Case {
                targets: Some(&["host-tuple", "host", "wasm"]),
                rows: &["host", "wasm"],
                ..HOST
            },
            Case {
                cargo_targets: &["host-tuple", "host", "wasm"],
                rows: &["host", "wasm"],
                ..HOST
            },
            // An opt-out leaves the package to Cargo's configuration, which names the host.
            Case {
                targets: Some(&[]),
                cargo_targets: &["host-tuple"],
                cli: Some("host-tuple"),
                ..HOST
            },
            Case {
                targets: Some(&[]),
                cargo_targets: &["host-tuple"],
                cli: Some("host"),
                ..HOST
            },
        ];

        let pkg = package("a")?;
        let ws = WorkspaceConfig::default();
        for case in cases {
            let cfg = config_with_targets(case.targets);
            let expansion = case.cli.map_or(TargetExpansion::Configured, |triple| {
                TargetExpansion::Explicit {
                    triple,
                    force: false,
                }
            });
            let plans = build_target_plans(
                &[selected(&pkg, &cfg)],
                &ws,
                &HashSet::new(),
                TargetPlanRequest {
                    expansion,
                    ..Default::default()
                },
                &cargo_env("host", case.cargo_targets, false),
                &mut StubEval::default(),
            )?;
            assert_eq!(
                triples(&plans.plans.iter().collect::<Vec<_>>()),
                case.rows,
                "{:?} / {:?} / {:?}",
                case.targets,
                case.cargo_targets,
                case.cli
            );
        }
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_filter_ignores_config_scoped_no_targets() -> eyre::Result<()> {
        // A config-scoped `no_targets` does not lift the package capability
        // filter — only the CLI `--no-targets` flag does, via `force`.
        let pkg = package("a")?;
        let mut cfg = config_with_targets(Some(&[]));
        cfg.base.settings.flags.no_targets = Some(true);
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert!(plans.plans.is_empty());
        Ok(())
    }

    #[test_util::test]
    fn forced_explicit_cli_target_overrides_package_constraints() -> eyre::Result<()> {
        // CLI `--no-targets --target <triple>`: `--no-targets` means "ignore
        // configured target lists", so the pair runs every selected package
        // for the triple — `targets = []` opt-outs and package lists included.
        let opted_out = package("opted-out")?;
        let wasm_only = package("wasm-only")?;
        let opted_out_cfg = config_with_targets(Some(&[]));
        let wasm_only_cfg = config_with_targets(Some(&["wasm32-unknown-unknown"]));
        let selected = vec![
            selected(&opted_out, &opted_out_cfg),
            selected(&wasm_only, &wasm_only_cfg),
        ];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: true,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        let plan = &plans.plans[0];
        assert_eq!(plan.packages.len(), 2);
        assert!(
            plan.packages
                .iter()
                .all(|p| p.target.source == TargetSource::Cli)
        );
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_rejects_empty_configured_triple() -> eyre::Result<()> {
        // A malformed package list fails under an explicit `--target` with
        // the same error every configured-list expansion reports, instead of
        // silently never matching.
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&["  "]));
        let selected_packages = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let result = build_target_plans(
            &selected_packages,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        );
        assert!(result.is_err());
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_matches_padded_configured_triple() -> eyre::Result<()> {
        // Configured triples are trimmed before the membership check, exactly
        // as configured-list expansion trims them.
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&[" aarch64-apple-darwin "]));
        let selected_packages = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected_packages,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn explicit_cli_target_respects_subcommand_scoped_opt_out() -> eyre::Result<()> {
        // `subcommands.test.targets = []` is a per-command opt-out: it filters
        // an explicit `--target` for `cargo fc test` but not for other
        // commands.
        let pkg = package("a")?;
        let cfg = config_with_subcommand_targets("test", TargetListPatch::Override(Vec::new()));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");

        let mut eval = StubEval::default();
        let test_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                raw_command: Some("test"),
                resolved_command: Some("test"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert!(test_plans.plans.is_empty());

        let mut eval = StubEval::default();
        let build_plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::Explicit {
                    triple: "aarch64-apple-darwin",
                    force: false,
                },
                raw_command: Some("build"),
                resolved_command: Some("build"),
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;
        assert_eq!(
            triples(&build_plans.plans.iter().collect::<Vec<_>>()),
            vec!["aarch64-apple-darwin".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn duplicate_targets_deduped_preserving_order() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&["linux", "windows", "linux"]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["linux".to_string(), "windows".to_string()]
        );
        Ok(())
    }

    #[test_util::test]
    fn same_triple_keeps_distinct_sources_per_package() -> eyre::Result<()> {
        // `a` inherits the workspace `linux`; `b` lists `linux` itself.
        let a = package("a")?;
        let b = package("b")?;
        let a_cfg = config_with_targets(None);
        let b_cfg = config_with_targets(Some(&["linux"]));
        let selected = vec![selected(&a, &a_cfg), selected(&b, &b_cfg)];
        let ws = workspace_targets(&["linux"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(plans.plans.len(), 1);
        let plan = &plans.plans[0];
        assert_eq!(plan.target.as_str(), "linux");
        let by_name = |name: &str| {
            plan.packages
                .iter()
                .find(|p| p.package.name.as_str() == name)
                .map(|p| p.target.source)
        };
        assert_eq!(by_name("a"), Some(TargetSource::WorkspaceConfig));
        assert_eq!(by_name("b"), Some(TargetSource::PackageConfig));
        Ok(())
    }

    #[test_util::test]
    fn capability_denied_ignores_configured_lists() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&["wasm32-unknown-unknown"]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                expansion: TargetExpansion::OptIn,
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert!(!shows_target(&plans));
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["host-triple".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Host);
        Ok(())
    }

    #[test_util::test]
    fn ignored_configured_targets_do_not_mark_target_display() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host-triple");
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest {
                cli_flags: FlagConfig {
                    no_targets: Some(true),
                    ..FlagConfig::default()
                },
                ..Default::default()
            },
            &env,
            &mut eval,
        )?;

        assert!(!shows_target(&plans));
        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            vec!["host-triple".to_string()]
        );
        assert_eq!(plans.plans[0].packages[0].target.source, TargetSource::Host);
        Ok(())
    }

    #[test_util::test]
    fn cargo_build_target_used_as_fallback_source() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = cargo_env("host", &["aarch64-unknown-linux-gnu"], true);
        let mut eval = StubEval::default();

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert!(!shows_target(&plans));
        assert_eq!(plans.plans[0].target.as_str(), "aarch64-unknown-linux-gnu");
        assert_eq!(
            plans.plans[0].packages[0].target.source,
            TargetSource::CargoBuildTargetEnv
        );
        Ok(())
    }

    /// Cargo builds every target of a list at once, so each gets a row that names it.
    #[test_util::test]
    fn several_targets_from_cargo_config_get_a_row_each() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = cargo_env("host", &["host-tuple", "wasm"], false);
        let plan = |expansion: TargetExpansion<'_>| -> eyre::Result<Vec<_>> {
            let plans = build_target_plans(
                &selected,
                &ws,
                &HashSet::new(),
                TargetPlanRequest {
                    expansion,
                    ..Default::default()
                },
                &env,
                &mut StubEval::default(),
            )?;
            Ok(plans
                .plans
                .iter()
                .map(|plan| (plan.target.to_string(), plan.packages[0].target.source))
                .collect())
        };

        assert_eq!(
            plan(TargetExpansion::Configured)?,
            [
                ("host".to_string(), TargetSource::CargoConfigList),
                ("wasm".to_string(), TargetSource::CargoConfigList),
            ]
        );
        // A command without a `--target` flag cannot be split.
        assert_eq!(
            plan(TargetExpansion::OptIn)?,
            [("host".to_string(), TargetSource::CargoConfig)]
        );
        Ok(())
    }

    /// A target section filters the `targets` lists of cargo-fc.
    /// Of Cargo's own list it can leave out nothing, since Cargo builds all of it at once.
    #[test_util::test]
    fn target_sections_do_not_split_the_list_from_cargo_config() -> eyre::Result<()> {
        let pkg = package("a")?;
        let mut section = WorkspaceTargetOverride::default();
        section.settings.flags.no_targets = Some(true);
        let mut cfg = Config::default();
        cfg.targets.insert("cfg(host)".to_string(), section);
        let ws = WorkspaceConfig::default();
        let env = cargo_env("host", &["host-tuple", "wasm"], false);
        let mut eval = StubEval::default();
        eval.matches.insert("cfg(host)".to_string());

        let plans = build_target_plans(
            &[selected(&pkg, &cfg)],
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(
            triples(&plans.plans.iter().collect::<Vec<_>>()),
            ["host", "wasm"]
        );
        Ok(())
    }

    #[test_util::test]
    fn workspace_target_override_excludes_only_matching_targets() -> eyre::Result<()> {
        let native = package("native-cli")?;
        let wasm_app = package("wasm-app")?;
        let native_cfg = Config::default();
        let wasm_cfg = Config::default();
        let selected = vec![
            selected(&native, &native_cfg),
            selected(&wasm_app, &wasm_cfg),
        ];

        let mut target = BTreeMap::new();
        target.insert(
            r#"cfg(target_arch = "wasm32")"#.to_string(),
            WorkspaceTargetOverride {
                settings: ScopeConfig {
                    exclude_packages: Some(StringSetPatch::Patch {
                        r#override: None,
                        add: HashSet::from(["native-cli".to_string()]),
                        remove: HashSet::new(),
                    }),
                    ..ScopeConfig::default()
                },
                ..WorkspaceTargetOverride::default()
            },
        );
        target.insert(
            r#"cfg(target_os = "linux")"#.to_string(),
            WorkspaceTargetOverride {
                settings: ScopeConfig {
                    exclude_packages: Some(StringSetPatch::Patch {
                        r#override: None,
                        add: HashSet::from(["wasm-app".to_string()]),
                        remove: HashSet::new(),
                    }),
                    ..ScopeConfig::default()
                },
                ..WorkspaceTargetOverride::default()
            },
        );
        let mut ws = workspace_targets(&["linux", "wasm"]);
        ws.targets = target;

        let env = TargetEnvironment::with_host("host");

        // The exclude set is target-specific, so use an evaluator that matches a
        // different cfg per target triple.
        let mut eval = PerTargetEval;

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(plans.plans.len(), 2);
        let excluded = |plan: &super::TargetPlan<'_>| {
            excluded_for_plan(&HashSet::new(), &ws, plan, None, None)
                .wrap_err("exclude resolution should succeed")
        };
        // The wasm32 override excludes native-cli only on wasm; the linux
        // override excludes wasm-app only on linux.
        assert_eq!(plans.plans[0].target.as_str(), "linux");
        assert!(excluded(&plans.plans[0])?.contains("wasm-app"));
        assert!(!excluded(&plans.plans[0])?.contains("native-cli"));
        assert_eq!(plans.plans[1].target.as_str(), "wasm");
        assert!(excluded(&plans.plans[1])?.contains("native-cli"));
        assert!(!excluded(&plans.plans[1])?.contains("wasm-app"));
        Ok(())
    }

    #[test_util::test]
    fn workspace_target_override_applies_to_single_target() -> eyre::Result<()> {
        // No configured target list, single host target, but a workspace target
        // override still excludes a package for the matching host cfg.
        let keep = package("keep")?;
        let drop = package("drop")?;
        let keep_cfg = Config::default();
        let drop_cfg = Config::default();
        let selected = vec![selected(&keep, &keep_cfg), selected(&drop, &drop_cfg)];

        let mut target = BTreeMap::new();
        target.insert(
            r#"cfg(target_os = "linux")"#.to_string(),
            WorkspaceTargetOverride {
                settings: ScopeConfig {
                    exclude_packages: Some(StringSetPatch::Override(HashSet::from([
                        "drop".to_string()
                    ]))),
                    ..ScopeConfig::default()
                },
                ..WorkspaceTargetOverride::default()
            },
        );
        let ws = WorkspaceConfig {
            targets: target,
            ..WorkspaceConfig::default()
        };

        let env = TargetEnvironment::with_host("x86_64-unknown-linux-gnu");
        let mut eval = StubEval::default();
        eval.matches
            .insert(r#"cfg(target_os = "linux")"#.to_string());

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        assert_eq!(plans.plans.len(), 1);
        let excluded = excluded_for_plan(&HashSet::new(), &ws, &plans.plans[0], None, None)?;
        assert!(excluded.contains("drop"));
        assert!(!excluded.contains("keep"));
        Ok(())
    }

    #[test_util::test]
    fn conflicting_workspace_target_flags_error() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = Config::default();
        let selected = vec![selected(&pkg, &cfg)];

        let mut target = BTreeMap::new();
        target.insert(
            "cfg(unix)".to_string(),
            WorkspaceTargetOverride {
                subcommands: BTreeMap::from([(
                    "check".to_string(),
                    CommandCapabilities {
                        flags: FlagConfig {
                            pedantic: Some(true),
                            ..FlagConfig::default()
                        },
                        ..CommandCapabilities::default()
                    },
                )]),
                ..WorkspaceTargetOverride::default()
            },
        );
        target.insert(
            r#"cfg(target_os = "linux")"#.to_string(),
            WorkspaceTargetOverride {
                subcommands: BTreeMap::from([(
                    "check".to_string(),
                    CommandCapabilities {
                        flags: FlagConfig {
                            pedantic: Some(false),
                            ..FlagConfig::default()
                        },
                        ..CommandCapabilities::default()
                    },
                )]),
                ..WorkspaceTargetOverride::default()
            },
        );
        let ws = WorkspaceConfig {
            targets: target,
            ..WorkspaceConfig::default()
        };
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();
        eval.matches.insert("cfg(unix)".to_string());
        eval.matches
            .insert(r#"cfg(target_os = "linux")"#.to_string());

        let plans = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        let Err(err) = Chain::workspace(
            &ws,
            &plans.plans[0].ws_matched,
            Some("check"),
            Some("check"),
        )
        .resolve(
            crate::config::resolve::CliOverlay {
                flags: FlagConfig::default(),
                driver: None,
                env_set: &[],
                env_remove: &[],
            },
            crate::config::resolve::ResolvePolicy {
                default_diagnostics_allowed: true,
            },
        ) else {
            eyre::bail!("expected conflicting workspace target flags to fail");
        };

        assert!(err.to_string().contains("subcommands.check.pedantic"));
        Ok(())
    }

    #[test_util::test]
    fn base_exclude_applies_to_all_targets() -> eyre::Result<()> {
        let keep = package("keep")?;
        let drop = package("drop")?;
        let keep_cfg = Config::default();
        let drop_cfg = Config::default();
        let selected = vec![selected(&keep, &keep_cfg), selected(&drop, &drop_cfg)];
        let ws = workspace_targets(&["linux", "windows"]);
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();
        let base_exclude = HashSet::from(["drop".to_string()]);

        let plans = build_target_plans(
            &selected,
            &ws,
            &base_exclude,
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        )?;

        // Exclusion is resolved command-aware at execution time; the base
        // exclude applies to every target regardless of command.
        for plan in &plans.plans {
            let excluded = excluded_for_plan(&base_exclude, &ws, plan, None, None)?;
            assert!(excluded.contains("drop"));
            assert!(!excluded.contains("keep"));
        }
        Ok(())
    }

    #[test_util::test]
    fn subcommand_exclude_packages_is_command_aware() -> eyre::Result<()> {
        // `exclude foo when testing` — the workspace subcommand override adds an
        // exclusion only for `cargo fc test`.
        let mut ws = WorkspaceConfig::default();
        ws.base.subcommands.insert(
            "test".to_string(),
            CommandCapabilities {
                exclude_packages: Some(StringSetPatch::Patch {
                    r#override: None,
                    add: HashSet::from(["gpu-pkg".to_string()]),
                    remove: HashSet::new(),
                }),
                ..CommandCapabilities::default()
            },
        );
        let base = HashSet::new();

        let for_test = Chain::workspace(&ws, &[], Some("test"), Some("test"))
            .exclude_packages(&base)
            .wrap_err("exclude resolution should succeed")?;
        assert!(for_test.contains("gpu-pkg"));

        // A different command, and the command-less (matrix) path, are unaffected.
        let for_build = Chain::workspace(&ws, &[], Some("build"), Some("build"))
            .exclude_packages(&base)
            .wrap_err("exclude resolution should succeed")?;
        assert!(!for_build.contains("gpu-pkg"));
        let command_less = Chain::workspace(&ws, &[], None, None)
            .exclude_packages(&base)
            .wrap_err("exclude resolution should succeed")?;
        assert!(!command_less.contains("gpu-pkg"));
        Ok(())
    }

    #[test_util::test]
    fn subcommand_exclude_packages_remove_reincludes_for_command() -> eyre::Result<()> {
        // The workspace base excludes `foo`; the `test` subcommand `remove`s it,
        // re-including foo for `cargo fc test` only — the case that requires
        // command-aware resolution at execution time.
        let mut ws = WorkspaceConfig::default();
        ws.base.subcommands.insert(
            "test".to_string(),
            CommandCapabilities {
                exclude_packages: Some(StringSetPatch::Patch {
                    r#override: None,
                    add: HashSet::new(),
                    remove: HashSet::from(["foo".to_string()]),
                }),
                ..CommandCapabilities::default()
            },
        );
        let base = HashSet::from(["foo".to_string()]);

        let for_test = Chain::workspace(&ws, &[], Some("test"), Some("test"))
            .exclude_packages(&base)
            .wrap_err("exclude resolution should succeed")?;
        assert!(!for_test.contains("foo"));

        let for_build = Chain::workspace(&ws, &[], Some("build"), Some("build"))
            .exclude_packages(&base)
            .wrap_err("exclude resolution should succeed")?;
        assert!(for_build.contains("foo"));
        Ok(())
    }

    #[test_util::test]
    fn workspace_target_subcommand_exclude_and_replace_apply() -> eyre::Result<()> {
        // `[ws.target.'cfg(unix)'.subcommands.test]` with `replace = true` and
        // `exclude_packages = ["foo"]`: for `cargo fc test` on a unix
        // target, `replace` discards the base exclusion and `foo` is excluded;
        // for `build` the section is inert.
        let mut ws = WorkspaceConfig::default();
        ws.targets.insert(
            "cfg(unix)".to_string(),
            WorkspaceTargetOverride {
                subcommands: BTreeMap::from([(
                    "test".to_string(),
                    CommandCapabilities {
                        deprecated: crate::config::DeprecatedScopeKeys { replace: true },
                        exclude_packages: Some(StringSetPatch::Override(HashSet::from([
                            "foo".to_string()
                        ]))),
                        ..CommandCapabilities::default()
                    },
                )]),
                ..WorkspaceTargetOverride::default()
            },
        );
        let matched = vec![(
            "cfg(unix)".to_string(),
            ws.targets
                .get("cfg(unix)")
                .ok_or_eyre("override should exist")?,
        )];
        let base = HashSet::from(["base-excluded".to_string()]);

        let for_test =
            Chain::workspace(&ws, &matched, Some("test"), Some("test")).exclude_packages(&base)?;
        assert!(for_test.contains("foo"), "foo excluded for test");
        assert!(
            !for_test.contains("base-excluded"),
            "replace discards the base exclusion for test"
        );

        let for_build = Chain::workspace(&ws, &matched, Some("build"), Some("build"))
            .exclude_packages(&base)?;
        assert!(!for_build.contains("foo"), "foo not excluded for build");
        assert!(
            for_build.contains("base-excluded"),
            "base exclusion intact for build"
        );
        Ok(())
    }

    #[test_util::test]
    fn empty_triple_in_list_is_rejected() -> eyre::Result<()> {
        let pkg = package("a")?;
        let cfg = config_with_targets(Some(&["linux", "  "]));
        let selected = vec![selected(&pkg, &cfg)];
        let ws = WorkspaceConfig::default();
        let env = TargetEnvironment::with_host("host");
        let mut eval = StubEval::default();

        let result = build_target_plans(
            &selected,
            &ws,
            &HashSet::new(),
            TargetPlanRequest::default(),
            &env,
            &mut eval,
        );
        assert!(result.is_err());
        Ok(())
    }
}
