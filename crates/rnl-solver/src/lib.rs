//! The solver of Rich Netlist (RNL) descriptions (standard 8.5, 11, 13.7, 14, chapter 17).
//!
//! [`solve`] takes the problem of one drawing level, the [`LevelProblem`] that the runtime builds
//! when it reads a document with `rnl_runtime::Options::solver()`, and gives a [`Solution`]: the
//! positions and orientations of the objects and the wires of the ROUTEs. The runtime writes it
//! back as the level's record of the solver:
//!
//! ```text
//! let solved = rnl_solver::solve(problem, &options);
//! let canonical = solved.report.canonical_options.clone().unwrap_or_else(|| options.canonical());
//! let hash = rnl_runtime::problem::sig2(problem, &canonical);
//! let written = rnl_runtime::solution::write_record(problem, &solved.solution, rnl_solver::AUTHOR, &hash);
//! ```
//!
//! [`SolveReport`] says what became of each fact: 8.5 first checks each fact on its own, and a fact
//! that has no solution on its own contradicts itself and fails, with an error (7.6); it takes the
//! others in the order of [`LevelProblem::facts`] and keeps each that fits with those kept before
//! it; a fact that does not is discarded, with every minimal group of facts kept before it that it
//! conflicts with, and each statement whose facts are in such a group is told which facts were
//! discarded because of it (the draft 0.3, 8.5).
//!
//! The work is in stages:
//!
//! - resolution of 8.5 with exact rationals and an incremental simplex (`rational`, `simplex`,
//!   `model`, `orient`, `resolve`);
//! - the structure of the level: devices, nets, current depth, groups, what is left to decide
//!   (`structure`, `group_tree`, `objectives`);
//! - the line layout (`lines`), which starts from the arrangement of the group tree (`tree`), each
//!   placing its drawings by a lexicographic LP (`coords`), routing them (`route`) and ranking
//!   them (`score`). The first note of the report says how the level was solved.
//!
//! The solver solves RNL 0.4 levels: a level of another version is refused with an error.
//!
//! [`resolve()`] resolves the facts of a level as 8.5 says, exactly, and gives a witness, a
//! placement that satisfies every fact kept. [`solve`] then analyses the structure of the level,
//! lays it out in the line layout, every fact kept holding exactly, routes its
//! ROUTEs around the symbols (13.7), with branch points and junctions (13.2), and takes the best
//! drawing by the layout's order. `rnl solve` (in `rnl-cli`) solves every level of a document and
//! writes the records back.
//!
//! The crate does no file I/O, reads no clock and takes no randomness, so it builds for
//! `wasm32-unknown-unknown`. The whole solve shares one budget of work, which a limit of time, of
//! work or of the seed bounds, the clock of a time limit being the caller's ([`solve_with_clock`];
//! [`solve`] gives one that never advances). A solve reports the work it took, and the same input,
//! options and work give the same result on every platform.

mod annotation;
mod beside;
mod bound;
mod budget;
mod config;
mod coords;
mod driver;
pub mod experimental;
mod fixed;
mod gauge;
mod group_tree;
mod holds;
mod lines;
mod model;
mod objectives;
mod options;
mod orient;
pub mod profile;
mod rational;
mod resolve;
mod route;
mod score;
mod search;
mod search_choices;
mod simplex;
mod skeleton;
mod structure;
mod table;
mod tree;
mod tree_hang;

use std::collections::{BTreeMap, BTreeSet};

use rnl_runtime::problem::FactKind;

pub use budget::{BudgetProgress, BudgetReport, ProgressKind, RunLimit, StopReason, WorkMeter};
pub use config::{is_run_setting, LinesWeights, SettingFrom, SettingProblem, Settings, SettingsCheck, VirtualWeight};
pub use holds::{fact_holds, holds_as_drawn, problem_fact_holds_as_drawn};
pub use lines::engine::{LayoutSkeleton, LineKind, SkeletonItem, SkeletonLine, SkeletonTable, SkeletonTree};
pub use options::{
    Budget, Layer, LinesOrder, Objectives, SolverOptions, TreeWork, DEFAULT_FINISH_RESERVE, DEFAULT_LAYERS,
    DEFAULT_LINES_ORDER, DEFAULT_TIME_LIMIT, LINES_ITEMS, MOST_FINISH_RESERVE, OBJECTIVES,
};
pub use resolve::Resolved;
pub use rnl_runtime::problem::LevelProblem;
pub use rnl_runtime::solution::Solution;
pub use table::{
    settings_table, ObjectiveRow, OrderRow, SettingChoice, SettingGroup, SettingKind, SettingRow, SettingsTable, When,
    LINES_ORDER, LINES_ORDER_WHAT, SETTINGS_TABLE_VERSION,
};

