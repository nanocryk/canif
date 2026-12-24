# Changelog

## 0.2.0

- `output: summary` in the header: only the lines starting with `$CANIF_SHOW` are printed, the log keeps every line. A script that fails before its summary gets its last 20 raw lines printed.
- `canif run --raw` attaches the script to the terminal, untrimmed and unlogged.
- `canif skill` prints the agent skill, so installing it no longer needs a clone of the repo.
- `--help` after a script name prints what `canif show` prints, unless the script declares a `help` arg.
- A validation error also prints the failing arg's `help`.
- Usage lines show int bounds: `[--height <height:200..=6000>=800]`.
- `canif check` warns about a `pattern` that only lists words: `choices` or `type: flag` shows them in usage lines.
- `canif misses [terms...] [--since <YYYY-MM-DD>]` filters by script name and day. The allow rule becomes `Bash(canif misses*)`.
- Example cargo scripts report test binaries that crashed, which the totals left out. `cargo/timings --top` is an int with a default.
- Fixed: `rust-version` is 1.89, which `serde-saphyr` already needed.
- `.py` scripts run with `PYTHONUNBUFFERED=1`, so their lines reach the log live.
- Changed: `canif: log <path>` is no longer printed on every run, only for `output: summary` scripts, after 10 seconds, or on failure. The trimmed notice still carries the path.
- Breaking: args named `dir`, `project` or `show` are header errors. The first two used to replace `CANIF_DIR` and `CANIF_PROJECT`.

## 0.1.0

Initial release.

- `canif run <name> [args...]`: validates args against the script's header, then runs it with values in `CANIF_<NAME>` env vars (and argv for the `many` arg).
- `canif auto <name> [args...]`: same as `run`, but refuses scripts with `risky: true`. Meant for the allowlist, with `run` kept off it so risky scripts always prompt.
- `canif list [terms...]` (then the scripts shadowed by a nearer `.canif/`), `canif show <name>`, `canif check`, `canif guide`.
- Discovery of every `.canif/` from the cwd up plus `~/.canif`, nearest wins; `root: true` stops the walk.
- Arg kinds: `choices`, `pattern` (anchored regex), `type: int` with `min` / `max`, `type: flag`, free text. Options: `optional`, `named`, `many`, `default`, `help`.
- Interpreters by extension: `.sh` bash (Git Bash on Windows), `.ps1` pwsh, `.py` python3 (`py` on Windows); overridable and extensible in `.canif/.config.yml`.
- Output trimming: `output: {head, tail}` in the header, `--head` / `--tail` per call. Every run is logged live to `~/.canif/.logs/`, each line prefixed by the seconds since the start, ending with `canif: exited <code> after <seconds>s`. The log path is printed before the script starts and again when lines were dropped.
- Miss log: unknown names and validation failures go to `~/.canif/.misses.log`; `canif misses` groups them by script name.
- Example scripts in `examples/global/`: cargo scripts with summarized, timestamped output, `git/loc`, `git/prune-merged`. A Claude Code skill in `skill/`.
