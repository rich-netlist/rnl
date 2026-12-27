//! The commands and options of `rnl` that solve, or show what a solver reads: `problem`, `solve`
//! and `preview`, their part of the usage, and the options only they take. `--level`, `-o` and
//! `--encoding` are shared with other commands and stay with them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use rnl_runtime::diag::codes;
use rnl_runtime::Options;
use rnl_solve::solve::{SolveOptions, Target, WallClock};
use rnl_solver::SolverOptions;

use crate::{map_input_err, needs, Args, OpenedInput, Said};

struct ProgressClock<'a> {
    inner: &'a dyn rnl_solver::Clock,
    enabled: bool,
}

impl rnl_solver::Clock for ProgressClock<'_> {
    fn check_every(&self) -> u64 {
        self.inner.check_every()
    }
    fn advances(&self) -> bool {
        self.inner.advances()
    }
    fn elapsed(&self) -> f64 {
        self.inner.elapsed()
    }
    fn profiler(&self) -> Option<rnl_solver::profile::ProfileHandle> {
        self.inner.profiler()
    }
    fn progress(&self, p: rnl_solver::BudgetProgress) {
        // the text lines tell of the work only, as they always have
        if self.enabled && matches!(p.kind, rnl_solver::ProgressKind::Work | rnl_solver::ProgressKind::Complete) {
            eprintln!("solver: {}: {} work units", p.stage, p.work);
        }
    }
}

