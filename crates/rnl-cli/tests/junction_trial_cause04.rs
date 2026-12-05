//! A dot placed in a subcircuit of an included file, whose record has an error with an upstream
//! cause (7.2), in a document where another file has errors first. A trial reads the level's file
//! alone, so its diagnostics are numbered apart from those of the whole reading, and an error the
//! file already had is the same error with the same cause, not a new one.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

const MAIN: &str = "* test\n\
    * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
    .include \"other.inc\"\n\
    .include \"dot.inc\"\n\
    X1 a 0 cell\nR9 a 0 1k\n\
    * @RNL { #R9 @PLACE(0, 0) }\n\
    .end\n";

/// Two errors, read before those of `dot.inc` in the whole document.
const OTHER: &str = "* other\n.subckt unused a b\nR1 a b 1k\n\
    * @RNL { #NoThing @PLACE(1, 2); #MISSING @PLACE(3, 4) }\n\
    .ends\n";

/// A ROUTE that joins three pins at one point, which the solve marks with a dot, and `%bad`, which
/// fails because `%missing` is not found: its error has that one as its cause.
const DOT: &str = "* included\n.subckt cell a g\n\
    R1 a b 1k\nR2 b g 1k\nR3 b g 1k\n\
    * @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT; %bad = %missing; %bad @PLACE(10, 5) }\n\
    .ends\n";

#[test]
fn an_error_with_a_cause_that_the_file_already_had_does_not_block_its_dots() {
    let files = MemoryProvider::new().with("/w/main.sp", MAIN).with("/w/other.inc", OTHER).with("/w/dot.inc", DOT);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/main.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() })
        .expect("the level of the included file is written");
    let dot = &run.files.iter().find(|f| f.path.ends_with("dot.inc")).expect("dot.inc written").text;
    assert!(dot.contains("$JUNCTION @ATTACH"), "the dot is written\n{dot}");
}
