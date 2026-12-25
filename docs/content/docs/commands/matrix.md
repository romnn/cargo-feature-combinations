---
title: The matrix subcommand
description: Print the feature matrix as JSON with cargo fc matrix, preview one command's combinations, and attach metadata to each row.
weight: 3
---

# The `matrix` subcommand

`cargo fc matrix` prints the feature matrix as JSON instead of running a command. It's the bridge to CI: emit the matrix in one job, then fan out a build/test job per row.

```sh
cargo fc matrix
cargo fc matrix --pretty
```

`cargo fc matrix` prints and exits — it never builds anything. It therefore parses its own arguments instead of forwarding them to Cargo, and `cargo fc matrix --help` prints the options it accepts. Arguments fall into three groups:

- **An argument the matrix cannot honor** (`--release`, `--all-targets`, a misspelled `--pretyy`) is an error rather than a silently ignored token.
- **Cargo-fc flags that only shape a *run*** — `--driver`, `--summary-only`, `--fail-fast` — stay accepted, so the same command line works against `matrix` or a real run; a note lists the ones that had no effect.
- **Cargo's lockfile flags** (`--frozen`, `--locked`, `--offline`) are also accepted: they constrain the `cargo tree` calls the matrix is built from. `cargo fc` makes one only for a package whose features depend on the target; otherwise it reads the manifests alone and needs neither the network nor a `Cargo.lock`.

## Previewing one command

The matrix depends on which command is being run, because [per-command configuration]({{< ref "../configuration/per-command.md" >}}) can add or remove features for a single subcommand. Name that command to see the matrix it would produce:

```sh
cargo fc matrix build     # exactly the combinations `cargo fc build` runs
cargo fc matrix test
cargo fc matrix lint      # cargo aliases are expanded first
```

A plain `cargo fc matrix` applies no per-command layer. Only one command may be named per invocation.

## Output shape

The matrix is a JSON array with one object per combination. Each object carries four fields:

- **`name`**, the package.
- **`features`**, the comma-joined features string.
- **`target`**, the effective target.
- **`metadata`**, any configured metadata.

{{< terminal "matrix" >}}

Without `--pretty` the array is printed on a single line (what CI consumes). Pass `--no-default-features --features "${features}"` from a row straight into a downstream `cargo` command. Without the first flag, Cargo adds the default features to every row. (The `metadata` field is covered [below](#custom-metadata).)

## Custom metadata

Attach arbitrary metadata to every row of a package — handy for routing jobs (for example, "this combination needs a GPU runner"). Configure it in `Cargo.toml`:

```toml
[package.metadata.cargo-fc]
matrix = { kind = "ci" }
```

or as its own section:

```toml
[package.metadata.cargo-fc.matrix]
requires-gpu = false
value-for-this-crate = "shows up in the feature matrix"
```

The values appear under each row's `metadata` key:

```sh
cargo fc matrix --pretty
```

```json
[
  {
    "features": "",
    "metadata": {
      "requires-gpu": false,
      "value-for-this-crate": "shows up in the feature matrix"
    },
    "name": "my-crate",
    "target": "x86_64-unknown-linux-gnu"
  }
]
```

In a GitHub Actions matrix this is available as `matrix.package.metadata.<key>`.

## The `target` field

Every row names the `target` it was resolved for: the host, or the target Cargo would pick, when no
target list is configured. With [configured targets]({{< ref "../targets/configured-targets.md" >}}),
the matrix has a row per target for each combination, so you can fan the CI matrix out over targets
as well as combinations:

```json
{ "features": "metrics", "metadata": {}, "name": "engine", "target": "wasm32-unknown-unknown" }
```

Pass `--target <triple>` to resolve the matrix for one specific target instead of the configured list. The triple selects the row's `target` field *and* the [`cfg(...)` target overrides]({{< ref "../configuration/per-target.md" >}}) the feature sets are resolved under, so it is the way to preview what a single CI leg will cover:

```sh
cargo fc matrix --target aarch64-apple-darwin build
```

## `--packages-only`

Emit one row per package (or package-target) instead of one row per feature combination, with
`"features": "default"` in each. It suits a downstream job that runs `cargo fc` itself and
iterates the combinations there:

```sh
cargo fc matrix --packages-only
```

## Scale

GitHub Actions starts at most 256 jobs from one matrix, so a workflow that runs one job per row
fits a matrix of up to 256 rows. For the CI patterns that use this output, see [Continuous integration]({{< ref "../ci/_index.md" >}}).