/// The usage of the solver's commands, after the other commands' options and before the saving
/// options.
macro_rules! usage {
    () => {
        "problem options (the levels are read without their type=\"generated\" records):
  --level TITLE       only the level with this title: a subcircuit name, or the file name
  --solver-options S  key=value;... over the solver's defaults, as for solve: the options the hash covers
  --previous          give each level what its type=\"generated\" record decided, as hints
  --solver-input      emit the lossless input protocol for the independent rnl-solver program
  --solver-config S   RNL named parameters; repeated options merge by key, the last value wins
  --solver-opt K=V    one solver setting (repeatable; bare string values are quoted automatically
                      to avoid shell-quoting issues, e.g. --solver-opt limit=time)
solve options (the levels are read without their type=\"generated\" records; -o or --in-place is needed):
  -o DIR              write the files solved under DIR, named as they are relative to FILE's directory,
                      with a copy of the other files they read from there, such as includes
  --with-comments     with -o DIR, also copy confirmed sibling *.comment.rnl files into DIR
                      (preserving their bytes and thread status)
  --in-place          write them over the files read instead
  --solver-config S   0.4 settings, for example limit=\"time\",seconds=10 or limit=\"work\",work=100000
                      overrides file/package settings by key; run limits are tool-only
  --solver-opt K=V    one 0.4 setting (repeatable; bare string values are quoted automatically,
                      for example --solver-opt limit=time --solver-opt seconds=10)
  --check             only check the solver's settings, level by level: the layout, then the settings
                      that layout uses, each with where it comes from: the defaults, a package, the
                      file's header, the level, the command line (14.10); a setting given that the
                      layout ignores is a warning; nothing is solved or written, and FILE may be left out to check the command
                      line's settings alone; with --json, as JSON; exits with 1 on an error
  --progress          report 0.4 stages and consumed work on standard error
  --progress=json     report the solve on standard error as events, one JSON object per line
                      (docs/solver-progress.md; solve and preview take it)
  --timeall S         the seconds that all levels of a time limit share, the whole file's time:
                      each has at most what is left of them, shared evenly among the levels still
                      to solve, and only its seed once they are spent; a level of a limit of work
                      or of its seed is solved as its limit says (solve and preview take it)
  --junction-work N   the work that the trials of the dots of each level may take, as the report of
                      a level gives it to replay them; otherwise a quarter of the level's limit, of
                      work or of time, and for a level of no limit every trial, within a quarter
                      of its safety limit (solve and preview take it)
  --respace           write each level with its objects where the record of the solver last put
                      them, the wires routed again and the gaps widened to the spacing given with
                      --solver-config, nothing searched; a level without a record that fits the
                      netlist as it is now is left as it is, with the reason
                      (docs/solver-respace.md; solve and preview take it)
  --external-solver P run executable P with the solver input/result JSON protocol
  --external-arg ARG  append one literal argument to P (repeatable; no shell)
  --external-timeout S  stop P after S seconds per level (120 by default)
  --level TITLE       only the level with this title
  --file F            with --level, the file F of the document that the level is written in: only
                      that file is read for the level, in the context of FILE, as a viewer that reads
                      the file shown alone reads it; what is written is the same, and the preview is
                      the Document of that file (solve and preview take it)
  --solver-options S  key=value;... over the solver's defaults, for tolerance, grid, objectives,
                      budget and time_limit, as rnl-solver's canonical text writes them; the hash
                      covers them. time_limit is the seconds the resolution of a level may spend on
                      checking (8.5), 5 by default, or none for no limit: a fact whose check does not
                      finish within it is discarded with a warning, and the result may then differ
                      from one run to the next; when the conflict groups of a fact are not all found
                      within it, its hint says that the list is not complete
  --profile OUT.json  checkpoint solver timings and counters (solve only; may affect a wall-clock deadline)
  --report            print what became of every fact, not only of the facts discarded, and the hints
                      of the facts of priority low and of the statements only they lose (8.5), whose
                      minimal conflict groups the solver then seeks all, not only the first
  a fact that has no solution on its own contradicts itself and fails (8.5): solve prints an error line
  for it, and solves the level and writes it back without it
  so does an absolute coordinate that would put the drawing past this implementation's limit of
  1,000,000 units from 0 (1.6)
  solve exits with 1 when an error was reported, once the files are written: one of the netlist as a
  solver reads it, whose number it gives on the standard error as rnl check --no-generated counts
  them, or one of the solver
"
    };
}
pub(crate) use usage;

/// The options only the solver's commands take.
#[derive(Default)]
pub(crate) struct SolverArgs {
    pub external: Option<PathBuf>,
    pub external_args: Vec<String>,
    pub external_timeout: Option<f64>,
    /// `solve --timeall`, `preview --timeall`: the whole file's time, in seconds.
    pub timeall: Option<f64>,
    /// `solve --junction-work`, `preview --junction-work`: the work of the trials of the dots of
    /// each level.
    pub junction_work: Option<u64>,
    pub solver_input: bool,
    pub progress: bool,
    pub progress_json: bool,
    /// `solve --check`: check the settings only.
    pub check: bool,
    /// `solve --respace`, `preview --respace`: each level as its record has it, spaced again.
    pub respace: bool,
    pub configs: Vec<(bool, String)>,
    /// As given; `problem` and `solve` each have their own default.
    pub in_place: bool,
    /// `solve --with-comments`: copy confirmed sibling `.comment.rnl` files alongside `-o DIR`.
    pub with_comments: bool,
    pub report: bool,
    pub profile: Option<PathBuf>,
    pub previous: bool,
}

impl SolverArgs {
    /// Take `option`, with its value from `rest` when it has one: true when it is one of these.
    pub fn take(&mut self, option: &str, rest: &mut impl Iterator<Item = String>) -> Result<bool, Said> {
        match option {
            "--external-solver" => {
                self.external =
                    Some(PathBuf::from(rest.next().ok_or_else(|| needs("--external-solver needs a path"))?));
            }
            "--external-arg" => {
                self.external_args.push(rest.next().ok_or_else(|| needs("--external-arg needs an argument"))?);
            }
            "--external-timeout" => {
                let value = rest.next().ok_or_else(|| needs("--external-timeout needs seconds"))?;
                let seconds: f64 =
                    value.parse().map_err(|_| needs("--external-timeout needs positive finite seconds"))?;
                if !seconds.is_finite() || seconds <= 0. || std::time::Duration::try_from_secs_f64(seconds).is_err() {
                    return Err(needs("--external-timeout needs positive finite seconds"));
                }
                self.external_timeout = Some(seconds);
            }
            "--timeall" => {
                let value = rest.next().ok_or_else(|| needs("--timeall needs seconds"))?;
                self.timeall = Some(
                    value
                        .parse::<f64>()
                        .ok()
                        .filter(|s| s.is_finite() && *s > 0.)
                        .ok_or_else(|| needs("--timeall needs positive finite seconds, such as 60"))?,
                );
            }
            "--junction-work" => {
                let value = rest.next().ok_or_else(|| needs("--junction-work needs a work"))?;
                self.junction_work =
                    Some(value.parse::<u64>().ok().ok_or_else(|| {
                        needs("--junction-work needs a whole number of work units, such as 50000000")
                    })?);
            }
            "--progress" => self.progress = true,
            "--progress=json" => self.progress_json = true,
            "--check" => self.check = true,
            "--respace" => self.respace = true,
            "--solver-config" => {
                self.configs.push((false, rest.next().ok_or_else(|| needs("--solver-config needs a text"))?))
            }
            "--solver-opt" => {
                let raw = rest.next().ok_or_else(|| needs("--solver-opt needs KEY=VALUE, such as limit=time"))?;
                self.configs.push((false, format_solver_opt(&raw)?));
            }
            "--with-comments" => self.with_comments = true,
            "--previous" => self.previous = true,
            "--solver-input" => self.solver_input = true,
            "--solver-options" => {
                self.configs.push((true, rest.next().ok_or_else(|| needs("--solver-options needs a text"))?))
            }
            "--in-place" => self.in_place = true,
            "--report" => self.report = true,
            "--profile" => {
                self.profile = Some(PathBuf::from(rest.next().ok_or_else(|| needs("--profile needs a JSON path"))?))
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Refuse what `command` does not take.
    pub fn check(&self, command: &str) -> Result<(), Said> {
        if self.external.is_none() && (!self.external_args.is_empty() || self.external_timeout.is_some()) {
            return Err(needs("--external-arg and --external-timeout require --external-solver"));
        }
        if self.external.is_some() && self.profile.is_some() {
            return Err(needs("--profile observes the embedded solver; it cannot be combined with --external-solver"));
        }
        if self.solver_input && self.previous {
            return Err("--previous is available only in the readable problem format; omit --solver-input".into());
        }
        if self.check {
            let writes = [
                (self.in_place, "--in-place"),
                (self.with_comments, "--with-comments"),
                (self.progress || self.progress_json, "--progress"),
                (self.external.is_some(), "--external-solver"),
                (self.profile.is_some(), "--profile"),
                (self.report, "--report"),
                (self.respace, "--respace"),
                (self.timeall.is_some(), "--timeall"),
                (self.junction_work.is_some(), "--junction-work"),
            ];
            if let Some((_, option)) = writes.iter().find(|(given, _)| *given) {
                let text = format!("solve --check solves and writes nothing, so it takes no {option}");
                return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
            }
        }
        if self.respace && self.external.is_some() {
            let text = "--respace spaces the record of the embedded solver, so it takes no --external-solver";
            return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
        }
        if self.respace && self.timeall.is_some() {
            let text = "--respace searches nothing, so it takes no --timeall";
            return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, text));
        }
        if self.profile.is_some() && command != "solve" {
            return Err(Said::new(codes::CLI_OPTION_WRONG_COMMAND, "--profile is an option of solve"));
        }
        Ok(())
    }
}

/// `rnl problem`: what a solver reads of each level, with its hash, as JSON.
/// Options the solver does not take.
fn solver_options(e: String) -> Said {
    Said::new(codes::CLI_SOLVER_OPTIONS_INVALID, format!("--solver-options: {e}"))
}

/// Convert a single `--solver-opt KEY=VALUE` argument into a `--solver-config` fragment.
/// Valid single-setting RNL literals (numbers, booleans, quoted strings, flat arrays) pass through;
/// bare values (such as `time` or `$DOT`) are quoted as RNL strings.
fn format_solver_opt(pair: &str) -> Result<String, Said> {
    let (raw_key, raw_val) =
        pair.split_once('=').ok_or_else(|| needs("--solver-opt needs KEY=VALUE, such as limit=time"))?;
    let key = raw_key.trim();
    if key.is_empty() {
        return Err(needs("--solver-opt needs a non-empty KEY before '='"));
    }
    let key_is_ident = key.as_bytes()[0].is_ascii_alphabetic() || key.as_bytes()[0] == b'_';
    let formatted_key = if key_is_ident && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        key.to_string()
    } else {
        format!("\"{}\"", key.replace('"', "\"\""))
    };
    let val = raw_val.trim();
    let candidate = format!("{formatted_key}={val}");
    if let Ok(parsed) = rnl_runtime::solver_settings::parse_overrides(&candidate) {
        if parsed.len() == 1 {
            return Ok(candidate);
        }
        return Err(needs("--solver-opt takes one KEY=VALUE per flag; repeat --solver-opt or use --solver-config"));
    }
    // Preserve malformed array or quoted literals so the solver-config parser reports them.
    if val.starts_with('[') || val.starts_with('"') {
        return Ok(candidate);
    }
    let shown = rnl_runtime::interp::obj::Lit::Str(rnl_runtime::interp::obj::WStr::new(val, None)).show();
    Ok(format!("{formatted_key}={shown}"))
}

fn configured(args: &Args) -> Result<SolverOptions, Said> {
    let mut options = SolverOptions::default();
    let mut merged = BTreeMap::new();
    for (legacy, text) in &args.solver.configs {
        let settings = if *legacy && !rnl_solve::solve::named_syntax(text) {
            // Keep the old syntax checks and option fields, but isolate them from partial named settings.
            options = options.with_legacy_config(text).map_err(solver_options)?;
            std::mem::take(&mut options.settings.overrides)
        } else {
            rnl_runtime::solver_settings::parse_overrides(text).map_err(|e| solver_options(e.message))?
        };
        merged.extend(settings.into_iter().map(|s| (s.key.clone(), s)));
        options.settings.legacy_alias |= *legacy;
    }
    // Validate the merged overrides without adding any more settings. A limit and its count may
    // come from different flags, in either order.
    options.settings.overrides = merged.into_values().collect();
    options.with_config("").map_err(solver_options)
}

pub(crate) fn problem(args: &Args, input: &OpenedInput<'_>) -> Result<ExitCode, Said> {
    // the options as the solver's canonical text writes them, so that the hash is the one
    // `rnl solve` writes with the same options
    let solver = configured(args)?;
    let options = Options {
        solver_config: solver
            .settings
            .overrides
            .iter()
            .filter(|s| !rnl_solver::is_run_setting(&s.key))
            .cloned()
            .collect(),
        std: input.std,
        include_std: input.include_std,
        std_version: args.std_version.clone(),
        bindings: input.bindings.clone(),
        leaves: input.leaves.clone(),
        ..Options::solver()
    };
    let (file, dialect) = (input.entry.as_str(), input.dialect.as_deref());
    let (r, previous) = if args.solver.previous {
        map_input_err(rnl_view::read_previous_with(file, dialect, &input.formats, input.provider(), &options), input)?
    } else {
        (
            map_input_err(rnl_view::interpret_with(file, dialect, &input.formats, input.provider(), &options), input)?,
            Vec::new(),
        )
    };
    if args.solver.solver_input {
        let diagnostics = r.diagnostics();
        for diagnostic in &diagnostics {
            eprintln!("{}", r.sink.render(diagnostic));
        }
        if diagnostics.iter().any(|d| d.severity == rnl_runtime::diag::Severity::Error) {
            return Ok(ExitCode::from(1));
        }
        let levels: Vec<_> = r
            .problems
            .iter()
            .filter(|p| args.level.as_ref().is_none_or(|t| *t == p.title))
            .map(|p| rnl_solver_io::LevelInput { problem: p.clone(), options: solver.clone() })
            .collect();
        if levels.is_empty() {
            if let Some(title) = &args.level {
                return Err(Said::new(codes::SOLVE_NO_LEVEL_TITLED, format!("no drawing level is titled {title}")));
            }
        }
        let input = rnl_solver_io::encode_input(&rnl_solver_io::InputDocument { levels })
            .map_err(|e| Said::from(format!("cannot export solver input: {e}")))?;
        println!("{}", serde_json::to_string_pretty(&input).unwrap());
        return Ok(ExitCode::SUCCESS);
    }
    let levels: Vec<_> = r
        .problems
        .iter()
        .enumerate()
        .filter(|(_, p)| args.level.as_ref().is_none_or(|t| *t == p.title))
        .map(|(k, p)| {
            let mut level = rnl_solve::problem::level(p, &solver.for_problem(p).0.canonical());
            if args.solver.previous {
                let hints = rnl_solve::problem::previous(previous.get(k).and_then(Option::as_ref));
                level.as_object_mut().unwrap().insert("previous".into(), hints);
            }
            level
        })
        .collect();
    if levels.is_empty() {
        if let Some(t) = &args.level {
            return Err(Said::new(codes::SOLVE_NO_LEVEL_TITLED, format!("no drawing level is titled {t}")));
        }
    }
    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "levels": levels })).unwrap());
    Ok(ExitCode::SUCCESS)
}

