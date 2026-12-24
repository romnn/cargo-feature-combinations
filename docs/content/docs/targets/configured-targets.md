---
title: Configured targets
description: Declare the target triples to check, per workspace or package, and which commands run on all of them.
weight: 1
---

# Configured targets

## Declaring a target list

Declare workspace-wide targets in the workspace `Cargo.toml`:

```toml
[workspace.metadata.cargo-fc]
targets = [
  "x86_64-unknown-linux-gnu",
  "x86_64-pc-windows-msvc",
  "aarch64-apple-darwin",
]
```

Now `cargo fc check` visits every combination on every target.

## Per-package target lists

A package can override the workspace list, or opt out of it:

```toml
[package.metadata.cargo-fc]
# Run this package only on wasm (overrides the workspace list, does not merge).
targets = ["wasm32-unknown-unknown"]
```

The three states:

| Value | Meaning |
|---|---|
| key missing | inherit the workspace target list |
| `targets = []` | opt out of the workspace list; build what Cargo builds by default |
| `targets = ["…"]` | this package's own list (overrides, does not merge) |

A package-level `targets` key is a capability statement, not just a sweep default: it also filters an explicit `--target <triple>`. A package whose own list does not admit the requested triple is skipped with a warning — for `targets = []`, any triple Cargo would not build for by default — so running one configured target at a time keeps the same package coverage as the full sweep. To deliberately override, combine `--target` with `--no-targets`.

`targets` only selects which targets are visited. The [`target.'cfg(...)'`]({{< ref "../configuration/per-target.md" >}}) overrides still shape the feature matrix for each concrete target.

## Precedence

For a command that supports targets, each package's target is resolved as:

1. an explicit Cargo `--target <triple>` (replaces the workspace list for the run; a package-level `targets` still filters membership as described above),
2. the package's `targets`,
3. the workspace `targets`,
4. the target Cargo itself is configured for: `build.target` in a `--config` flag, `CARGO_BUILD_TARGET`, or `build.target` in `.cargo/config.toml`,
5. the host target.

If `build.target` is a list, each of its targets gets its own row. With `--no-targets`, or for a command that takes no `--target`, Cargo gets the list as it is and the plan follows its first target. `cargo fc` does not follow `include` in a Cargo config file.

> [!WARNING]
> **Configured lists intentionally beat `CARGO_BUILD_TARGET`.** Repository config is the declarative matrix and shouldn't be silently collapsed by a developer's ambient environment — this differs from Cargo's own `[build].target` precedence. To change that for one invocation, pass either flag:
>
> - **`--target <triple>`** replaces the workspace list, honoring package-level `targets` constraints.
> - **`--no-targets`** ignores configured lists and leaves the target to Cargo's defaults.
>
> Combining both ignores package-level constraints too, forcing every selected package onto the explicit target.

## The host target runs as a plain build

When a configured list names the host, `cargo fc` runs that target the way a bare `cargo check` would: no `--target` flag, and plain `cargo` as the [driver]({{< ref "drivers.md" >}}). The host can be named by its triple or as `host-tuple`, as in Cargo, and with a `+toolchain` it is the host of that toolchain.

The flag would change nothing about *what* is built — Cargo already defaults to the host — but it changes *where* and *how*. Output moves from `target/debug` into `target/<triple>/`, so an ordinary `cargo build` in the same workspace can reuse none of it, and Cargo stops applying `build.rustflags` to build scripts and proc macros, fingerprinting those units differently from every other build in that directory. Listing your host among `targets` would otherwise cost a second full copy of the host build.

An `--aggregate-targets` invocation that groups the host with cross targets keeps every `--target`, the host's included — dropping one there would narrow what Cargo builds. The host also keeps its `--target` if Cargo itself is configured for another target, which it would build otherwise.

To build the host row under `target/<triple>/` like every other configured target — for uniform artifact paths in CI, or to keep `build.rustflags` off build scripts and proc macros — turn the omission off:

```toml
[workspace.metadata.cargo-fc]
omit_host_target_flag = false
```

Or per invocation with `--omit-host-target-flag=false`. This resolves per package-target like every other [flag]({{< ref "../configuration/flags.md" >}}), and only controls the injected flag; the host row's [driver]({{< ref "drivers.md" >}}) stays plain `cargo` unless you set `driver` yourself.

## Which commands expand targets

Configured targets apply only to commands that accept Cargo's `--target` flag. The built-ins `check`, `clippy`, `build`, `doc`, `test`, `run`, and `cargo fc matrix` get this automatically. Aliases that resolve to a built-in inherit it.

A custom command that doesn't resolve to a built-in must opt in:

```toml
[workspace.metadata.cargo-fc.subcommands.my-custom-cmd]
expand_targets = true
```

The same table overrides built-in defaults — for example, lint every target but keep `build` host-only:

```toml
[workspace.metadata.cargo-fc.subcommands.build]
expand_targets = false
```

Well-known plugins (`nextest`, `audit`, `deny`, `machete`, `udeps`, `leptos`, …) have their capability hint suppressed to avoid noise; this does not grant capability. Opt in or out explicitly with the same `subcommands.<name>` table. If configured targets exist but the command lacks the capability, `cargo fc` warns once and falls back to the single effective target; an explicit `expand_targets = false` is quiet.

> [!CAUTION]
> **`test` and `run` execute the binary.** The `targets` list is shared by all target-capable commands, but `test`/`run` **run** the produced binary and can't execute a foreign target. Keep them host-only — narrow with `--target` or `--no-targets`. Every other command still runs build scripts, which compile C for the target in crates such as `ring`, `zstd-sys` or `openssl-sys`, so a foreign target needs the [cross C toolchain]({{< ref "drivers.md" >}}) that `cargo-zigbuild` supplies.

## Per-target package selection

Workspace package exclusions can vary by target, using the same `cfg(...)` selectors and patch semantics:

```toml
[workspace.metadata.cargo-fc]
targets = ["x86_64-unknown-linux-gnu", "wasm32-unknown-unknown"]

[workspace.metadata.cargo-fc.target.'cfg(target_arch = "wasm32")']
exclude_packages = { add = ["native-cli"] }

[workspace.metadata.cargo-fc.target.'cfg(target_os = "linux")']
exclude_packages = { add = ["wasm-app"] }
```

## Throughput: `--aggregate-targets`

`--aggregate-targets` batches a combination's compatible configured targets into a single Cargo invocation (one `--target` per target) instead of one invocation per target. It's faster on many-core machines and reports results per target group. It falls back to serial execution for `run` and pruned summaries. Different resolved [drivers]({{< ref "drivers.md" >}}) or [child environments]({{< ref "../configuration/environment.md" >}}) split into separate aggregate invocations. A package in which a feature enables another only on some targets, through an optional dependency under `[target.'cfg(...)'.dependencies]`, runs once per target, because Cargo would enable that feature for the whole batch.

Targets join a group only when they build with the same driver. In this example the host target
builds with plain `cargo` and `wasm32-unknown-unknown` with `cargo-zigbuild`, the default drivers,
so each combination still runs once per target, now one combination after the other:

{{< terminal "aggregate-targets" >}}

When the targets share a driver, as with `driver = "cargo"` in a workspace without C dependencies,
each row covers a combination's whole target group, shown as `targets = [...]`.
