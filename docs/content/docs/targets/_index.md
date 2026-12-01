---
title: Targets and cross-compilation
description: Check every feature combination on several target triples, with a cross driver for native C dependencies.
weight: 6
collapsed: true
---

# Targets and cross-compilation

By default `cargo fc` runs for a single target — the same one Cargo would pick. You can instead declare a list of target triples and turn each run into a full matrix of:

```text
selected packages × effective targets × feature combinations
```

With `targets = ["x86_64-unknown-linux-gnu", "wasm32-unknown-unknown"]` declared in `Cargo.toml`, a single `cargo fc` run checks every feature combination on every target:

{{< terminal "targets" >}}

- **[Configured targets]({{< ref "configured-targets.md" >}})** — declare the target list and control which commands expand it.
- **[Build drivers]({{< ref "drivers.md" >}})** — how native-C dependencies cross-compile, and how to choose the driver.
- **[Installing missing targets]({{< ref "installing-targets.md" >}})** — opt-in installation of missing `rustup` target components.
