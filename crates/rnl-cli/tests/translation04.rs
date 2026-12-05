//! A level drawn wherever its absolute coordinates put it: with one absolute coordinate, the record
//! written for any value of it is the same drawing, moved, and so it is when every absolute
//! coordinate moves by steps of the grid.
use std::collections::BTreeMap;
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};
use rnl_solver::SolverOptions;

/// A level of two resistors and a capacitor in a row and a title that no fact places, `extra` at
/// the end of its record.
fn level(extra: &str) -> String {
    format!(
        "* t\n* @RNL(type=\"header\") {{ @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }}\n\
         R1 a b 1k\nR2 b c 1k\nC1 c 0 1p\n\
         * @RNL {{\n*   {{#R1 #R2 #C1}} @ORDER(\"left-to-right\");\n*   (_, _) @TEXT(\"a title\") => %title{extra}\n* }}\n.end\n"
    )
}

/// The places of the record of the solver written for the level, by what it places.
fn places(extra: &str) -> BTreeMap<String, (f64, f64)> {
    let files = MemoryProvider::new().with("t.sp", &level(extra));
    let solver = SolverOptions { safety_seconds: None, ..SolverOptions::without_time_limit() };
    let run = solve(Path::new("t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).unwrap();
    assert_eq!(run.errors, 0);
    let text = &run.files[0].text;
    let record = &text[text.rfind("type=\"generated\"").expect("a record of the solver")..];
    let mut out = BTreeMap::new();
    for line in record.lines() {
        let Some((what, rest)) = line.trim_start_matches(['*', ' ']).split_once(" @PLACE(") else { continue };
        let Some((xy, _)) = rest.split_once(')') else { continue };
        let Some((x, y)) = xy.split_once(", ") else { continue };
        out.insert(what.to_string(), (x.parse().unwrap(), y.parse().unwrap()));
    }
    assert!(out.contains_key("#R1"), "{record}");
    out
}

/// The places moved so that `#R1` is at the origin.
fn relative(places: &BTreeMap<String, (f64, f64)>) -> BTreeMap<String, (f64, f64)> {
    let (x0, y0) = places["#R1"];
    places.iter().map(|(k, (x, y))| (k.clone(), (x - x0, y - y0))).collect()
}

#[test]
fn the_record_for_any_value_of_the_one_absolute_coordinate_is_the_same_drawing_moved() {
    let free = places("");
    for (x, y) in [(0.0, 0.0), (24.0, 0.0), (-11.0, 3.0)] {
        let placed = places(&format!(";\n*   #R1 @PLACE({x}, {y})"));
        assert_eq!(placed["#R1"], (x, y));
        assert_eq!(relative(&placed), relative(&free), "R1 at ({x}, {y})");
    }
}

#[test]
fn the_record_when_every_absolute_coordinate_moves_by_steps_of_the_grid_is_the_same_drawing_moved() {
    let first = places(";\n*   #R1 @PLACE(3, 1);\n*   #C1 @PLACE(17, 2)");
    let other = places(";\n*   #R1 @PLACE(10, -2);\n*   #C1 @PLACE(24, -1)");
    let moved: BTreeMap<String, (f64, f64)> = first.iter().map(|(k, (x, y))| (k.clone(), (x + 7.0, y - 3.0))).collect();
    assert_eq!(other, moved);
}

/// A point on a wire as the level's one absolute coordinate, off the grid: moving the point alone
/// would slant the segments it ends, so the coordinate is kept; the point is where it is written,
/// and every segment of the drawn wire that ends at it is horizontal or vertical.
#[test]
fn a_point_on_a_wire_as_the_one_coordinate_keeps_the_segments_at_it_straight() {
    let files = MemoryProvider::new().with("t.sp", &level(";\n*   %p = (0.5, 0.25);\n*   &b @WIRE {#R1:2 %p #R2:1}"));
    let solver = SolverOptions { safety_seconds: None, ..SolverOptions::without_time_limit() };
    let run = solve(Path::new("t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).unwrap();
    assert_eq!(run.errors, 0);
    let solved = &run.files[0].text;
    let read = rnl_solve::interpret_file(
        Path::new("t.sp"),
        None,
        &MemoryProvider::new().with("t.sp", solved),
        &rnl_runtime::Options::default(),
    )
    .unwrap();
    let lv = &read.model.levels[0];
    let point = (0.5, 0.25);
    let mut ends = 0;
    for wire in lv.wires.iter().filter(|w| w.nets == ["b"]) {
        for pair in wire.points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a == point || b == point {
                ends += 1;
                assert!(a.0 == b.0 || a.1 == b.1, "a slanted segment {a:?} to {b:?}\n{solved}");
            }
        }
    }
    assert!(ends > 0, "the wire passes the point\n{solved}");
}
