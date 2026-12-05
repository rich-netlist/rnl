//! An indented comment on line 1 of a file is a comment, as one in column 1 is: a header written
//! into the file goes on line 2, after it, with no line of the comment marker alone in front, and
//! the dots solved in a subcircuit of the file are written and read back.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

fn options(level: Option<&str>) -> SolveOptions {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    SolveOptions { solver, include_std: true, level: level.map(String::from), ..SolveOptions::default() }
}

/// The text written for `file` when `main` is solved, `level` alone if given.
fn written(files: &MemoryProvider, main: &str, file: &str, level: Option<&str>) -> String {
    let run = solve(Path::new(main), files, &options(level)).expect("solved");
    assert_eq!(run.errors, 0);
    run.files.iter().find(|f| f.path.ends_with(file)).expect("the file written").text.clone()
}

fn assert_header_after(text: &str, first: &str, marker: &str) {
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], first, "{text}");
    assert!(lines[1].starts_with(&format!("{marker} @RNL(type=\"header\")")), "{text}");
    assert!(text.contains("$JUNCTION @ATTACH"), "the dot is written\n{text}");
}

#[test]
fn an_included_spectre_file_whose_line_1_is_an_indented_comment() {
    let main = "// title\n// @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
                include \"padded.scs\"\nX1 (a 0) cell\nR9 (a 0) resistor r=1k\n// @RNL { #R9 @PLACE(0, 0) }\n";
    let padded = "  //\nsubckt cell (a g)\nR1 (a b) resistor r=1k\nR2 (b g) resistor r=1k\nR3 (b g) resistor r=1k\n\
                  // @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\nends cell\n";
    let files = MemoryProvider::new().with("/w/padmain.scs", main).with("/w/padded.scs", padded);
    assert_header_after(&written(&files, "/w/padmain.scs", "padded.scs", None), "  //", "//");
}

#[test]
fn a_main_scs_file_whose_line_1_is_an_indented_comment() {
    let main =
        "  // title\nsubckt cell (a g)\nR1 (a b) resistor r=1k\nR2 (b g) resistor r=1k\nR3 (b g) resistor r=1k\n\
                // @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\nends cell\n\
                X1 (a 0) cell\nR9 (a 0) resistor r=1k\n";
    let files = MemoryProvider::new().with("/w/main.scs", main);
    assert_header_after(&written(&files, "/w/main.scs", "main.scs", Some("cell")), "  // title", "//");
}

#[test]
fn an_included_spice_file_whose_line_1_is_an_indented_comment() {
    let main =
        "* main\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
                .include \"lib.inc\"\nX1 a 0 cell\nR9 a 0 1k\n* @RNL { #R9 @PLACE(0, 0) }\n.end\n";
    let lib = "  * the cell\n.subckt cell a g\nR1 a b 1k\nR2 b g 1k\nR3 b g 1k\n\
               * @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\n.ends\n";
    let files = MemoryProvider::new().with("/w/main.sp", main).with("/w/lib.inc", lib);
    assert_header_after(&written(&files, "/w/main.sp", "lib.inc", None), "  * the cell", "*");
}
