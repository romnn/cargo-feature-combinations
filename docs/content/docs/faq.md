---
title: FAQ and troubleshooting
description: Answers to common questions and fixes for common problems with cargo fc.
weight: 9
---

# FAQ and troubleshooting

## How is this different from `--all-features`?

`--all-features` enables every feature at once — a single configuration. `cargo fc` runs *many* configurations: the combinations of your features. That's what catches a conflict between two features that each work alone but not together, or a crate that breaks with `--no-default-features`.

## How is this different from `cargo-all-features`?

Both explore feature combinations. `cargo fc` adds:

- **A single readable summary** of every combination.
- **Diagnostics de-duplication** across combinations.
- **Automatic pruning** of redundant combinations.
- **A JSON `matrix`** for CI.
- **Per-target and per-command configuration.**
- **Driver-based cross-compilation.**

The `skip_optional_dependencies` behavior is intentionally compatible.

## My matrix is huge / I hit `max_combinations`.

The powerset grows as `2ⁿ`. Rather than only raising [`max_combinations`]({{< ref "configuration/feature-matrix.md#max_combinations" >}}), shape the matrix:

- [`skip_optional_dependencies`]({{< ref "configuration/feature-matrix.md#skip_optional_dependencies" >}}) if optional deps are inflating it.
- [`mutually_exclusive_features`]({{< ref "configuration/feature-matrix.md#mutually_exclusive_features" >}}) for alternative backends or runtimes.
- [`required_feature_groups`]({{< ref "configuration/feature-matrix.md#required_feature_groups" >}}) when every build needs at least one of those alternatives.
- [`isolated_feature_sets`]({{< ref "recipes/large-feature-sets.md" >}}) for independent feature groups.
- [`only_features`]({{< ref "configuration/feature-matrix.md#only_features" >}}) or [`allow_feature_sets`]({{< ref "recipes/restrict-matrix.md" >}}) to restrict what's varied.

## My `target.'cfg(...)'` addition replaced the base instead of extending it.

An array is always an override. Use a patch object:

```toml
# replaces the inherited value
exclude_features = ["cuda"]
# extends the inherited value
exclude_features = { add = ["cuda"] }
```

See [the override model]({{< ref "configuration/override-model.md" >}}).

## `--diagnostics-only` shows nothing for `cargo fc test`.

Diagnostics-only needs a command that emits rustc JSON diagnostics (`build`, `check`, `clippy`, `doc`). `test` and `run` aren't diagnostics-safe, so broad diagnostics defaults are ignored for them. You can opt a specific command in explicitly — see [Flag defaults in config]({{< ref "configuration/flags.md#diagnostics-safety" >}}).

## `cargo fc test` fails for a non-host target.

`test` executes the compiled binary, which can't run a foreign target. Keep `test`/`run` host-only: narrow with `--target`, `--no-targets`, or `expand_targets = false`. See [Configured targets]({{< ref "targets/configured-targets.md" >}}).

## A configured target isn't installed.

By default `cargo fc` won't touch the toolchain. Preinstall the target with `rustup target add`, or pass [`--install-missing-targets`]({{< ref "targets/installing-targets.md" >}}).

## The driver `cargo-zigbuild` is missing.

`cargo fc` builds every non-host target with `cargo-zigbuild` so native-C deps cross-compile. Install `zig` and `cargo-zigbuild`, or force plain cargo with `--driver cargo` (or `driver = "cargo"` in config). See [Build drivers]({{< ref "targets/drivers.md" >}}).

## `CARGO_BUILD_TARGET` is being ignored.

Configured target lists intentionally take precedence over `CARGO_BUILD_TARGET`, so repository config isn't silently collapsed by your environment. Two flags change that for one run:

- **`--target <triple>`** runs a single target.
- **`--no-targets`** falls back to Cargo's default.

See [Configured targets]({{< ref "targets/configured-targets.md#precedence" >}}).

## `--target <triple>` skipped one of my packages.

A package-level `targets` key is a capability statement: an explicit `--target` outside that list skips the package with a warning (for `targets = []`, any triple other than the package's single default target). Pass `--no-targets` together with `--target` to deliberately override, or extend the package's list. See [Configured targets]({{< ref "targets/configured-targets.md#per-package-target-lists" >}}).

## Can I rely on the Rust API?

No. The CLI is the supported interface. The Rust API exists for the tool's own binaries and integration tests and has no stability guarantees.

## Where's the canonical flag reference?

`cargo fc --help`, mirrored in the [CLI reference]({{< ref "commands/cli-reference.md" >}}).
