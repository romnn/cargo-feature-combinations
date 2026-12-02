---
title: Documentation
description: Guides to cargo fc, from a first run to per-target and per-command configuration and CI.
---

# Documentation

The [README](https://github.com/romnn/cargo-feature-combinations#readme) covers installing
`cargo fc`, its everyday commands and every configuration key; these pages go into each topic in
depth.

- **[Getting started]({{< ref "getting-started.md" >}})** - install `cargo fc`, run a first matrix
  and read its summary.
- **[Commands]({{< ref "commands/_index.md" >}})** - running cargo through `cargo fc`, output modes,
  the `matrix` subcommand and every flag.
- **[Configuration]({{< ref "configuration/_index.md" >}})** - shape the matrix from `Cargo.toml`,
  per package, target and command.
- **[Targets and cross-compilation]({{< ref "targets/_index.md" >}})** - check every combination on
  several target triples.
- **[Recipes]({{< ref "recipes/_index.md" >}})** - complete configurations for common cases.
- **[Continuous integration]({{< ref "ci/_index.md" >}})** - run the matrix in GitHub Actions.
- **[FAQ and troubleshooting]({{< ref "faq.md" >}})** - common questions and the fixes for common
  errors.
