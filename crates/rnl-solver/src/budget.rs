//! A level's shared, replayable budget. Only admitted checkpoints consume work. A time
//! run and a work run therefore stop before the same operation, including inside a stage.
//! The borrowed clock lives only for this scope; nested solves restore the outer budget.

use std::cell::Cell;

use crate::Clock;

/// The limit of a complete 0.4 solve, including fact resolution.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RunLimit {
    Time(f64),
    Work(u64),
    Unlimited,
    /// The initial layout pass, including its layout-specific greedy refinement.
    Seed,
}

/// Why the solver stopped admitting optional work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Complete,
    Time,
    Work,
    Safety,
}

/// Work admitted by the budget, independently of optional profiling.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BudgetReport {
    pub limit: RunLimit,
    pub work: u64,
    pub reason: StopReason,
}

/// What a [`BudgetProgress`] tells of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressKind {
    /// The solver entered a stage of its own, [`BudgetProgress::solver_stage`].
    Stage,
    /// More work was admitted.
    Work,
    /// The solver took a better candidate than any before in this level.
    Best,
    /// The level's budget closed.
    Complete,
}

/// Observational progress, outside persisted results. Observing never consumes work. The clock
/// is read for `elapsed` and `fraction` only when [`Clock::observes_progress`] says so.
#[derive(Clone, Debug, PartialEq)]
pub struct BudgetProgress {
    pub kind: ProgressKind,
    pub work: u64,
    /// The kind of step that last admitted work, such as "coordinates" or "search"; "complete"
    /// when the budget closed.
    pub stage: &'static str,
    /// The stage of the solver: "resolve", "structure", "lines" or "respace"; empty before
    /// the first.
    pub solver_stage: &'static str,
    /// The arrangements admitted so far in this level.
    pub tried: u64,
    /// The seconds since the level's budget opened, by its clock.
    pub elapsed: f64,
    /// The share of a time or a work limit used so far, from 0 to 1.
    pub fraction: Option<f64>,
    /// With [`ProgressKind::Best`], the new best's cost: lower is better, compared element by
    /// element. Its entries carry no promised meaning.
    pub cost: Vec<f64>,
}

impl BudgetReport {
    /// A safety interruption depends on elapsed time, even in work mode.
    pub fn reproducible(self) -> bool {
        self.reason != StopReason::Safety
    }
}

/// Fixed integer weights. Costs also scale with the size of the operation's input.
/// Changing these weights changes the replay protocol and requires a solver version change.
#[derive(Clone, Copy)]
pub(crate) enum Step {
    Resolve,
    Pivot,
    Candidate,
    Placement,
    Route,
    Structure,
    Line,
}

impl Step {
    fn name(self) -> &'static str {
        match self {
            Self::Resolve => "resolution",
            Self::Pivot => "coordinates",
            Self::Candidate => "search",
            Self::Placement => "placement",
            Self::Route => "routing",
            Self::Structure => "structure",
            Self::Line => "lines",
        }
    }
    fn weight(self) -> u64 {
        match self {
            Self::Resolve => 8,
            Self::Pivot => 2,
            Self::Candidate => 32,
            Self::Placement => 32,
            Self::Route => 1,
            Self::Structure => 4,
            Self::Line => 1,
        }
    }
}

struct Control<'a> {
    clock: &'a dyn Clock,
    start: f64,
    limit: RunLimit,
    safety_seconds: Option<f64>,
    used: Cell<u64>,
    stopped: Cell<Option<StopReason>>,
    last_progress: Cell<u64>,
    tried: Cell<u64>,
    solver_stage: Cell<&'static str>,
    step: Cell<&'static str>,
    /// Whether the lines layout's group-tree start ran ([`note_tree_start`]), and the work at which
    /// it stopped refining by its allowance, if it did ([`note_tree_stop`]).
    tree_stop: Cell<Option<Option<u64>>>,
    /// The work between two readings of the clock for the limits ([`Clock::check_every`]), the
    /// work at which it is read next, and the steps admitted since it was read.
    every: u64,
    clock_due: Cell<u64>,
    steps: Cell<u32>,
    /// The share of the limit the search may use ([`Search`]); the rest is the finish's.
    search: Search,
    /// The work at which the search ended and the finish of the drawing taken began ([`finish`]),
    /// and what stopped the search, if a limit did.
    finished_at: Cell<Option<u64>>,
    search_reason: Cell<Option<StopReason>>,
    /// How many [`required`] scopes are open: work charged in them is never refused.
    required: Cell<u32>,
}

/// How much of a level's limit its search may use, so that the rest is kept for the finish of the
/// drawing it takes ([`finish`]): the coordinates, the routing and the spacing of that drawing,
/// counted in the same work (`SolverOptions::finish_reserve`). A search stopped by its share stops
/// as one stopped by the limit does, and the finish goes on to the limit itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Search {
    /// The work the search may bring the level to, with a limit of work, or the work at which a
    /// solve replayed ended its search (`SolverOptions::search_work`).
    pub work: Option<u64>,
    /// The seconds the search may take, with a limit of time.
    pub seconds: Option<f64>,
}

impl Search {
    /// The search's share of `limit`, all of it but `reserve`; or the search of a solve replayed,
    /// which ended at `given`.
    pub(crate) fn of(limit: RunLimit, reserve: f64, given: Option<u64>) -> Search {
        let reserve = reserve.clamp(0., 1.);
        match (limit, given) {
            (RunLimit::Seed | RunLimit::Unlimited, _) => Search::default(),
            (_, Some(work)) => Search { work: Some(work), seconds: None },
            // the reserve rounded down, so that a reserve of 0 leaves the search the whole limit
            (RunLimit::Work(n), None) => Search { work: Some(n - (n as f64 * reserve) as u64), seconds: None },
            (RunLimit::Time(s), None) => Search { work: None, seconds: Some(s * (1. - reserve)) },
        }
    }
}

