//! A level whose absolute coordinates on an axis are solved in a frame shifted by the first of them
//! keeps the others where they are written: an axis whose coordinates the shift does not keep
//! exactly is solved as written, and coordinates at this implementation's limit, 1,000,000 units from 0
//! (1.6), are moved back where they are written.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

/// The coordinates `x, y` that the solve writes for each of `objects`, in a level of three
/// resistors with the statements `body`, and how many facts it discards.
fn placed(body: &str, objects: &[&str]) -> (Vec<String>, usize) {
    let text = format!("* t\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\nR2 b c 1k\nR3 c 0 1k\n* @RNL {{ {body} }}\n.end\n");
    let files = MemoryProvider::new().with("/w/t.sp", &text);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).expect("solved");
    let discarded = run.levels.iter().map(|l| l.solved.report.discarded.len()).sum();
    let written = &run.files.iter().find(|f| f.path.ends_with("t.sp")).expect("t.sp written").text;
    let generated = written.split("type=\"generated\"").nth(1).expect("a record of the solver");
    let at = objects
        .iter()
        .map(|object| {
            let at =
                generated.find(&format!("{object} @PLACE(")).unwrap_or_else(|| panic!("{object} placed\n{written}"));
            let rest = &generated[at + object.len() + " @PLACE(".len()..];
            rest[..rest.find(')').unwrap()].to_string()
        })
        .collect();
    (at, discarded)
}

#[test]
fn coordinates_that_a_large_shift_would_round_are_kept() {
    let (at, _) = placed(
        // 0.1000000000000001 less the least, -999999.3, is not a float: moved and back, it would
        // be 0.1
        "#R1 @PLACE(x=0.1000000000000001); #R2 @PLACE(x=0.2); {#R1 #R2} @ALIGN(\"x\",priority=\"low\"); \
         #R3 @PLACE(x=-999999.3)",
        &["#R1", "#R2", "#R3"],
    );
    assert!(at[0].starts_with("0.1000000000000001,"), "{at:?}");
    assert!(at[1].starts_with("0.2,"), "{at:?}");
    assert!(at[2].starts_with("-999999.3,"), "{at:?}");
}

#[test]
fn a_distance_that_a_large_shift_would_round_away_holds() {
    let (at, discarded) = placed(
        // less the least, of R1, 0.1000000000000001 would be 999999.8000000000000001, which is not
        // a float: moved and back, R2 would be at 0.1
        "#R3 @PLACE(0, 0); #R2 @PLACE(0.1000000000000001, 0); \
         {#R3 #R2} @DISTANCE(\"left-to-right\", min=0.1000000000000001, max=0.1000000000000001); \
         #R1 @PLACE(-999999.7, 0)",
        &["#R2", "#R3"],
    );
    assert_eq!(at, vec!["0.1000000000000001, 0".to_string(), "0, 0".to_string()]);
    assert_eq!(discarded, 0);
}

#[test]
fn coordinates_at_the_implementation_limit_are_kept() {
    let (at, _) = placed("#R1 @PLACE(1e6, 0); #R2 @PLACE(-1e6, 0)", &["#R1", "#R2"]);
    assert_eq!(at, vec!["1000000, 0".to_string(), "-1000000, 0".to_string()]);
}
