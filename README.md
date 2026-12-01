<h1 align="center">cargo-feature-combinations</h1>

<p align="center">Run cargo commands for every combination of features.</p>

<p align="center">
    <a href="#install">Install</a> · <a href="#example">Example</a> ·
    <a href="#commands">Commands</a> · <a href="#configuration">Configuration</a> ·
    <a href="https://romnn.github.io/cargo-feature-combinations/">Documentation</a>
</p>

<p align="center">
    <a href="https://github.com/romnn/cargo-feature-combinations/actions/workflows/build.yaml"
        ><img
            alt="build status"
            src="https://img.shields.io/github/actions/workflow/status/romnn/cargo-feature-combinations/build.yaml?label=build"
    /></a>
    <a href="https://github.com/romnn/cargo-feature-combinations/actions/workflows/test.yaml"
        ><img
            alt="test status"
            src="https://img.shields.io/github/actions/workflow/status/romnn/cargo-feature-combinations/test.yaml?label=test"
    /></a>
    <a href="https://deps.rs/repo/github/romnn/cargo-feature-combinations"
        ><img
            alt="dependency status"
            src="https://deps.rs/repo/github/romnn/cargo-feature-combinations/status.svg"
    /></a>
    <a href="https://docs.rs/cargo-feature-combinations"
        ><img
            alt="docs.rs"
            src="https://img.shields.io/docsrs/cargo-feature-combinations/latest?label=docs.rs"
    /></a>
    <a href="https://crates.io/crates/cargo-feature-combinations"
        ><img
            alt="crates.io"
            src="https://img.shields.io/crates/v/cargo-feature-combinations"
    /></a>
</p>

<p align="center">
    <br />
    <picture>
        <source
            media="(prefers-color-scheme: light)"
            srcset="
                https://raw.githubusercontent.com/romnn/cargo-feature-combinations/main/docs/screenshots/hero-light.png
            "
        />
        <img
            width="90%"
            alt="cargo fc --summary-only check over four feature combinations of a package: two pass with a warning, two fail"
            src="https://raw.githubusercontent.com/romnn/cargo-feature-combinations/main/docs/screenshots/hero.png"
        />
    </picture>
    <br />
    <code>cargo-fc</code> checks all four combinations of two features and finds the two that fail.
    <br /><br />
</p>

`cargo-fc` runs a cargo command once for every combination of a crate's features and prints one
summary. A crate can compile with its defaults and still fail with `--no-default-features`, or only
when two features are enabled together; `cargo check` tries one combination and misses both.

The CLI is the supported interface. The Rust API exists for the binaries and integration tests and
has no stability guarantees.

## Install

Pick one:

```bash
# With Homebrew
brew install --cask romnn/tap/cargo-fc

# With Nix, from a package the community maintains
nix-shell --packages cargo-feature-combinations

# From source, which compiles it and takes a few minutes
cargo install --locked cargo-feature-combinations
```

`cargo-fc` is the short name of `cargo-feature-combinations`. Both commands are installed, so
`cargo feature-combinations check` works as well as `cargo fc check`.

## Example

1. In a crate or workspace, put `fc` between `cargo` and the command:

    ```bash
    cargo fc check
    ```

    Every invocation starts with `--no-default-features` and enables one combination's features, so
    the empty combination builds with no features at all. `cargo-fc` exits with an error when any
    combination fails.

2. Configure the matrix in the package's `Cargo.toml` when not every combination makes sense. For
   example, never enable two TLS backends together:

    ```toml
    [package.metadata.cargo-fc]
    mutually_exclusive_features = [["native-tls", "rustls"]]
    ```