/// `--file` of `solve` and `preview`: the name in the document of the file that the level is
/// written in. In a request, the file is named as the document names it, and taken as it is.
fn level_file(args: &Args, input: &OpenedInput<'_>) -> Result<Option<String>, Said> {
    match &args.only_file {
        Some(given) if !args.request => Ok(Some(map_input_err(
            rnl_cli::dump::file_in(
                Path::new(&input.entry),
                input.dialect.as_deref(),
                &input.formats,
                input.provider(),
                &crate::options_in(args, input),
                given,
            ),
            input,
        )?)),
        given => Ok(given.clone()),
    }
}

/// `rnl preview`: as `rnl solve` solves, and nothing written: the Document of the files as solved
/// and the report, which the desktop viewer shows (decision 0010), and the texts the solve would write
/// by their paths (`files`), which a viewer draws the preview again from. With `--request`, FILE is a
/// solve request and the files are its own, read as every viewer reads them, none from disk; `files`
/// names them by the request's paths.
pub(crate) fn preflight_failure(args: &Args, started: std::time::Instant, said: &Said) {
    if args.solver.progress_json {
        use rnl_solve::progress::Event;
        for event in [
            Event::Error { message: said.to_string() },
            Event::Done { seconds: started.elapsed().as_secs_f64(), exit: Some(2), written: None },
        ] {
            eprintln!("{}", event.line());
        }
    }
}

