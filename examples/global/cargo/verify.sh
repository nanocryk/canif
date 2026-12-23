#!/usr/bin/env bash
# ---
# description: Pre-commit gate, stops at the first failing step (fmt check, clippy with warnings denied, tests)
# output: summary
# args:
#   package:
#     pattern: '[A-Za-z0-9_-]+'
#     optional: true
#     help: Crate for fmt, clippy and tests, default is the whole workspace
# ---
set -uo pipefail
source "$CANIF_DIR/_lib/cargo.sh"

# cargo fmt takes --all for the whole workspace, not --workspace.
fmt_args=(--all)
if [[ -n "${CANIF_PACKAGE:-}" ]]; then
  fmt_args=(-p "$CANIF_PACKAGE")
fi

echo "$CANIF_SHOW == fmt"
cargo fmt "${fmt_args[@]}" --check --message-format short 2>&1 | show
[[ ${PIPESTATUS[0]} -eq 0 ]] || exit 1
echo "$CANIF_SHOW formatted"

echo "$CANIF_SHOW == clippy"
cargo_capture clippy "${package_args[@]}" --all-targets --message-format short -- -D warnings
summarize_diagnostics
[[ $cargo_code -eq 0 ]] || exit "$cargo_code"

echo "$CANIF_SHOW == test"
# Every test binary runs even after one fails, so the totals cover them all.
cargo_capture test "${package_args[@]}" --no-fail-fast --message-format short
summarize_tests
exit "$cargo_code"
