#!/usr/bin/env bash
# Render the README's hero screenshot, docs/screenshots/hero.png and hero-light.png, from the
# `summary` session that scripts/terminals.sh captures, so the README shows the same real output as
# the documentation site.
#
# ghost-shot (https://github.com/romnn/ghost-shot) draws the session in a dark and a light terminal
# theme, set in scripts/ghost-shot.json, and the same input always gives the same image.
# Run `task docs:screenshots`, which captures the sessions first.
set -euo pipefail

repo="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out="$repo/docs/screenshots"

mkdir -p "$out"
ghost-shot "$repo/docs/assets/terminals/summary.ansi" -c "$repo/scripts/ghost-shot.json" \
  -o "$out/hero.png"
echo "wrote $out/hero.png and $out/hero-light.png"