/// The `author` the solver writes in the head of its record (2.8, chapter 17).
pub const AUTHOR: &str = "rnl-solver 0.1";

/// The work a test solves a level of 0.4 within when it wants the level drawn, not stopped at a
/// work of its own: the lines layout of a level of 0.4 searches on as long as nothing stops it, so a
/// fixed work keeps a test short and the same on every run, as `limit="work"` does (17). The tests
/// of the workspace share it, so that one change moves them all, and the snapshots solved within it
/// with them.
#[doc(hidden)]
pub const TEST_WORK: u64 = 200_000_000;

/// What [`solve`] gives: the solution, and the report of how it was reached.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solved {
    pub solution: Solution,
    pub report: SolveReport,
}

/// What became of the facts, and how much work it took.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SolveReport {
    /// An authored wire could not be represented reliably. This level must not be written.
    pub fatal_written_wire: Option<usize>,
    /// Index in LevelProblem.annotations of geometry that cannot safely be evaluated.
    pub fatal_annotation: Option<usize>,
    /// The final line-layout tables and line identities, when that layout was requested.
    pub skeleton: Option<LayoutSkeleton>,
    /// Whole-solve budget for 0.4; absent for released input versions.
    pub budget: Option<BudgetReport>,
    /// Canonical options for persisting the result, with a time limit normalized to admitted work.
    pub canonical_options: Option<String>,
    /// The facts kept, by their index in [`LevelProblem::facts`], in that order (8.5).
    pub kept: Vec<usize>,
    /// The facts discarded, in the order of [`LevelProblem::facts`] (8.5), each with every minimal
    /// conflict group it has (the draft 0.3, 8.5); a fact of priority low with its first only,
    /// unless [`SolverOptions::hints_for_low`] asks for its hints.
    pub discarded: Vec<Discarded>,
    /// The facts that contradict themselves, by their index, in order (the draft 0.3, 8.5): each
    /// has no solution on its own, whatever orientations the objects it reaches take and whatever
    /// way it holds in, and fails (7.6). They take no part in the resolution: neither kept nor
    /// discarded, in no group and in no hint by statement; the level is solved as if they were
    /// not written, and the report has an error for each. So do the absolute coordinates on an
    /// axis that put a coordinate of the drawing past this implementation's limit of 1,000,000 units
    /// from 0 (1.6, `gauge`).
    pub failed: Vec<usize>,
    /// The hints of 8.5 by statement (the draft 0.3, 8.5): each statement whose facts are in a
    /// minimal conflict group of a fact discarded, with those facts and the facts discarded because
    /// of them, so that the author sees which statements lost their effect through it; a fact of
    /// priority low only when [`SolverOptions::hints_for_low`] asks for its hints. In the order of
    /// [`Statement`]: by where the statement is written, then by usage.
    pub statements: BTreeMap<Statement, StatementHint>,
    /// The objectives given that are on but have nothing to work with, such as `misleading`
    /// where nothing is drawn as wires: one sentence each.
    pub inert_objectives: Vec<String>,
    /// The ROUTEs whose nets the router could not join into one tree (13.7), in the order of the
    /// ROUTEs. The wires it made for them are in the solution all the same; a viewer draws flight
    /// lines for what is left. Not an error.
    pub unrouted: Vec<Unrouted>,
    pub work: Work,
    /// The errors of the solve (7.6), one sentence each: a fact that contradicts itself and fails
    /// (the draft 0.3, 8.5), one for each fact of `failed`, in order, naming it by its index, its
    /// label, where its statement is written and the definitions it was expanded from, such as
    /// `the fact [3] ALIGN (amp.sp:12) contradicts itself and fails (8.5, 7.6)`, or that puts
    /// the drawing past this implementation's limit of 1,000,000 units from 0, which says so (1.6). A
    /// drawing with a coordinate that far out and no absolute coordinate on its axis has an error
    /// that says how many there are and the first of them.
    pub errors: Vec<String>,
    /// The warnings of the solve (7.6), one sentence each: a fact discarded because the check for
    /// it did not finish within the time limit (the draft 0.3, 8.5), one for each such fact, in
    /// the order of the facts.
    pub warnings: Vec<String>,
    /// Anything else worth saying, such as a budget that ran out.
    pub notes: Vec<String>,
}

