//! The check of a level's numbers (5.9) is made on a reading of the level's file alone: the solve of
//! a document whose levels are in several files, and of one with dots placed by trials, gives the
//! same check as a reading of the whole document, which `checking_whole` asserts for every record
//! finished, and writes the same files.
use std::path::Path;

use rnl_cli::solve::{solve, SolveOptions};
use rnl_cli::FsProvider;
use rnl_runtime::solution::checking_whole;
use rnl_runtime::source::Provider;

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
