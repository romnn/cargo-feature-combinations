//! Feature combination generation for one package.
//!
//! Turns a package's declared features plus resolved matrix configuration
//! (exclusions, exact allowlists, isolated sets, mutually exclusive groups,
//! required groups, and combination limits) into the feature combinations to run.

use crate::config::ResolvedFeatures;
use crate::implication::FeatureImplications;
use color_eyre::eyre;
use itertools::Itertools;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

const DEFAULT_MAX_FEATURE_COMBINATIONS: u128 = 100_000;

/// Errors that can occur while generating feature combinations.
#[derive(Debug, thiserror::Error)]
pub enum FeatureCombinationError {
    /// The package's matrix has more combinations than this tool is willing to
    /// generate.
    #[error(
        "too many configurations for package `{package}`: {} combinations exceed the limit of {limit}",
        .num_configurations.map_or_else(|| format!("more than {limit}"), |v| v.to_string())
    )]
    TooManyConfigurations {
        /// Package name from Cargo metadata.
        package: String,
        /// Number of features the failing check considered.
        num_features: usize,
        /// Total number of combinations, if known.
        num_configurations: Option<u128>,
        /// Maximum number of configurations allowed before failing.
        limit: u128,
    },
}

/// Compute all feature combinations for `package` under the resolved config, with feature
/// groups applied through `implications`.
///
/// Backs [`crate::package::Package::feature_combinations`]; see the trait
/// method for the caller-facing contract.
pub(crate) fn feature_combinations<'a>(
    package: &'a cargo_metadata::Package,
    implications: &FeatureImplications<'a>,
    config: &ResolvedFeatures,
) -> eyre::Result<Vec<Vec<&'a String>>> {
    let combinations = build_matrix(package, implications, config)?;

    // The generators refuse to build an oversized powerset, but rows also come from
    // `allow_feature_sets` and `include_feature_sets`, so the finished matrix is counted too.
    let num_configurations = u128::try_from(combinations.len())?;
    let limit = combination_limit(config);
    if num_configurations > limit {
        return Err(FeatureCombinationError::TooManyConfigurations {
            package: package.name.to_string(),
            num_features: combinations.iter().flatten().unique().count(),
            num_configurations: Some(num_configurations),
            limit,
        }
        .into());
    }
    Ok(combinations)
}

fn combination_limit(config: &ResolvedFeatures) -> u128 {
    config
        .max_combinations
        .unwrap_or(DEFAULT_MAX_FEATURE_COMBINATIONS)
}

/// The sorted rows `include_feature_sets` adds, which pruning and maximal mode keep.
///
/// A non-empty `allow_feature_sets` is the complete matrix, so no row is added to it.
pub(crate) fn listed_rows<'a>(
    package: &'a cargo_metadata::Package,
    config: &ResolvedFeatures,
) -> BTreeSet<Vec<&'a String>> {
    if !config.allow_feature_sets.is_empty() {
        return BTreeSet::new();
    }
    config
        .include_feature_sets
        .iter()
        .map(|set| {
            // Names the package does not declare are dropped.
            set.iter()
                .filter_map(|feature| package.features.get_key_value(feature))
                .map(|(feature, _)| feature)
                .sorted()
                .collect()
        })
        .collect()
}

fn build_matrix<'a>(
    package: &'a cargo_metadata::Package,
    implications: &FeatureImplications<'a>,
    config: &ResolvedFeatures,
) -> eyre::Result<Vec<Vec<&'a String>>> {
    // Short-circuit: if an explicit allowlist of feature sets is configured,
    // interpret it as the complete matrix.
    //
    // This is intentionally *not* combined with the normal powerset-based
    // generation and its filters: the user is declaring the exact sets they
    // care about (e.g. SSR vs hydrate), and we should not implicitly add
    // `[]` or any other combinations.
    if !config.allow_feature_sets.is_empty() {
        let mut allowed: BTreeSet<BTreeSet<&'a String>> = config
            .allow_feature_sets
            .iter()
            .map(|proposed_allowed_set| {
                // Normalize to this package by dropping unknown feature
                // names and switching to references into `package.features`.
                proposed_allowed_set
                    .iter()
                    .filter_map(|maybe_feature| {
                        package
                            .features
                            .get_key_value(maybe_feature)
                            .map(|(k, _v)| k)
                    })
                    .collect::<BTreeSet<_>>()
            })
            .collect::<BTreeSet<_>>();

        if config.no_empty_feature_set {
            // In exact-matrix mode, `[]` is only included if explicitly
            // listed. This option makes it easy to forbid `[]` entirely.
            allowed.retain(|set| !set.is_empty());
        }

        return Ok(allowed
            .into_iter()
            .map(|set| set.into_iter().sorted().collect::<Vec<_>>())
            .sorted()
            .collect::<Vec<_>>());
    }

    let effective_exclude_features = derive_effective_exclude_features(&package.features, config);

    validate_disjoint_groups(&package.name, &config.mutually_exclusive_features)?;

    // Generate the base powerset from
    // - all features
    // - or from isolated sets, minus excluded features
    let base_powerset =
        generate_base_powerset(package, implications, &effective_exclude_features, config)?;

    // Filter out feature sets that contain skip sets
    let mut filtered_powerset = base_powerset
        .into_iter()
        .filter(|feature_set| {
            !config.exclude_feature_sets.iter().any(|skip_set| {
                if skip_set.is_empty() {
                    // Special-case: an empty skip set means "exclude only the empty
                    // feature set".
                    //
                    // Without this, the usual "all()" subset test would treat an empty
                    // set as contained in every feature set (vacuously true), and thus
                    // exclude *everything*.
                    feature_set.is_empty()
                } else {
                    // Remove feature sets containing any of the skip sets
                    skip_set
                        .iter()
                        // Skip set is contained when all its features are contained
                        .all(|skip_feature| feature_set.contains(skip_feature))
                }
            })
        })
        .collect::<BTreeSet<_>>();

    let generated_powerset = filtered_powerset.clone();
    retain_required_feature_groups(
        &mut filtered_powerset,
        implications,
        &config.required_feature_groups,
    );

    filtered_powerset.extend(
        listed_rows(package, config)
            .into_iter()
            .map(|row| row.into_iter().collect()),
    );

    if config.no_empty_feature_set {
        // When enabled, drop the empty feature set (`[]`) from the final matrix.
        filtered_powerset.retain(|set| !set.is_empty());
    }

    // Rows that meet a required group are never empty, so an empty matrix here means the groups
    // removed every generated row and nothing else replaced them.
    if filtered_powerset.is_empty()
        && !generated_powerset.is_empty()
        && !config.required_feature_groups.is_empty()
    {
        return Err(required_feature_groups_removed_every_row(
            &package.name,
            implications,
            &config.required_feature_groups,
            &generated_powerset,
        ));
    }

    // Re-collect everything into a vector of vectors
    Ok(filtered_powerset
        .into_iter()
        .map(|set| set.into_iter().sorted().collect::<Vec<_>>())
        .sorted()
        .collect::<Vec<_>>())
}

