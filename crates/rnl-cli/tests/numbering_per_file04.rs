//! The check of a level's numbers (5.9) is made on a reading of the level's file alone: the solve of
//! a document whose levels are in several files, and of one with dots placed by trials, gives the
//! same check as a reading of the whole document, which `checking_whole` asserts for every record
//! finished, and writes the same files.
use std::path::Path;

use rnl_cli::solve::{solve, SolveOptions};
use rnl_cli::FsProvider;
use rnl_runtime::solution::checking_whole;
use rnl_runtime::source::{MemoryProvider, Provider};

/// No time limit and no safety limit: a level the safety limit stops places its dots within what is
/// left of that limit, a time on the clock, and a debug build on a slow machine can reach it, the
/// solve with every record finished twice the sooner. Without it the two solves are the same.
fn options() -> SolveOptions {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    SolveOptions { solver, ..SolveOptions::default() }
}

/// The files the solve of `entry` writes, solved as usual and solved with every record finished on
/// the whole document as well: the same, and each record numbered.
fn same_with_the_whole_document(entry: &Path, files: &dyn Provider) {
    let usual = solve(entry, files, &options()).unwrap();
    let checked = checking_whole(|| solve(entry, files, &options()).unwrap());
    assert_eq!(usual.errors, 0);
    let texts = |run: &rnl_cli::solve::SolveRun| run.files.iter().map(|f| f.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&usual), texts(&checked));
    assert!(texts(&usual).iter().any(|t| t.contains("numbering=")), "a record uses a number");
}

#[test]
fn a_hierarchy_whose_levels_are_in_two_files_is_numbered_as_the_whole_document_numbers_it() {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/examples/cases/04-hierarchy.sp");
    same_with_the_whole_document(&entry, &FsProvider::new(&[]));
}

#[test]
fn a_level_whose_dots_are_placed_by_trials_is_numbered_as_the_whole_document_numbers_it() {
    let entry = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/examples/cases/15-chinese.sp");
    same_with_the_whole_document(&entry, &FsProvider::new(&[]));
}

#[test]
fn an_included_level_is_solved_with_the_whole_documents_object_ids() {
    let main = r#"* main
* @RNL(type="header") { @VERSION("0.4") }
.include padding.inc
.include cell.inc
X1 a b cell
.end
"#;
    let padding = r#"* padding
* @RNL(type="header") { @VERSION("0.4") }
.subckt unused a b
* @RNL { $S = @DEFINE-SYMBOL { @RECTANGLE {(0,0) (2,1)} }; (_,_) @ANNOTATION $S }
.ends
"#;
    // A nested group makes a crowded-node hint that names the outer usage's anonymous
    // position attachment. The other file shifts the running IDs in the whole reading.
    let resistors: String = (1..=21).map(|i| format!("R{i} a b 1k\n")).collect();
    let parts = (1..=21).map(|i| format!("#R{i}")).collect::<Vec<_>>().join(" ");
    let cell = format!(
        r#"* cell
* @RNL(type="header") {{ @VERSION("0.4") }}
.subckt cell a b
{resistors}* @RNL {{
*   $S = @DEFINE-SYMBOL {{ @RECTANGLE {{(0,0) (2,1)}} }}; (_,_) @ANNOTATION $S;
*   $INNER = @DEFINE(roles=["{{parts}}"]) {{ ?parts @GROUP }};
*   $OUTER = @DEFINE(roles=["at","{{members}}"]) {{ ?members @AS $INNER }};
*   #R1::position(at) {{ {parts} }}(members) @AS $OUTER
* }}
.ends
"#,
    );
    let files =
        MemoryProvider::new().with("/w/main.sp", main).with("/w/padding.inc", padding).with("/w/cell.inc", &cell);
    let entry = Path::new("/w/main.sp");
    let options = SolveOptions { std: false, ..options() };
    let run = checking_whole(|| solve(entry, &files, &options).unwrap());
    let whole = solve(entry, &files, &SolveOptions { whole_readings: true, ..options }).unwrap();
    assert_eq!((run.errors, whole.errors), (0, 0));
    let included = |run: &rnl_cli::solve::SolveRun| run.levels.iter().position(|l| l.problem.title == "cell").unwrap();
    let (level, expected) = (&run.levels[included(&run)], &whole.levels[included(&whole)]);
    assert!(
        expected.problem.ids.objects.iter().any(|id| id.strip_prefix('@').is_some_and(|n| n.parse::<u32>().is_ok())),
        "{:?}",
        expected.problem.ids
    );
    assert_eq!(level.problem.ids, expected.problem.ids);
    assert_eq!(level.hash, expected.hash);
    assert_eq!(level.record, expected.record);
    let saved =
        |run: &rnl_cli::solve::SolveRun| run.files.iter().find(|f| f.path.ends_with("cell.inc")).unwrap().text.clone();
    assert_eq!(saved(&run), saved(&whole));
}
