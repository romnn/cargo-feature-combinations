---
title: Commands
description: Run cargo commands through cargo-fc, control how much it prints, and print the matrix as JSON.
weight: 4
collapsed: true
---

# Commands

`cargo-fc` wraps `cargo`: give it a cargo command and it runs that command across your feature matrix. It also adds a handful of its own flags and one subcommand.

- **[Running commands]({{< ref "running-commands.md" >}})** — how arguments are forwarded, package selection, toolchains and aliases.
- **[Output modes]({{< ref "output-modes.md" >}})** — `--diagnostics-only`, `--dedupe`, `--summary-only`, `--show-pruned`, and friends.
- **[The matrix subcommand]({{< ref "matrix.md" >}})** — emit the feature matrix as JSON.
- **[CLI reference]({{< ref "cli-reference.md" >}})** — every flag and subcommand.
