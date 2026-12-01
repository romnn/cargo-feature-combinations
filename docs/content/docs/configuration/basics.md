---
title: Configuration basics
description: Where cargo-fc reads its configuration, the package and workspace scopes, and which settings each accepts.
weight: 1
---

# Configuration basics

## Where configuration lives

Configuration goes in `Cargo.toml` metadata tables. There are two scopes:

- **Package** — `[package.metadata.cargo-fc]`, in a crate's `Cargo.toml`. Shapes that package's feature matrix.
- **Workspace** — `[workspace.metadata.cargo-fc]`, in the workspace root `Cargo.toml`. Applies across the workspace (package selection, targets, flag defaults).

```toml
# crate Cargo.toml
[package.metadata.cargo-fc]
exclude_features = ["unstable"]
```

```toml
# workspace root Cargo.toml
[workspace.metadata.cargo-fc]
exclude_packages = ["examples"]
```

## Excluding workspace packages

Remove packages from every run in the workspace metadata:

```toml
[workspace.metadata.cargo-fc]
exclude_packages = ["package-a", "package-b"]
```

Package exclusion is a workspace-level decision — a package can't exclude its siblings. A name that
is not a workspace member fails before anything runs, so a stale entry after a rename cannot
silently change which packages run.

`exclude_packages` in the root package's `[package.metadata.cargo-fc]` still works for backwards
compatibility: it is added to the workspace list with a deprecation warning. In that package's
target and subcommand sections it is rejected.

## Other names for the table

Besides `cargo-fc`, `cargo-fc` reads the same table under three other names, in `package.metadata`
and `workspace.metadata` alike:

- `[package.metadata.cargo-feature-combinations]`
- `[package.metadata.feature-combinations]`
- `[package.metadata.fc]`

`cargo-fc` is the recommended one. When a manifest has more than one, only the first of
`cargo-feature-combinations`, `feature-combinations`, `cargo-fc` and `fc` is read.

## What can be configured where

Not every setting is meaningful in every scope. The feature-matrix keys, for instance, only make sense on a package, because a workspace has no features of its own. The full picture is the [override model]({{< ref "override-model.md" >}}); the short version:

| Setting | Workspace | Package |
|---|:--:|:--:|
| `cargo-fc` flag defaults | ✓ | ✓ |
| Feature-matrix keys (`exclude_features`, `only_features`, …) |  | ✓ |
| `exclude_packages` | ✓ |  |
| `targets` (target list) | ✓ | ✓ |
| `driver` | ✓ | ✓ |
| `env` (child Cargo process) | ✓ | ✓ |

Each of these can be refined further by target and by command — that's what the rest of this section covers.

## A first example

```toml
[package.metadata.cargo-fc]
# Do not vary an unsupported experimental feature.
exclude_features = ["unstable"]

# These two features are mutually exclusive.
exclude_feature_sets = [["postgres", "sqlite"]]

# Ignore implicit features created for optional dependencies.
skip_optional_dependencies = true
```

Next: [shaping the feature matrix]({{< ref "feature-matrix.md" >}}).
