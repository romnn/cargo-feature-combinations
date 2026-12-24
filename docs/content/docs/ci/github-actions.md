---
title: GitHub Actions
description: GitHub Actions workflows that run cargo fc in one job or fan the matrix out into a job per combination.
weight: 1
---

# GitHub Actions

GitHub Actions' [matrix](https://docs.github.com/en/actions/using-jobs/using-a-matrix-for-your-jobs) feature pairs naturally with `cargo fc matrix` to test feature combinations in parallel.

## Approach 1 — fan out one job per combination

First, a reusable workflow that computes the feature matrix:

```yaml
# .github/workflows/feature-matrix.yaml
name: feature-matrix
on:
  workflow_call:
    outputs:
      matrix:
        description: "feature matrix"
        value: ${{ jobs.matrix.outputs.matrix }}
jobs:
  matrix:
    name: Generate feature matrix
    runs-on: ubuntu-24.04
    outputs:
      matrix: ${{ steps.compute-matrix.outputs.matrix }}
    steps:
      - uses: actions/checkout@v7
      - uses: romnn/cargo-feature-combinations@main
      - name: Compute feature matrix
        id: compute-matrix
        run: |-
          MATRIX="$(cargo fc matrix)"
          echo "${MATRIX}"
          echo "matrix=${MATRIX}" >> "$GITHUB_OUTPUT"
```

Then consume it to build every combination in parallel:

```yaml
# .github/workflows/build.yaml
name: build
on:
  push: {}
  pull_request: {}
jobs:
  feature-matrix:
    uses: ./.github/workflows/feature-matrix.yaml

  build:
    name: build ${{ matrix.package.name }} (${{ matrix.os }}, features ${{ matrix.package.features }})
    runs-on: ${{ matrix.os }}
    needs: [feature-matrix]
    strategy:
      fail-fast: false
      matrix:
        os: [macos-latest, ubuntu-24.04]
        package: ${{ fromJson(needs.feature-matrix.outputs.matrix) }}
    steps:
      - uses: actions/checkout@v7
      - uses: dtolnay/rust-toolchain@stable
      - name: Build
        run: >-
          cargo build
          --package "${{ matrix.package.name }}"
          --no-default-features
          --features "${{ matrix.package.features }}"
          --all-targets
```

The same pattern works for `test.yaml` or `lint.yaml`. GitHub Actions starts at most 256 jobs from
one matrix, so this fits a feature matrix of up to 256 rows, or fewer when it is crossed with
several `os` values: two operating systems leave room for 128 rows.

### Custom metadata

If you configure [matrix metadata]({{< ref "../commands/matrix.md#custom-metadata" >}}), it's available as `matrix.package.metadata`:

```yaml
name: build ${{ matrix.package.name }} (${{ matrix.package.metadata.kind }})
```

## Fanning out over targets too

Every matrix row carries a `target` field, and with [configured targets]({{< ref "../targets/configured-targets.md" >}})
the matrix has a row for each target, so the jobs can fan out over targets too:

```yaml
strategy:
  fail-fast: false
  matrix:
    package: ${{ fromJson(needs.feature-matrix.outputs.matrix) }}
steps:
  - uses: actions/checkout@v7
  - uses: dtolnay/rust-toolchain@stable
    with:
      targets: ${{ matrix.package.target }}
  - run: >-
      cargo check
      --package "${{ matrix.package.name }}"
      --no-default-features
      --features "${{ matrix.package.features }}"
      --target "${{ matrix.package.target }}"
```

## Approach 2 — one job, the whole matrix

For linting or checking, where you don't need a separate CI job per combination, a **single** invocation iterates every configured target and feature combination:

```yaml
- uses: actions/checkout@v7
- uses: romnn/cargo-feature-combinations@main
- run: cargo fc clippy   # or: cargo fc check
```

If the runner doesn't already have the configured targets installed, either preinstall them (recommended — more reproducible and cache-friendly) or add `--install-missing-targets`:

```yaml
- uses: dtolnay/rust-toolchain@stable
  with:
    targets: x86_64-unknown-linux-gnu, wasm32-unknown-unknown
```

Add `--aggregate-targets` to batch each combination's targets into one Cargo invocation for extra throughput on many-core runners.

## The setup action

`romnn/cargo-feature-combinations@main` downloads the latest released binary and puts `cargo fc`
on the `PATH`.

To install a fixed release instead, set `version` to its tag:

```yaml
- uses: romnn/cargo-feature-combinations@main
  with:
    version: v0.10.0
```

Without `version`, an action pinned to a release tag after `v0.10.0` installs that release, and one
pinned to a commit installs the latest release. The action at `v0.10.0` and older tags ignores
`version` and always installs the latest release, so use `@main` with `version` to install one of
those releases.