fn derive_effective_exclude_features(
    package_features: &BTreeMap<String, Vec<String>>,
    config: &ResolvedFeatures,
) -> HashSet<String> {
    // When `skip_optional_dependencies` is enabled, extend the configured
    // `exclude_features` with implicit features that correspond to optional
    // dependencies for this package.
    //
    // This mirrors the behaviour in `cargo-all-features`: only the
    // *implicit* features generated by Cargo for optional dependencies are
    // skipped, i.e. features of the form
    //
    //   foo = ["dep:foo"]
    //
    // that are not also referenced via `dep:foo` in any other feature.
    let mut effective_exclude_features = config.exclude_features.clone();

    if config.skip_optional_dependencies {
        let mut implicit_features: HashSet<String> = HashSet::new();
        let mut optional_dep_used_with_dep_syntax_outside: HashSet<String> = HashSet::new();

        // Classify implicit optional-dependency features and track optional
        // dependencies that are referenced via `dep:NAME` in other
        // features, following the logic from cargo-all-features'
        // features_finder.rs.
        for (feature_name, implied) in package_features {
            for value in implied.iter().filter(|v| v.starts_with("dep:")) {
                let dep_name = value.trim_start_matches("dep:");
                if implied.len() == 1 && dep_name == feature_name {
                    // Feature of the shape `foo = ["dep:foo"]`.
                    implicit_features.insert(feature_name.clone());
                } else {
                    // The dep is used with `dep:` syntax in another
                    // feature, so Cargo will not generate an implicit
                    // feature for it.
                    optional_dep_used_with_dep_syntax_outside.insert(dep_name.to_string());
                }
            }
        }

        // If the dep is used with `dep:` syntax in another feature, it is
        // not an implicit feature and should not be skipped purely because
        // it is an optional dependency.
        for dep_name in &optional_dep_used_with_dep_syntax_outside {
            implicit_features.remove(dep_name);
        }

        // Extend the effective exclude list with the remaining implicit
        // optional-dependency features.
        effective_exclude_features.extend(implicit_features);
    }

    effective_exclude_features
}

fn validate_disjoint_groups(package_name: &str, groups: &[HashSet<String>]) -> eyre::Result<()> {
    for (left_index, left) in groups.iter().enumerate() {
        for right in groups.iter().skip(left_index + 1) {
            if let Some(shared) = left.intersection(right).sorted().next() {
                eyre::bail!(
                    "invalid mutually_exclusive_features for package `{package_name}`: groups {} and {} overlap at feature `{shared}`",
                    format_feature_group(left),
                    format_feature_group(right),
                );
            }
        }
    }
    Ok(())
}

fn format_feature_group(group: &HashSet<String>) -> String {
    format!("[{}]", group.iter().sorted().join(", "))
}

/// Two members of one mutually exclusive group that are enabled together.
struct GroupConflict<'a> {
    first: &'a str,
    second: &'a str,
}

/// Returns the member that `enabled` selects from each mutually exclusive group, by group index.
///
/// `enabled` includes the implied features, and `group_of` maps every member to its group.
fn selected_members<'a>(
    enabled: &BTreeSet<&'a str>,
    group_of: &HashMap<&str, usize>,
) -> Result<BTreeMap<usize, &'a str>, GroupConflict<'a>> {
    let mut selected = BTreeMap::new();
    for member in enabled.iter().copied() {
        if let Some(group) = group_of.get(member)
            && let Some(first) = selected.insert(*group, member)
        {
            return Err(GroupConflict {
                first,
                second: member,
            });
        }
    }
    Ok(selected)
}

/// Keeps the combinations whose implied features meet every required group.
///
/// A combination meets a group when it enables at least one member, either directly or
/// through a feature that implies it, so `rustls-webpki-roots = ["rustls"]` meets
/// `[native-tls, rustls]`.
fn retain_required_feature_groups<'a>(
    combinations: &mut BTreeSet<BTreeSet<&'a String>>,
    implications: &FeatureImplications<'a>,
    groups: &[HashSet<String>],
) {
    if groups.is_empty() {
        return;
    }
    combinations.retain(|combination| {
        let closure = implications.closure(combination.iter().copied());
        groups.iter().all(|group| enables_member(&closure, group))
    });
}

fn enables_member(closure: &BTreeSet<&str>, group: &HashSet<String>) -> bool {
    group
        .iter()
        .any(|feature| closure.contains(feature.as_str()))
}

/// Explains why the required groups removed every generated combination.
///
/// An empty matrix would pass without running anything, which is almost always a group whose
/// members other settings exclude, so it is an error rather than a silent loss of coverage.
fn required_feature_groups_removed_every_row(
    package_name: &str,
    implications: &FeatureImplications<'_>,
    groups: &[HashSet<String>],
    generated: &BTreeSet<BTreeSet<&String>>,
) -> eyre::Report {
    let closures = generated
        .iter()
        .map(|combination| implications.closure(combination.iter().copied()))
        .collect::<Vec<_>>();
    let unmet = groups
        .iter()
        .filter(|group| {
            !closures
                .iter()
                .any(|closure| enables_member(closure, group))
        })
        .map(format_feature_group)
        .sorted()
        .collect::<Vec<_>>();
    let reason = if unmet.is_empty() {
        "no generated combination enables a member of every group at once".to_string()
    } else {
        format!(
            "no generated combination enables a member of {}, directly or through feature implications",
            unmet.join(" or "),
        )
    };
    eyre::eyre!(
        "invalid required_feature_groups for package `{package_name}`: {reason}, so every generated combination would be removed and the matrix would be empty; check exclude_features, only_features, isolated_feature_sets and mutually_exclusive_features"
    )
}

fn checked_num_combinations(num_features: usize) -> Option<u128> {
    if num_features >= u128::BITS as usize {
        return None;
    }
    let shift: u32 = num_features.try_into().ok()?;
    Some(1u128 << shift)
}