pub(crate) fn preview(args: &Args, input: &OpenedInput<'_>) -> Result<ExitCode, Said> {
    let started = std::time::Instant::now();
    let preflight = |said: &Said| preflight_failure(args, started, said);
    let solver = configured(args).inspect_err(preflight)?;
    let provider = input.provider();
    let file = match &input.request_file {
        Some(file) => Some(file.clone()),
        None => level_file(args, input).inspect_err(preflight)?,
    };
    let options = SolveOptions {
        dialect: input.dialect.clone(),
        formats: input.formats.clone(),
        std: input.std,
        include_std: input.include_std,
        level: args.level.clone(),
        file,
        solver,
        total_seconds: args.solver.timeall,
        junction_work: args.solver.junction_work,
        bindings: input.bindings.clone(),
        leaves: input.leaves.clone(),
        whole_readings: false,
        check_whole: false,
    };
    let entry = if args.request || input.is_manifest() { input.entry.clone() } else { rnl_files::path_str(&args.file) };
    let asked = &input.asked;
    if !args.solver.progress_json {
        let shown = if args.solver.respace {
            map_input_err(rnl_solve::preview::respace(&entry, provider, &options, &WallClock::new(), &|_| true), input)?
        } else {
            map_input_err(rnl_solve::preview::preview(&entry, provider, &options, &WallClock::new(), &|_| true), input)?
        };
        let out = serde_json::json!({ "document": shown.shown(), "report": shown.report, "files": shown.copy.written_by(asked) });
        println!("{}", serde_json::to_string_pretty(&out).unwrap());
        return Ok(ExitCode::SUCCESS);
    }
    // with --progress=json, as for solve, the events go on the standard error and the run ends with `done`,
    // after `error` when it fails
    let emit = |e: rnl_solve::progress::Event| eprintln!("{}", e.line());
    let done = |exit| rnl_solve::progress::Event::Done {
        seconds: started.elapsed().as_secs_f64(),
        exit: Some(exit),
        written: None,
    };
    let events = |e: &rnl_solve::progress::Event| {
        eprintln!("{}", e.line());
        true
    };
    let shown = if args.solver.respace {
        rnl_solve::preview::respace(&entry, provider, &options, &WallClock::new(), &events)
    } else {
        rnl_solve::preview::preview_progress(&entry, provider, &options, &WallClock::new(), &events)
    };
    match map_input_err(shown, input) {
        Ok(shown) => {
            let out = serde_json::json!({ "document": shown.shown(), "report": shown.report, "files": shown.copy.written_by(asked) });
            println!("{}", serde_json::to_string_pretty(&out).unwrap());
            emit(done(0));
            Ok(ExitCode::SUCCESS)
        }
        Err(said) => {
            emit(rnl_solve::progress::Event::Error { message: said.to_string() });
            emit(done(2));
            Err(said)
        }
    }
}

