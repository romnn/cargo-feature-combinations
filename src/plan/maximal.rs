//! Reduce a package-target's combinations to its maximal feature sets.
//!
//! Backs the `maximal_features` flag (`--maximal-features` on the CLI, or any
//! config scope such as `[workspace.metadata.cargo-fc.subcommands.udeps]`):
//! keep only combinations that are not a subset of another generated
//! combination, so commands that need broad feature reachability (for example
//! `cargo udeps`) run once per package-target instead of once per feature
//! interaction, without losing matrix constraints.
//!
//! A purely additive matrix becomes one row whose feature set is the union of
//! all features. Matrix constraints remain authoritative: mutually exclusive
//! features, `exclude_feature_sets`, isolated feature sets, and exact
//! allowlists can leave multiple maximal rows, and sets listed in
//! `include_feature_sets` stay even when a larger row contains them.

use crate::implication::PrunedCombination;
use std::collections::{BTreeMap, BTreeSet};

/// Keep only `listed` combinations and those that are not a strict subset of
/// another combination.
///
/// Pruned combinations re-enter the search because a pruned union (for example
/// `[base, extended]` when `extended` implies `base`) may be the true maximal
/// set. When such a row survives, its kept representative (`[extended]`) is
/// returned instead, so execution runs the canonical spelling.
pub(super) fn maximal_feature_sets(
    mut combinations: Vec<Vec<String>>,
    pruned: Vec<PrunedCombination>,
    listed: &BTreeSet<Vec<&String>>,
) -> Vec<Vec<String>> {
    let mut representatives = BTreeMap::new();
    for redundant in pruned {
        combinations.push(redundant.features.clone());
        representatives.insert(redundant.features, redundant.equivalent_to);
    }

    // Combination generation emits each set as a sorted vector; the binary
    // searches below rely on that order.
    debug_assert!(
        combinations
            .iter()
            .all(|combination| combination.is_sorted()),
        "feature combinations must be sorted"
    );

    // Visit larger sets first, so each combination only needs to compare
    // against already-retained, strictly larger sets.
    combinations.sort_by(|left, right| right.len().cmp(&left.len()).then_with(|| left.cmp(right)));
    combinations.dedup();

    let mut maximal: Vec<Vec<String>> = Vec::new();
    for combination in combinations {
        let is_covered = maximal
            .iter()
            .take_while(|candidate| candidate.len() > combination.len())
            .any(|candidate| {
                combination
                    .iter()
                    .all(|feature| candidate.binary_search(feature).is_ok())
            });
        if !is_covered || listed.contains(&combination.iter().collect::<Vec<_>>()) {
            maximal.push(combination);
        }
    }
    // Swap surviving pruned rows for their canonical representatives. Distinct
    // maximal rows can share one representative, hence the final dedup.
    let mut maximal = maximal
        .into_iter()
        .map(|combination| representatives.remove(&combination).unwrap_or(combination))
        .collect::<Vec<_>>();
    maximal.sort();
    maximal.dedup();
    maximal
}

#[cfg(test)]
mod test {
    use super::maximal_feature_sets;
    use crate::implication::PrunedCombination;
    use similar_asserts::assert_eq as sim_assert_eq;
    use std::collections::BTreeSet;

    fn string_vec(values: &[&str]) -> Vec<String> {
        values.iter().copied().map(String::from).collect()
    }

    #[test_util::test]
    fn maximal_features_collapse_an_additive_powerset_to_its_union() {
        let combinations = vec![
            Vec::new(),
            string_vec(&["a"]),
            string_vec(&["b"]),
            string_vec(&["a", "b"]),
        ];

        let maximal = maximal_feature_sets(combinations, Vec::new(), &BTreeSet::new());

        sim_assert_eq!(maximal, vec![string_vec(&["a", "b"])]);
    }

    #[test_util::test]
    fn maximal_features_keep_listed_rows_that_another_row_covers() {
        let combinations = vec![
            Vec::new(),
            string_vec(&["a"]),
            string_vec(&["b"]),
            string_vec(&["a", "b"]),
        ];
        let a = "a".to_string();

        let maximal = maximal_feature_sets(combinations, Vec::new(), &[vec![&a]].into());

        sim_assert_eq!(maximal, vec![string_vec(&["a"]), string_vec(&["a", "b"])]);
    }

    #[test_util::test]
    fn maximal_features_keep_one_row_for_each_of_five_alternatives() {
        let combinations = vec![
            Vec::new(),
            string_vec(&["shared"]),
            string_vec(&["backend-a"]),
            string_vec(&["backend-b"]),
            string_vec(&["backend-c"]),
            string_vec(&["backend-d"]),
            string_vec(&["backend-e"]),
            string_vec(&["backend-a", "shared"]),
            string_vec(&["backend-b", "shared"]),
            string_vec(&["backend-c", "shared"]),
            string_vec(&["backend-d", "shared"]),
            string_vec(&["backend-e", "shared"]),
        ];

        let maximal = maximal_feature_sets(combinations, Vec::new(), &BTreeSet::new());

        sim_assert_eq!(
            maximal,
            vec![
                string_vec(&["backend-a", "shared"]),
                string_vec(&["backend-b", "shared"]),
                string_vec(&["backend-c", "shared"]),
                string_vec(&["backend-d", "shared"]),
                string_vec(&["backend-e", "shared"]),
            ]
        );
    }

    #[test_util::test]
    fn maximal_features_keep_shorter_rows_when_they_are_not_subsets() {
        let combinations = vec![
            Vec::new(),
            string_vec(&["a"]),
            string_vec(&["b"]),
            string_vec(&["c"]),
            string_vec(&["b", "c"]),
        ];

        let maximal = maximal_feature_sets(combinations, Vec::new(), &BTreeSet::new());

        sim_assert_eq!(maximal, vec![string_vec(&["a"]), string_vec(&["b", "c"])]);
    }

    #[test_util::test]
    fn maximal_features_cross_independent_alternative_groups() {
        let combinations = vec![
            Vec::new(),
            string_vec(&["postgres"]),
            string_vec(&["sqlite"]),
            string_vec(&["tokio"]),
            string_vec(&["async-std"]),
            string_vec(&["tracing"]),
            string_vec(&["postgres", "tokio", "tracing"]),
            string_vec(&["async-std", "postgres", "tracing"]),
            string_vec(&["sqlite", "tokio", "tracing"]),
            string_vec(&["async-std", "sqlite", "tracing"]),
        ];

        let maximal = maximal_feature_sets(combinations, Vec::new(), &BTreeSet::new());

        sim_assert_eq!(
            maximal,
            vec![
                string_vec(&["async-std", "postgres", "tracing"]),
                string_vec(&["async-std", "sqlite", "tracing"]),
                string_vec(&["postgres", "tokio", "tracing"]),
                string_vec(&["sqlite", "tokio", "tracing"]),
            ]
        );
    }

    #[test_util::test]
    fn maximal_features_use_the_canonical_implied_feature_representative() {
        let combinations = vec![Vec::new(), string_vec(&["base"]), string_vec(&["extended"])];
        let pruned = vec![PrunedCombination {
            features: string_vec(&["base", "extended"]),
            equivalent_to: string_vec(&["extended"]),
        }];

        let maximal = maximal_feature_sets(combinations, pruned, &BTreeSet::new());

        sim_assert_eq!(maximal, vec![string_vec(&["extended"])]);
    }
}