/// A fact the resolution of 8.5 discarded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discarded {
    /// Its index in [`LevelProblem::facts`].
    pub fact: usize,
    /// Its minimal conflict groups, which the hint of 8.5 names (the draft 0.3, 8.5): each a set
    /// of facts kept before it that has no solution together with it and from which no fact can
    /// be left out, by index. Each group is sorted by rank, and the groups are sorted too. Every
    /// group here is minimal; there are all of them when `complete` says so. Never empty but when
    /// the fact is `undecided`, or the time limit ran out before a first group was made minimal: a
    /// fact that cannot hold even alone is not discarded but fails ([`SolveReport::failed`]).
    pub groups: Vec<Vec<usize>>,
    /// Whether `groups` holds every minimal conflict group of the fact. False when the time limit
    /// ([`SolverOptions::time_limit`]) ran out before they were all found, so that the hint says
    /// that its list is not complete (the draft 0.3, 8.5); for a fact of priority low whose other
    /// groups were not sought, as its hints may be left out (8.5, 7.6), unless
    /// [`SolverOptions::hints_for_low`] asks for them, which a note of the report says; and for a
    /// fact `undecided`.
    pub complete: bool,
    /// The check for it did not finish within the time limit ([`SolverOptions::time_limit`], the
    /// draft 0.3, 8.5): it is discarded without a proof that it conflicts, `groups` is empty, and
    /// the report has a warning for it (7.6), which names it by its index, its label and where its
    /// statement is written.
    pub undecided: bool,
}

impl SolveReport {
    /// The settings that replay this solve alike, as `--solver-config` takes them and the note of
    /// the budget gives them: `limit="work",work=W`, with `tree_work` when the lines layout's
    /// group-tree start was stopped, or might be, by its allowance, and `search_work`, the work at
    /// which its search ended and the finish of its drawing began. None when the replay is not by
    /// work, and when the safety limit stopped the solve, which its work does not replay
    /// ([`BudgetReport::reproducible`]).
    pub fn replay_config(&self) -> Option<String> {
        if self.budget.is_some_and(|b| !b.reproducible()) {
            return None;
        }
        let options = SolverOptions::parse(self.canonical_options.as_deref()?).ok()?;
        let Some(RunLimit::Work(work)) = options.run_limit else { return None };
        let tree = options.tree_work.map_or_else(String::new, |t| format!(",{}", t.setting()));
        let search = options.search_work.map_or_else(String::new, |w| format!(",search_work={w}"));
        Some(format!("limit=\"work\",work={work}{tree}{search}"))
    }
}

impl Discarded {
    /// The first of its groups by rank: the facts that rank first among those it conflicts with.
    /// None when it has none.
    pub fn first_group(&self) -> Option<&[usize]> {
        self.groups.first().map(Vec::as_slice)
    }

    /// Every fact in one of its groups, sorted, each once.
    pub fn in_groups(&self) -> Vec<usize> {
        let set: BTreeSet<usize> = self.groups.iter().flatten().copied().collect();
        set.into_iter().collect()
    }
}

/// A statement, as the hints of 8.5 name a fact: by the statement that wrote it (the draft 0.3,
/// 8.5; 7.6). The facts of one statement, such as the x and the y of a PLACE, share it; the same
/// statement of a definition expanded by two usages is two statements, told apart by `chain`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Statement {
    /// The file the statement is written in, as [`ProblemFact::source`] gives it: for a fact
    /// expanded from a usage, the file of the statement in the body of the definition. Empty for
    /// the coordinates of a point, which have no statement of their own.
    ///
    /// [`ProblemFact::source`]: rnl_runtime::problem::ProblemFact::source
    pub file: String,
    /// Its line and column there; 0 for the coordinates of a point.
    pub line: u32,
    pub col: u32,
    /// The usages the facts were expanded from, outermost first, by index in
    /// [`LevelProblem::usages`]: the first is the AS or ATTACH statement written in the level.
    /// Empty for a statement written in the level itself.
    pub chain: Vec<usize>,
    /// For the coordinates of a point, the point, by index in [`LevelProblem::objects`]; none for a
    /// statement.
    pub point: Option<usize>,
}

