//! A text written at a point takes room in the group-tree layout: a symbol that the lists put on it
//! is placed clear of it, as the crowding of the drawing would count the symbol's texts on it.
use std::path::Path;

use rnl_runtime::source::MemoryProvider;
use rnl_runtime::Options;
use rnl_solve::interpret_file;
use rnl_solve::solve::{solve, SolveOptions};
use rnl_solver::SolverOptions;

/// Three resistors in a row from R1 at the origin, and a note written at the point where the row
/// puts R2 when the note is not there.
const LEVEL: &str =
    "* t\n* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }\n\
                     R1 a b 1k\nR2 b c 1k\nR3 c 0 1k\n\
                     * @RNL {\n*   #R1 @PLACE(0, 0);\n*   {#R1 #R2 #R3} @ORDER(\"left-to-right\");\n\
                     *   (4, 0) @TEXT(\"a note\")\n* }\n.end\n";

fn meet(a: &[f64; 4], b: &[f64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

#[test]
fn a_symbol_the_row_puts_on_a_text_written_at_a_point_is_placed_clear_of_it() {
    let files = MemoryProvider::new().with("t.sp", LEVEL);
    let solver = SolverOptions { safety_seconds: None, ..SolverOptions::without_time_limit() };
    let run = solve(Path::new("t.sp"), &files, &SolveOptions { solver, ..SolveOptions::default() }).unwrap();
    assert_eq!(run.errors, 0);
    let solved = &run.files[0].text;
    let r = interpret_file(Path::new("t.sp"), None, &MemoryProvider::new().with("t.sp", solved), &Options::default())
        .unwrap();
    let lv = &r.model.levels[0];
    let drawn = rnl_render::primitives(lv, &rnl_render::RenderOptions::default());
    let note = lv.texts.iter().find(|t| t.markup == "a note").expect("the note");
    let note_box = drawn.iter().find(|p| p.owner == note.id).map(|p| p.bbox).expect("the note drawn");
    assert_eq!((note.anchor.0, note.anchor.1), (4.0, 0.0), "{solved}");
    for item in lv.items.iter().filter(|i| i.kind == "instance") {
        for p in drawn.iter().filter(|p| p.owner == item.id && !matches!(p.kind, rnl_render::Kind::Text(_))) {
            assert!(
                !meet(&p.bbox, &note_box),
                "{} drawn over the note: {:?} and {note_box:?}\n{solved}",
                item.object_id,
                p.bbox
            );
        }
    }
}
