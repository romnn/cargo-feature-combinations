---
title: Cross-compilation in CI
description: Check every feature combination on several targets from one CI job.
weight: 7
---

# Cross-compilation in CI

**Scenario:** you want to check every feature combination on several target triples, from a single CI job, without a matrix of GitHub Actions jobs.

## Declare the targets

Declare the target list in the workspace `Cargo.toml`:

{{< cargofile "targets" >}}

A single `cargo fc check` then visits every feature combination on every target:

{{< terminal "targets" >}}

(Add more triples — `aarch64-unknown-linux-gnu`, `x86_64-pc-windows-msvc`, … — to the `targets` list as needed.)

## Install zig and cargo-zigbuild

`cargo check` and `cargo clippy` run build scripts, and crates such as `ring`, `zstd-sys` or
`openssl-sys` compile C for the target there, which fails without a cross C toolchain. `cargo fc`
therefore builds every non-host target with [`cargo-zigbuild`]({{< ref "../targets/drivers.md" >}}),
which uses zig as that toolchain. Install both on the runner; the host target still builds with
plain `cargo`.

## Keep host-executing commands host-only

`test` and `run` execute the binary and can't run a foreign target, so keep them host-only:

```toml
[workspace.metadata.cargo-fc.subcommands.test]
expand_targets = false
```

## Lint everything in one invocation

```yaml
- uses: actions/checkout@v7
- uses: dtolnay/rust-toolchain@stable
  with:
    targets: x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu, wasm32-unknown-unknown
- uses: jdx/mise-action@v5
  with:
    install: false
- run: mise use --global zig github:rust-cross/cargo-zigbuild
- uses: romnn/cargo-feature-combinations@main
- run: cargo fc clippy
```

A single `cargo fc clippy` iterates every configured target and feature combination.

## Pure-Rust workspaces

A workspace whose dependencies are all pure Rust compiles no C, so it can skip zig and build every
target with plain `cargo`:

```toml
[workspace.metadata.cargo-fc]
driver = "cargo"
```

## Features that can't cross-compile

Some feature-gated toolchains only build natively — nvcc has no cross setup, Metal shader compilation needs a macOS host. Don't encode the runner's architecture into the manifest (`cfg(not(target_arch = "x86_64"))` is wrong the day a native aarch64 runner joins); subtract those rows only where they are actually cross-compiled, with the [`cfg(cross)` selector]({{< ref "../configuration/per-target.md#cfgcross" >}}):

```toml
[package.metadata.cargo-fc.target.'cfg(cross)']
exclude_features = { add = ["cuda"] }
```

Every runner then keeps its own native rows: the x86_64 job checks `cuda` on x86_64, an aarch64 job checks it on aarch64, and each skips the other's. The excluded rows only exist on a native runner of that target, so cover each such platform with its own job.

## Throughput

Add `--aggregate-targets` to batch each combination's targets into one Cargo invocation on many-core runners:

```yaml
- run: cargo fc clippy --aggregate-targets
```

For fanning targets out across separate jobs instead, see [Continuous integration]({{< ref "../ci/_index.md" >}}).
