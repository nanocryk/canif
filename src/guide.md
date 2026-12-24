# Writing canif scripts

Scripts live in `.canif/` directories: every `.canif/` from the cwd up, plus `~/.canif`. Nearest wins on name clashes.
Name = path under `.canif/` without extension: `.canif/cargo/test.sh` is `cargo/test`.
Entries starting with `.` or `_` are not scripts: put shared helpers in `_lib/`.
Interpreters: `.sh` bash (Git Bash on Windows), `.ps1` pwsh, `.py` python3 (`py` launcher on Windows).
Symlinked directories inside `.canif/` are not followed; symlinked files are scripts.

## Header

YAML in a comment block fenced by `---`, on the first line or right after the shebang. `#` or `//` comments.

```
#!/usr/bin/env bash
# ---
# description: Run tests of one crate
# args:
#   crate:
#     choices: [core, cli]
#   filter:
#     pattern: '[A-Za-z0-9_:]+'
#     optional: true
#     help: Test name filter
#   jobs:
#     type: int
#     min: 1
#     max: 16
#     optional: true
#     default: 4
#   release:
#     type: flag
# ---
set -euo pipefail
cargo test -p "$CANIF_CRATE" ${CANIF_RELEASE:+--release} -j "$CANIF_JOBS" ${CANIF_FILTER:+"$CANIF_FILTER"}
```

Called as: `canif auto cargo/test core --filter foo --release` (agents, allowlisted) or `canif run ...` (anyone).

- `description` is required. It is what `canif list <terms>` searches.
- `description` and `help` are folded to one line (whitespace runs become one space), so `|` / `>` blocks can wrap long text.
- Quote YAML values containing `: ` or starting with a special character: `'...'`.
- Arg names match `[a-z][a-z0-9-]*`, except `dir`, `project` and `show`. Key order is the positional order.
- `risky: true`: `canif auto` refuses the script, so it only runs through `canif run`, which is not allowlisted and makes the agent frontend ask. Use for deploys, deletions, anything hard to undo.
- `output: summary`: print only the lines the script marks, log everything. For any script wrapping a verbose tool, see [Output](#output).
- `output: {head: <n>, tail: <n>}` (either key or both, positive): print only the first / last n lines of the merged stdout and stderr. `canif auto --head <n> --tail <n> <name> ...` overrides per call.

## Arg kinds (at most one per arg)

- `choices: [a, b]`: one of the values.
- `pattern: <regex>`: must match the whole value (anchored automatically). For a list of words, use `choices`: usage lines show them.
- `type: int`, optional `min` / `max`: integer in range, shown in usage lines.
- `type: flag`: bare `--name`, no value. Always optional.
- none: any text.

## Arg options

- `optional: true`: passed as `--name value` or `--name=value`.
- `named: true`: required but passed by name.
- `many: true`: takes all remaining positional values. Only one, and it must be the last positional.
- `help: ...`: shown by `canif show <name>`, `canif auto <name> --help`, and the error when a value is refused. Say what the pattern expects: `Trace name, without folder or extension`.
- `default: <value>`: exported when an optional arg is omitted, shown in the usage line (`[--jobs <jobs:1..=16>=4]`). Not allowed on required, `many` or flag args. Validated like a call-time value; an invalid default is a header error.

Required args without `named` are positional.

## Values

Rejected everywhere: leading `-` (except ints), newline, carriage return, NUL. No `--` pass-through: every value the script receives was validated.
Ints reach the script in canonical form: `+5` is `5`, `0008` is `8`.

## Script environment

- Runs in the caller's cwd; `cd "$CANIF_PROJECT"` if the script needs the project root.
- `CANIF_<NAME>` per arg, `-` becomes `_` (`dry-run` is `CANIF_DRY_RUN`). Absent optional args are unset, or set to their `default`. Flags are `1` or unset.
- The `many` arg is the script's argv (`"$@"`) and its env var joined with newlines.
- `CANIF_DIR`: the `.canif/` holding the script (`source "$CANIF_DIR/_lib/x.sh"`). `CANIF_PROJECT`: its parent.
- `CANIF_SHOW`: starts the lines to print, see [Output](#output).
- Inherited `CANIF_*` variables are cleared. The exit code is the script's.

## Output

Every line a script writes goes to its log under `~/.canif/.logs/`, live, prefixed by the seconds since the start (`[  123.4s] `). The log ends with `canif: exited <code> after <seconds>s`.

With `output: summary` in the header, only the lines starting with `$CANIF_SHOW` are printed, without that marker and the space after it. Let the tool write its raw output, then print a marked summary.

Bash:

```
cargo test 2>&1 | tee "$raw"               # log only
echo "$CANIF_SHOW 433 passed, 0 failed"    # printed
summarize | sed "s/^/$CANIF_SHOW /"        # printed, several lines
```

Python:

```
print("raw details")                             # log only
print(os.environ["CANIF_SHOW"], "433 passed")    # printed
```

JavaScript (needs `js: node` in the config):

```
console.log("raw details");                           // log only
console.log(process.env.CANIF_SHOW, "433 passed");    // printed
```

- Print the marker at the start of a line, on stdout or stderr. After raw stdout output without a final newline, it still counts. It changes on every run: never write it by hand.
- Do not send a tool's raw output to a private temp file only: it would be missing from the log.
- A failing script needs no fallback: when it stops before its summary, canif prints the last 20 raw lines.
- A shared `_lib/` helper can mark lines for any script: without `output: summary`, the marker is just removed.
- `canif run --raw`: `CANIF_SHOW` is empty, everything prints.
- canif prints the log path when the header says `output: summary`, when the run passes 10 seconds, fails, or was trimmed.

## Config: `.canif/.config.yml`

```
root: true          # stop looking for .canif/ in parent directories
interpreters:
  sh: C:/Program Files/Git/bin/bash.exe
  js: node          # makes .js files scripts
```

Merged per key, nearer directory wins. An interpreter containing `/` or `\` is a path; relative ones resolve against the `.canif/` holding that config. Bare names go through `PATH`.

## After writing

Run `canif check`, then `canif show <name>` to confirm the usage line.