/// `rnl solve`: solve, print what became of each level, write the files (plan 5.10). Exits with 1
/// when any error was reported, once the files are written: an error of the netlist as a solver
/// reads it, counted as `rnl check --no-generated` counts them (7.6), or an error of the solver, a
/// fact that contradicts itself (the draft 0.3, 8.5; 7.6); with 2 when a file cannot be read or
/// written.
/// `rnl solve --check`: the solver's settings of each level of FILE, or of the command line alone,
/// with where each comes from; nothing solved or written. Exits with 1 when a level has an error.
fn check(args: &Args, input: &OpenedInput<'_>) -> Result<ExitCode, Said> {
    use rnl_solve::solve::ToolSettings;
    let tool: Vec<_> = args
        .solver
        .configs
        .iter()
        .map(|(old, text)| if *old { ToolSettings::Options(text.clone()) } else { ToolSettings::Config(text.clone()) })
        .collect();
    let options = SolveOptions {
        dialect: input.dialect.clone(),
        formats: input.formats.clone(),
        std: input.std,
        include_std: input.include_std,
        level: args.level.clone(),
        file: level_file(args, input)?,
        bindings: input.bindings.clone(),
        leaves: input.leaves.clone(),
        ..SolveOptions::default()
    };
    let entry_path = (!input.entry.is_empty()).then(|| PathBuf::from(&input.entry));
    let checked =
        rnl_solve::solve::check_settings(entry_path.as_deref(), input.provider(), &options, &tool).map_err(|e| {
            if let Some(fatal) = input.fatal_error() {
                return fatal;
            }
            if e.starts_with("no drawing level is titled") {
                Said::new(codes::SOLVE_NO_LEVEL_TITLED, e)
            } else {
                Said::from(e)
            }
        })?;
    if let Some(fatal) = input.fatal_error() {
        return Err(fatal);
    }
    if args.json {
        println!("{}", serde_json::to_string_pretty(&checked).unwrap());
    } else {
        for line in rnl_solve::solve::check_lines(&checked) {
            println!("{line}");
        }
    }
    Ok(if checked.ok { ExitCode::SUCCESS } else { ExitCode::from(1) })
}

