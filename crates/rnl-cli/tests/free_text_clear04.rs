//! A symbol that a free text lies on is put clear of it where the text stays, at its point: when
//! the facts move the point with the symbol on an axis, on the other. A text written at a position
//! of an object is that object's, not a free text, and asks nothing of it.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions, SolveRun};

/// The level of `devices` with the record `body` solved, and the text written.
fn solved(devices: &str, body: &str) -> (SolveRun, String) {
    let text =
        format!("* t\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n{devices}* @RNL {{\n{body}\n* }}\n.end\n");
    let files = MemoryProvider::new().with("/w/t.sp", &text);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).expect("solved");
    let written = run.files.iter().find(|f| f.path.ends_with("t.sp")).expect("t.sp written").text.clone();
    (run, written)
}

/// The coordinates that the record of the solver gives `object`.
fn at(written: &str, object: &str) -> (f64, f64) {
    let generated = written.split("type=\"generated\"").nth(1).expect("a record of the solver");
    let start = generated.find(&format!("{object} @PLACE(")).unwrap_or_else(|| panic!("{object} placed\n{written}"));
    let rest = &generated[start + object.len() + " @PLACE(".len()..];
    let (x, y) = rest[..rest.find(')').unwrap()].split_once(", ").unwrap();
    (x.parse().unwrap(), y.parse().unwrap())
}

#[test]
fn a_symbol_aligned_with_the_point_of_a_free_text_is_put_clear_of_it_on_the_other_axis() {
    // a wide flat symbol, and a text at a point aligned with it on y: put apart on y, they would
    // move together and still meet
    let (_, written) = solved(
        "R1 a b 1k\n",
        "* $C = @DEFINE-SYMBOL(box=[-8,-1,8,1]) { @RECTANGLE {(-8,-1) (8,1)} };\n\
         * #R1 @SET-SYMBOL $C; #R1 @ORIENT(\"R0\");\n\
         * %p = (0,_); %t = %p @TEXT(\"hello\",halign=\"middle\",valign=\"middle\");\n\
         * {%p #R1} @ALIGN(\"y\")",
    );
    let (r1, p) = (at(&written, "#R1"), at(&written, "%p"));
    assert_eq!(r1.1, p.1, "aligned\n{written}");
    assert_eq!(p.0, 0.0, "{written}");
    // the text is centred at the point: the symbol's box, 8 either side of its origin, is off it
    assert!(r1.0.abs() > 8.0, "R1 at {r1:?}, the text at {p:?}\n{written}");
}

#[test]
fn a_text_at_a_position_of_a_symbol_asks_nothing_of_the_symbol() {
    // both symbols held by their facts: a free text would leave a relation to put R1 clear of it
    // out, but this text is R1's
    let (run, written) = solved(
        "R1 a b 1k\nR2 b 0 1k\n",
        "* #R1 @PLACE(0, 0); #R2 @PLACE(10, 0); #R1::position @TEXT(\"R1\", dx=0, dy=0)",
    );
    let notes: Vec<&String> = run.levels.iter().flat_map(|l| &l.solved.report.notes).collect();
    assert!(!notes.iter().any(|n| n.contains("free text")), "{notes:?}\n{written}");
}
