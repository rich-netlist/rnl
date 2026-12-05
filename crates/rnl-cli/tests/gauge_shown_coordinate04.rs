//! An annotation whose text shows a coordinate of its anchor, `${x}`, is measured with the value it
//! shows where the solve writes it, as the same text written out is: a symbol kept clear of it is
//! placed alike, however far from the origin the anchor is.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_solve::solve::{solve, SolveOptions};

/// Where the solve writes `#R1`, to the right of an annotation at (100000, 0) that shows `text`.
fn placed(text: &str) -> String {
    let net = format!(
        "* t\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\n* @RNL {{\n\
         * $C = @DEFINE-SYMBOL(box=[-1,-1,1,1]) {{ @RECTANGLE {{(-1,-1) (1,1)}} }};\n\
         * $T = @DEFINE-SYMBOL {{ ? @TEXT(\"{text}\", halign=\"start\",valign=\"middle\") }};\n\
         * #R1 @SET-SYMBOL $C; #R1 @ORIENT(\"R0\");\n\
         * %p = (100000,0); %a = %p @ANNOTATION $T;\n\
         * {{%p #R1}} @ALIGN(\"y\"); %p #R1 @DISTANCE(\"left-to-right\",min=2)\n* }}\n.end\n"
    );
    let files = MemoryProvider::new().with("/w/t.sp", &net);
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).expect("solved");
    let written = &run.files.iter().find(|f| f.path.ends_with("t.sp")).expect("t.sp written").text;
    let generated = written.split("type=\"generated\"").nth(1).expect("a record of the solver");
    let at = generated.find("#R1 @PLACE(").expect("#R1 placed");
    let rest = &generated[at + "#R1 @PLACE(".len()..];
    rest[..rest.find(')').unwrap()].to_string()
}

#[test]
fn a_shown_coordinate_is_measured_as_the_text_it_shows() {
    assert_eq!(placed("${x}"), placed("100000"));
}
