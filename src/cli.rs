use std::io::{self, Write};
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use clap::{Args, Parser, Subcommand};

use crate::binding::{self, BindError};
use crate::discovery::{self, Discovery, DiscoveryError, Script};
use crate::exec::{self, ExecError};
use crate::header::{self, ArgKind, ArgSpec, Arity, Header, HeaderError, Presence, Risk};
use crate::misses;
use crate::output::{Delivery, LOGS_DIR, Shown, Trim};
use crate::suggest;
use crate::usage;

/// Run reviewed scripts from `.canif/` directories with validated args.
#[derive(Debug, Parser)]
#[command(name = "canif", version)]
pub struct Cli {
    #[command(subcommand)]
    pub action: Action,
}

#[derive(Debug, Subcommand)]
pub enum Action {
    /// List scripts; with terms, only those whose name or description contains any term.
    List { terms: Vec<String> },
    /// Show a script's usage, description, source path and arg rules.
    Show { name: String },
    /// Validate args against the script header, then run it.
    // Without this, a `--help` right after the name is taken by clap instead of the script.
    #[command(disable_help_flag = true)]
    Run(RunInvocation),
    /// Same as `run`, but refuses scripts whose header sets `risky: true`. Meant for allowlisting.
    #[command(disable_help_flag = true)]
    Auto(Invocation),
    /// Print the miss log (unknown names, validation failures) grouped by script name;
    /// with terms, only the names containing any term.
    Misses {
        terms: Vec<String>,
        /// Only the misses from this day on (UTC)
        #[arg(long, value_name = "YYYY-MM-DD")]
        since: Option<misses::Day>,
    },
    /// Validate every script header and report conflicts.
    Check,
    /// Print the reference for writing scripts: header format, arg kinds, env, config.
    Guide,
    /// Print the agent skill, to write into a `SKILL.md`.
    Skill,
}

#[derive(Debug, Args)]
pub struct Invocation {
    /// Print only the first <n> lines of output (overrides the header)
    #[arg(long, value_name = "n")]
    head: Option<NonZeroUsize>,
    /// Print only the last <n> lines of output (overrides the header)
    #[arg(long, value_name = "n")]
    tail: Option<NonZeroUsize>,
    /// Script name, then its args.
    // One positional, so that options after the name (even `--head`) go to the script.
    #[arg(
        required = true,
        value_name = "NAME [ARGS]",
        trailing_var_arg = true,
        allow_hyphen_values = true
    )]
    command: Vec<String>,
}

#[derive(Debug, Args)]
pub struct RunInvocation {
    #[command(flatten)]
    invocation: Invocation,
    /// Attach the script to the terminal: full output, no trimming, no log
    #[arg(long, conflicts_with_all = ["head", "tail"])]
    raw: bool,
}

impl RunInvocation {
    fn streams(&self) -> Streams {
        if self.raw {
            Streams::Raw
        } else {
            Streams::Relayed
        }
    }
}

impl Invocation {
    fn name(&self) -> &str {
        &self.command[0]
    }

    fn args(&self) -> &[String] {
        &self.command[1..]
    }
}

pub const GUIDE: &str = include_str!("guide.md");
const SKILL: &str = include_str!("../skill/SKILL.md");
/// After a script name, prints its usage unless the script declares [`HELP_ARG`] itself.
const HELP_OPTION: &str = "--help";
const HELP_ARG: &str = "help";