fn generate_base_powerset<'a>(
    package: &'a cargo_metadata::Package,
    implications: &FeatureImplications<'a>,
    effective_exclude_features: &HashSet<String>,
    config: &ResolvedFeatures,
) -> eyre::Result<BTreeSet<BTreeSet<&'a String>>> {
    let max_combinations = combination_limit(config);
    if !config.mutually_exclusive_features.is_empty() {
        return generate_mutually_exclusive_combinations(
            package,
            implications,
            effective_exclude_features,
            config,
            max_combinations,
        );
    }
    if !config.isolated_feature_sets.is_empty() {
        return Ok(generate_isolated_base_powerset(
            &package.name,
            &package.features,
            &config.isolated_feature_sets,
            effective_exclude_features,
            &config.include_features,
            &config.only_features,
            max_combinations,
        )?);
    }
    Ok(generate_global_base_powerset(
        &package.name,
        &package.features,
        effective_exclude_features,
        &config.include_features,
        &config.only_features,
        max_combinations,
    )?)
}

fn ensure_within_combination_limit(
    package_name: &str,
    num_features: usize,
    limit: u128,
) -> Result<(), FeatureCombinationError> {
    let num_configurations = checked_num_combinations(num_features);
    let exceeds = match num_configurations {
        Some(n) => n > limit,
        None => true,
    };

    if exceeds {
        return Err(FeatureCombinationError::TooManyConfigurations {
            package: package_name.to_string(),
            num_features,
            num_configurations,
            limit,
        });
    }

    Ok(())
}

/// Known `include_features` as references into `package_features`.
///
/// These are chained into every generated combination, deliberately bypassing
/// `exclude_features` / `only_features`, which only shape the varied universe.
fn known_include_features<'a>(
    package_features: &'a BTreeMap<String, Vec<String>>,
    include_features: &HashSet<String>,
) -> BTreeSet<&'a String> {
    include_features
        .iter()
        .filter_map(|feature| package_features.get_key_value(feature).map(|(key, _)| key))
        .collect()
}

/// Generates the **global** base [powerset](Itertools::powerset) of features.
/// Global features are all features that are defined in the package, except the
/// features from the provided denylist.
///
/// The returned powerset is a two-level [`BTreeSet`], with the strings pointing
/// back to the `package_features`.
fn generate_global_base_powerset<'a>(
    package_name: &str,
    package_features: &'a BTreeMap<String, Vec<String>>,
    exclude_features: &HashSet<String>,
    include_features: &HashSet<String>,
    only_features: &HashSet<String>,
    max_combinations: u128,
) -> Result<BTreeSet<BTreeSet<&'a String>>, FeatureCombinationError> {
    let included = known_include_features(package_features, include_features);
    let features = package_features
        .keys()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|ft| !exclude_features.contains(*ft))
        .filter(|ft| only_features.is_empty() || only_features.contains(*ft))
        .collect::<BTreeSet<_>>();

    ensure_within_combination_limit(package_name, features.len(), max_combinations)?;

    Ok(features
        .into_iter()
        .powerset()
        .map(|combination| {
            combination
                .into_iter()
                .chain(included.iter().copied())
                .collect::<BTreeSet<&'a String>>()
        })
        .collect())
}

/// Generates the global or isolated matrix in which no combination enables two members of a
/// mutually exclusive group, directly or through the features it implies.
///
/// Conflicting combinations are never built, so `max_combinations` counts only the others.
fn generate_mutually_exclusive_combinations<'a>(
    package: &'a cargo_metadata::Package,
    implications: &FeatureImplications<'a>,
    exclude_features: &HashSet<String>,
    config: &ResolvedFeatures,
    max_combinations: u128,
) -> eyre::Result<BTreeSet<BTreeSet<&'a String>>> {
    struct Row<'a> {
        features: BTreeSet<&'a String>,
        selected: BTreeMap<usize, &'a str>,
        /// Index of the first varied feature that may extend this row.
        next: usize,
    }

    let package_name = &package.name;
    let group_of = config
        .mutually_exclusive_features
        .iter()
        .enumerate()
        .flat_map(|(index, group)| group.iter().map(move |member| (member.as_str(), index)))
        .collect::<HashMap<_, _>>();

    // Every combination contains the included features and extends this one.
    let included = known_include_features(&package.features, &config.include_features);
    let selected = selected_members(&implications.closure(included.iter().copied()), &group_of)
        .map_err(|GroupConflict { first, second }| {
            eyre::eyre!(
                "invalid mutually_exclusive_features for package `{package_name}`: include_features enables both `{first}` and `{second}` of one group in every combination"
            )
        })?;

    let varied = package
        .features
        .keys()
        .filter(|feature| !included.contains(feature))
        .filter(|feature| !exclude_features.contains(*feature))
        .filter(|feature| {
            config.only_features.is_empty() || config.only_features.contains(*feature)
        })
        .collect::<BTreeSet<_>>();
    let universes = if config.isolated_feature_sets.is_empty() {
        vec![varied]
    } else {
        config
            .isolated_feature_sets
            .iter()
            .map(|set| {
                set.iter()
                    .filter_map(|feature| varied.get(feature).copied())
                    .collect()
            })
            .collect()
    };

    let mut combinations = BTreeSet::new();
    for universe in universes {
        let members = universe
            .iter()
            .map(|feature| {
                selected_members(&implications.closure([*feature]), &group_of).map_err(
                    |GroupConflict { first, second }| {
                        eyre::eyre!(
                            "invalid mutually_exclusive_features for package `{package_name}`: feature `{feature}` alone enables both `{first}` and `{second}` of one group, so no combination could contain it; add it to exclude_features, and to include_feature_sets if it should still be checked"
                        )
                    },
                )
            })
            .collect::<Result<Vec<_>, _>>()?;

        // Extending a row only with later features reaches every combination exactly once.
        let mut pending = vec![Row {
            features: included.clone(),
            selected: selected.clone(),
            next: 0,
        }];
        while let Some(row) = pending.pop() {
            for (index, (feature, members)) in
                universe.iter().zip(&members).enumerate().skip(row.next)
            {
                let conflicts = members.iter().any(|(group, member)| {
                    row.selected
                        .get(group)
                        .is_some_and(|selected| selected != member)
                });
                if !conflicts {
                    let mut features = row.features.clone();
                    features.insert(*feature);
                    let mut selected = row.selected.clone();
                    selected.extend(members);
                    pending.push(Row {
                        features,
                        selected,
                        next: index + 1,
                    });
                }
            }

            // Isolated sets share combinations, which count once.
            combinations.insert(row.features);
            if u128::try_from(combinations.len())? > max_combinations {
                return Err(FeatureCombinationError::TooManyConfigurations {
                    package: package_name.to_string(),
                    num_features: universe.len(),
                    num_configurations: None,
                    limit: max_combinations,
                }
                .into());
            }
        }
    }
    Ok(combinations)
}