pub(crate) fn solve(args: &Args, input: &OpenedInput<'_>) -> Result<ExitCode, Said> {
    if args.solver.check {
        let started = std::time::Instant::now();
        return check(args, input).inspect_err(|said| preflight_failure(args, started, said));
    }
    if !args.solver.progress_json {
        return solve_with(args, input).map(|(code, _, _)| code);
    }
    // with --progress=json, every run ends with `done`, after `error` when it fails
    let started = std::time::Instant::now();
    let emit = |e: rnl_solve::progress::Event| eprintln!("{}", e.line());
    let done = |exit, written| rnl_solve::progress::Event::Done {
        seconds: started.elapsed().as_secs_f64(),
        exit: Some(exit),
        written,
    };
    match solve_with(args, input) {
        Ok((code, exit, written)) => {
            emit(done(exit, Some(written)));
            Ok(code)
        }
        Err(said) => {
            emit(rnl_solve::progress::Event::Error { message: said.to_string() });
            emit(done(2, None));
            Err(said)
        }
    }
}

/// [`solve`]: the exit code, as a number too, and how many files were written.
fn solve_with(args: &Args, input: &OpenedInput<'_>) -> Result<(ExitCode, u8, usize), Said> {
    let target = match (&args.out, args.solver.in_place) {
        (Some(_), true) => {
            let text = "solve writes under -o DIR or --in-place, not both";
            return Err(Said::new(codes::CLI_SOLVE_TARGET_BOTH, text));
        }
        (Some(dir), false) => Target::Dir(dir.clone()),
        (None, true) => Target::InPlace,
        (None, false) => {
            let text = "solve needs -o DIR, to write the files solved under DIR, or --in-place, to write them over the files read";
            return Err(Said::new(codes::CLI_SOLVE_TARGET_MISSING, text));
        }
    };
    if matches!(target, Target::InPlace) {
        if let Some(mp) = input.manifest_provider() {
            mp.check_in_place_entry(&input.entry)?;
        }
    }
    let solver = configured(args)?;
    // the groups of the facts of priority low are sought only for their hints (8.5, 7.6)
    let solver = SolverOptions { hints_for_low: args.solver.report, ..solver };
    let provider = input.provider();
    let options = SolveOptions {
        dialect: input.dialect.clone(),
        formats: input.formats.clone(),
        std: input.std,
        include_std: input.include_std,
        level: args.level.clone(),
        file: level_file(args, input)?,
        solver,
        total_seconds: args.solver.timeall,
        junction_work: args.solver.junction_work,
        bindings: input.bindings.clone(),
        leaves: input.leaves.clone(),
        whole_readings: false,
        check_whole: false,
    };
    let entry_path = PathBuf::from(&input.entry);
    let profile_input_path = input
        .manifest_provider()
        .and_then(|mp| mp.physical_local_path(&input.entry))
        .unwrap_or_else(|| entry_path.clone());
    let profile_clock = args
        .solver
        .profile
        .as_ref()
        .map(|path| {
            if std::fs::canonicalize(path)
                .ok()
                .zip(std::fs::canonicalize(&profile_input_path).ok())
                .is_some_and(|(a, b)| a == b)
            {
                return Err(Said::new(codes::CLI_PROFILE_SAME_AS_INPUT, "--profile must differ from the input file"));
            }
            rnl_solve::profile::ProfileClock::new(path).map_err(Said::from)
        })
        .transpose()?;
    let wall_clock = WallClock::new();
    let clock: &dyn rnl_solver::Clock = profile_clock.as_ref().map_or(&wall_clock as &dyn rnl_solver::Clock, |c| c);
    let observed = ProgressClock { inner: clock, enabled: args.solver.progress && !args.solver.progress_json };
    let events = |e: &rnl_solve::progress::Event| {
        eprintln!("{}", e.line());
        true
    };
    let result = if args.solver.respace {
        // the events are written only with --progress=json; the solve goes on either way
        rnl_solve::respace::respace_progress(&entry_path, provider, &options, &observed, &|e| {
            !args.solver.progress_json || events(e)
        })
    } else if args.solver.progress_json {
        let external = args.solver.external.as_ref();
        rnl_solve::progress::solve_progress_using(
            &entry_path,
            provider,
            &options,
            &observed,
            &events,
            &|problem, options, clock| match external {
                Some(program) => rnl_solve::external_solver::solve(
                    program,
                    &args.solver.external_args,
                    args.solver.external_timeout.unwrap_or(120.),
                    problem,
                    options,
                ),
                None => Ok(rnl_solve::solve::BackendResult {
                    solved: rnl_solver::solve_with_clock(problem, options, clock),
                    author: rnl_solver::AUTHOR.to_string(),
                    report_available: true,
                }),
            },
        )
    } else if let Some(program) = &args.solver.external {
        rnl_solve::solve::solve_using(&entry_path, provider, &options, &|_| true, &|problem, options| {
            rnl_solve::external_solver::solve(
                program,
                &args.solver.external_args,
                args.solver.external_timeout.unwrap_or(120.),
                problem,
                options,
            )
        })
    } else {
        rnl_solve::solve::solve_with_clock(&entry_path, provider, &options, &observed)
    };
    if let Some(clock) = &profile_clock {
        clock.finish(result.is_ok())?;
    }
    let run = map_input_err(result, input)?;
    // nothing is written when a file has no place to go
    let plan = input.manifest_provider().map(|mp| mp.plan(&run, &target, args.solver.with_comments)).transpose()?;
    let output_paths = match &plan {
        Some(plan) => plan.destinations(),
        None => rnl_solve::solve::all_destinations(&run, &target)?,
    };
    if let Some(profile) = &args.solver.profile {
        let profile = std::fs::canonicalize(profile)
            .map_err(|e| Said::new(codes::CLI_PROFILE_PATH_UNRESOLVED, format!("cannot resolve profile path: {e}")))?;
        if output_paths.iter().any(|p| std::fs::canonicalize(p).is_ok_and(|p| p == profile)) {
            return Err(Said::new(
                codes::CLI_PROFILE_CONFLICTS_OUTPUT,
                "--profile conflicts with a solved output path",
            ));
        }
    }
    if args.solver.external.is_none() && run.levels.iter().all(|l| l.solved.report.budget.is_none()) {
        println!("solver options: {}", options.solver.canonical());
    }
    if run.levels.is_empty() && run.not_solved.is_empty() {
        println!("hint: {}: {} has no drawing level to solve", codes::CLI_SOLVE_NO_LEVEL, run.entry);
    }
    for line in rnl_solve::solve::lines(&run, args.solver.report) {
        println!("{line}");
    }
    let mut writing = match input.manifest_provider() {
        Some(mp) => mp.write_solve(&run, plan.expect("manifest plan"), args.encoding)?,
        None => rnl_solve::solve::write_with_encoding(&run, &target, args.encoding),
    };
    if input.manifest_provider().is_none()
        && args.solver.with_comments
        && writing.error.is_none()
        && !run.files.is_empty()
    {
        if let Target::Dir(dir) = &target {
            match copy_sibling_comments(&run, dir, &writing.written, &writing.copied) {
                Ok(extra) => writing.copied.extend(extra),
                Err(e) => writing.error = Some(e),
            }
        }
    }
    for path in &writing.written {
        println!("wrote {}", rnl_files::path_str(path));
    }
    for path in &writing.copied {
        println!("copied {}", rnl_files::path_str(path));
    }
    if let Target::Dir(dir) = &target {
        for path in &writing.outside {
            eprintln!(
                "warning: {}: {} reads {path}, which is outside its directory and is not copied under {}",
                codes::CLI_SOLVE_OUTSIDE_NOT_COPIED,
                run.entry,
                rnl_files::path_str(dir)
            );
        }
    }
    if run.errors > 0 {
        eprintln!(
            "error: {}: {} errors in {} as a solver reads it; run `rnl check --no-generated` to see them",
            codes::CLI_SOLVE_NETLIST_ERRORS,
            run.errors,
            run.entry
        );
    }
    // an error of the netlist, or a fact that contradicts itself (8.5, 7.6): the levels are written
    // all the same
    let written = writing.written.len();
    match writing.error {
        Some(e) => Err(e.into()),
        None if run.errors + rnl_solve::solve::errors(&run) > 0 => Ok((ExitCode::from(1), 1, written)),
        None => Ok((ExitCode::SUCCESS, 0, written)),
    }
}

