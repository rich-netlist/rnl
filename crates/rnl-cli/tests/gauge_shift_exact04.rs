//! A level whose absolute coordinates on an axis are solved in a frame shifted by the first of them
//! keeps the others where they are written: an axis whose coordinates the shift does not keep
//! exactly, or carries past the range of a float, is solved as written.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

/// The coordinates `x, y` that the solve writes for each of `objects`, in a level of three
/// resistors with the statements `body`.
fn placed(body: &str, objects: &[&str]) -> Vec<String> {
    let text = format!("* t\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\nR2 b c 1k\nR3 c 0 1k\n* @RNL {{ {body} }}\n.end\n");
    let files = MemoryProvider::new().with("/w/t.sp", &text);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).expect("solved");
    let written = &run.files.iter().find(|f| f.path.ends_with("t.sp")).expect("t.sp written").text;
    let generated = written.split("type=\"generated\"").nth(1).expect("a record of the solver");
    objects
        .iter()
        .map(|object| {
            let at =
                generated.find(&format!("{object} @PLACE(")).unwrap_or_else(|| panic!("{object} placed\n{written}"));
            let rest = &generated[at + object.len() + " @PLACE(".len()..];
            rest[..rest.find(')').unwrap()].to_string()
        })
        .collect()
}

#[test]
fn coordinates_that_a_large_shift_would_round_are_kept() {
    let at = placed(
        "#R1 @PLACE(x=0.1); #R2 @PLACE(x=0.2); {#R1 #R2} @ALIGN(\"x\",priority=\"low\"); #R3 @PLACE(x=10000000000000000)",
        &["#R1", "#R2", "#R3"],
    );
    assert!(at[0].starts_with("0.1,"), "{at:?}");
    assert!(at[1].starts_with("0.2,"), "{at:?}");
    assert!(at[2].starts_with("10000000000000000,"), "{at:?}");
}

#[test]
fn a_distance_that_a_large_shift_would_round_away_holds() {
    let at = placed(
        "#R3 @PLACE(0, 0); #R2 @PLACE(0.4, 0); {#R3 #R2} @DISTANCE(\"left-to-right\", min=0.4, max=0.4); #R1 @PLACE(1e16, 0)",
        &["#R2", "#R3"],
    );
    assert_eq!(at, vec!["0.4, 0".to_string(), "0, 0".to_string()]);
}

#[test]
fn coordinates_that_a_shift_would_carry_past_the_range_of_a_float_are_kept() {
    let at = placed("#R1 @PLACE(1e308, 0); #R2 @PLACE(-1e308, 0)", &["#R1", "#R2"]);
    let ten = format!("1{}", "0".repeat(308));
    assert_eq!(at, vec![format!("{ten}, 0"), format!("-{ten}, 0")]);
}
