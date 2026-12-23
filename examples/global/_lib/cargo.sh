# Shared helpers for cargo scripts with `output: summary`: cargo's raw output goes to canif's log,
# the summaries are marked to be printed.

# Cargo's output, for the summaries to read.
cargo_log=$(mktemp)
cargo_code=0
trap 'rm -f "$cargo_log"' EXIT

# Selects `-p <package>` when CANIF_PACKAGE is set, else the whole workspace.
package_args=(--workspace)
if [[ -n "${CANIF_PACKAGE:-}" ]]; then
  package_args=(-p "$CANIF_PACKAGE")
fi

# Marks the lines read on stdin, so canif prints them.
show() {
  sed "s/^/$CANIF_SHOW /"
}

cargo_capture() {
  cargo "$@" 2>&1 | tee "$cargo_log"
  cargo_code=${PIPESTATUS[0]}
}

# One line per diagnostic (needs --message-format short), deduplicated across targets, then counts.
summarize_diagnostics() {
  grep -E '^[^ ]+:[0-9]+:[0-9]+: (error|warning)|^error' "$cargo_log" | awk '!seen[$0]++' | show
  local errors warnings
  errors=$(grep -E '^[^ ]+:[0-9]+:[0-9]+: error' "$cargo_log" | sort -u | wc -l)
  warnings=$(grep -E '^[^ ]+:[0-9]+:[0-9]+: warning' "$cargo_log" | sort -u | wc -l)
  if [[ $cargo_code -eq 0 && $errors -eq 0 && $warnings -eq 0 ]]; then
    echo "$CANIF_SHOW clean"
  else
    echo "$CANIF_SHOW $errors errors, $warnings warnings"
  fi
}

# Build errors if tests never ran, else failure details and summed totals.
summarize_tests() {
  if ! grep -q '^test result:' "$cargo_log"; then
    summarize_diagnostics
    return
  fi
  sed -n '/^failures:$/,/^test result:/p' "$cargo_log" \
    | grep -vE '^test result:|^note: run with `RUST_BACKTRACE' | cat -s | head -150 | show
  awk '/^test result:/ { passed += $4; failed += $6; ignored += $8; binaries++ }
       END { print passed " passed, " failed " failed, " ignored " ignored, in " binaries " test binaries" }' \
    "$cargo_log" | show
}