impl Statement {
    /// The statement that wrote a fact.
    pub fn of(problem: &LevelProblem, fact: usize) -> Statement {
        let Some(f) = problem.facts.get(fact) else { return Statement::default() };
        let point = match &f.kind {
            FactKind::PointCoordinate { point, .. } if f.source.is_none() => Some(*point),
            _ => None,
        };
        let (file, line, col) = f.source.as_ref().map_or((String::new(), 0, 0), |l| (l.file.clone(), l.line, l.col));
        Statement { file, line, col, chain: f.chain.clone(), point }
    }
}

/// The hint of 8.5 for one statement (the draft 0.3, 8.5): which of its facts are in minimal
/// conflict groups, and which facts were discarded because of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatementHint {
    /// Its facts that are in a group of some fact discarded, by index, sorted.
    pub facts: Vec<usize>,
    /// The facts discarded that have one of `facts` in a group, by index, sorted: the facts that
    /// lost their effect through this statement.
    pub discarded: Vec<usize>,
}

/// A ROUTE whose net the router left in parts (13.7).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unrouted {
    /// The ROUTE, by its index in [`LevelProblem::routes`]: the first ROUTE of its net, whose style
    /// the wires routed for it take.
    pub route: usize,
    pub net: String,
    /// The parts the net is left in, two or more: its pins, and the wires written on it, that no
    /// wire joins to the rest.
    pub parts: usize,
    /// The budget of the router for the net ran out ([`Budget::astar_expansions`]); otherwise no
    /// path around the symbols and the other wires joins a part to the rest.
    pub budget: bool,
}

/// The work done. The expansions are what the [`Budget`] counts; the nodes and
/// the pivots are counted whatever bounds them: the time limit in the resolution of 8.5, the
/// caps of the implementation in the solver's own uses of it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Work {
    /// The nodes of the searches over the literals: those of the resolution of 8.5, the checks of
    /// the facts on their own among them, and those of the solver's own relations; and the nodes
    /// of the search for the seeds of the enumeration of the conflict groups.
    pub resolve_nodes: u64,
    /// The pivots of every simplex.
    pub pivots: u64,
    /// The candidates the row layout's search made; no layout counts them since it went, so 0. The
    /// field stays for the report's format.
    pub candidates: u64,
    /// The cells the router expanded, over every candidate routed.
    pub astar_expansions: u64,
}

/// The work a wall clock lets the budget admit between two readings ([`Clock::check_every`]):
/// about a millisecond of it. The budget also reads the clock at each 256th step at the latest,
/// so that the smallest steps do not put a reading off for long.
pub const WALL_CLOCK_CHECK_EVERY: u64 = 1_000_000;

/// The clock that the time limit of the resolution is measured on (the draft 0.3, 8.5): the
/// caller gives it, as the crate reads no clock of its own and builds for
/// `wasm32-unknown-unknown`. `rnl solve` gives one on `std::time::Instant`; a test can give one
/// that advances by a step each time it is read, so that the limit is reached at the same point
/// on every run.
pub trait Clock {
    /// Whether wall time can advance. A stopped clock requests the initial heuristic pass.
    fn advances(&self) -> bool {
        true
    }
    /// Optional progress. Observation can affect a time cutoff, but cannot consume work.
    fn progress(&self, _progress: BudgetProgress) {}
    /// Whether [`Clock::progress`] should be given the elapsed time and the share of the limit
    /// used, which reads the clock at each observation. False by default, so that a clock that
    /// does not watch progress is read only where the limits are checked.
    fn observes_progress(&self) -> bool {
        false
    }
    /// How much work the budget may admit between two readings of this clock for the time limit
    /// and the safety limit. 0, the default, reads it at every step, as a clock that counts its
    /// readings needs. A wall clock gives [`WALL_CLOCK_CHECK_EVERY`]: reading the system's clock
    /// at each of the tens of millions of steps of a solve took several percent of its time.
    /// With more than 0 the budget still reads it at each 256th step at the latest. The work
    /// admitted, and so what a work limit gives, does not depend on it.
    fn check_every(&self) -> u64 {
        0
    }
    /// The seconds since some start of the clock's own, never less than at an earlier reading.
    /// Only differences count: the limit of a level runs from the reading when its resolution
    /// begins.
    fn elapsed(&self) -> f64;