/// Generates the **isolated** base [powerset](Itertools::powerset) of features.
/// Isolated features are features from the provided isolated feature sets,
/// except non-existent features and except the features from the provided
/// denylist.
///
/// The returned powerset is a two-level [`BTreeSet`], with the strings pointing
/// back to the `package_features`.
fn generate_isolated_base_powerset<'a>(
    package_name: &str,
    package_features: &'a BTreeMap<String, Vec<String>>,
    isolated_feature_sets: &[HashSet<String>],
    exclude_features: &HashSet<String>,
    include_features: &HashSet<String>,
    only_features: &HashSet<String>,
    max_combinations: u128,
) -> Result<BTreeSet<BTreeSet<&'a String>>, FeatureCombinationError> {
    // Collect known package features for easy querying
    let known_features = package_features.keys().collect::<HashSet<_>>();
    let included = known_include_features(package_features, include_features);

    let mut worst_case_total: u128 = 0;
    for isolated_feature_set in isolated_feature_sets {
        let num_features = isolated_feature_set
            .iter()
            .filter(|ft| known_features.contains(*ft))
            .filter(|ft| !exclude_features.contains(*ft))
            .filter(|ft| only_features.is_empty() || only_features.contains(*ft))
            .count();

        let Some(n) = checked_num_combinations(num_features) else {
            return Err(FeatureCombinationError::TooManyConfigurations {
                package: package_name.to_string(),
                num_features,
                num_configurations: None,
                limit: max_combinations,
            });
        };

        worst_case_total = worst_case_total.saturating_add(n);
        if worst_case_total > max_combinations {
            return Err(FeatureCombinationError::TooManyConfigurations {
                package: package_name.to_string(),
                num_features,
                num_configurations: Some(worst_case_total),
                limit: max_combinations,
            });
        }
    }

    Ok(isolated_feature_sets
        .iter()
        .flat_map(|isolated_feature_set| {
            isolated_feature_set
                .iter()
                .filter(|ft| known_features.contains(*ft)) // remove non-existent features
                .filter(|ft| !exclude_features.contains(*ft)) // remove features from denylist
                .filter(|ft| only_features.is_empty() || only_features.contains(*ft))
                .powerset()
                .map(|combination| {
                    combination
                        .into_iter()
                        .filter_map(|feature| known_features.get(feature).copied())
                        .chain(included.iter().copied())
                        .collect::<BTreeSet<_>>()
                })
        })
        .collect())
}

#[cfg(test)]
mod test {
    use super::FeatureCombinationError;
    use crate::config::{Config, ResolvedFeatures};
    use crate::implication::FeatureImplications;
    use crate::package::Package as _;
    use crate::package::test::package_with_features;
    use color_eyre::eyre;
    use color_eyre::eyre::OptionExt as _;
    use itertools::Itertools;
    use similar_asserts::assert_eq as sim_assert_eq;
    use std::collections::{BTreeSet, HashSet};

