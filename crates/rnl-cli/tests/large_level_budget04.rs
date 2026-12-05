//! Deterministic regression tests for #1024: large 0.4 levels respect both time limits (measured
//! on a stepping test clock, never wall time) and work limits across `preview` and `solve`,
//! stopping promptly once the limit is reached while keeping valid placements and every kept fact.

use std::cell::Cell;
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::preview::preview;
use rnl_solve::solve::{solve_with_clock, SolveOptions};
use rnl_solver::{problem_fact_holds_as_drawn, Clock, SolverOptions, StopReason, StoppedClock};

/// A deterministic clock advancing by `step` seconds on every reading (`check_every = 0`).
struct StepClock {
    step: f64,
    limit: f64,
    reads: Cell<u64>,
    reads_after_limit: Cell<u64>,
}

impl StepClock {
    fn new(step: f64, limit: f64) -> Self {
        Self { step, limit, reads: Cell::new(0), reads_after_limit: Cell::new(0) }
    }

    fn reads(&self) -> u64 {
        self.reads.get()
    }

    fn reads_after_limit(&self) -> u64 {
        self.reads_after_limit.get()
    }
}

impl Clock for StepClock {
    fn elapsed(&self) -> f64 {
        let n = self.reads.get();
        let now = n as f64 * self.step;
        self.reads.set(n + 1);
        if now >= self.limit {
            self.reads_after_limit.set(self.reads_after_limit.get() + 1);
        }
        now
    }
}

