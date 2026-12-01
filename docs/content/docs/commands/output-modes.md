---
title: Output modes
description: Flags that show only diagnostics, fold repeated ones, print only the summary, stop at the first failure or treat warnings as errors.
weight: 2
---

# Output modes

A full matrix run can print a lot. These flags control how much you see. They are CLI flags, but most can also be set as [defaults in `Cargo.toml`]({{< ref "../configuration/flags.md" >}}).

## `--diagnostics-only`

Show only warnings and errors per combination, suppressing build progress and "Finished" chatter.

{{< terminal "diagnostics" >}}

Cargo's own warnings, such as the manifest lints `cargo::redundant_homepage` and `cargo::unused_workspace_dependencies`, are shown and counted too.

The command must accept `--message-format` and emit rustc JSON diagnostics. That is true for `build`, `check`, `clippy`, and `doc` — and any alias or wrapper that does the same. It is **not** safe for `test` or `run`, which is why broad diagnostics defaults don't apply to them automatically.

A `--message-format` you pass to the command wins over `--diagnostics-only`. With a JSON format other than `json-render-diagnostics`, Cargo prints compiler warnings as JSON on stdout, and whether cargo-fc counts them depends on the command:

- **`build` and `check`**: cargo-fc relays that stdout unchanged, even under `--summary-only`, and counts the warnings in it.
- **Other commands** keep stdout to themselves, so the warnings they print as JSON are not counted: `test` and `run` print program output there, and an alias may shadow short forms such as `c` and external subcommands such as `clippy`.

For build-only commands such as `clippy`, use `--diagnostics-only` to count their warnings instead.

## `--dedupe`

Like `--diagnostics-only`, but also collapses identical diagnostics that repeat across combinations, so a warning present in twenty combinations is shown once.

{{< terminal "dedupe" >}}

`--dedupe` implies `--diagnostics-only`.

A diagnostic counts as shown once a deduplicated combination prints it. Under `--summary-only`, a combination's diagnostics are printed only when it fails without a compiler error, or when it stops `--fail-fast`, so a hidden copy never suppresses the one that explains a later failure, and the `suppressed` column counts repeats of diagnostics actually shown.

## `--summary-only`

Hide cargo output entirely and print only the final per-combination result table.

{{< terminal "summary" >}}

## `--fail-fast`

Stop at the first combination that fails instead of running the whole matrix. Useful locally when you just want the first problem.

```sh
cargo fc --fail-fast test
```

## `--pedantic`

Treat warnings as failures in the summary and under `--fail-fast`. A combination with warnings but no errors is then reported as failing.

Warnings count whether rustc or Cargo itself reports them. Whether Cargo's own warnings count depends on how Cargo prints them:

- **With a `generated N warnings` summary line**, such as manifest lints, they count.
- **Without such a line**, such as a build script's `cargo::warning`, they do not.

```sh
cargo fc --pedantic --fail-fast clippy
```

## `--errors-only`

Allow all warnings and surface errors only (equivalent to `-A warnings`). This appends to the effective child `RUSTFLAGS` / `CARGO_ENCODED_RUSTFLAGS`, including values from cargo-fc [`env` config]({{< ref "../configuration/environment.md" >}}). Like any `RUSTFLAGS` environment override, the result shadows `rustflags` set in Cargo config files.

```sh
cargo fc --errors-only check
```

## Pruning: `--show-pruned` and `--prune-implied`

`cargo fc` prunes redundant feature combinations by default (you never need to enable this). Two flags change that:

- **`--show-pruned`** includes them in the summary marked `SKIP`.
- **`--prune-implied=false`** disables pruning for the run.

```sh
cargo fc --show-pruned check
cargo fc --prune-implied=false check
```

See [Automatic pruning]({{< ref "../configuration/feature-matrix.md#automatic-pruning" >}}) for what it does and a worked example.

## Combining flags

Flags compose. A common local loop:

```sh
# Fast feedback: first failure only, warnings-as-errors, deduped diagnostics
cargo fc --dedupe --pedantic --fail-fast clippy
```

For the exhaustive list, see the [CLI reference]({{< ref "cli-reference.md" >}}).
