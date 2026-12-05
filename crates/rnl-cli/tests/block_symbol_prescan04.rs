//! `# @SET-SYMBOL` in a subcircuit gives the block symbol that every instance of it is drawn with
//! (9.2.6), wherever the statement is written: in the subcircuit's own records or in one written
//! above it with scope= it (2.6), alone, down a pipe or in a set. A level that instantiates the
//! subcircuit draws it so whatever the order of the files, and so does a reading of its file alone.
use std::path::Path;

use rnl_runtime::per_file;
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::solve::{solve, SolveOptions};

const SYMBOL: &str =
    "$BLK = @DEFINE-SYMBOL { @RECTANGLE {(0,-1) (4,1)}; %myname = (0,0) @PIN(terminal=1, direction=\"left\"); \
                      (4,0) @PIN(terminal=2, direction=\"right\") }";

const FORMS: [&str; 4] =
    ["# @SET-SYMBOL $BLK", "# => @SET-SYMBOL $BLK", "{# @SET-SYMBOL $BLK}", "# @SET-SYMBOL $BLK => %c"];

/// The files of a document where `top.sp` defines `$BLK` and includes `child.inc`, which defines
/// `child`, and `parent.inc`, whose subcircuit instantiates it and has a dot to place; `form` sets
/// the block symbol of `child` in a record of `top.sp` with scope= it, or in its own.
fn files(form: &str, scope: bool, child_first: bool) -> MemoryProvider {
    let includes = if child_first {
        ".include \"child.inc\"\n.include \"parent.inc\"\n"
    } else {
        ".include \"parent.inc\"\n.include \"child.inc\"\n"
    };
    let scoped = if scope { format!("* @RNL(scope=\"child\") {{ {form} }}\n") } else { String::new() };
    let own = if scope { String::new() } else { format!("* @RNL {{ {form} }}\n") };
    let top = format!(
        "* top\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }}\n\
         {includes}* @RNL {{ {SYMBOL} }}\n{scoped}X0 n1 0 parent\nR9 n1 0 1k\n* @RNL {{ #R9 @PLACE(0, 0) }}\n.end\n"
    );
    let child = format!("* child\n.subckt child p q\nR2 p q 1k\n{own}.ends\n");
    let parent = "* parent\n.subckt parent a b\nX1 a b child\nR1 a c 1k\nR3 c b 1k\nR4 c b 1k\n\
                  * @RNL { #X1 @PLACE(0, 0); {#R1:2 #R3:1 #R4:1} @ROUTE-OBJECT }\n.ends\n";
    MemoryProvider::new().with("/w/top.sp", &top).with("/w/child.inc", &child).with("/w/parent.inc", parent)
}

fn read(files: &MemoryProvider, only_file: Option<String>) -> Interpretation {
    let options = Options { problems: true, only_file, ..Options::default() };
    rnl_solve::interpret_file(Path::new("/w/top.sp"), None, files, &options).expect("read")
}

/// Whether `#X1` of `parent` is drawn with `$BLK`, the symbol that `top.sp` defines.
fn drawn_with_the_block_symbol(r: &Interpretation) -> bool {
    let level = r.model.levels.iter().find(|l| l.title == "parent").expect("parent drawn");
    let item = level.items.iter().find(|i| i.id == "#X1").expect("#X1 drawn");
    level.symbols[item.symbol].source.as_ref().is_some_and(|(start, _)| start.file.ends_with("top.sp"))
}

#[test]
fn every_form_of_the_block_symbol_reaches_the_instances_in_either_order_and_alone() {
    for form in FORMS {
        for scope in [true, false] {
            for child_first in [true, false] {
                let case = format!("{form}, scope={scope}, child first={child_first}");
                let files = files(form, scope, child_first);
                let whole = read(&files, None);
                assert!(drawn_with_the_block_symbol(&whole), "{case}: the whole document");
                let file =
                    per_file::files(&whole.doc).into_iter().find(|f| f.ends_with("parent.inc")).expect("parent.inc");
                let alone = read(&files, Some(file.clone()));
                assert!(drawn_with_the_block_symbol(&alone), "{case}: parent.inc alone");
                let differences = per_file::differences(&whole, &alone, &file);
                assert!(differences.is_empty(), "{case}: {differences:?}");
            }
        }
    }
}

#[test]
fn a_block_symbol_set_with_scope_is_solved_and_read_back() {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(
        Path::new("/w/top.sp"),
        &files(FORMS[0], true, true),
        &SolveOptions { solver, ..SolveOptions::default() },
    )
    .expect("the level of parent.inc is written");
    assert_eq!(run.errors, 0);
    let parent = &run.files.iter().find(|f| f.path.ends_with("parent.inc")).expect("parent.inc written").text;
    assert!(parent.contains("$JUNCTION @ATTACH"), "the dot is written\n{parent}");
}