/// The steps admitted on one reading of the clock at most ([`Control::late`]).
const CHECK_STEPS: u32 = 256;

scoped_tls_hkt::scoped_thread_local!(static ACTIVE: for<'a> Option<&'a Control<'a>>);

impl<'a> Control<'a> {
    fn new(clock: &'a dyn Clock, limit: RunLimit, safety_seconds: Option<f64>, search: Search) -> Control<'a> {
        Control {
            clock,
            start: clock.elapsed(),
            limit,
            safety_seconds,
            used: Cell::new(0),
            stopped: Cell::new(None),
            last_progress: Cell::new(0),
            tried: Cell::new(0),
            solver_stage: Cell::new(""),
            step: Cell::new(""),
            tree_stop: Cell::new(None),
            every: clock.check_every(),
            clock_due: Cell::new(0),
            steps: Cell::new(0),
            search,
            finished_at: Cell::new(None),
            search_reason: Cell::new(None),
            required: Cell::new(0),
        }
    }

    fn observe(&self, kind: ProgressKind, cost: Vec<f64>) {
        let (elapsed, fraction) = if self.clock.observes_progress() {
            let elapsed = self.clock.elapsed() - self.start;
            let fraction = match self.limit {
                RunLimit::Time(s) if s > 0. => Some((elapsed / s).clamp(0., 1.)),
                RunLimit::Work(n) if n > 0 => Some((self.used.get() as f64 / n as f64).clamp(0., 1.)),
                _ => None,
            };
            (elapsed, fraction)
        } else {
            (0., None)
        };
        self.clock.progress(BudgetProgress {
            kind,
            work: self.used.get(),
            stage: self.step.get(),
            solver_stage: self.solver_stage.get(),
            tried: self.tried.get(),
            elapsed,
            fraction,
            cost,
        });
    }

    fn permit(&self, cost: u64) -> bool {
        if self.stopped.get().is_some() {
            return false;
        }
        let searching = self.finished_at.get().is_none();
        let reason = match self.used.get().checked_add(cost) {
            None => Some(StopReason::Work),
            Some(next) if matches!(self.limit, RunLimit::Work(n) if next > n) => Some(StopReason::Work),
            // the search's share of the limit: it stops there as at the limit
            Some(next) if searching && self.search.work.is_some_and(|n| next > n) => Some(StopReason::Work),
            Some(next) => {
                let reason = self.late(next);
                if reason.is_none() {
                    self.used.set(next);
                }
                reason
            }
        };
        if let Some(reason) = reason {
            self.stopped.set(Some(reason));
        }
        reason.is_none()
    }

    /// Whether the time or the safety limit has passed, for a step that would bring the work to
    /// `next`. The clock is read when [`Clock::check_every`] more work is done since its last
    /// reading, and at each [`CHECK_STEPS`]th step at the latest, since some steps cost a unit and
    /// take a third of a microsecond; in between, a step is admitted on the last reading. A stop
    /// is still at a step, with the work so far, so that the work reported replays it exactly.
    fn late(&self, next: u64) -> Option<StopReason> {
        if !matches!(self.limit, RunLimit::Time(_)) && self.safety_seconds.is_none() && self.search.seconds.is_none() {
            return None;
        }
        let steps = self.steps.get() + 1;
        if steps < CHECK_STEPS && next < self.clock_due.get() {
            self.steps.set(steps);
            return None;
        }
        self.steps.set(0);
        self.clock_due.set(next.saturating_add(self.every));
        let elapsed = self.clock.elapsed() - self.start;
        let searching = self.finished_at.get().is_none();
        if matches!(self.limit, RunLimit::Time(s) if elapsed >= s)
            || searching && self.search.seconds.is_some_and(|s| elapsed >= s)
        {
            Some(StopReason::Time)
        } else if self.safety_seconds.is_some_and(|s| elapsed >= s) {
            Some(StopReason::Safety)
        } else {
            None
        }
    }
}

pub(crate) fn with<T>(
    clock: &dyn Clock,
    limit: RunLimit,
    safety_seconds: Option<f64>,
    f: impl FnOnce() -> T,
) -> (T, BudgetReport) {
    with_search(clock, limit, safety_seconds, Search::default(), f).0
}

/// [`with`], the search given its share of the limit ([`Search`]). Gives as well the work at which
/// the search ended: where [`finish`] was first called, else the work of the whole run, which is
/// then all search.
pub(crate) fn with_search<T>(
    clock: &dyn Clock,
    limit: RunLimit,
    safety_seconds: Option<f64>,
    search: Search,
    f: impl FnOnce() -> T,
) -> ((T, BudgetReport), u64) {
    let control = Control::new(clock, limit, safety_seconds, search);
    let result = ACTIVE.set(Some(&control), f);
    control.step.set("complete");
    control.observe(ProgressKind::Complete, Vec::new());
    // a run whose search a limit stopped stopped there, though its finish was done
    let reason = control.stopped.get().or(control.search_reason.get()).unwrap_or(StopReason::Complete);
    let searched = control.finished_at.get().unwrap_or(control.used.get());
    ((result, BudgetReport { limit, work: control.used.get(), reason }), searched)
}

/// A budget of its own for work done outside a solve, such as the trials of a tool after it: the
/// work of a level's budget, with its limits and its replay. Each [`WorkMeter::permit`] admits a
/// charge or refuses it, and once one is refused every later one is. Under a limit of time or of
/// safety the clock is read as a level's budget reads it, by the work done and at least every
/// [`CHECK_STEPS`] charges; a meter limited by the work its [`WorkMeter::report`] gives admits the
/// same charges and stops at the same one, so that a run limited by time is replayed by its work.
/// The meter is not the level's budget: what it admits is not the level's work, and a solve run
/// while it is open has a budget of its own.
pub struct WorkMeter<'a> {
    control: Control<'a>,
}

impl<'a> WorkMeter<'a> {
    /// A meter of `limit`, with an optional limit of safety in seconds, on `clock`, whose reading
    /// now is its start.
    pub fn new(clock: &'a dyn Clock, limit: RunLimit, safety_seconds: Option<f64>) -> WorkMeter<'a> {
        WorkMeter { control: Control::new(clock, limit, safety_seconds, Search::default()) }
    }

    /// Admits `cost` units of work, at least 1, or refuses them when they would pass the limit of
    /// work, or the limit of time or of safety has passed; then every later charge is refused.
    pub fn permit(&self, cost: u64) -> bool {
        self.control.permit(cost.max(1))
    }

    /// The limit, the work admitted so far, and what stopped the meter: [`StopReason::Complete`]
    /// while nothing has.
    pub fn report(&self) -> BudgetReport {
        let c = &self.control;
        BudgetReport { limit: c.limit, work: c.used.get(), reason: c.stopped.get().unwrap_or(StopReason::Complete) }
    }
}

/// The search of the level is over and its drawing taken: from here on, the finish of that
/// drawing may use the whole limit, not only the search's share ([`Search`]). A search stopped by
/// its share or its time goes on as the finish; one the safety limit stopped stays stopped. Only
/// the first call counts. Without a budget, nothing.
pub(crate) fn finish() {
    if active() {
        ACTIVE.with(|c| {
            let c = c.unwrap();
            if c.finished_at.get().is_some() {
                return;
            }
            c.finished_at.set(Some(c.used.get()));
            match c.stopped.get() {
                Some(StopReason::Safety) | None => {}
                Some(reason) => {
                    c.search_reason.set(Some(reason));
                    c.stopped.set(None);
                }
            }
        });
    }
}

/// Whether a limit stopped the search of the level before its drawing was taken ([`finish`]).
pub(crate) fn search_cut() -> bool {
    active()
        && ACTIVE.with(|c| {
            let c = c.unwrap();
            c.search_reason.get().is_some() || c.finished_at.get().is_none() && c.stopped.get().is_some()
        })
}

/// Tell the observer that the solver entered `stage`, when it is not the stage it is in.
pub(crate) fn enter(stage: &'static str) {
    if active() {
        ACTIVE.with(|c| {
            let c = c.unwrap();
            if c.solver_stage.get() != stage {
                c.solver_stage.set(stage);
                c.observe(ProgressKind::Stage, Vec::new());
            }
        });
    }
}

/// Tell the observer that the solver took a better candidate, of this cost.
pub(crate) fn best(cost: Vec<f64>) {
    if active() {
        ACTIVE.with(|c| c.unwrap().observe(ProgressKind::Best, cost));
    }
}

pub(crate) fn active() -> bool {
    ACTIVE.is_set() && ACTIVE.with(|c| c.is_some())
}

/// Public entry points cannot borrow a caller's budget through an observer callback.
pub(crate) fn without<T>(f: impl FnOnce() -> T) -> T {
    ACTIVE.set(None, f)
}

/// `f`, work the solver has to finish whatever the limit, such as replaying in a new tableau the
/// facts it has kept: each step is admitted, and [`stopped`] is false, as without a budget, but
/// the steps are charged as any other. A limit passed in `f` stops the next step after it. A step
/// after a stop is not charged, so that the work reported still replays the run: a run limited
/// by that work stops at the same step and leaves out the same work after it.
pub(crate) fn required<T>(f: impl FnOnce() -> T) -> T {
    struct Open;
    impl Drop for Open {
        fn drop(&mut self) {
            if active() {
                ACTIVE.with(|c| {
                    let c = c.unwrap();
                    c.required.set(c.required.get() - 1);
                });
            }
        }
    }
    if !active() {
        return f();
    }
    ACTIVE.with(|c| {
        let c = c.unwrap();
        c.required.set(c.required.get() + 1);
    });
    let _open = Open;
    f()
}

pub(crate) fn stopped() -> bool {
    active()
        && ACTIVE.with(|c| {
            let c = c.unwrap();
            c.required.get() == 0 && c.stopped.get().is_some()
        })
}

/// The product of two counts, as a size: made in `u64`, so that it saturates where it would on
/// any target, not at `usize::MAX` of a 32-bit one.
pub(crate) fn product(a: usize, b: usize) -> u64 {
    (a as u64).saturating_mul(b as u64)
}

/// Never charge zero: otherwise a work count would not uniquely identify the cutoff.
pub(crate) fn permit(step: Step, size: usize) -> bool {
    permit_size(step, size as u64)
}

/// [`permit`] for a size made in `u64`, such as a [`product`] of counts, so that a charge is the
/// same on a 32-bit and a 64-bit target.
pub(crate) fn permit_size(step: Step, size: u64) -> bool {
    let cost = step.weight().saturating_mul(size.max(1));
    permit_weighted(step, cost)
}

/// Admit a calibrated cost without narrowing it to the platform's pointer width.
pub(crate) fn permit_weighted(step: Step, cost: u64) -> bool {
    let cost = cost.max(1);
    !active()
        || ACTIVE.with(|c| {
            let c = c.unwrap();
            if c.required.get() > 0 {
                if c.stopped.get().is_none() {
                    c.used.set(c.used.get().saturating_add(cost));
                }
                return true;
            }
            let admitted = c.permit(cost);
            if admitted {
                c.step.set(step.name());
                if matches!(step, Step::Candidate) {
                    c.tried.set(c.tried.get() + 1);
                }
            }
            if admitted && c.used.get().saturating_sub(c.last_progress.get()) >= 100_000 {
                c.last_progress.set(c.used.get());
                c.observe(ProgressKind::Work, Vec::new());
            }
            admitted
        })
}

/// The common work count, also used for diagnostic costs of line-search solutions.
pub(crate) fn current_limit() -> Option<RunLimit> {
    if active() {
        ACTIVE.with(|c| Some(c.unwrap().limit))
    } else {
        None
    }
}

/// The group-tree start of the lines layout begins, for the replay of the solve
/// (`SolverOptions::tree_work`).
pub(crate) fn note_tree_start() {
    if active() {
        ACTIVE.with(|c| {
            let c = c.unwrap();
            if c.tree_stop.get().is_none() {
                c.tree_stop.set(Some(None));
            }
        });
    }
}

/// The group-tree start of the lines layout stopped refining by its allowance, at the work so far:
/// the first time only, for the replay of the solve (`SolverOptions::tree_work`).
pub(crate) fn note_tree_stop() {
    if active() {
        ACTIVE.with(|c| {
            let c = c.unwrap();
            if !matches!(c.tree_stop.get(), Some(Some(_))) {
                c.tree_stop.set(Some(Some(c.used.get())));
            }
        });
    }
}

/// Whether the group-tree start of the lines layout ran in this solve, and where it stopped
/// refining by its allowance, if it did.
pub(crate) fn tree_stop() -> Option<Option<u64>> {
    if active() {
        ACTIVE.with(|c| c.unwrap().tree_stop.get())
    } else {
        None
    }
}

pub(crate) fn consumed() -> u64 {
    if active() {
        ACTIVE.with(|c| c.unwrap().used.get())
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::StoppedClock;

    #[test]
    fn calibrated_costs_keep_their_full_width_and_zero_costs_still_advance() {
        let large = u64::from(u32::MAX) + 17;
        let (accepted, report) = with(&StoppedClock, RunLimit::Work(large + 1), None, || {
            assert!(permit_weighted(Step::Line, large));
            assert_eq!(consumed(), large);
            assert!(permit_weighted(Step::Line, 0));
            permit_weighted(Step::Line, 1)
        });
        assert!(!accepted);
        assert_eq!(report.work, large + 1);
        assert_eq!(report.reason, StopReason::Work);
    }

    /// The search stops at its share of the limit as at the limit; once its drawing is taken
    /// ([`finish`]), the finish goes on to the limit itself, its work counted with the rest, and the
    /// run is said to be stopped by the limit that stopped its search. Replayed by the work it
    /// reports with the work at which its search ended, it admits the same steps.
    #[test]
    fn the_search_stops_at_its_share_and_the_finish_goes_on_to_the_limit() {
        let run = || {
            let mut search = 0;
            while permit(Step::Route, 3) {
                search += 1;
            }
            assert!(stopped() && search_cut());
            finish();
            assert!(!stopped() && search_cut());
            let mut finish_steps = 0;
            while permit(Step::Route, 1) {
                finish_steps += 1;
            }
            finish();
            (search, finish_steps)
        };
        let search = Search::of(RunLimit::Work(10), 0.4, None);
        assert_eq!(search, Search { work: Some(6), seconds: None });
        let ((steps, report), searched) = with_search(&StoppedClock, RunLimit::Work(10), None, search, run);
        assert_eq!(steps, (2, 4));
        assert_eq!((report.work, report.reason, searched), (10, StopReason::Work, 6));
        let replayed = Search::of(RunLimit::Work(report.work), 0.4, Some(searched));
        let ((again, report), searched) = with_search(&StoppedClock, RunLimit::Work(report.work), None, replayed, run);
        assert_eq!((again, report.work, report.reason, searched), (steps, 10, StopReason::Work, 6));
        // a run whose search ends within its share, and its finish within the limit, is complete
        let ((), report) = with(&StoppedClock, RunLimit::Work(10), None, || {
            assert!(permit(Step::Route, 3));
            finish();
            assert!(permit(Step::Route, 3) && !search_cut());
        });
        assert_eq!((report.work, report.reason), (6, StopReason::Complete));
        // without a budget, nothing
        finish();
        assert!(!search_cut());
    }

    /// The search's share is the limit less the reserve, rounded so that a reserve of 0 leaves it
    /// the whole limit; a time limit is shared alike; a solve replayed takes the work at which its
    /// search ended; a seed or no limit has no share.
    #[test]
    fn the_share_of_the_search_is_the_limit_less_the_reserve() {
        let of = Search::of;
        assert_eq!(of(RunLimit::Work(1000), 0.05, None), Search { work: Some(950), seconds: None });
        assert_eq!(of(RunLimit::Work(999), 0.05, None), Search { work: Some(950), seconds: None });
        assert_eq!(of(RunLimit::Work(1000), 0., None), Search { work: Some(1000), seconds: None });
        assert_eq!(of(RunLimit::Time(10.), 0.5, None), Search { work: None, seconds: Some(5.) });
        assert_eq!(of(RunLimit::Work(1000), 0.05, Some(7)), Search { work: Some(7), seconds: None });
        assert_eq!(of(RunLimit::Unlimited, 0.05, Some(7)), Search::default());
        assert_eq!(of(RunLimit::Seed, 0.05, None), Search::default());
    }

    /// The safety limit stops the search and the finish alike: a search it stopped stays stopped
    /// once its drawing is taken, and the run is said to be stopped by it, not replayed by its work.
    #[test]
    fn the_safety_limit_stops_the_finish_too() {
        let ((), report) = with(&Ticks(Cell::new(0)), RunLimit::Work(1_000_000), Some(40.0), || {
            while permit(Step::Pivot, 1) {}
            assert!(stopped());
            finish();
            assert!(stopped() && !permit(Step::Pivot, 1));
        });
        assert_eq!(report.reason, StopReason::Safety);
        assert!(!report.reproducible());
        // the search stopped by its time, the finish stopped by the safety limit
        let search = Search::of(RunLimit::Time(20.), 0.5, None);
        let ((), report) = with_search(&Ticks(Cell::new(0)), RunLimit::Time(1000.), Some(40.0), search, || {
            while permit(Step::Pivot, 1) {}
            finish();
            while permit(Step::Pivot, 1) {}
        })
        .0;
        assert_eq!(report.reason, StopReason::Safety);
    }

    /// A solve limited by work that the safety limit stops, as on a slow machine, is reported
    /// stopped by its safety limit, with no replay offered: it went as far as the clock let it. On a
    /// fast machine the same solve stops by its work, or ends, and replays.
    #[test]
    fn a_solve_the_safety_limit_stops_is_not_replayed_by_its_work() {
        use crate::resolve::tests::{instance, problem_of};
        use crate::{solve_with_clock, SolverOptions};
        use rnl_runtime::problem::PointRef;
        struct Steps(Cell<f64>, f64);
        impl Clock for Steps {
            fn elapsed(&self) -> f64 {
                let now = self.0.get();
                self.0.set(now + self.1);
                now
            }
        }
        let mut p = problem_of(vec![instance(), instance()], Vec::new());
        p.version = "0.4".into();
        p.routes.push(rnl_runtime::problem::RouteIntent {
            tree: true,
            net: "n".into(),
            mode: "auto".into(),
            style: Vec::new(),
            wires: Vec::new(),
            pins: vec![
                PointRef::Pin { object: 0, pin: 0, terminal: "g".into() },
                PointRef::Pin { object: 1, pin: 0, terminal: "g".into() },
            ],
        });
        let options = SolverOptions::default().with_config("limit=\"work\",work=1000000,safety_seconds=30").unwrap();
        // each reading of the clock a microsecond on: the safety limit is never reached
        let fast = solve_with_clock(&p, &options, &Steps(Cell::new(0.), 1e-6));
        let budget = fast.report.budget.unwrap();
        assert_ne!(budget.reason, StopReason::Safety);
        assert!(budget.reproducible());
        assert!(fast.report.replay_config().is_some());
        // each reading 31 seconds on: the safety limit passes at the first reading
        let slow = solve_with_clock(&p, &options, &Steps(Cell::new(0.), 31.));
        let budget = slow.report.budget.unwrap();
        assert_eq!(budget.reason, StopReason::Safety);
        assert!(!budget.reproducible());
        assert_eq!(slow.report.replay_config(), None);
        assert!(
            slow.report.notes.iter().any(|n| n.starts_with("budget:") && n.contains("not replayed")),
            "{:?}",
            slow.report.notes
        );
    }

    struct Ticks(Cell<u64>);
    impl Clock for Ticks {
        fn elapsed(&self) -> f64 {
            let n = self.0.get();
            self.0.set(n + 1);
            n as f64
        }
    }

    #[test]
    fn time_work_replay_has_the_same_admitted_prefix() {
        for seconds in 0..20 {
            let run = || {
                let mut admitted = Vec::new();
                for i in 0..30 {
                    if !permit(Step::Pivot, i) {
                        break;
                    }
                    admitted.push(i);
                }
                admitted
            };
            let (timed, report) = with(&Ticks(Cell::new(0)), RunLimit::Time(seconds as f64), None, run);
            let (replayed, again) = with(&StoppedClock, RunLimit::Work(report.work), None, run);
            assert_eq!(timed, replayed);
            assert_eq!(report.work, again.work);
        }
    }

    /// A clock that asks to be read only every so much work: it is read far less often than
    /// there are steps, the stop is still at a step, and the work it reports replays the run.
    /// So it is where a step costs more than the work between two readings, and where the work
    /// never comes to a reading and the clock is read at each 256th step.
    #[test]
    fn a_clock_read_every_so_much_work_still_replays_by_work() {
        struct Sparse(Cell<u64>, u64);
        impl Clock for Sparse {
            fn check_every(&self) -> u64 {
                self.1
            }
            fn elapsed(&self) -> f64 {
                let n = self.0.get();
                self.0.set(n + 1);
                n as f64
            }
        }
        for (every, scale) in [(100, 1), (100, 500), (u64::MAX, 1)] {
            let run = || {
                let mut admitted = Vec::new();
                for i in 0..2000u64 {
                    if !permit(Step::Route, scale * (1 + (i % 7) as usize)) {
                        break;
                    }
                    admitted.push(i);
                }
                admitted
            };
            let (all, _) = with(&StoppedClock, RunLimit::Unlimited, None, run);
            assert_eq!(all.len(), 2000);
            let mut stopped_within = false;
            for seconds in 0..12 {
                let clock = Sparse(Cell::new(0), every);
                let (timed, report) = with(&clock, RunLimit::Time(seconds as f64), None, run);
                // a reading when the budget starts and one at the first step; then one for each
                // `every` units of work and one for each 256 steps at most
                let most = 3 + report.work / every + timed.len() as u64 / 256;
                assert!(clock.0.get() <= most, "every {every}, scale {scale}: {} readings", clock.0.get());
                let (replayed, again) = with(&StoppedClock, RunLimit::Work(report.work), None, run);
                assert_eq!(timed, replayed, "every {every}, scale {scale}, limit {seconds}");
                assert_eq!(report.work, again.work);
                stopped_within |= report.reason == StopReason::Time && !timed.is_empty() && timed.len() < 2000;
            }
            assert!(stopped_within, "every {every}, scale {scale}: no time limit stopped the run part way");
        }
        // a step that costs more than the work between two readings reads the clock each time
        let clock = Sparse(Cell::new(0), 100);
        let (admitted, _) =
            with(&clock, RunLimit::Time(5.), None, || (0..50).take_while(|_| permit(Step::Route, 500)).count());
        assert_eq!(admitted, 4);
        // under a work limit the safety limit reads the clock as rarely, and changes nothing
        let run = || (0..2000).take_while(|_| permit(Step::Route, 3)).count();
        let clock = Sparse(Cell::new(0), 100);
        let (limited, report) = with(&clock, RunLimit::Work(1000), Some(1e9), run);
        let (plain, _) = with(&StoppedClock, RunLimit::Work(1000), None, run);
        assert_eq!(limited, plain);
        assert_eq!(report.reason, StopReason::Work);
        assert!(clock.0.get() <= 13, "{} readings", clock.0.get());
    }

    /// A meter admits charges up to its limit and refuses every one after; one limited by time is
    /// replayed by the work it reports, reading the clock as a level's budget does.
    #[test]
    fn a_work_meter_stops_at_its_limit_and_replays_by_its_work() {
        struct Sparse(Cell<u64>, u64);
        impl Clock for Sparse {
            fn check_every(&self) -> u64 {
                self.1
            }
            fn elapsed(&self) -> f64 {
                let n = self.0.get();
                self.0.set(n + 1);
                n as f64
            }
        }
        let run = |meter: &WorkMeter| (0..2000u64).take_while(|i| meter.permit(1 + i % 5)).count();
        // a limit of work: the charges that fit, a charge of 0 counted as 1, then none
        let meter = WorkMeter::new(&StoppedClock, RunLimit::Work(10), None);
        assert!(meter.permit(4) && meter.permit(0) && meter.permit(5));
        assert!(!meter.permit(1));
        assert!(!meter.permit(0), "a meter stopped stays stopped");
        assert_eq!(meter.report(), BudgetReport { limit: RunLimit::Work(10), work: 10, reason: StopReason::Work });
        // no limit: everything, Complete
        let meter = WorkMeter::new(&StoppedClock, RunLimit::Unlimited, None);
        assert_eq!(run(&meter), 2000);
        assert_eq!(meter.report().reason, StopReason::Complete);
        // a limit of time stops part way; its work replays it, and the clock is read sparingly
        let mut stopped_within = false;
        for every in [10, 100, u64::MAX] {
            for seconds in 0..12 {
                let clock = Sparse(Cell::new(0), every);
                let meter = WorkMeter::new(&clock, RunLimit::Time(seconds as f64), None);
                let timed = run(&meter);
                let report = meter.report();
                let most = 3 + report.work / every + timed as u64 / 256;
                assert!(clock.0.get() <= most, "every {every}: {} readings", clock.0.get());
                let again = WorkMeter::new(&StoppedClock, RunLimit::Work(report.work), None);
                assert_eq!(run(&again), timed, "every {every}, limit {seconds}");
                assert_eq!(again.report().work, report.work);
                stopped_within |= report.reason == StopReason::Time && timed > 0 && timed < 2000;
            }
        }
        assert!(stopped_within);
        // a safety limit stops it too, and says so
        let clock = Sparse(Cell::new(0), 1);
        let meter = WorkMeter::new(&clock, RunLimit::Work(1_000_000), Some(3.));
        assert!(run(&meter) < 2000);
        assert_eq!(meter.report().reason, StopReason::Safety);
        // the meter is not a level's budget
        let meter = WorkMeter::new(&StoppedClock, RunLimit::Work(1), None);
        assert!(meter.permit(1));
        assert!(!active());
        let ((), report) = with(&StoppedClock, RunLimit::Work(5), None, || assert!(permit(Step::Route, 5)));
        assert_eq!(report.work, 5);
        assert_eq!(meter.report().work, 1);
    }

    #[test]
    fn scope_restores_after_nested_solve_and_panic_and_is_thread_local() {
        let (_, report) = with(&StoppedClock, RunLimit::Work(5), None, || {
            assert!(permit(Step::Route, 2));
            let _ = std::panic::catch_unwind(|| {
                with(&StoppedClock, RunLimit::Work(0), None, || {
                    assert!(!permit(Step::Route, 1));
                    panic!("scope unwinds");
                })
            });
            assert!(permit(Step::Route, 3));
            assert!(!permit(Step::Route, 1));
            std::thread::spawn(|| assert!(!active())).join().unwrap();
        });
        assert_eq!(report.work, 5);
        assert!(!active());
    }

    /// Work that has to be done is charged and never refused, and the work reported still replays
    /// the run: a required step that passes the limit stops the next step, and one after a stop
    /// is not charged.
    #[test]
    fn required_work_is_charged_never_refused_and_replays() {
        // a run of optional steps with a required stretch in the middle, and one after it stops
        let run = || {
            let mut admitted = Vec::new();
            for i in 0..20u64 {
                if i == 5 || i == 12 {
                    let all = required(|| {
                        assert!(!stopped());
                        (0..4).all(|_| permit(Step::Resolve, 3))
                    });
                    assert!(all);
                }
                if permit(Step::Route, 2) {
                    admitted.push(i);
                }
            }
            admitted
        };
        let (all, report) = with(&StoppedClock, RunLimit::Unlimited, None, run);
        assert_eq!(all.len(), 20);
        assert_eq!(report.work, 20 * 2 + 2 * 4 * 8 * 3);
        // a limit inside the first required stretch stops the step after it; the second is not
        // charged
        let (cut, report) = with(&StoppedClock, RunLimit::Work(20), None, run);
        assert_eq!(cut, vec![0, 1, 2, 3, 4]);
        assert_eq!(report.work, 5 * 2 + 4 * 8 * 3);
        assert_eq!(report.reason, StopReason::Work);
        let (again, replayed) = with(&StoppedClock, RunLimit::Work(report.work), None, run);
        assert_eq!(again, cut);
        assert_eq!(replayed.work, report.work);
        // a limit between the two stretches: the run up to it replays by the work reported
        for limit in [120, 121, 130, 140] {
            let (cut, report) = with(&StoppedClock, RunLimit::Work(limit), None, run);
            let (again, replayed) = with(&StoppedClock, RunLimit::Work(report.work), None, run);
            assert_eq!((again, replayed.work), (cut, report.work), "limit {limit}");
        }
        // without a budget, nothing
        assert!(required(|| permit(Step::Route, 1)));
    }

    /// A product of two counts is charged as it is made in `u64`, past what a 32-bit `usize`
    /// holds: 65,536 pins squared is 2^32, not `u32::MAX`.
    #[test]
    fn a_product_of_counts_is_charged_in_u64() {
        // the same on any target
        assert_eq!(product(65_536, 65_536), 1u64 << 32);
        // the largest counts saturate where u64 does: on a 64-bit target, but not on a 32-bit one,
        // whose largest count squared fits
        let max = usize::MAX as u64;
        let squared = if max > u64::from(u32::MAX) { u64::MAX } else { max * max };
        assert_eq!(product(usize::MAX, usize::MAX), squared);
        let weight = Step::Structure.weight();
        let big = product(65_536, 65_536);
        let ((), report) =
            with(&StoppedClock, RunLimit::Unlimited, None, || assert!(permit_size(Step::Structure, big)));
        assert_eq!(report.work, weight * (1u64 << 32));
        // a count charges as before
        let ((), report) = with(&StoppedClock, RunLimit::Unlimited, None, || assert!(permit(Step::Structure, 7)));
        assert_eq!(report.work, weight * 7);
    }

    #[test]
    fn safety_stop_is_explicit_and_latched() {
        let clock = Ticks(Cell::new(0));
        let (_, report) = with(&clock, RunLimit::Work(100), Some(2.0), || {
            assert!(permit(Step::Route, 1));
            assert!(!permit(Step::Route, 1));
            let reads = clock.0.get();
            assert!(!permit(Step::Route, 1));
            assert_eq!(clock.0.get(), reads);
        });
        assert_eq!(report.reason, StopReason::Safety);
        assert!(!report.reproducible());
    }

    #[test]
    fn full_solve_replays_at_stage_and_inner_loop_boundaries() {
        use crate::resolve::tests::{fact, instance, problem_of};
        use crate::{solve_with_clock, SolverOptions};
        use rnl_runtime::problem::{sig2, Axis, FactKind, PointRef};
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![
                fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 4.0 }),
                fact(FactKind::Place { at: PointRef::Origin(1), axis: Axis::Y, value: 3.0 }),
                fact(FactKind::Align { axis: Axis::X, members: vec![PointRef::Origin(0), PointRef::Origin(1)] }),
            ],
        );
        p.version = "0.4".into();
        p.facts.push(fact(FactKind::Orient { object: 0, code: rnl_runtime::geom::Orient::R0 }));
        p.orient_lists.push((3, vec![rnl_runtime::geom::Orient::R0, rnl_runtime::geom::Orient::MY]));
        p.facts.push(fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 4.0000015 }));
        p.facts.push(fact(FactKind::Place {
            at: PointRef::Pin { object: 0, pin: 0, terminal: "g".into() },
            axis: Axis::Y,
            value: 2.0,
        }));
        p.routes.push(rnl_runtime::problem::RouteIntent {
            tree: true,
            net: "n".into(),
            mode: "auto".into(),
            style: Vec::new(),
            wires: Vec::new(),
            pins: vec![
                PointRef::Pin { object: 0, pin: 0, terminal: "g".into() },
                PointRef::Pin { object: 1, pin: 0, terminal: "g".into() },
            ],
        });
        for seconds in (0..30).chain([40, 60, 100, 200, 500]) {
            let options = SolverOptions { run_limit: Some(RunLimit::Time(seconds as f64)), ..SolverOptions::default() };
            let timed = solve_with_clock(&p, &options, &Ticks(Cell::new(0)));
            let work = timed.report.budget.unwrap().work;
            // with where the lines layout's group-tree start stopped and where the search ended,
            // which its work does not tell
            let reported = SolverOptions::parse(timed.report.canonical_options.as_deref().unwrap()).unwrap();
            let (tree_work, search_work) = (reported.tree_work, reported.search_work);
            let replay = SolverOptions {
                run_limit: Some(RunLimit::Work(work)),
                time_limit: None,
                tree_work,
                search_work,
                ..options
            };
            let again = solve_with_clock(&p, &replay, &StoppedClock);
            assert_eq!(timed.solution, again.solution, "cutoff {seconds}, work {work}");
            assert_eq!(timed.report.kept, again.report.kept);
            assert_eq!(timed.report.discarded, again.report.discarded);
            let mut drawn = vec![rnl_runtime::previous::Drawn { at: [None, None], orient: None }; p.objects.len()];
            for placed in &timed.solution.placements {
                drawn[placed.object] = rnl_runtime::previous::Drawn { at: [placed.x, placed.y], orient: placed.orient };
            }
            for &f in &timed.report.kept {
                assert_eq!(
                    crate::problem_fact_holds_as_drawn(&p, &drawn, f, 1.00001e-6),
                    Some(true),
                    "kept fact {f}, cutoff {seconds}"
                );
            }
            let written = |s: &crate::Solved| {
                let hash = sig2(&p, s.report.canonical_options.as_ref().unwrap());
                rnl_runtime::solution::write_record(&p, &s.solution, crate::AUTHOR, &hash).record
            };
            assert_eq!(written(&timed), written(&again), "record cutoff {seconds}");
        }
    }

    #[test]
    fn table_expansion_stops_without_materializing_its_cartesian_product() {
        use crate::resolve::tests::{fact, point, problem_of};
        use rnl_runtime::problem::{Axis, FactKind, PointRef, TableCell};
        let row = |object| TableCell::List(vec![TableCell::Point(PointRef::Origin(object)); 5000]);
        let p = problem_of(
            vec![point(), point()],
            vec![fact(FactKind::Table { axis: Axis::X, rows: TableCell::List(vec![row(0), row(1)]) })],
        );
        let (model, report) =
            with(&StoppedClock, RunLimit::Work(32), None, || crate::model::Model::new(&p, crate::rational::int(0)));
        assert_eq!(report.reason, StopReason::Work);
        assert_eq!(report.work, 32);
        assert!(model.unfinished.contains(&0));
        assert!(model.units[0].fixed.is_empty());
    }

    #[test]
    fn routing_time_cutoff_after_expansions_replays_the_complete_record() {
        use crate::resolve::tests::{fact, instance, problem_of};
        use rnl_runtime::problem::{sig2, Axis, FactKind, PointRef, RouteIntent};
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![
                fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 0.0 }),
                fact(FactKind::Place { at: PointRef::Origin(1), axis: Axis::X, value: 20.0 }),
            ],
        );
        p.version = "0.4".into();
        p.routes.push(RouteIntent {
            tree: true,
            net: "n".into(),
            mode: "auto".into(),
            style: vec![],
            wires: vec![],
            pins: (0..2).map(|object| PointRef::Pin { object, pin: 0, terminal: "g".into() }).collect(),
        });
        for seconds in 0..400 {
            let options = crate::SolverOptions {
                objectives: crate::Objectives::none(),
                run_limit: Some(RunLimit::Time(f64::from(seconds))),
                ..Default::default()
            };
            let timed = crate::solve_with_clock(&p, &options, &Ticks(Cell::new(0)));
            let report = timed.report.budget.unwrap();
            if report.reason != StopReason::Time || timed.report.work.astar_expansions == 0 {
                continue;
            }
            // with where the search ended, which its work does not tell
            let search_work =
                crate::SolverOptions::parse(timed.report.canonical_options.as_deref().unwrap()).unwrap().search_work;
            let replay = crate::solve(
                &p,
                &crate::SolverOptions { run_limit: Some(RunLimit::Work(report.work)), search_work, ..options },
            );
            let written = |s: &crate::Solved| {
                rnl_runtime::solution::write_record(
                    &p,
                    &s.solution,
                    crate::AUTHOR,
                    &sig2(&p, s.report.canonical_options.as_ref().unwrap()),
                )
                .record
            };
            assert_eq!(written(&timed), written(&replay));
            assert!(timed.report.unrouted.is_empty());
            return;
        }
        panic!("the test must interrupt a route after at least one A* expansion");
    }

    #[test]
    fn observer_nested_public_calls_cannot_consume_the_outer_budget() {
        struct Nested;
        impl Clock for Nested {
            fn elapsed(&self) -> f64 {
                0.0
            }
            fn progress(&self, _: BudgetProgress) {
                use crate::resolve::tests::{fact, point, problem_of};
                use rnl_runtime::problem::{Axis, FactKind, PointRef};
                let mut p = problem_of(
                    vec![point()],
                    vec![fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 4.0 })],
                );
                p.version = "0.4".into();
                let options = crate::SolverOptions::without_time_limit();
                assert_eq!(crate::solve(&p, &options).report.kept, vec![0]);
                assert_eq!(crate::resolve(&p, &options).kept, vec![0]);
                let stopped =
                    crate::resolve(&p, &crate::SolverOptions { run_limit: Some(RunLimit::Work(0)), ..options });
                assert_eq!(stopped.budget.unwrap().work, 0);
            }
        }
        let (_, report) = with(&Nested, RunLimit::Work(20001), None, || {
            assert!(permit(Step::Pivot, 10_000));
            assert!(permit(Step::Route, 1));
        });
        assert_eq!(report.work, 20001);
        assert_eq!(report.reason, StopReason::Complete);
    }
}