    /// Optional profiling, kept outside all solver options and results. Profile timing uses
    /// this observer's `Clock`; the deadline continues to read only `self.elapsed()` at the
    /// original check sites. Wall-clock observation overhead can still move a deadline boundary.
    fn profiler(&self) -> Option<profile::ProfileHandle> {
        None
    }
}

/// A clock that never advances: no time limit is ever reached, and the resolution is that of 8.5
/// whatever [`SolverOptions::time_limit`] says. What [`solve`] and [`resolve()`] measure on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StoppedClock;

impl Clock for StoppedClock {
    fn advances(&self) -> bool {
        false
    }
    fn elapsed(&self) -> f64 {
        0.0
    }
}

/// Solves one drawing level: resolves its facts (8.5), places and orients its objects, and
/// routes its ROUTEs (13.7). The time limit is never reached: [`solve_with_clock`] with a
/// [`StoppedClock`].
///
/// Places every object with a position of its own and orients every object that has an
/// orientation, as the best candidate of the search says, every fact kept holding exactly, the
/// positions that the file fixes included (the draft 0.3, 14.8); a text that its owner's symbol
/// places is given its position when the scene gives it an axis of its own (13.3). What the solver
/// has nothing to place by is left free, neither placed nor oriented: a text attached to a wire or
/// a net, which has no coordinate point, or to anything else the solver has no point for, and that
/// no fact kept reaches, which the viewer places next to what it is attached to (13.3). Routes the
/// ROUTEs, each wire from
/// a pin or a branch point to a pin or a branch point (13.2, 13.7). The objectives that are on but
/// inert in the level, and the ROUTEs left in parts, are in the report.
pub fn solve(problem: &LevelProblem, options: &SolverOptions) -> Solved {
    solve_with_clock(problem, options, &StoppedClock)
}

/// [`solve`] measured on the caller's clock. For 0.4, the shared time or work budget covers
/// resolution, structure, search, coordinates and routing. Use the report's canonical options
/// when hashing the persisted result, so time-to-work replay includes the same hash.
/// Released input versions retain their resolution-only time limit.
pub fn solve_with_clock(problem: &LevelProblem, options: &SolverOptions, clock: &dyn Clock) -> Solved {
    if let Some(refused) = refused(problem) {
        return refused;
    }
    // in the level's gauge, so that where its absolute coordinates put it moves the drawing alone
    for single in [true, false] {
        let Some((p, gauge)) = gauge::of(problem, options, single) else { break };
        let mut solved = solve_isolated(&p, Some(problem), options, clock, true, driver::solve);
        match gauge.restore(&mut solved) {
            // a coordinate of an axis that was not moved may be too far out too
            gauge::Restored::Done => return gauge::held(problem, solved, |p| solve_with_clock(p, options, clock)),
            // too far out, the absolute coordinates of an axis fail, and the level is solved
            // without them: it has none left on that axis, so this is not reached again
            gauge::Restored::Far(far) => {
                return gauge::failing_far(problem, &far, |p| solve_with_clock(p, options, clock));
            }
            gauge::Restored::Unplaced => {}
        }
        // a fatal error is the level's, in the gauge or not: solved again, it would be again
        if solved.report.fatal_written_wire.is_some() || solved.report.fatal_annotation.is_some() {
            return solved;
        }
        // Not reached: a solve is moved back unless it leaves the object of a coordinate solved
        // without it unplaced, and that object is a symbol that its PLACE touches (`gauge::of`), which
        // the solve never leaves free (`structure::left_free`) and always places first, whatever its
        // budget. Should it be reached, the level is solved again with the coordinate kept.
        debug_assert!(
            !single,
            "a level solved without its one absolute coordinate left the symbol of it unplaced, which a \
             symbol that a fact touches never is (structure::left_free)"
        );
    }
    let solved = solve_isolated(problem, None, options, clock, true, driver::solve);
    gauge::held(problem, solved, |p| solve_with_clock(p, options, clock))
}

