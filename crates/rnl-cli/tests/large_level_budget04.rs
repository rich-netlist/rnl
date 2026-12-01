//! Regression tests for #1024: large 0.4 levels finish `preview` and `solve` within their
//! configured time limits without running far past `seconds` in resolve, structure, or tree.

use std::path::Path;
use std::time::Instant;

use rnl_cli::preview::preview;
use rnl_cli::solve::{solve_with_clock, SolveOptions, WallClock};
use rnl_runtime::source::MemoryProvider;
use rnl_solver::SolverOptions;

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
        let col = if row % 2 == 0 { i % cols } else { cols - 1 - (i % cols) };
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

#[test]
fn large_placed_grid_preview_finishes_within_time_limit() {
    let n = if cfg!(debug_assertions) { 400 } else { 800 };
    let text = grid_netlist(n, 0);
    let files = MemoryProvider::new().with("/w/grid.sp", &text);
    let options = SolveOptions {
        solver: SolverOptions::default().with_config(r#"limit="time",seconds=10"#).unwrap(),
        ..Default::default()
    };
    let started = Instant::now();
    let shown = preview("/w/grid.sp", &files, &options, &WallClock::new(), &|_| true).unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(shown.report.errors, 0, "{:?}", shown.report.notes);
    assert_eq!(shown.document.levels.len(), 1);
    assert_eq!(shown.report.levels[0].facts.len(), 3 * n);
    assert!(shown.report.levels[0].facts.iter().all(|f| f.status == "kept" && f.holds == Some(true)));
    let ceiling = if cfg!(debug_assertions) { 15.0 } else { 5.0 };
    assert!(elapsed < ceiling, "preview of {n} placed resistors took {elapsed:.2}s (ceiling {ceiling:.1}s)");
}

#[test]
fn large_partially_placed_grid_respects_short_time_limit() {
    let n = if cfg!(debug_assertions) { 400 } else { 800 };
    let text = grid_netlist(n, 10);
    let files = MemoryProvider::new().with("/w/partial.sp", &text);
    let options = SolveOptions {
        solver: SolverOptions::default().with_config(r#"limit="time",seconds=2"#).unwrap(),
        ..Default::default()
    };
    let started = Instant::now();
    let run = solve_with_clock(Path::new("/w/partial.sp"), &files, &options, &WallClock::new()).unwrap();
    let elapsed = started.elapsed().as_secs_f64();
    assert_eq!(run.errors, 0);
    assert_eq!(run.levels.len(), 1);
    assert!(!run.levels[0].solved.solution.placements.is_empty());
    let ceiling = if cfg!(debug_assertions) { 15.0 } else { 4.0 };
    assert!(elapsed < ceiling, "solve of {n} partially placed resistors took {elapsed:.2}s (ceiling {ceiling:.1}s)");
}