#[derive(Debug, thiserror::Error)]
pub enum CliError {
    #[error("cannot read the current directory: {0}")]
    CurrentDir(io::Error),
    #[error(transparent)]
    Discovery(#[from] DiscoveryError),
    #[error("{}", unknown_script_text(name, suggestion.as_deref()))]
    UnknownScript {
        name: String,
        suggestion: Option<String>,
    },
    #[error(
        "script `{name}` is defined more than once: {}, run `canif check`",
        joined_paths(paths)
    )]
    Conflict { name: String, paths: Vec<PathBuf> },
    #[error("{}: cannot read script: {source}", path.display())]
    Read { path: PathBuf, source: io::Error },
    #[error("{}: {source}", path.display())]
    Header {
        path: PathBuf,
        source: Box<HeaderError>,
    },
    #[error("script `{name}` has `risky: true`, run it with `canif run {name}`")]
    RiskyInAuto { name: String },
    #[error(transparent)]
    Bind(#[from] Box<BindError>),
    #[error(transparent)]
    Exec(#[from] ExecError),
    #[error("cannot read miss log {}: {source}", path.display())]
    MissLog { path: PathBuf, source: io::Error },
    #[error("cannot write to stdout: {0}")]
    Stdout(io::Error),
}

/// Runs the parsed command and returns the process exit code.
pub fn execute(cli: Cli) -> Result<i32, CliError> {
    match cli.action {
        Action::List { terms } => {
            emit(&list(&discover()?, &terms))?;
            Ok(0)
        }
        Action::Show { name } => {
            let discovery = discover()?;
            let script = find(&discovery, &name)?;
            emit(&show(script, &load_header(script)?))?;
            Ok(0)
        }
        Action::Run(run_invocation) => run(
            &run_invocation.invocation,
            Mode::Any,
            run_invocation.streams(),
        ),
        Action::Auto(invocation) => run(&invocation, Mode::Auto, Streams::Relayed),
        Action::Misses { terms, since } => {
            emit(&misses_summary(&misses::Filter { terms, since })?)?;
            Ok(0)
        }
        Action::Check => {
            let report = check(&discover_all()?);
            emit(&report.text)?;
            Ok(match report.outcome {
                Outcome::Clean => 0,
                Outcome::Problems => 1,
            })
        }
        Action::Guide => {
            emit(GUIDE)?;
            Ok(0)
        }
        Action::Skill => {
            emit(SKILL)?;
            Ok(0)
        }
    }
}

/// Writes to stdout; a reader that stopped early (`canif list | head`) is not an error.
fn emit(text: &str) -> Result<(), CliError> {
    let mut stdout = io::stdout().lock();
    match stdout
        .write_all(text.as_bytes())
        .and_then(|()| stdout.flush())
    {
        Err(error) if error.kind() != io::ErrorKind::BrokenPipe => Err(CliError::Stdout(error)),
        _ => Ok(()),
    }
}

/// Which scripts a run subcommand accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `canif run`: every script.
    Any,
    /// `canif auto`: scripts without `risky: true`.
    Auto,
}

/// How a run hands the script's output to the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Streams {
    /// Trimmed and logged by canif.
    Relayed,
    /// `canif run --raw`: inherited from canif.
    Raw,
}

fn run(invocation: &Invocation, mode: Mode, streams: Streams) -> Result<i32, CliError> {
    let home = std::env::home_dir();
    let result = run_script(invocation, mode, streams, home.as_deref());
    let miss_reason = match &result {
        Err(CliError::UnknownScript { .. }) => Some("unknown script".to_owned()),
        Err(CliError::Bind(error)) => Some(error.reason()),
        _ => None,
    };
    if let Some(reason) = miss_reason {
        misses::record(
            home.as_deref(),
            invocation.name(),
            invocation.args(),
            reason,
        );
    }
    result
}

fn run_script(
    invocation: &Invocation,
    mode: Mode,
    streams: Streams,
    home: Option<&Path>,
) -> Result<i32, CliError> {
    let discovery = discover()?;
    let script = find(&discovery, invocation.name())?;
    let header = load_header(script)?;
    let asks_help = invocation.args().iter().any(|arg| arg == HELP_OPTION);
    if asks_help && !header.args.contains_key(HELP_ARG) {
        emit(&show(script, &header))?;
        return Ok(0);
    }
    if mode == Mode::Auto && header.risk == Risk::Risky {
        return Err(CliError::RiskyInAuto {
            name: script.name.clone(),
        });
    }
    let bindings = binding::bind(&script.name, &header, invocation.args())?;
    let origin = &discovery.origins[script.origin];
    let logs_dir = home.map(|home| home.join(discovery::DIR_NAME).join(LOGS_DIR));
    let delivery = match streams {
        Streams::Relayed => Delivery::Relayed {
            trim: header.output.trim.overridden_by(Trim {
                head: invocation.head,
                tail: invocation.tail,
            }),
            shown: header.output.shown,
            logs_dir: logs_dir.as_deref(),
        },
        Streams::Raw => Delivery::Raw,
    };
    Ok(exec::run(
        script,
        origin,
        &discovery.config,
        &bindings,
        delivery,
    )?)
}