/// The level as its previous result has it, spaced again to the options' spacing: each object
/// placed and turned as the record of the solver put it, the wires routed again, then the drawing
/// spaced with its line identities and wire topology kept. Nothing is searched. `previous` is that
/// record, read onto this problem (`rnl_runtime::previous::previous`); it must be of this problem as
/// it is now (its hash's input digest is the problem's) and place something, or nothing is done.
/// The budget is as for [`solve_with_clock`], and a work replay gives the same result from the
/// same record.
pub fn respace_with_clock(
    problem: &LevelProblem,
    previous: &rnl_runtime::previous::Previous,
    options: &SolverOptions,
    clock: &dyn Clock,
) -> Result<Solved, String> {
    if problem.version != "0.4" {
        return Err("respacing needs an RNL 0.4 level".into());
    }
    if previous.same_input != Some(true) || previous.numbering == Some(false) {
        return Err("the record of the solver is not of the netlist as it is now".into());
    }
    if previous.placements.is_empty() {
        return Err("the record of the solver places nothing".into());
    }
    let from = driver::Respace { previous, refused: std::cell::RefCell::new(None) };
    let solved = solve_isolated(problem, None, options, clock, true, |cx, p, o, c| driver::respace(cx, p, o, c, &from));
    if let Some(why) = from.refused.into_inner() {
        return Err(why);
    }
    Ok(solved)
}

/// The solve of a level of another version than 0.4, which the solver does not solve: nothing
/// placed, and an error that says so.
fn refused(problem: &LevelProblem) -> Option<Solved> {
    (problem.version != "0.4").then(|| Solved {
        solution: Solution::default(),
        report: SolveReport {
            errors: vec![format!("the solver solves RNL 0.4 levels only, not a level of {}", problem.version)],
            ..SolveReport::default()
        },
    })
}

