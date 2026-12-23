#!/usr/bin/env bash
# ---
# description: Run the tests, failure details then summed totals (whole workspace unless --package)
# output: summary
# args:
#   package:
#     pattern: '[A-Za-z0-9_-]+'
#     optional: true
#     help: Crate to test, default is the whole workspace
#   filter:
#     pattern: '[A-Za-z0-9_:]+'
#     optional: true
#     help: Only tests whose name contains this
# ---
set -uo pipefail
source "$CANIF_DIR/_lib/cargo.sh"

# Every test binary runs even after one fails, so the totals cover them all.
cargo_capture test "${package_args[@]}" --no-fail-fast --message-format short ${CANIF_FILTER:+"$CANIF_FILTER"}
summarize_tests
exit "$cargo_code"