fn misses_summary(filter: &misses::Filter) -> Result<String, CliError> {
    let Some(home) = std::env::home_dir() else {
        return Ok(misses::summary("", filter));
    };
    let path = misses::log_path(&home);
    match std::fs::read(&path) {
        Ok(bytes) => Ok(misses::summary(&String::from_utf8_lossy(&bytes), filter)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(misses::summary("", filter)),
        Err(source) => Err(CliError::MissLog { path, source }),
    }
}

/// Discovery that fails on the first unreadable entry or invalid config.
fn discover() -> Result<Discovery, CliError> {
    Ok(discover_all()?.require_clean()?)
}

/// Discovery that keeps its problems, for `check` to report them all.
fn discover_all() -> Result<Discovery, CliError> {
    let cwd = std::env::current_dir().map_err(CliError::CurrentDir)?;
    let home = std::env::home_dir();
    Ok(discovery::discover(&cwd, home.as_deref()))
}

fn load_header(script: &Script) -> Result<Header, CliError> {
    let path = script.path.clone();
    let source = match std::fs::read_to_string(&script.path) {
        Ok(source) => source,
        Err(source) => return Err(CliError::Read { path, source }),
    };
    header::parse(&source).map_err(|source| CliError::Header {
        path,
        source: Box::new(source),
    })
}

fn find<'discovery>(
    discovery: &'discovery Discovery,
    name: &str,
) -> Result<&'discovery Script, CliError> {
    if let Some(script) = discovery.scripts.iter().find(|script| script.name == name) {
        return Ok(script);
    }
    if let Some(conflict) = discovery
        .conflicts
        .iter()
        .find(|conflict| conflict.name == name)
    {
        return Err(CliError::Conflict {
            name: name.to_owned(),
            paths: conflict.paths.clone(),
        });
    }
    let names: Vec<&str> = discovery
        .scripts
        .iter()
        .map(|script| script.name.as_str())
        .collect();
    Err(CliError::UnknownScript {
        name: name.to_owned(),
        suggestion: suggest::closest(name, &names).map(str::to_owned),
    })
}

fn unknown_script_text(name: &str, suggestion: Option<&str>) -> String {
    match suggestion {
        Some(suggestion) => format!("unknown script `{name}`, did you mean `{suggestion}`?"),
        None => format!("unknown script `{name}`, run `canif list` to see available scripts"),
    }
}

fn joined_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn list(discovery: &Discovery, terms: &[String]) -> String {
    if discovery.scripts.is_empty() && discovery.shadowed.is_empty() {
        return "no .canif scripts found\n".to_owned();
    }
    let terms: Vec<String> = terms.iter().map(|term| term.to_lowercase()).collect();
    let matches = |text: &str| {
        let text = text.to_lowercase();
        terms.iter().any(|term| text.contains(term.as_str()))
    };
    let selected = |script: &Script, header: Option<&Header>| {
        terms.is_empty()
            || matches(&script.name)
            || header.is_some_and(|header| matches(&header.description))
    };
    let mut output = String::new();
    for (origin_index, origin) in discovery.origins.iter().enumerate() {
        let mut lines = Vec::new();
        for script in discovery
            .scripts
            .iter()
            .filter(|script| script.origin == origin_index)
        {
            let header = load_header(script).ok();
            if !selected(script, header.as_ref()) {
                continue;
            }
            lines.push(match &header {
                Some(header) => format!(
                    "  {}  # {}{}",
                    usage::line(&script.name, header),
                    match header.risk {
                        Risk::Risky => "[risky] ",
                        Risk::Routine => "",
                    },
                    header.description
                ),
                None => format!("  {}  # invalid header, run canif check", script.name),
            });
        }
        if lines.is_empty() {
            continue;
        }
        output.push_str(&format!("{}:\n", origin.canif_dir.display()));
        for line in lines {
            output.push_str(&line);
            output.push('\n');
        }
    }
    let shadowed: Vec<String> = discovery
        .shadowed
        .iter()
        .filter(|entry| selected(&entry.script, load_header(&entry.script).ok().as_ref()))
        .map(|entry| {
            let by = discovery.origins[entry.by].canif_dir.display();
            let is_conflict = discovery
                .conflicts
                .iter()
                .any(|conflict| conflict.origin == entry.by && conflict.name == entry.script.name);
            format!(
                "  {}  {}  (by {}{by})",
                entry.script.name,
                discovery.origins[entry.script.origin].canif_dir.display(),
                if is_conflict { "conflict in " } else { "" },
            )
        })
        .collect();
    if !shadowed.is_empty() {
        output.push_str("shadowed:\n");
        for line in shadowed {
            output.push_str(&line);
            output.push('\n');
        }
    }
    if output.is_empty() {
        return format!("no script matches: {}\n", terms.join(" "));
    }
    output
}