/// `by_layout` says that `run` lays the level out in the lines layout, as a solve does: the skeleton
/// experiment has an engine of its own.
/// `given` is the level as the caller gave it, when `problem` is that level in its gauge
/// ([`gauge`]): the profile names the level by its hash.
fn solve_isolated(
    problem: &LevelProblem,
    given: Option<&LevelProblem>,
    options: &SolverOptions,
    clock: &dyn Clock,
    by_layout: bool,
    run: impl FnOnce(budget::Cx<'_>, &LevelProblem, &SolverOptions, &dyn Clock) -> Solved,
) -> Solved {
    if let Some(refused) = refused(problem) {
        return refused;
    }
    let (effective, warnings, errors) = options.for_problem(problem);
    let options = &effective;
    // the trees of each net as one (`join_trees`), solved on a problem of its own; what refers to a
    // tree of it is given back by the first tree of the net in the problem
    let trees = problem.routes.len();
    let joined = options.settings.join_trees.then(|| join_trees(problem));
    let (problem, first) = match &joined {
        Some((p, first)) => (p, Some(first)),
        None => (problem, None),
    };
    // the run's context: the observer of the caller's clock, and, below, the level's budget
    let profiler = clock.profiler();
    let cx = budget::Cx::observing(profiler.as_deref());
    let mut solved = {
        if crate::profile::enabled(cx) {
            crate::profile::emit(
                cx,
                profile::ProfileEvent::Level {
                    level: problem.level,
                    title: problem.title.clone(),
                    objects: problem.objects.len(),
                    facts: problem.facts.len(),
                    routes: problem.routes.len(),
                    options: options.canonical(),
                    hash: rnl_runtime::problem::sig2(given.unwrap_or(problem), &options.canonical()),
                },
            );
        }
        if crate::profile::enabled(cx) {
            crate::profile::set(cx, "input_nets", problem.nets.len() as u64);
            crate::profile::set(cx, "input_groups", problem.groups.len() as u64);
            crate::profile::set(
                cx,
                "input_host_instances",
                problem.objects.iter().filter(|o| o.kind == rnl_runtime::problem::ObjectKind::Instance).count() as u64,
            );
        }
        let mut solved = {
            let (limit, safety) = run_limits(options, clock);
            // the search's share of the limit; the rest is kept for the finish of its drawing
            let search = budget::Search::of(limit, options.finish_reserve, options.search_work);
            let (((mut solved, tree_stop), report), searched) =
                cx.with_search(clock, limit, safety, search, |cx| (run(cx, problem, options, clock), cx.tree_stop()));
            // the lines layout keeps a seed or no limit as it is; the skeleton experiment replays by
            // its work
            let replay_limit = if by_layout && matches!(limit, RunLimit::Seed | RunLimit::Unlimited) {
                limit
            } else {
                RunLimit::Work(report.work)
            };
            // where the group-tree start of the lines layout stopped refining, when it ran: what the
            // replay's work would not tell (`lines::lay_out`)
            let tree_work = match tree_stop {
                Some(stop) if matches!(replay_limit, RunLimit::Work(_)) => {
                    Some(stop.map_or(TreeWork::Off, TreeWork::At))
                }
                _ => options.tree_work,
            };
            // where the search ended, which the work of the whole solve does not tell either
            let search_work = matches!(replay_limit, RunLimit::Work(_)).then_some(searched);
            let replay = SolverOptions {
                run_limit: Some(replay_limit),
                time_limit: None,
                tree_work,
                search_work,
                ..options.clone()
            };
            solved.report.canonical_options = Some(replay.canonical());
            solved.report.budget = Some(report);
            solved.report.notes.push(if !report.reproducible() {
                format!(
                    "budget: {} work units; limit: {:?}; stopped: {:?}; not replayed by its work: the safety \
                     limit stopped it by the clock",
                    report.work, report.limit, report.reason
                )
            } else if matches!(replay_limit, RunLimit::Work(_)) {
                let tree = tree_work.map_or_else(String::new, |t| format!(", {}", t.setting()));
                format!(
                    "budget: {} work units; limit: {:?}; stopped: {:?}; the search ended at {searched}, the finish of \
                     its drawing took {}; replay with limit=\"work\", work={}{tree}, search_work={searched}",
                    report.work,
                    report.limit,
                    report.reason,
                    report.work - searched,
                    report.work
                )
            } else {
                format!(
                    "budget: {} work units; limit: {:?}; stopped: {:?}; deterministic {:?} settings retained",
                    report.work, report.limit, report.reason, replay_limit
                )
            });
            solved
        };
        solved.report.warnings.extend(warnings);
        // a value of SOLVER-CONFIG that is not taken is an error for its key; the solve went on
        // with the value before it (14.10)
        solved.report.errors.extend(errors);
        crate::profile::emit(cx, profile::ProfileEvent::LevelEnd);
        solved
    };
    if let Some(first) = first {
        give_back(&mut solved, first, trees);
    }
    solved
}

/// What refers to a tree of the problem [`join_trees`] made given back by the first tree of its net
/// in the problem of `trees` trees: each wire, each part left unrouted, and each tree and line of
/// the line layout; and a note of how many trees were joined.
fn give_back(solved: &mut Solved, first: &[usize], trees: usize) {
    let back = |t: usize| first.get(t).copied().unwrap_or(t);
    for w in &mut solved.solution.wires {
        w.route = back(w.route);
    }
    for u in &mut solved.report.unrouted {
        u.route = back(u.route);
    }
    if let Some(skeleton) = &mut solved.report.skeleton {
        for line in &mut skeleton.lines {
            line.tree = line.tree.map(back);
        }
        for tree in &mut skeleton.trees {
            tree.route = back(tree.route);
        }
    }
    if first.len() < trees {
        solved
            .report
            .notes
            .push(format!("join_trees: the {trees} trees of the ROUTEs routed as {}, one for each net", first.len()));
    }
}

/// The problem with the trees of the ROUTEs of each net joined into one (`join_trees`): the first
/// tree of the net, with the pins and the wires of the others after its own, each once, and its
/// style; the nets list it alone. With, for each tree of it, the index of the tree of `problem` it
/// begins with.
fn join_trees(problem: &LevelProblem) -> (LevelProblem, Vec<usize>) {
    let mut out = problem.clone();
    let mut routes: Vec<rnl_runtime::problem::RouteIntent> = Vec::new();
    let mut first: Vec<usize> = Vec::new();
    // the tree of `out` that each tree of `problem` is joined into
    let mut into: Vec<usize> = Vec::with_capacity(problem.routes.len());
    for (i, r) in problem.routes.iter().enumerate() {
        match routes.iter().position(|t| t.net == r.net) {
            Some(k) => {
                for p in &r.pins {
                    if !routes[k].pins.contains(p) {
                        routes[k].pins.push(p.clone());
                    }
                }
                for &w in &r.wires {
                    if !routes[k].wires.contains(&w) {
                        routes[k].wires.push(w);
                    }
                }
                into.push(k);
            }
            None => {
                into.push(routes.len());
                routes.push(r.clone());
                first.push(i);
            }
        }
    }
    out.routes = routes;
    for net in &mut out.nets {
        let mut trees: Vec<usize> = Vec::new();
        for &r in &net.routes {
            if let Some(&k) = into.get(r) {
                if !trees.contains(&k) {
                    trees.push(k);
                }
            }
        }
        net.routes = trees;
    }
    (out, first)
}

/// Resolves the facts of one drawing level (8.5): checks each on its own first, a fact with no
/// solution on its own failing (the draft 0.3, 8.5; 7.6); takes the others in the order of
/// [`LevelProblem::facts`], keeps each that fits with those kept before it and discards the others,
/// each with every minimal group of facts it conflicts with, says for each statement which facts
/// were discarded because of it (the draft 0.3, 8.5), and gives a witness, a placement that
/// satisfies every fact kept ([`Resolved`]). The time limit is never reached:
/// [`resolve_with_clock`] with a [`StoppedClock`].
pub fn resolve(problem: &LevelProblem, options: &SolverOptions) -> Resolved {
    resolve_with_clock(problem, options, &StoppedClock)
}

/// [`resolve()`], with the time limit ([`SolverOptions::time_limit`], the draft 0.3, 8.5) measured
/// on `clock`.
pub fn resolve_with_clock(problem: &LevelProblem, options: &SolverOptions, clock: &dyn Clock) -> Resolved {
    let (options, warnings, errors) = options.for_problem(problem);
    let (limit, safety) = run_limits(&options, clock);
    let (mut resolved, report) =
        budget::with(clock, limit, safety, |cx| resolve::resolve(cx, problem, &options, clock));
    resolved.budget = Some(report);
    // the groups of the facts of priority low asked for, in as much work again
    resolve::seek_low_groups(budget::Cx::default(), problem, &options, clock, &mut resolved, Some(report.work));
    resolved.warnings.extend(warnings);
    resolved.errors.extend(errors);
    resolved
}

/// The limit a level is solved with under `options`, read on `clock`: a time limit on a clock that
/// does not advance is the initial pass instead.
pub fn run_limit(options: &SolverOptions, clock: &dyn Clock) -> RunLimit {
    run_limits(options, clock).0
}

fn run_limits(options: &SolverOptions, clock: &dyn Clock) -> (RunLimit, Option<f64>) {
    let mut limit =
        options.run_limit.unwrap_or(if options.time_limit.is_some() { RunLimit::Time(10.0) } else { RunLimit::Seed });
    if matches!(limit, RunLimit::Time(_)) && !clock.advances() {
        limit = RunLimit::Seed;
    }
    let safety = (!matches!(limit, RunLimit::Time(_))).then_some(options.safety_seconds).flatten();
    (limit, safety)
}

#[cfg(test)]
mod join_tests {
    use super::*;
    use crate::lines::engine::{LayoutSkeleton, LineKind, SkeletonLine, SkeletonTree};
    use rnl_runtime::solution::RoutedWire;

    /// Every index of a tree that leaves the solve is given back by the first tree of its net: the
    /// problem's trees [n, n, m] were solved as [n, m].
    #[test]
    fn what_refers_to_a_joined_tree_is_given_back_by_the_first_of_its_net() {
        let mut solved = Solved::default();
        solved.solution.wires =
            vec![RoutedWire { route: 0, points: Vec::new() }, RoutedWire { route: 1, points: Vec::new() }];
        solved.report.unrouted = vec![Unrouted { route: 1, net: "m".into(), parts: 2, budget: false }];
        let line =
            |tree| SkeletonLine { axis: 0, kind: LineKind::Wire, rank: Some(0), at: 0.0, owner: String::new(), tree };
        solved.report.skeleton = Some(LayoutSkeleton {
            lines: vec![line(Some(1)), line(None), line(Some(0))],
            trees: vec![
                SkeletonTree { route: 0, net: "n".into(), ..SkeletonTree::default() },
                SkeletonTree { route: 1, net: "m".into(), ..SkeletonTree::default() },
            ],
            ..LayoutSkeleton::default()
        });
        give_back(&mut solved, &[0, 2], 3);
        assert_eq!(solved.solution.wires.iter().map(|w| w.route).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(solved.report.unrouted[0].route, 2);
        let skeleton = solved.report.skeleton.unwrap();
        assert_eq!(skeleton.lines.iter().map(|l| l.tree).collect::<Vec<_>>(), [Some(2), None, Some(0)]);
        assert_eq!(skeleton.trees.iter().map(|t| t.route).collect::<Vec<_>>(), [0, 2]);
        assert_eq!(solved.report.notes, ["join_trees: the 3 trees of the ROUTEs routed as 2, one for each net"]);
    }
}