    fn naive_mutually_exclusive_combinations<'a>(
        package: &'a cargo_metadata::Package,
        config: &ResolvedFeatures,
    ) -> Vec<Vec<&'a String>> {
        let included = config
            .include_features
            .iter()
            .filter_map(|feature| package.features.get_key_value(feature).map(|(key, _)| key))
            .collect::<BTreeSet<_>>();
        let features = package
            .features
            .keys()
            .filter(|feature| !config.exclude_features.contains(*feature))
            .filter(|feature| {
                config.only_features.is_empty() || config.only_features.contains(*feature)
            })
            .collect::<BTreeSet<_>>();
        let forbidden_pairs = config
            .mutually_exclusive_features
            .iter()
            .flat_map(|group| group.iter().array_combinations::<2>())
            .collect::<Vec<_>>();
        let implications = FeatureImplications::new(package);
        let mut combinations = features
            .into_iter()
            .powerset()
            .map(|combination| {
                combination
                    .into_iter()
                    .chain(included.iter().copied())
                    .collect::<BTreeSet<_>>()
            })
            .filter(|combination| {
                let enabled = implications.closure(combination.iter().copied());
                forbidden_pairs.iter().all(|[left, right]| {
                    !(enabled.contains(left.as_str()) && enabled.contains(right.as_str()))
                })
            })
            .filter(|combination| {
                !config.exclude_feature_sets.iter().any(|excluded| {
                    if excluded.is_empty() {
                        combination.is_empty()
                    } else {
                        excluded.iter().all(|feature| combination.contains(feature))
                    }
                })
            })
            .collect::<BTreeSet<_>>();

        for included_set in &config.include_feature_sets {
            combinations.insert(
                included_set
                    .iter()
                    .filter_map(|feature| {
                        package.features.get_key_value(feature).map(|(key, _)| key)
                    })
                    .collect(),
            );
        }
        if config.no_empty_feature_set {
            combinations.retain(|combination| !combination.is_empty());
        }

        combinations
            .into_iter()
            .map(|combination| combination.into_iter().sorted().collect())
            .sorted()
            .collect()
    }

    #[test_util::test]
    fn combinations() -> eyre::Result<()> {
        let package = package_with_features(&["foo-c", "foo-a", "foo-b"])?;
        let config = Config::default();
        let want = vec![
            vec![],
            vec!["foo-a"],
            vec!["foo-a", "foo-b"],
            vec!["foo-a", "foo-b", "foo-c"],
            vec!["foo-a", "foo-c"],
            vec!["foo-b"],
            vec!["foo-b", "foo-c"],
            vec!["foo-c"],
        ];
        let have = package.feature_combinations(&ResolvedFeatures::from_config(&config))?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_only_features() -> eyre::Result<()> {
        let package = package_with_features(&["foo", "bar", "baz"])?;
        let config = ResolvedFeatures {
            only_features: HashSet::from(["foo".to_string(), "bar".to_string()]),
            ..Default::default()
        };

        let want = vec![vec![], vec!["bar"], vec!["bar", "foo"], vec!["foo"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_preserve_open_world_powerset() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml", "webgpu", "tracing"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            ..ResolvedFeatures::default()
        };

        let have = package.feature_combinations(&config)?;

        assert_eq!(have.len(), 12);
        assert!(have.iter().any(Vec::is_empty));
        assert!(have.iter().any(|features| features == &["cuda"]));
        assert!(have.iter().any(|features| features == &["coreml"]));
        assert!(
            have.iter()
                .any(|features| { features == &["coreml", "tracing", "webgpu"] })
        );
        assert!(!have.iter().any(|features| {
            features.contains(&&"cuda".to_string()) && features.contains(&&"coreml".to_string())
        }));
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_ignore_unknown_and_degenerate_groups() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "tracing"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![
                HashSet::new(),
                HashSet::from(["cuda".to_string()]),
                HashSet::from(["unknown-a".to_string(), "unknown-b".to_string()]),
            ],
            ..ResolvedFeatures::default()
        };

        let want = vec![
            vec![],
            vec!["cuda"],
            vec!["cuda", "tracing"],
            vec!["tracing"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_respect_universe_filters() -> eyre::Result<()> {
        let mut package = package_with_features(&["cuda", "coreml", "tracing"])?;
        package
            .features
            .insert("coreml".to_string(), vec!["dep:coreml".to_string()]);
        let group = HashSet::from(["cuda".to_string(), "coreml".to_string()]);

        for config in [
            ResolvedFeatures {
                mutually_exclusive_features: vec![group.clone()],
                exclude_features: HashSet::from(["coreml".to_string()]),
                ..ResolvedFeatures::default()
            },
            ResolvedFeatures {
                mutually_exclusive_features: vec![group.clone()],
                only_features: HashSet::from(["cuda".to_string(), "tracing".to_string()]),
                ..ResolvedFeatures::default()
            },
            ResolvedFeatures {
                mutually_exclusive_features: vec![group.clone()],
                skip_optional_dependencies: true,
                ..ResolvedFeatures::default()
            },
        ] {
            let have = package.feature_combinations(&config)?;
            let want = vec![
                vec![],
                vec!["cuda"],
                vec!["cuda", "tracing"],
                vec!["tracing"],
            ];
            sim_assert_eq!(have: have, want: want);
        }
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_collapse_around_included_member() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml", "tracing"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            include_features: HashSet::from(["cuda".to_string()]),
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["cuda"], vec!["cuda", "tracing"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_collapse_around_included_excluded_member() -> eyre::Result<()>
    {
        let package = package_with_features(&["cuda", "coreml", "tracing"])?;
        // `cuda` is excluded from the varied universe but still chained into
        // every combination through `include_features`, so the group must
        // collapse to it instead of offering `coreml`.
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            include_features: HashSet::from(["cuda".to_string()]),
            exclude_features: HashSet::from(["cuda".to_string()]),
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["cuda"], vec!["cuda", "tracing"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_reject_forced_conflict_with_excluded_member()
    -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        // Excluding `cuda` does not stop `include_features` from forcing it
        // into every combination, so this must still be a forced conflict
        // instead of a silently empty matrix.
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            include_features: HashSet::from(["cuda".to_string(), "coreml".to_string()]),
            exclude_features: HashSet::from(["cuda".to_string()]),
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("forcing two mutually exclusive features should fail")?;
        let message = err.to_string();

        assert!(message.contains("cuda"), "{message}");
        assert!(message.contains("coreml"), "{message}");
        assert!(message.contains("include_features"), "{message}");
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_reject_forced_conflict() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            include_features: HashSet::from(["cuda".to_string(), "coreml".to_string()]),
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("forcing two mutually exclusive features should fail")?;
        let message = err.to_string();

        assert!(message.contains("test"), "{message}");
        assert!(message.contains("cuda"), "{message}");
        assert!(message.contains("coreml"), "{message}");
        assert!(message.contains("include_features"), "{message}");
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_include_exact_set_is_escape_hatch() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            include_feature_sets: vec![HashSet::from(["cuda".to_string(), "coreml".to_string()])],
            ..ResolvedFeatures::default()
        };

        let want = vec![vec![], vec!["coreml"], vec!["coreml", "cuda"], vec!["cuda"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_allow_feature_sets_ignore_mutually_exclusive_groups() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![
                HashSet::from(["cuda".to_string(), "coreml".to_string()]),
                HashSet::from(["coreml".to_string(), "overlap".to_string()]),
            ],
            include_features: HashSet::from(["cuda".to_string(), "coreml".to_string()]),
            allow_feature_sets: vec![HashSet::from(["cuda".to_string(), "coreml".to_string()])],
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["coreml", "cuda"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_filter_isolated_powersets() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml", "tracing"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
                "tracing".to_string(),
            ])],
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            ..ResolvedFeatures::default()
        };

        let want = vec![
            vec![],
            vec!["coreml"],
            vec!["coreml", "tracing"],
            vec!["cuda"],
            vec!["cuda", "tracing"],
            vec!["tracing"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_respect_no_empty_feature_set() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![HashSet::from([
                "cuda".to_string(),
                "coreml".to_string(),
            ])],
            no_empty_feature_set: true,
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["coreml"], vec!["cuda"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_follow_implications_in_isolated_sets() -> eyre::Result<()> {
        let package = tls_client()?;
        let config = ResolvedFeatures {
            // `default` enables `rustls`, which the set itself does not list.
            isolated_feature_sets: vec![group(&["default", "native-tls"])],
            mutually_exclusive_features: vec![group(&["native-tls", "rustls"])],
            ..ResolvedFeatures::default()
        };

        let want = vec![vec![], vec!["default"], vec!["native-tls"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_reject_members_forced_through_implications()
    -> eyre::Result<()> {
        let package = tls_client()?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![group(&["native-tls", "rustls"])],
            include_features: group(&["default", "native-tls"]),
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("pinning features that enable two members must not empty the matrix")?;
        let message = err.to_string();

        assert!(message.contains("include_features"), "{message}");
        assert!(message.contains("`native-tls` and `rustls`"), "{message}");
        Ok(())
    }

    /// A feature that enables two members by itself would silently lose all coverage.
    #[test_util::test]
    fn combinations_mutually_exclusive_reject_a_feature_no_row_could_contain() -> eyre::Result<()> {
        let mut package = package_with_features(&["native-tls", "rustls"])?;
        package.features.insert(
            "full".to_string(),
            vec!["native-tls".to_string(), "rustls".to_string()],
        );
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![group(&["native-tls", "rustls"])],
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("`full` must not vanish from the matrix silently")?;
        let message = err.to_string();
        assert!(message.contains("`full` alone enables both"), "{message}");

        // The settings the message names keep `full` checked on its own.
        let config = ResolvedFeatures {
            exclude_features: group(&["full"]),
            include_feature_sets: vec![group(&["full"])],
            ..config
        };
        let want = vec![vec![], vec!["full"], vec!["native-tls"], vec!["rustls"]];
        let have = package.feature_combinations(&config)?;
        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_mutually_exclusive_reject_overlapping_groups() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "coreml"])?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![
                HashSet::from(["cuda".to_string(), "shared".to_string()]),
                HashSet::from(["coreml".to_string(), "shared".to_string()]),
            ],
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("overlapping mutually exclusive groups should fail")?;
        let message = err.to_string();

        assert!(message.contains("test"), "{message}");
        assert!(message.contains("shared"), "{message}");
        assert!(message.contains("cuda"), "{message}");
        assert!(message.contains("coreml"), "{message}");
        Ok(())
    }

    #[test_util::test]
    fn mutually_exclusive_direct_generator_matches_pairwise_exclusion_oracle() -> eyre::Result<()> {
        let mut package = package_with_features(&["a", "b", "c", "d", "e"])?;
        // `implies-a-c` reaches a member of each group in the last family.
        package.features.insert(
            "implies-a-c".to_string(),
            vec!["a".to_string(), "c".to_string()],
        );
        let group_families = [
            vec![],
            vec![HashSet::from(["a".to_string(), "b".to_string()])],
            vec![
                HashSet::from(["a".to_string(), "b".to_string()]),
                HashSet::from(["c".to_string(), "d".to_string()]),
            ],
        ];

        // Each bit independently enables one matrix-shaping interaction, so
        // every group family is checked against all 128 configurations. Bits 2
        // and 5 together include *and* exclude the group member `a` — the case
        // where direct generation and pairwise desugaring diverge most easily.
        for groups in group_families {
            for options in 0u8..128 {
                let config = ResolvedFeatures {
                    mutually_exclusive_features: groups.clone(),
                    exclude_features: {
                        let mut excluded = HashSet::new();
                        if options & 1 != 0 {
                            excluded.insert("e".to_string());
                        }
                        if options & 32 != 0 {
                            excluded.insert("a".to_string());
                        }
                        excluded
                    },
                    only_features: if options & 2 != 0 {
                        HashSet::from([
                            "a".to_string(),
                            "b".to_string(),
                            "c".to_string(),
                            "d".to_string(),
                        ])
                    } else {
                        HashSet::new()
                    },
                    include_features: if options & 4 != 0 {
                        HashSet::from(["a".to_string()])
                    } else {
                        HashSet::new()
                    },
                    include_feature_sets: if options & 8 != 0 {
                        vec![HashSet::from(["a".to_string(), "b".to_string()])]
                    } else {
                        Vec::new()
                    },
                    no_empty_feature_set: options & 16 != 0,
                    exclude_feature_sets: if options & 64 != 0 {
                        vec![HashSet::from(["a".to_string(), "c".to_string()])]
                    } else {
                        Vec::new()
                    },
                    ..ResolvedFeatures::default()
                };

                let have = package.feature_combinations(&config)?;
                let want = naive_mutually_exclusive_combinations(&package, &config);

                sim_assert_eq!(have: have, want: want, "groups={groups:?}, options={options:07b}");
            }
        }
        Ok(())
    }

    #[test_util::test]
    fn mutually_exclusive_limit_uses_constrained_count() -> eyre::Result<()> {
        let package = package_with_features(&["a", "b", "c", "free-a", "free-b"])?;
        let group = HashSet::from(["a".to_string(), "b".to_string(), "c".to_string()]);
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![group.clone()],
            max_combinations: Some(16),
            ..ResolvedFeatures::default()
        };

        let combinations = package.feature_combinations(&config)?;

        assert_eq!(combinations.len(), 16);

        let err = package
            .feature_combinations(&ResolvedFeatures {
                mutually_exclusive_features: vec![group],
                max_combinations: Some(15),
                ..ResolvedFeatures::default()
            })
            .err()
            .ok_or_eyre("the constrained 16-row matrix should exceed limit 15")?;
        assert!(matches!(
            err.downcast_ref::<FeatureCombinationError>(),
            Some(FeatureCombinationError::TooManyConfigurations {
                num_configurations: None,
                limit: 15,
                ..
            })
        ));
        Ok(())
    }

    /// The limit counts neither a second member nor a feature that would imply one.
    #[test_util::test]
    fn mutually_exclusive_limit_ignores_members_an_included_feature_rules_out() -> eyre::Result<()>
    {
        let package = tls_client()?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![group(&["native-tls", "rustls"])],
            include_features: group(&["default"]),
            only_features: group(&["native-tls"]),
            max_combinations: Some(1),
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["default"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    /// The two sets share the row `[]`, which counts once.
    #[test_util::test]
    fn mutually_exclusive_limit_counts_rows_shared_by_isolated_sets_once() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![group(&["cuda"]), group(&["metal"])],
            mutually_exclusive_features: vec![group(&["cuda", "metal"])],
            max_combinations: Some(3),
            ..ResolvedFeatures::default()
        };

        let want = vec![vec![], vec!["cuda"], vec!["metal"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn mutually_exclusive_group_avoids_naive_powerset_overflow() -> eyre::Result<()> {
        let features = (0..128)
            .map(|index| format!("f{index}"))
            .collect::<Vec<_>>();
        let feature_refs = features.iter().map(String::as_str).collect::<Vec<_>>();
        let package = package_with_features(&feature_refs)?;
        let config = ResolvedFeatures {
            mutually_exclusive_features: vec![features.into_iter().collect()],
            max_combinations: Some(129),
            ..ResolvedFeatures::default()
        };

        let combinations = package.feature_combinations(&config)?;

        assert_eq!(combinations.len(), 129);
        Ok(())
    }

    #[test_util::test]
    fn combinations_respects_configured_max_combinations() -> eyre::Result<()> {
        let package = package_with_features(&["foo", "bar"])?;
        let config = ResolvedFeatures {
            max_combinations: Some(3),
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("2 features produce 4 combinations and should exceed limit 3")?;

        assert!(matches!(
            err.downcast_ref::<FeatureCombinationError>(),
            Some(FeatureCombinationError::TooManyConfigurations { limit: 3, .. })
        ));
        Ok(())
    }

    /// Hand-written rows count towards the limit like generated ones.
    #[test_util::test]
    fn max_combinations_counts_explicit_feature_sets() -> eyre::Result<()> {
        let package = package_with_features(&["a", "b", "c"])?;
        let allowed = ResolvedFeatures {
            allow_feature_sets: vec![group(&["a"]), group(&["b"]), group(&["c"])],
            ..ResolvedFeatures::default()
        };
        // The generated rows `[]` and `[a]`, plus `[b, c]`.
        let included = ResolvedFeatures {
            only_features: group(&["a"]),
            include_feature_sets: vec![group(&["a"]), group(&["b", "c"])],
            ..ResolvedFeatures::default()
        };

        for config in [allowed, included] {
            let at_limit = package.feature_combinations(&ResolvedFeatures {
                max_combinations: Some(3),
                ..config.clone()
            })?;
            assert_eq!(at_limit.len(), 3);

            let err = package
                .feature_combinations(&ResolvedFeatures {
                    max_combinations: Some(2),
                    ..config
                })
                .err()
                .ok_or_eyre("three rows should exceed limit 2")?;
            assert!(matches!(
                err.downcast_ref::<FeatureCombinationError>(),
                Some(FeatureCombinationError::TooManyConfigurations {
                    num_features: 3,
                    num_configurations: Some(3),
                    limit: 2,
                    ..
                })
            ));
        }
        Ok(())
    }

    #[test_util::test]
    fn combinations_isolated() -> eyre::Result<()> {
        let package =
            package_with_features(&["foo-a", "foo-b", "bar-b", "bar-a", "car-b", "car-a"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![
                HashSet::from(["foo-a".to_string(), "foo-b".to_string()]),
                HashSet::from(["bar-a".to_string(), "bar-b".to_string()]),
            ],
            ..Default::default()
        };
        let want = vec![
            vec![],
            vec!["bar-a"],
            vec!["bar-a", "bar-b"],
            vec!["bar-b"],
            vec!["foo-a"],
            vec!["foo-a", "foo-b"],
            vec!["foo-b"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_isolated_non_existent() -> eyre::Result<()> {
        let package =
            package_with_features(&["foo-a", "foo-b", "bar-a", "bar-b", "car-a", "car-b"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![
                HashSet::from(["foo-a".to_string(), "non-existent".to_string()]),
                HashSet::from(["bar-a".to_string(), "bar-b".to_string()]),
            ],
            ..Default::default()
        };
        let want = vec![
            vec![],
            vec!["bar-a"],
            vec!["bar-a", "bar-b"],
            vec!["bar-b"],
            vec!["foo-a"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_isolated_denylist() -> eyre::Result<()> {
        let package =
            package_with_features(&["foo-a", "foo-b", "bar-b", "bar-a", "car-a", "car-b"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![
                HashSet::from(["foo-a".to_string(), "foo-b".to_string()]),
                HashSet::from(["bar-a".to_string(), "bar-b".to_string()]),
            ],
            exclude_features: HashSet::from(["bar-a".to_string()]),
            ..Default::default()
        };
        let want = vec![
            vec![],
            vec!["bar-b"],
            vec!["foo-a"],
            vec!["foo-a", "foo-b"],
            vec!["foo-b"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_isolated_non_existent_denylist() -> eyre::Result<()> {
        let package =
            package_with_features(&["foo-b", "foo-a", "bar-a", "bar-b", "car-a", "car-b"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![
                HashSet::from(["foo-a".to_string(), "non-existent".to_string()]),
                HashSet::from(["bar-a".to_string(), "bar-b".to_string()]),
            ],
            exclude_features: HashSet::from(["bar-a".to_string()]),
            ..Default::default()
        };
        let want = vec![vec![], vec!["bar-b"], vec!["foo-a"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_isolated_non_existent_denylist_exact() -> eyre::Result<()> {
        let package =
            package_with_features(&["foo-a", "foo-b", "bar-a", "bar-b", "car-a", "car-b"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![
                HashSet::from(["foo-a".to_string(), "non-existent".to_string()]),
                HashSet::from(["bar-a".to_string(), "bar-b".to_string()]),
            ],
            exclude_features: HashSet::from(["bar-a".to_string()]),
            include_feature_sets: vec![HashSet::from([
                "car-a".to_string(),
                "bar-a".to_string(),
                "non-existent".to_string(),
            ])],
            ..Default::default()
        };
        let want = vec![vec![], vec!["bar-a", "car-a"], vec!["bar-b"], vec!["foo-a"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_allow_feature_sets_exact() -> eyre::Result<()> {
        let package = package_with_features(&["hydrate", "ssr", "other"])?;
        let config = ResolvedFeatures {
            allow_feature_sets: vec![
                HashSet::from(["ssr".to_string()]),
                HashSet::from(["hydrate".to_string()]),
            ],
            ..Default::default()
        };

        let want = vec![vec!["hydrate"], vec!["ssr"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_allow_feature_sets_ignores_other_options() -> eyre::Result<()> {
        let package = package_with_features(&["hydrate", "ssr"])?;
        let config = ResolvedFeatures {
            allow_feature_sets: vec![HashSet::from(["hydrate".to_string()])],
            exclude_features: HashSet::from(["hydrate".to_string()]),
            exclude_feature_sets: vec![HashSet::from(["hydrate".to_string()])],
            include_feature_sets: vec![HashSet::from(["ssr".to_string()])],
            only_features: HashSet::from(["ssr".to_string()]),
            ..Default::default()
        };

        let want = vec![vec!["hydrate"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_allow_feature_sets_normalize_unknown_features() -> eyre::Result<()> {
        let package = package_with_features(&["hydrate", "ssr"])?;
        // Unknown names are rejected at config load; a `ResolvedFeatures`
        // built directly (library callers, tests) still normalizes them away
        // as defense in depth.
        let config = ResolvedFeatures {
            allow_feature_sets: vec![
                HashSet::from(["hydrate".to_string(), "unknown".to_string()]),
                HashSet::from(["ssr".to_string()]),
            ],
            ..Default::default()
        };

        let want = vec![vec!["hydrate"], vec!["ssr"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_no_empty_feature_set_filters_generated_empty() -> eyre::Result<()> {
        let package = package_with_features(&["foo", "bar"])?;
        let config = ResolvedFeatures {
            no_empty_feature_set: true,
            ..Default::default()
        };

        let want = vec![vec!["bar"], vec!["bar", "foo"], vec!["foo"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_no_empty_feature_set_filters_included_empty() -> eyre::Result<()> {
        let package = package_with_features(&["foo"])?;
        let config = ResolvedFeatures {
            include_feature_sets: vec![HashSet::new()],
            no_empty_feature_set: true,
            ..Default::default()
        };

        let want = vec![vec!["foo"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_exclude_empty_feature_set_only() -> eyre::Result<()> {
        let package = package_with_features(&["foo", "bar"])?;
        let config = ResolvedFeatures {
            exclude_feature_sets: vec![HashSet::new()],
            ..Default::default()
        };

        let want = vec![vec!["bar"], vec!["bar", "foo"], vec!["foo"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn too_many_feature_configurations() -> eyre::Result<()> {
        let features: Vec<String> = (0..25).map(|i| format!("f{i}")).collect();
        let feature_refs: Vec<&str> = features.iter().map(String::as_str).collect();
        let package = package_with_features(&feature_refs)?;

        let config = ResolvedFeatures::default();
        let Err(err) = package.feature_combinations(&config) else {
            eyre::bail!("expected too-many-configurations error");
        };
        let Some(err) = err.downcast_ref::<FeatureCombinationError>() else {
            eyre::bail!("expected FeatureCombinationError");
        };
        assert!(
            err.to_string().contains("too many configurations"),
            "expected 'too many configurations' error, got: {err}"
        );
        Ok(())
    }

    fn group(features: &[&str]) -> HashSet<String> {
        features
            .iter()
            .map(|feature| (*feature).to_string())
            .collect()
    }

    /// A crate that needs exactly one of two TLS backends, where `default` and
    /// `rustls-webpki-roots` imply `rustls`, plus the independent `logging` and `metrics`.
    fn tls_client() -> eyre::Result<cargo_metadata::Package> {
        let mut package = package_with_features(&["logging", "metrics", "native-tls", "rustls"])?;
        package
            .features
            .insert("default".to_string(), vec!["rustls".to_string()]);
        package.features.insert(
            "rustls-webpki-roots".to_string(),
            vec!["rustls".to_string()],
        );
        Ok(package)
    }

    #[test_util::test]
    fn combinations_required_groups_with_mutual_exclusion_select_exactly_one() -> eyre::Result<()> {
        let package = tls_client()?;
        let backends = group(&["native-tls", "rustls"]);
        let config = ResolvedFeatures {
            required_feature_groups: vec![backends.clone()],
            mutually_exclusive_features: vec![backends.clone()],
            ..ResolvedFeatures::default()
        };

        let have = package.feature_combinations(&config)?;

        // Every row enables exactly one backend once implications apply.
        let implications = crate::implication::FeatureImplications::new(&package);
        for row in &have {
            let enabled = implications.closure(row.iter().copied());
            let selected = backends
                .iter()
                .filter(|backend| enabled.contains(backend.as_str()))
                .count();
            assert_eq!(selected, 1, "{row:?} must select exactly one backend");
        }

        // Rows without a backend are gone, rows that reach `rustls` through `default` or
        // `rustls-webpki-roots` stay, and the independent features still vary around both
        // backends.
        let has = |row: &[&str]| have.iter().any(|features| features == row);
        assert!(!has(&[]));
        assert!(!has(&["logging"]));
        assert!(!has(&["logging", "metrics"]));
        assert!(has(&["rustls-webpki-roots"]));
        assert!(has(&["default"]));
        assert!(has(&["logging", "metrics", "native-tls"]));
        assert!(has(&["metrics", "rustls", "rustls-webpki-roots"]));

        // Count the rows per backend choice over the 2^4 subsets of default, logging, metrics
        // and rustls-webpki-roots.
        // No explicit backend keeps the 12 subsets with `default` or `rustls-webpki-roots`.
        // `rustls` keeps all 16.
        // `native-tls` keeps the 4 subsets without `default` and `rustls-webpki-roots`.
        assert_eq!(have.len(), 12 + 16 + 4);
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_require_a_member_of_every_group() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal", "rustls", "openssl"])?;
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["cuda", "metal"]), group(&["rustls", "openssl"])],
            mutually_exclusive_features: vec![
                group(&["cuda", "metal"]),
                group(&["rustls", "openssl"]),
            ],
            ..ResolvedFeatures::default()
        };

        let want = vec![
            vec!["cuda", "openssl"],
            vec!["cuda", "rustls"],
            vec!["metal", "openssl"],
            vec!["metal", "rustls"],
        ];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_filter_isolated_powersets() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal", "tracing"])?;
        let config = ResolvedFeatures {
            isolated_feature_sets: vec![group(&["cuda", "tracing"]), group(&["metal"])],
            required_feature_groups: vec![group(&["cuda", "metal"])],
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["cuda"], vec!["cuda", "tracing"], vec!["metal"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_met_by_include_features_keep_every_row() -> eyre::Result<()> {
        let mut package = package_with_features(&["cuda", "metal", "tracing"])?;
        package
            .features
            .insert("gpu".to_string(), vec!["cuda".to_string()]);
        let config = ResolvedFeatures {
            include_features: HashSet::from(["gpu".to_string()]),
            required_feature_groups: vec![group(&["cuda", "metal"])],
            ..ResolvedFeatures::default()
        };

        // The pinned `gpu` implies `cuda` in every row, so the full powerset of the other three
        // features survives.
        let have = package.feature_combinations(&config)?;

        assert_eq!(have.len(), 8);
        assert!(have.iter().any(|features| features == &["gpu"]));
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_do_not_filter_exact_sets() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal", "tracing"])?;

        // `include_feature_sets` is an escape hatch that other rules do not filter.
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["cuda", "metal"])],
            include_feature_sets: vec![group(&["tracing"])],
            ..ResolvedFeatures::default()
        };
        let have = package.feature_combinations(&config)?;
        assert!(have.iter().any(|features| features == &["tracing"]));
        assert!(!have.iter().any(Vec::is_empty));

        // A non-empty `allow_feature_sets` is the complete matrix and ignores the groups.
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["cuda", "metal"])],
            allow_feature_sets: vec![group(&[]), group(&["tracing"])],
            ..ResolvedFeatures::default()
        };
        let want = vec![vec![], vec!["tracing"]];
        let have = package.feature_combinations(&config)?;
        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_reject_a_group_no_row_can_meet() -> eyre::Result<()> {
        let package = tls_client()?;
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["native-tls", "rustls"])],
            exclude_features: group(&["default", "native-tls", "rustls", "rustls-webpki-roots"]),
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("excluding every way to reach a backend must not empty the matrix")?;
        let message = err.to_string();

        assert!(message.contains("[native-tls, rustls]"), "{message}");
        assert!(message.contains("every generated combination"), "{message}");
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_accept_exact_sets_replacing_every_row() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal", "tracing"])?;

        // No generated row can reach a member, but the exact set keeps the matrix non-empty.
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["cuda", "metal"])],
            exclude_features: group(&["cuda", "metal"]),
            include_feature_sets: vec![group(&["cuda", "tracing"])],
            ..ResolvedFeatures::default()
        };

        let want = vec![vec!["cuda", "tracing"]];
        let have = package.feature_combinations(&config)?;

        sim_assert_eq!(have: have, want: want);
        Ok(())
    }

    #[test_util::test]
    fn combinations_required_groups_reject_groups_no_row_meets_together() -> eyre::Result<()> {
        let package = package_with_features(&["cuda", "metal"])?;

        // Each group alone is reachable, but the mutual exclusion forbids meeting both.
        let config = ResolvedFeatures {
            required_feature_groups: vec![group(&["cuda"]), group(&["metal"])],
            mutually_exclusive_features: vec![group(&["cuda", "metal"])],
            ..ResolvedFeatures::default()
        };

        let err = package
            .feature_combinations(&config)
            .err()
            .ok_or_eyre("jointly unsatisfiable groups must not empty the matrix")?;

        assert!(err.to_string().contains("every group at once"), "{err}");
        Ok(())
    }
}
