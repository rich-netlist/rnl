//! A subcircuit in an included file that begins with its `.subckt`, solved with a dot to place: the
//! file gets its header on line 2, after a line of the comment marker alone that the writer puts in
//! front (line 1 of a file carries no RNL, 2.2), and its record with the dot. The check that the
//! record reads back maps the lines of the file around that new line.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

const MAIN: &str = "* main\n\
    * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
    .include \"lib.inc\"\n\
    X1 a 0 cell\nR9 a 0 1k\n\
    * @RNL { #R9 @PLACE(0, 0) }\n\
    .end\n";

/// The subcircuit on line 1, and a ROUTE that joins three pins at one point, which the solve marks
/// with a dot.
const LIB: &str = ".subckt cell a g\n\
    R1 a b 1k\nR2 b g 1k\nR3 b g 1k\n\
    * @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\n\
    .ends\n";

#[test]
fn a_subcircuit_of_an_included_file_that_begins_with_it_is_written_with_its_dots() {
    let files = MemoryProvider::new().with("/w/main.sp", MAIN).with("/w/lib.inc", LIB);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/main.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() })
        .expect("the level of the included file is written");
    assert_eq!(run.errors, 0);
    let lib = &run.files.iter().find(|f| f.path.ends_with("lib.inc")).expect("lib.inc written").text;
    let lines: Vec<&str> = lib.lines().collect();
    assert_eq!(lines[0], "*", "{lib}");
    assert!(lines[1].starts_with("* @RNL(type=\"header\")"), "{lib}");
    assert_eq!(lines[2], ".subckt cell a g", "{lib}");
    assert!(lib.contains("$JUNCTION @ATTACH"), "the dot is written\n{lib}");
}