fn show(script: &Script, header: &Header) -> String {
    let mut lines = vec![
        format!("usage: {}", usage::command(&script.name, header)),
        format!("description: {}", header.description),
        format!("source: {}", script.path.display()),
    ];
    if header.risk == Risk::Risky {
        lines.push("risky: true".to_owned());
    }
    let trim = header.output.trim;
    let mut output_parts: Vec<String> = [("head", trim.head), ("tail", trim.tail)]
        .into_iter()
        .filter_map(|(key, count)| count.map(|count| format!("{key} {count}")))
        .collect();
    if header.output.shown == Shown::Marked {
        output_parts.push(header::SUMMARY.to_owned());
    }
    if !output_parts.is_empty() {
        lines.push(format!("output: {}", output_parts.join(", ")));
    }
    for (name, spec) in &header.args {
        lines.push(format!("arg {name}: {}", arg_details(spec)));
    }
    let mut output = lines.join("\n");
    output.push('\n');
    output
}

fn arg_details(spec: &ArgSpec) -> String {
    let mut parts = vec![kind_text(&spec.kind)];
    parts.push(
        match spec.presence {
            Presence::Required => "required",
            Presence::Optional => "optional",
        }
        .to_owned(),
    );
    if spec.arity == Arity::Many {
        parts.push("many".to_owned());
    }
    if let Some(default) = &spec.default {
        parts.push(format!("default: {default}"));
    }
    if let Some(help) = &spec.help {
        parts.push(format!("help: {help}"));
    }
    parts.join(", ")
}

