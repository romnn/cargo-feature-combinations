#!/usr/bin/env bash
# Capture cargo-fc's colored output for the documentation site.
#
# Each capture is the real output of `cargo fc` against the committed, dependency-free workspaces
# under examples/, written as the raw session to docs/assets/terminals/<name>.ansi: a `$ cargo fc …`
# line, then what it printed with its color escapes. A page shows it with {{< terminal "<name>" >}},
# and illumine colors it on the built site. The same workspaces feed scripts/screenshots.sh, which
# renders the README's screenshots.
#
# Regenerating changes nothing until cargo-fc's output does: each example's build is warmed first, so
# the capture is only the feature-combination run, and every duration is printed as 0.00s.
set -euo pipefail

# Output is captured through a pipe, not a terminal, so color has to be forced. CLICOLOR_FORCE makes
# cargo-fc color its output through a pipe, and since it lets TERM=dumb (as CI sets it) and NO_COLOR
# win over `--color always`, both are overridden too.
export CLICOLOR_FORCE=1 TERM=xterm-256color
unset NO_COLOR

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
fc="$repo/target/release/cargo-fc"
examples="$repo/examples"
out="$repo/docs/assets/terminals"

cargo build --quiet --release --bin cargo-fc --manifest-path "$repo/Cargo.toml"
mkdir -p "$out"

# Capture one session. Usage: capture <name> <example-dir> <fc args...>
capture() {
  local name="$1" dir="$examples/$2"
  shift 2
  # Warm the build, so the capture holds no one-time `Compiling` lines.
  (cd "$dir" && "$fc" "$@" >/dev/null 2>&1 || true)
  {
    printf '$ cargo fc %s\n' "$*"
    # Diagnostics go to stderr and the summary to stdout; a user sees both, merged.
    (cd "$dir" && "$fc" "$@" 2>&1 || true) \
      | sed -E -e 's/ in [0-9]+(\.[0-9]+)?s/ in 0.00s/g' -e "s|$repo/||g"
  } >"$out/$name.ansi"
  echo "wrote $out/$name.ansi"
}

# Diagnostics workspace — real warnings, plus a feature that fails to compile.
capture summary     diagnostics --summary-only check --workspace
capture diagnostics diagnostics --diagnostics-only clippy --workspace
capture dedupe      diagnostics --dedupe clippy --workspace

# Pruning workspace — a `full` feature implies the others, so combinations prune.
capture pruned      pruning --summary-only --show-pruned check --workspace

# Targets workspace — a feature matrix checked across multiple target triples,
# and the same run with --aggregate-targets (one invocation per combination).
capture targets           targets --summary-only check --workspace
capture aggregate-targets targets --aggregate-targets --summary-only check --workspace

# Clean workspace: the JSON feature matrix.
capture matrix      clean matrix --pretty

# Recipe workspaces (examples/docs/recipes/*) — the real output each recipe shows.
capture recipe-incompatible  docs/recipes/incompatible-features --summary-only check
capture recipe-restrict      docs/recipes/restrict-matrix       --summary-only check
capture recipe-large         docs/recipes/large-feature-sets    --summary-only check
capture recipe-optional      docs/recipes/optional-dependencies -p store --summary-only check
capture recipe-per-cmd-build docs/recipes/per-command           --summary-only build
capture recipe-per-cmd-test  docs/recipes/per-command           --summary-only test