[Getting started](https://romnn.github.io/cargo-feature-combinations/docs/getting-started/) walks
through a first run and how to read its summary, and
[Shaping the feature matrix](https://romnn.github.io/cargo-feature-combinations/docs/configuration/feature-matrix/)
covers the other ways to shape it, such as skipping features, requiring them or grouping them.

## Commands

Every cargo argument is passed along, except `--all-features`, `--features` and
`--no-default-features`, which `cargo-fc` sets itself:

```bash
# Run tests, and stop at the first failing combination
cargo fc --fail-fast test

# Show only warnings and errors, without build output
cargo fc --diagnostics-only clippy

# The same, with identical diagnostics from several combinations shown once
cargo fc --dedupe clippy

# Show only the summary
cargo fc --summary-only build

# Print the combinations as JSON, for a CI matrix
cargo fc matrix --pretty

# Run only the largest combinations, here to find unused dependencies
cargo +nightly fc udeps --maximal-features --all-targets
```

`cargo fc --help` lists every flag, and the documentation covers
[output modes](https://romnn.github.io/cargo-feature-combinations/docs/commands/output-modes/),
[the `matrix` subcommand](https://romnn.github.io/cargo-feature-combinations/docs/commands/matrix/),
[toolchains and aliases](https://romnn.github.io/cargo-feature-combinations/docs/commands/running-commands/)
and [GitHub Actions](https://romnn.github.io/cargo-feature-combinations/docs/ci/github-actions/).

## Configuration

`cargo-fc` reads `[package.metadata.cargo-fc]` in a crate's `Cargo.toml` and
`[workspace.metadata.cargo-fc]` in the workspace root. A feature or package name that does not
exist fails before anything runs.

The keys that shape a package's matrix:

```toml
[package.metadata.cargo-fc]
# Features that are never varied.
exclude_features = ["full"]

# Vary only these features; empty means all of them.
only_features = ["default", "json", "yaml"]

# Features enabled in every combination.
include_features = ["std"]

# Leave out the features Cargo makes for optional dependencies (`foo = ["dep:foo"]`).
skip_optional_dependencies = true

# At most one feature of each group per combination; "none of them" stays in.
mutually_exclusive_features = [["cuda", "coreml", "webgpu"]]

# At least one feature of each group per combination, directly or through a feature
# that implies it.
required_feature_groups = [["native-tls", "rustls"]]

# Combinations to drop; `[[]]` drops the empty one.
exclude_feature_sets = [["json", "yaml"]]

# Exact combinations always added, unless the matrix already has them.
include_feature_sets = [["json", "yaml", "std"]]

# Exactly these combinations, instead of all of them.
allow_feature_sets = [["hydrate"], ["ssr"]]

# Never include the combination with no features.
no_empty_feature_set = true

# Independent groups of features: each gets its own matrix, and they are merged.
isolated_feature_sets = [["foo-a", "foo-b"], ["bar-a", "bar-b"]]

# Fail when the matrix would grow past this many combinations (default 100000).
max_combinations = 250000

# Extra fields for each row of `cargo fc matrix`, under its `metadata` key.
matrix = { kind = "ci" }
```

The keys for the run, at the workspace or a package:

```toml
[workspace.metadata.cargo-fc]
# Workspace members to leave out (workspace only).
exclude_packages = ["examples"]

# Target triples to run every combination on; a package's own list replaces it.
targets = ["x86_64-unknown-linux-gnu", "wasm32-unknown-unknown"]

# The program that builds; by default plain cargo for the host and cargo-zigbuild
# for other targets.
driver = "cargo-zigbuild"

# Environment variables for each cargo process `cargo-fc` starts.
env = { add = { RUST_BACKTRACE = "1" }, remove = ["OPENSSL_DIR"] }

# Defaults for the command-line flags, spelled with `_` instead of `-`.
dedupe = true
fail_fast = true
```

The flags that take a default this way are `summary_only`, `diagnostics_only`, `dedupe`, `verbose`,
`pedantic`, `errors_only`, `packages_only`, `fail_fast`, `prune_implied`, `show_pruned`,
`maximal_features`, `aggregate_targets`, `no_targets`, `install_missing_targets`,
`only_packages_with_lib_target` and `omit_host_target_flag`.

Any of these keys can differ by target or by command, and a narrower table wins:

```toml
# Only on targets this cfg matches.
[package.metadata.cargo-fc.target.'cfg(target_os = "macos")']
exclude_features = { add = ["cuda"] }

# Only for `cargo fc test`; `expand_targets = false` runs it on one target, the host
# by default.
[package.metadata.cargo-fc.subcommands.test]
exclude_features = { add = ["gpu"] }
expand_targets = false

# Start from the defaults instead of inheriting the broader tables.
[package.metadata.cargo-fc.target.'cfg(target_arch = "wasm32")']
inherit = false
```

A list such as `["cuda"]` replaces what a broader table set; `{ add = [...] }` and
`{ remove = [...] }` change it. The documentation explains each part:

- **[Shaping the feature matrix](https://romnn.github.io/cargo-feature-combinations/docs/configuration/feature-matrix/):**
  every matrix key with worked examples, and pruning of redundant combinations.
- **[The override model](https://romnn.github.io/cargo-feature-combinations/docs/configuration/override-model/):**
  the order tables apply in, and where each key is allowed.
- **[Configured targets](https://romnn.github.io/cargo-feature-combinations/docs/targets/configured-targets/)**
  and **[build drivers](https://romnn.github.io/cargo-feature-combinations/docs/targets/drivers/):**
  which commands run per target, `--target` and `--no-targets`, and cross-compiling C dependencies.
- **[Per-target](https://romnn.github.io/cargo-feature-combinations/docs/configuration/per-target/)**
  and **[per-command](https://romnn.github.io/cargo-feature-combinations/docs/configuration/per-command/) configuration:**
  `cfg(...)` predicates, `cfg(cross)`, and cargo aliases.
- **[Flag defaults](https://romnn.github.io/cargo-feature-combinations/docs/configuration/flags/)**
  and **[child-process environment](https://romnn.github.io/cargo-feature-combinations/docs/configuration/environment/):**
  precedence, and which commands take diagnostics-only defaults.

## License

MIT