fn kind_text(kind: &ArgKind) -> String {
    match kind {
        ArgKind::Choices(choices) => format!("choices {}", choices.join("|")),
        ArgKind::Pattern { source, .. } => format!("pattern {source}"),
        ArgKind::Int { min, max } => match (min, max) {
            (Some(min), Some(max)) => format!("int {min}..={max}"),
            (Some(min), None) => format!("int >= {min}"),
            (None, Some(max)) => format!("int <= {max}"),
            (None, None) => "int".to_owned(),
        },
        ArgKind::Flag => "flag".to_owned(),
        ArgKind::Text => "text".to_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Clean,
    Problems,
}

struct Report {
    text: String,
    outcome: Outcome,
}

fn check(discovery: &Discovery) -> Report {
    let mut lines = Vec::new();
    let mut problem_count = 0;
    for problem in &discovery.problems {
        lines.push(problem.to_string());
        problem_count += 1;
    }
    let mut pattern_warnings = Vec::new();
    for script in &discovery.scripts {
        match load_header(script) {
            Ok(header) => pattern_warnings.extend(word_pattern_warnings(script, &header)),
            Err(error) => {
                lines.push(error.to_string());
                problem_count += 1;
            }
        }
    }
    for conflict in &discovery.conflicts {
        lines.push(format!(
            "conflict: {}: {}",
            conflict.name,
            joined_paths(&conflict.paths)
        ));
        problem_count += 1;
    }
    lines.append(&mut pattern_warnings);
    for unknown in &discovery.unknown {
        lines.push(format!(
            "warning: not a script (unknown extension): {}",
            unknown.path.display()
        ));
    }
    let outcome = if problem_count == 0 {
        let count = discovery.scripts.len();
        lines.push(format!("{count} {} OK", plural(count, "script", "scripts")));
        Outcome::Clean
    } else {
        lines.push(format!(
            "{problem_count} {}",
            plural(problem_count, "problem", "problems")
        ));
        Outcome::Problems
    };
    let mut text = lines.join("\n");
    text.push('\n');
    Report { text, outcome }
}

/// Patterns that only list words hide them from usage lines, unlike `choices` or a flag.
fn word_pattern_warnings(script: &Script, header: &Header) -> Vec<String> {
    let path = script.path.display();
    header
        .args
        .iter()
        .filter_map(|(name, spec)| {
            let ArgKind::Pattern { source, .. } = &spec.kind else {
                return None;
            };
            let words = header::listed_words(source)?;
            Some(match (words.as_slice(), spec.presence) {
                ([word], Presence::Optional) => format!(
                    "warning: {path}: arg `{name}`: pattern only accepts `{word}`, use `type: flag`"
                ),
                _ => format!(
                    "warning: {path}: arg `{name}`: pattern only lists words, use `choices: [{}]` to show them in the usage line",
                    words.join(", ")
                ),
            })
        })
        .collect()
}

fn plural<'word>(count: usize, one: &'word str, many: &'word str) -> &'word str {
    if count == 1 { one } else { many }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_command(argv: &[&str]) -> RunInvocation {
        let cli = Cli::try_parse_from(argv).unwrap();
        let Action::Run(run_invocation) = cli.action else {
            panic!("expected run");
        };
        run_invocation
    }

    fn run_invocation(argv: &[&str]) -> Invocation {
        run_command(argv).invocation
    }

    fn run_args(argv: &[&str]) -> (String, Vec<String>) {
        let invocation = run_invocation(argv);
        (invocation.name().to_owned(), invocation.args().to_vec())
    }

    #[test]
    fn trim_options_come_before_the_name() {
        let invocation = run_invocation(&["canif", "run", "--tail", "80", "--head=3", "x", "a"]);
        assert_eq!(invocation.head, NonZeroUsize::new(3));
        assert_eq!(invocation.tail, NonZeroUsize::new(80));
        assert_eq!(invocation.name(), "x");
        assert_eq!(invocation.args(), ["a"]);

        let invocation = run_invocation(&["canif", "run", "x", "--head", "3"]);
        assert_eq!(invocation.head, None);
        assert_eq!(invocation.args(), ["--head", "3"]);

        assert!(Cli::try_parse_from(["canif", "run", "--head", "3"]).is_err());

        for bad in ["0", "-1", "abc"] {
            assert!(Cli::try_parse_from(["canif", "run", "--head", bad, "x"]).is_err());
        }
        let cli = Cli::try_parse_from(["canif", "auto", "--tail", "2", "x"]).unwrap();
        let Action::Auto(invocation) = cli.action else {
            panic!("expected auto");
        };
        assert_eq!(invocation.tail, NonZeroUsize::new(2));
    }

    #[test]
    fn raw_is_run_only_and_excludes_trimming() {
        let run_invocation = run_command(&["canif", "run", "--raw", "x", "--raw"]);
        assert_eq!(run_invocation.streams(), Streams::Raw);
        assert_eq!(run_invocation.invocation.args(), ["--raw"]);
        assert_eq!(
            run_command(&["canif", "run", "x"]).streams(),
            Streams::Relayed
        );

        for trim in ["--head", "--tail"] {
            assert!(Cli::try_parse_from(["canif", "run", "--raw", trim, "3", "x"]).is_err());
        }
        let cli = Cli::try_parse_from(["canif", "auto", "--raw", "x"]).unwrap();
        let Action::Auto(invocation) = cli.action else {
            panic!("expected auto");
        };
        assert_eq!(invocation.name(), "--raw");
    }

    #[test]
    fn run_passes_hyphen_args_verbatim() {
        let (name, args) = run_args(&["canif", "run", "x", "--filter", "foo", "--release"]);
        assert_eq!(name, "x");
        assert_eq!(args, ["--filter", "foo", "--release"]);
    }

    #[test]
    fn run_passes_help_and_double_dash_to_the_script() {
        let (_, args) = run_args(&["canif", "run", "x", "-5", "--help", "--", "-h"]);
        assert_eq!(args, ["-5", "--help", "--", "-h"]);
        let (_, args) = run_args(&["canif", "run", "x", "--help"]);
        assert_eq!(args, ["--help"]);
        let (_, args) = run_args(&["canif", "run", "x", "-h"]);
        assert_eq!(args, ["-h"]);
    }

    #[test]
    fn guide_example_parses() {
        let example = GUIDE
            .split("```")
            .nth(1)
            .expect("guide has a fenced example");
        let header = header::parse(example.trim_start()).unwrap();
        assert_eq!(
            usage::line("cargo/test", &header),
            "cargo/test <crate:core|cli> [--filter <filter>] [--jobs <jobs:1..=16>=4] [--release]"
        );
    }

    #[test]
    fn auto_parses_like_run() {
        let cli = Cli::try_parse_from(["canif", "auto", "x", "--help"]).unwrap();
        let Action::Auto(invocation) = cli.action else {
            panic!("expected auto");
        };
        assert_eq!(invocation.name(), "x");
        assert_eq!(invocation.args(), ["--help"]);
    }

    #[test]
    fn run_without_args() {
        let (name, args) = run_args(&["canif", "run", "x"]);
        assert_eq!(name, "x");
        assert!(args.is_empty());
    }
}
