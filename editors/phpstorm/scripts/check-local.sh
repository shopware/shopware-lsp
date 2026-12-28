#!/usr/bin/env bash
# Check the plugin's server contract against this checkout instead of the pinned release.
set -euo pipefail

REPOSITORY_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$REPOSITORY_ROOT"
"${SWLSP_CARGO:-cargo}" build --locked -p swlsp-cli --bin shopware-lsp
python3 editors/phpstorm/scripts/test-packaging.py
python3 editors/phpstorm/scripts/check-lsp-integration.py \
  "${CARGO_TARGET_DIR:-target}/debug/shopware-lsp"