/// Copy confirmed sibling `*.comment.rnl` files beside each solved/read netlist under the entry
/// directory into `dir`, preserving relative paths and raw bytes.
fn copy_sibling_comments(
    run: &rnl_solve::solve::SolveRun,
    dir: &std::path::Path,
    written: &[PathBuf],
    already_copied: &[PathBuf],
) -> Result<Vec<PathBuf>, String> {
    use std::collections::BTreeSet;
    use std::path::Path;

    const SUFFIX: &str = ".comment.rnl";
    const CASELESS: bool = cfg!(any(windows, target_os = "macos"));
    const MOST_NAMES: usize = 1000;
    let same_name = |a: &str, b: &str| if CASELESS { a.eq_ignore_ascii_case(b) } else { a == b };

    let entry_path = Path::new(&run.entry);
    let base_raw = entry_path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let Ok(base) = std::fs::canonicalize(base_raw) else { return Ok(Vec::new()) };

    let mut input_keys = BTreeSet::new();
    let mut sources = BTreeSet::new();
    for raw in std::iter::once(&run.entry).chain(run.files.iter().map(|f| &f.path)).chain(run.read.iter()) {
        if let Ok(canon) = std::fs::canonicalize(raw) {
            input_keys.insert(canon.clone());
            sources.insert(canon);
        }
    }
    let mut done_dests: BTreeSet<PathBuf> = written
        .iter()
        .chain(already_copied.iter())
        .map(|p| std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()))
        .collect();
    let mut copied = Vec::new();
    let mut seen_candidates = BTreeSet::new();

    for src in sources {
        let Ok(rel_src) = src.strip_prefix(&base) else { continue };
        let (Some(src_dir), Some(name)) = (src.parent(), src.file_name().and_then(|s| s.to_str())) else {
            continue;
        };
        if name.len() > SUFFIX.len() && name.to_ascii_lowercase().ends_with(SUFFIX) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(src_dir) else { continue };
        let mut names: BTreeSet<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| !n.starts_with('.') && n.len() > SUFFIX.len() && n.to_ascii_lowercase().ends_with(SUFFIX))
            .collect();
        while names.len() > MOST_NAMES {
            names.pop_last();
        }
        let default_comment = format!("{name}{SUFFIX}");
        let rel_dir = rel_src.parent().unwrap_or(Path::new(""));
        for cand_name in names {
            let matches = cand_name.get(..name.len()).is_some_and(|prefix| same_name(prefix, name))
                && cand_name[name.len()..].starts_with('.');
            if !matches {
                continue;
            }
            let cand_path = src_dir.join(&cand_name);
            let Ok(meta) = std::fs::metadata(&cand_path) else { continue };
            if !meta.is_file() {
                continue;
            }
            let Ok(cand_canon) = std::fs::canonicalize(&cand_path) else { continue };
            if input_keys.contains(&cand_canon) || seen_candidates.contains(&cand_canon) {
                continue;
            }
            if !same_name(&cand_name, &default_comment) && !comment_file_confirms(&cand_canon, &src) {
                continue;
            }
            seen_candidates.insert(cand_canon.clone());
            let dest = dir.join(rel_dir).join(&cand_name);
            let dest_canon = std::fs::canonicalize(&dest).ok();
            if dest_canon.as_ref() == Some(&cand_canon) {
                continue;
            }
            if dest_canon.as_ref().is_some_and(|d| input_keys.contains(d)) {
                return Err(format!(
                    "cannot copy {} to {}: destination is an input file",
                    rnl_files::path_str(&cand_path),
                    rnl_files::path_str(&dest)
                ));
            }
            if !done_dests.insert(dest_canon.unwrap_or_else(|| dest.clone())) {
                continue;
            }
            if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot make {}: {e}", parent.display()))?;
            }
            std::fs::copy(&cand_path, &dest).map_err(|e| {
                format!("cannot copy {} to {}: {e}", rnl_files::path_str(&cand_path), rnl_files::path_str(&dest))
            })?;
            copied.push(dest);
        }
    }
    Ok(copied)
}

/// Confirm that `candidate` includes `source` beside itself when parsed alone (matching the
/// viewers' companion `.comment.rnl` rule).
pub(crate) fn comment_file_confirms(candidate: &std::path::Path, source: &std::path::Path) -> bool {
    let (Some(dir), Some(name)) = (candidate.parent(), candidate.file_name().and_then(|n| n.to_str())) else {
        return false;
    };
    let Ok(bytes) = rnl_files::read_bounded(candidate) else { return false };
    let entry = format!("/w/{name}");
    let files = rnl_runtime::source::MemoryProvider::new().with(&entry, &rnl_files::codec::decode(&bytes));
    let Ok(outline) = rnl_view::outline(&entry, &files, &rnl_view::BuildOptions::default()) else { return false };
    outline
        .missing
        .iter()
        .filter_map(|p| p.strip_prefix("/w/"))
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        .any(|rest| std::fs::canonicalize(dir.join(rest)).ok().as_deref() == Some(source))
}
