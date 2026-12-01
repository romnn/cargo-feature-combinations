---
title: Recipes
description: Complete configurations for common cases, each with the output it produces.
weight: 7
collapsed: true
---

# Recipes

Copy-paste configurations for common situations. Each recipe is a small, self-contained snippet with a short explanation. For the underlying model, see [Configuration]({{< ref "../configuration/_index.md" >}}).

- **[Incompatible features]({{< ref "incompatible-features.md" >}})** — two features that must never be enabled together.
- **[Optional dependencies]({{< ref "optional-dependencies.md" >}})** — stop the matrix exploding over optional deps.
- **[Only the sets you ship]({{< ref "restrict-matrix.md" >}})** — test only an explicit allowlist of configurations.
- **[Independent feature groups]({{< ref "large-feature-sets.md" >}})** — independent feature groups without a combinatorial explosion.
- **[Build a feature you never test]({{< ref "per-command-differences.md" >}})** — build a feature you never test.
- **[Cross-compilation in CI]({{< ref "cross-compilation-ci.md" >}})** — check every combination on every target.
