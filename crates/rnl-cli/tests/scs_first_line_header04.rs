//! A main `.scs` file starts in Spectre mode and has no title: its line 1 is a statement (2.2). A
//! header written or moved there goes before that line, after a line of `//` alone (line 1 of a
//! file carries no RNL), not on line 2, where it would be inside a subcircuit written on line 1.
use std::path::Path;

use rnl_runtime::diag::Severity;
use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

fn options(include_std: bool) -> SolveOptions {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    SolveOptions { solver, include_std, level: Some("cell".into()), ..SolveOptions::default() }
}

/// The file `main.scs` as `text`, its level `cell` solved: the text written, and the errors it
/// reads with.
fn solved(text: &str, include_std: bool) -> (String, Vec<String>) {
    let files = MemoryProvider::new().with("/w/main.scs", text);
    let run = solve(Path::new("/w/main.scs"), &files, &options(include_std)).expect("solved");
    assert_eq!(run.errors, 0);
    let written = run.files.iter().find(|f| f.path.ends_with("main.scs")).expect("main.scs written").text.clone();
    let read = rnl_solve::interpret_file(
        Path::new("/w/main.scs"),
        None,
        &MemoryProvider::new().with("/w/main.scs", &written),
        &rnl_runtime::Options::default(),
    )
    .expect("read again");
    let errors = read
        .diagnostics()
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| format!("{} {}", d.code, d.message))
        .collect();
    (written, errors)
}

fn first_lines(text: &str) -> Vec<&str> {
    text.lines().take(3).collect()
}

#[test]
fn a_header_after_the_subcircuit_on_line_1_moves_before_it() {
    let text = "subckt cell (a g)\nR1 (a b) resistor r=1k\nR2 (b g) resistor r=1k\nends cell\n\
                // @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
                X1 (a 0) cell\nR9 (a 0) resistor r=1k\n";
    let (written, errors) = solved(text, false);
    let lines = first_lines(&written);
    assert_eq!(lines[0], "//", "{written}");
    assert!(lines[1].starts_with("// @RNL(type=\"header\")"), "{written}");
    assert_eq!(lines[2], "subckt cell (a g)", "{written}");
    assert!(errors.is_empty(), "{errors:?}\n{written}");
}

#[test]
fn a_new_header_of_a_file_whose_line_1_continues_goes_before_it_and_its_dots_read_back() {
    // no header, the subcircuit's first line continued with `\`, a dot to place with the standard
    // package that the solve adds
    let text = "subckt cell (a \\\ng)\nR1 (a b) resistor r=1k\nR2 (b g) resistor r=1k\nR3 (b g) resistor r=1k\n\
                // @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\nends cell\n\
                X1 (a 0) cell\nR9 (a 0) resistor r=1k\n";
    let (written, errors) = solved(text, true);
    let lines = first_lines(&written);
    assert_eq!(lines[0], "//", "{written}");
    assert!(lines[1].starts_with("// @RNL(type=\"header\")"), "{written}");
    assert_eq!(lines[2], "subckt cell (a \\", "{written}");
    assert!(written.contains("$JUNCTION @ATTACH"), "the dot is written\n{written}");
    assert!(errors.is_empty(), "{errors:?}\n{written}");
}

#[test]
fn a_new_header_of_a_file_that_switches_to_spice_on_line_1_goes_before_the_switch() {
    // in SPICE mode after line 1, where `//` is no comment, the header could not be read
    let text = "simulator lang=spice\n.subckt cell a g\nR1 a b 1k\nR2 b g 1k\nR3 b g 1k\n\
                * @RNL { #R1 @PLACE(0, 0); {#R1:2 #R2:1 #R3:1} @ROUTE-OBJECT }\n.ends\n\
                X1 a 0 cell\nR9 a 0 1k\n";
    let (written, errors) = solved(text, true);
    let lines = first_lines(&written);
    // the bare marker that carries the file's records, `*` here, a comment in Spectre mode as well
    let marker = lines[0];
    assert!(marker == "*" || marker == "//", "{written}");
    assert!(lines[1].starts_with(&format!("{marker} @RNL(type=\"header\")")), "{written}");
    assert_eq!(lines[2], "simulator lang=spice", "{written}");
    assert!(errors.is_empty(), "{errors:?}\n{written}");
}
