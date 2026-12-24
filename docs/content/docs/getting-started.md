---
title: Getting started
weight: 1
description: Install cargo fc, run a first command across every feature combination, read its summary, and shape the matrix.
---

# Getting started

`cargo fc` runs a cargo command once for every combination of a crate's features and prints one
summary of the results. This page takes you from installing it to a first run, and to the first
change in what it runs.

Cargo features are meant to be additive, yet a crate can compile with its defaults and fail with
`--no-default-features`, or fail only when two features are enabled together. `cargo check`, with
the defaults or with `--all-features`, tries one combination and misses both.

## 1. Install it

{{< tabs group="install" >}}
{{< tab name="brew" label="Homebrew" >}}

```sh
brew install --cask romnn/tap/cargo-fc
```

{{< /tab >}}
{{< tab name="cargo" label="Cargo" >}}

```sh
cargo install --locked cargo-feature-combinations
```

{{< /tab >}}
{{< tab name="nix" label="Nix" >}}

```sh
nix-shell --packages cargo-feature-combinations
```

The Nix package is maintained by the community, not by the author of `cargo fc`.

{{< /tab >}}
{{< /tabs >}}

Homebrew installs a prebuilt binary; Cargo builds it from source, with `--locked` pinning the
dependency versions of the release. Check that it is on your `PATH`:

```console
$ cargo fc version
cargo-fc v0.10.0
```

If cargo answers with ``error: no such command: `fc` ``, add Cargo's binary directory, `~/.cargo/bin` by default, to
your `PATH`.

## 2. Run a command across the matrix

From any crate or workspace, put `fc` between `cargo` and the command:

```sh
cargo fc check
```

`cargo fc` works out the combinations of each package's features, runs `cargo check` for each one,
and prints a summary. Here a workspace's `loader` package has a warning in its plain build and an
`experimental` feature that does not compile; `--summary-only` hides cargo's own output and leaves
the progress and the summary:

{{< terminal "summary" >}}

Each summary row is one combination: `PASS`, `WARN` or `FAIL`, the package, its error and warning
counts, and the features it enabled. Both rows with `experimental` fail, so that feature is broken
whatever it is combined with. `features = []` is the build with no features at all, since
`cargo fc` passes `--no-default-features` to every invocation and then enables the row's features.
The command exits with a non-zero status when any combination fails, or when there is none to run.

## 3. Run other commands

Any cargo command works, and its arguments are passed through to cargo:

```console
$ cargo fc clippy
$ cargo fc test
$ cargo fc build --all-targets
$ cargo fc check -p engine
```

`cargo fc` manages only `--features`, `--all-features` and `--no-default-features` itself, because
they make up the matrix. [Running commands]({{< ref "commands/running-commands.md" >}}) covers
packages, toolchains and cargo aliases.

## 4. See only what matters

A matrix prints a lot of build output. Two flags cut it down:

- **`--summary-only`** prints only the progress and the summary.
- **`--dedupe`** shows warnings and errors only, each once however many combinations repeat it:

```sh
cargo fc --dedupe clippy
```

[Output modes]({{< ref "commands/output-modes.md" >}}) shows each mode's output, and every flag can
become a default in `Cargo.toml`.

## 5. Shape the matrix

By default the matrix is every subset of a package's features, so it doubles with each feature.
When some combinations make no sense, configure the matrix in the package's `Cargo.toml`. A crate
with two TLS backends that must never be enabled together, and an independent `logging` feature,
says so with one key:

```toml {title="Cargo.toml"}
[features]
native-tls = []
rustls = []
logging = []

[package.metadata.cargo-fc]
mutually_exclusive_features = [
  ["native-tls", "rustls"],
]
```

Of the eight subsets, the two that enable both backends are gone. `cargo fc matrix` prints the
matrix as JSON without running anything, here with `jq` picking out the features of each of the six
combinations that are left, where `""` is the one with no features:

```console
$ cargo fc matrix | jq -c '.[].features'
""
"logging"
"logging,native-tls"
"logging,rustls"
"native-tls"
"rustls"
```

## Next steps

- [Configured targets]({{< ref "targets/configured-targets.md" >}}) checks every combination on
  several targets; building them needs `zig` and `cargo-zigbuild`, as
  [Build drivers]({{< ref "targets/drivers.md" >}}) explains.

- [Shaping the feature matrix]({{< ref "configuration/feature-matrix.md" >}}) lists every key that
  adds, removes or pins combinations.
- [Recipes]({{< ref "recipes/_index.md" >}}) has complete configurations for common cases, such as
  [features that cannot be combined]({{< ref "recipes/incompatible-features.md" >}}).
- [GitHub Actions]({{< ref "ci/github-actions.md" >}}) runs the matrix in CI, in one job or one job
  per combination.
