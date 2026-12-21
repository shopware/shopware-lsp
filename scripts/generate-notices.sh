#!/usr/bin/env bash
# Keep local and CI generation identical. A check must leave the source tree alone.
set -euo pipefail

notices=THIRD_PARTY_NOTICES.md
case "${1:-}" in
  '') output="$notices" ;;
  --check)
    output="$(mktemp)"
    trap 'rm "$output"' EXIT
    ;;
  *) echo "usage: $0 [--check]" >&2; exit 2 ;;
esac

"${SWLSP_CARGO:-cargo}" fetch --locked
"${SWLSP_CARGO:-cargo}" about generate --frozen --fail -m crates/cli/Cargo.toml -o "$output" about.hbs
if [[ "$output" != "$notices" ]]; then
  diff -u "$notices" "$output"
fi
