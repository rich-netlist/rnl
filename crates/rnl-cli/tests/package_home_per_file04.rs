//! A package's statements read without a level take the packages in effect on the first chain it
//! is in effect on (16.2). That first chain may be a subcircuit of another file, which brings the
//! package in with a USE-PACKAGE of its own: a reading of one file finds it there too, so that its
//! levels read as in the whole document, and its solve reads back.
use std::path::Path;

use rnl_cli::solve::{solve, SolveOptions};
use rnl_runtime::per_file;
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};

/// `dep` in two major versions, whose `$MARK` gives a text of another key; `shared` names it
/// `$TAG`, a statement read without a level. `other`, first in the document, uses dep 1.0 with
/// shared, and `target` uses dep 2.0 with shared: shared's `$TAG` is dep 1.0's `$MARK` in both.
/// With `comment`, the record of `other` names USE-PACKAGE once more after its statements, in a
/// comment, where a reading that looks only up to the last USE-PACKAGE of a record cuts it.
fn files(comment: bool) -> MemoryProvider {
    let dep = |version: &str, key: &str| {
        format!(
            "@RNL(type=\"header\") {{ @VERSION(\"0.4\"); @PACKAGE(name=\"dep\", version=\"{version}\") }}\n\
             @RNL {{ $MARK = @DEFINE(roles=[\"r\"]) {{ ?r @TEXT(\"{key}\", key=\"{key}\") }} }}\n"
        )
    };
    let shared = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"shared\", version=\"1.0\"); \
                  @USE-PACKAGE(name=\"dep\", version=\"1.0\", path=\"dep_v1.rnl\") }\n@RNL { $TAG = $MARK }\n";
    let uses = |version: &str, path: &str| {
        format!(
            "* @RNL {{ @USE-PACKAGE(name=\"dep\", version=\"{version}\", path=\"{path}\"); \
             @USE-PACKAGE(name=\"shared\", version=\"1.0\", path=\"shared.rnl\") }}\n"
        )
    };
    let mut used = uses("1.0", "dep_v1.rnl");
    if comment {
        used = used.replace(" }\n", " /* not @USE-PACKAGE(name=\"none\") */ }\n");
    }
    let other = format!("* other\n.subckt other a b\nR1 a b 1k\n{used}.ends\n");
    let target = format!(
        "* target\n.subckt target a b\nR1 a b 1k\n{}* @RNL {{ #R1 @AS $TAG; #R1 @PLACE(0, 0) }}\n.ends\n",
        uses("2.0", "dep_v2.rnl")
    );
    let top = "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
               .include \"other.inc\"\n.include \"target.inc\"\nX0 n1 0 target\nR9 n1 0 1k\n* @RNL { #R9 @PLACE(0, 0) }\n.end\n";
    MemoryProvider::new()
        .with("/w/top.sp", top)
        .with("/w/other.inc", &other)
        .with("/w/target.inc", &target)
        .with("/w/dep_v1.rnl", &dep("1.0", "k1"))
        .with("/w/dep_v2.rnl", &dep("2.0", "k2"))
        .with("/w/shared.rnl", shared)
}

fn read(files: &MemoryProvider, only_file: Option<String>) -> Interpretation {
    let options = Options { problems: true, only_file, ..Options::default() };
    rnl_cli::interpret_file(Path::new("/w/top.sp"), None, files, &options).expect("read")
}

/// The keys of the texts of `dep` that `target` draws, `k1` or `k2`.
fn keys(r: &Interpretation) -> Vec<String> {
    let level = r.model.levels.iter().find(|l| l.title == "target").expect("target drawn");
    level.texts.iter().filter_map(|t| t.key.clone()).filter(|k| k == "k1" || k == "k2").collect()
}

#[test]
fn a_file_alone_takes_the_package_home_from_a_subcircuit_of_another_file() {
    for comment in [false, true] {
        alone_as_whole(&files(comment));
    }
}

fn alone_as_whole(files: &MemoryProvider) {
    let whole = read(files, None);
    assert_eq!(keys(&whole), vec!["k1".to_string()]);
    let file = per_file::files(&whole.doc).into_iter().find(|f| f.ends_with("target.inc")).expect("target.inc");
    let alone = read(files, Some(file.clone()));
    assert_eq!(keys(&alone), vec!["k1".to_string()]);
    let differences = per_file::differences(&whole, &alone, &file);
    assert!(differences.is_empty(), "{differences:?}");
}

#[test]
fn its_level_is_solved_and_read_back() {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    let run = solve(Path::new("/w/top.sp"), &files(false), &SolveOptions { solver, ..SolveOptions::default() })
        .expect("the level of target.inc is written");
    assert_eq!(run.errors, 0);
    assert!(run.files.iter().any(|f| f.path.ends_with("target.inc")), "target.inc written");
}
