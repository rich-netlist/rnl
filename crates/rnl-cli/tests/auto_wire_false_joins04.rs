//! A wire that runs over a pin of another net reads as joined to it (RNL7003), whether or not
//! anything draws that net: the solve counts it as a false join from the netlist, as the check
//! does, and takes a drawing without it where it has one. Here auto wires to a pin inside a body
//! and between two pins on a line of other pins.
use std::path::Path;

use rnl_cli::solve::{solve, SolveOptions};
use rnl_runtime::source::MemoryProvider;
use rnl_view::hints::{interpretation_hints, Kind};

const HEADER: &str =
    "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n";

/// The hints that a wire looks joined (RNL7003) of the level of `body`, solved in `layout` and read again.
fn joined(body: &str, layout: &str) -> Vec<String> {
    let text = format!("{HEADER}{body}.end\n");
    let files = MemoryProvider::new().with("/w/t.sp", &text);
    let mut solver =
        rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    solver.settings.layout = match layout {
        "tree" => rnl_solver::Layout::Tree,
        _ => rnl_solver::Layout::Lines,
    };
    let run = solve(Path::new("/w/t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).expect("solved");
    let written = &run.files.iter().find(|f| f.path.ends_with("t.sp")).expect("t.sp written").text;
    let read = rnl_cli::interpret_file(
        Path::new("/w/t.sp"),
        None,
        &MemoryProvider::new().with("/w/t.sp", written),
        &rnl_runtime::Options { problems: true, ..rnl_runtime::Options::default() },
    )
    .expect("read again");
    interpretation_hints(&read)
        .into_iter()
        .flat_map(|l| l.hints)
        .filter(|h| h.kind == Kind::LooksJoined)
        .map(|h| format!("{layout}: {}", h.message))
        .collect()
}

#[test]
fn an_auto_wire_to_a_pin_inside_a_body_runs_over_no_pin_of_another_net() {
    let body = "R1 x bulk 1k\nM1 d g s bulk nch\n* @RNL {\n\
                * $S = @DEFINE-SYMBOL(box=[-2,-2,2,2]) { @RECTANGLE {(-2,-2) (2,2)}; %d=(0,2) @PIN(terminal=1, direction=\"up\"); \
                %g=(-2,0) @PIN(terminal=2, direction=\"left\"); %s=(0,-2) @PIN(terminal=3, direction=\"down\"); \
                %b=(0,0) @PIN(terminal=4, direction=\"down\") };\n\
                * #M1 @SET-SYMBOL $S; {#R1 #M1} @ORDER(\"left-to-right\"); &bulk @WIRE {#R1:n #M1:b}\n* }\n";
    for layout in ["tree", "lines"] {
        let joined = joined(body, layout);
        assert!(joined.is_empty(), "{joined:?}");
    }
}

#[test]
fn an_auto_wire_between_pins_on_a_line_of_other_pins_runs_over_none_of_them() {
    let body = "M1 d1 g1 s1 bulk nch\nM2 d2 g2 s2 bulk nch\n\
                * @RNL { #M1 @SET-SYMBOL $NMOS_4TERM; #M2 @SET-SYMBOL $NMOS_4TERM; {#M1 #M2} @ORDER(\"top-to-bottom\"); \
                &bulk @WIRE {#M1:b #M2:b} }\n";
    let joined = joined(body, "tree");
    assert!(joined.is_empty(), "{joined:?}");
}