fn grid_netlist(n: usize, unplaced_every: usize) -> String {
    let cols = (n as f64).sqrt().ceil() as usize;
    let mut lines = vec![
        format!("* Grid of {n} resistors"),
        r#"* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }"#.to_string(),
    ];
    for i in 0..n {
        lines.push(format!("R{i} n{i} n{} 1k", (i + 1) % n));
    }
    lines.push("* @RNL {".to_string());
    let mut stmts = Vec::new();
    for i in 0..n {
        if unplaced_every > 0 && i % unplaced_every == 0 {
            continue;
        }
        let row = i / cols;
        let col = if row.is_multiple_of(2) { i % cols } else { cols - 1 - (i % cols) };
        stmts.push(format!(r#"#R{i} @PLACE({}, {}) => @ORIENT("R0")"#, col * 12, row * 10));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        stmts.push(format!("&n{j} @WIRE {{#R{i}::n #R{j}::p}}"));
    }
    let last = stmts.len().saturating_sub(1);
    for (idx, s) in stmts.into_iter().enumerate() {
        let sep = if idx < last { ";" } else { "" };
        lines.push(format!("*   {s}{sep}"));
    }
    lines.push("* }".to_string());
    lines.push(".end".to_string());
    lines.join("\n") + "\n"
}

fn assert_kept_facts_hold(level: &rnl_solve::solve::SolvedLevel) {
    let p = &level.problem;
    let mut drawn = vec![rnl_runtime::previous::Drawn { at: [None, None], orient: None }; p.objects.len()];
    for placed in &level.solved.solution.placements {
        drawn[placed.object] = rnl_runtime::previous::Drawn { at: [placed.x, placed.y], orient: placed.orient };
    }
    for &f in &level.solved.report.kept {
        assert_eq!(
            problem_fact_holds_as_drawn(p, &drawn, f, 1.00001e-6),
            Some(true),
            "kept fact {f} failed on drawn solution"
        );
    }
}

fn parse_budget_work(notes: &[String]) -> Option<u64> {
    notes.iter().find_map(|n| {
        let rest = n.strip_prefix("budget: ")?;
        rest.split_whitespace().next()?.parse::<u64>().ok()
    })
}

#[test]
fn large_placed_grid_preview_stops_on_time_limit() {
    let n = 400;
    let text = grid_netlist(n, 0);
    let files = MemoryProvider::new().with("/w/grid.sp", &text);
    let options = SolveOptions {
        solver: SolverOptions::default().with_config(r#"limit="time",seconds=10"#).unwrap(),
        ..Default::default()
    };
    // 10_000 readings reaches 10.0s inside `tree` (after `resolve` and `structure`), so the
    // solver must stop on Time, keep all placed facts, and stop reading the clock promptly.
    let step = 0.001;
    let clock = StepClock::new(step, 10.0);
    let shown = preview("/w/grid.sp", &files, &options, &clock, &|_| true).unwrap();
    assert_eq!(shown.report.errors, 0, "{:?}", shown.report.notes);
    assert_eq!(shown.document.levels.len(), 1);
    assert!(!shown.document.levels[0].empty);
    assert!(!shown.document.levels[0].hits.is_empty());
    let level_report = &shown.report.levels[0];
    assert_eq!(level_report.facts.len(), 3 * n);
    assert!(level_report.facts.iter().all(|f| f.status == "kept" && f.holds == Some(true)));
    assert!(
        level_report.notes.iter().any(|note| note.starts_with("budget:") && note.contains("stopped: Time")),
        "expected Time stop note, got {:?}",
        level_report.notes
    );
    assert!(clock.reads() > 0 && clock.reads() <= 10_016, "unexpected reads: {}", clock.reads());
    assert!(clock.reads_after_limit() <= 16, "clock read {} times after limit", clock.reads_after_limit());
}

#[test]
fn large_placed_grid_preview_stops_on_work_limit() {
    let n = 400;
    let work_limit = 30_000_000u64;
    let text = grid_netlist(n, 0);
    let files = MemoryProvider::new().with("/w/grid.sp", &text);
    let cfg = format!(r#"limit="work",work={work_limit}"#);
    let options = SolveOptions { solver: SolverOptions::default().with_config(&cfg).unwrap(), ..Default::default() };
    let shown = preview("/w/grid.sp", &files, &options, &StoppedClock, &|_| true).unwrap();
    assert_eq!(shown.report.errors, 0, "{:?}", shown.report.notes);
    assert_eq!(shown.document.levels.len(), 1);
    assert!(!shown.document.levels[0].empty);
    assert!(!shown.document.levels[0].hits.is_empty());
    let level_report = &shown.report.levels[0];
    assert_eq!(level_report.facts.len(), 3 * n);
    assert!(level_report.facts.iter().all(|f| f.status == "kept" && f.holds == Some(true)));
    assert!(
        level_report.notes.iter().any(|note| note.starts_with("budget:") && note.contains("stopped: Work")),
        "expected Work stop note, got {:?}",
        level_report.notes
    );
    let used = parse_budget_work(&level_report.notes).expect("budget work note present");
    assert!(used <= work_limit, "used {used} work units past limit {work_limit}");
}

#[test]
fn large_partially_placed_grid_stops_on_time_limit() {
    let n = 400;
    let text = grid_netlist(n, 10);
    let files = MemoryProvider::new().with("/w/partial.sp", &text);
    let options = SolveOptions {
        solver: SolverOptions::default().with_config(r#"limit="time",seconds=2"#).unwrap(),
        ..Default::default()
    };
    // 10_000 readings reaches 2.0s inside `tree` (after `resolve` and `structure`).
    let step = 0.0002;
    let clock = StepClock::new(step, 2.0);
    let run = solve_with_clock(Path::new("/w/partial.sp"), &files, &options, &clock).unwrap();
    assert_eq!(run.errors, 0);
    assert_eq!(run.levels.len(), 1);
    let level = &run.levels[0];
    let budget = level.solved.report.budget.expect("0.4 budget report");
    assert_eq!(budget.reason, StopReason::Time, "{:?}", level.solved.report.notes);
    assert!(
        level.solved.report.notes.iter().any(|note| note.starts_with("budget:") && note.contains("stopped: Time")),
        "{:?}",
        level.solved.report.notes
    );
    assert!(!level.solved.solution.placements.is_empty());
    assert!(!level.solved.report.kept.is_empty());
    assert_kept_facts_hold(level);
    assert!(clock.reads() > 0 && clock.reads() <= 10_016, "unexpected reads: {}", clock.reads());
    assert!(clock.reads_after_limit() <= 16, "clock read {} times after limit", clock.reads_after_limit());
}

#[test]
fn large_partially_placed_grid_stops_on_work_limit() {
    let n = 400;
    let work_limit = 30_000_000u64;
    let text = grid_netlist(n, 10);
    let files = MemoryProvider::new().with("/w/partial.sp", &text);
    let cfg = format!(r#"limit="work",work={work_limit}"#);
    let options = SolveOptions { solver: SolverOptions::default().with_config(&cfg).unwrap(), ..Default::default() };
    let run = solve_with_clock(Path::new("/w/partial.sp"), &files, &options, &StoppedClock).unwrap();
    assert_eq!(run.errors, 0);
    assert_eq!(run.levels.len(), 1);
    let level = &run.levels[0];
    let budget = level.solved.report.budget.expect("0.4 budget report");
    assert_eq!(budget.reason, StopReason::Work, "{:?}", level.solved.report.notes);
    assert!(budget.work <= work_limit, "used {} work units past limit {work_limit}", budget.work);
    assert!(
        level.solved.report.notes.iter().any(|note| note.starts_with("budget:") && note.contains("stopped: Work")),
        "{:?}",
        level.solved.report.notes
    );
    assert!(!level.solved.solution.placements.is_empty());
    assert!(!level.solved.report.kept.is_empty());
    assert_kept_facts_hold(level);
}
