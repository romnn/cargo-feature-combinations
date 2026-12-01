---
title: cargo-feature-combinations
description: A cargo subcommand that runs a cargo command for every combination of a crate's features and reports which combinations fail.
toc: false
intro:
  lead: Run cargo commands against **every combination** of a crate's features, and see which ones fail.
  install:
    - via: Homebrew
      command: brew install --cask romnn/tap/cargo-fc
    - via: Cargo
      command: cargo install --locked cargo-feature-combinations
---

{{< terminal "summary" >}}

A workspace whose `loader` package has one warning and an `experimental` feature that does not
compile: `cargo fc` checks all four combinations and finds the two that fail, `[experimental]` and
`[experimental, validation]`.

## How it works

1. `cargo fc` reads each package's features and makes every combination of them, from none to all.
2. It runs your cargo command once per combination, with `--no-default-features` and that
   combination's `--features`.
3. It prints one summary and exits with an error when any combination fails.

A combination that ends up with the same features as a smaller one, because one of its features
already turns on the others, is skipped. `Cargo.toml` can leave out or pin combinations.

## Get started

In a crate or workspace, put `fc` between `cargo` and the command:

```sh
cargo fc check
```

When two features must never be enabled together, such as two TLS backends, say so in the
package's `Cargo.toml`:

```toml {title="Cargo.toml"}
[package.metadata.cargo-fc]
mutually_exclusive_features = [
  ["native-tls", "rustls"],
]
```

Continue with [Getting started]({{< ref "docs/getting-started.md" >}}); the README lists
[every configuration key](https://github.com/romnn/cargo-feature-combinations#configuration).
