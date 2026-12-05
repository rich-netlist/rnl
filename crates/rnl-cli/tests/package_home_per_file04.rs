//! A package's statements read without a level take the packages in effect on the first chain it
//! is in effect on (16.2). That first chain may be a subcircuit of another file, which brings the
//! package in with a USE-PACKAGE of its own: a reading of one file finds it there too, so that its
//! levels read as in the whole document, and its solve reads back.
use std::path::Path;

use rnl_runtime::per_file;
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::solve::{solve, SolveOptions};

/// How `other` writes its USE-PACKAGE statements.
#[derive(Clone, Copy)]
enum Uses {
    /// As `target` does.
    Plain,
    /// Naming USE-PACKAGE once more after its statements, in a comment, where a reading that looks
    /// only up to the last USE-PACKAGE of a record cuts it.
    Comment,
    /// The one of shared with a keyword alias of its file, after the one of dep so spelled.
    Aliased,
    /// In a record of the other language, which brings its packages into effect all the same.
    OtherLanguage,
    /// Then shared again, empty, with a body, which drops the file's shared from `other` (16.2):
    /// its home is `target` then, which uses dep 2.0.
    Dropped,
}

/// `dep` in two major versions, whose `$MARK` gives a text of another key; `shared` names it
/// `$TAG`, a statement read without a level. `other`, first in the document, uses dep 1.0 with
/// shared, and `target` uses dep 2.0 with shared: shared's `$TAG` is dep 1.0's `$MARK` in both,
/// `k1`, but with [`Uses::Dropped`], where shared is not in effect on `other`: dep 2.0's, `k2`.
fn files(how: Uses) -> MemoryProvider {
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
    let used = uses("1.0", "dep_v1.rnl");
    let (header, used) = match how {
        Uses::Plain => (String::new(), used),
        Uses::Comment => (String::new(), used.replace(" }\n", " /* not @USE-PACKAGE(name=\"none\"); */ }\n")),
        Uses::Aliased => (
            "* @RNL(type=\"header\") { @VERSION(\"0.4\"); @ALIAS(\"@BRING\",\"@USE-PACKAGE\") }\n".to_string(),
            used.replace("@USE-PACKAGE(name=\"shared\"", "@BRING(name=\"shared\""),
        ),
        Uses::OtherLanguage => (String::new(), used.replace("* @RNL {", "* @RNL(language=\"spectre\") {")),
        Uses::Dropped => (String::new(), used.replace(" }\n", "; @USE-PACKAGE(name=\"shared\") {} }\n")),
    };
    let other = format!("* other\n{header}.subckt other a b\nR1 a b 1k\n{used}.ends\n");
    let target = format!(
        "* target\n.subckt target a b\nR1 a c 1k\nR2 c b 1k\nR3 c b 1k\n{}\
         * @RNL {{ #R1 @AS $TAG; #R1 @PLACE(0, 0); {{#R1:2 #R2:1 #R3:1}} @ROUTE-OBJECT }}\n.ends\n",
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
    rnl_solve::interpret_file(Path::new("/w/top.sp"), None, files, &options).expect("read")
}

/// The keys of the texts of `dep` that `target` draws, `k1` or `k2`.
fn keys(r: &Interpretation) -> Vec<String> {
    let level = r.model.levels.iter().find(|l| l.title == "target").expect("target drawn");
    level.texts.iter().filter_map(|t| t.key.clone()).filter(|k| k == "k1" || k == "k2").collect()
}

#[test]
fn a_file_alone_takes_the_package_home_from_a_subcircuit_of_another_file() {
    for how in [Uses::Plain, Uses::Comment, Uses::Aliased, Uses::OtherLanguage] {
        let keys = alone_as_whole(&files(how));
        assert_eq!(keys, vec!["k1".to_string()], "the home of shared is other, which uses dep 1.0");
    }
    let keys = alone_as_whole(&files(Uses::Dropped));
    assert_eq!(keys, vec!["k2".to_string()], "shared is not in effect on other: its home is target");
}

/// The keys that `target` draws in the whole document, which it draws read alone as well.
fn alone_as_whole(files: &MemoryProvider) -> Vec<String> {
    let whole = read(files, None);
    let file = per_file::files(&whole.doc).into_iter().find(|f| f.ends_with("target.inc")).expect("target.inc");
    let alone = read(files, Some(file.clone()));
    assert_eq!(keys(&alone), keys(&whole));
    let differences = per_file::differences(&whole, &alone, &file);
    assert!(differences.is_empty(), "{differences:?}");
    keys(&whole)
}

#[test]
fn its_level_is_solved_and_read_back() {
    let solver = rnl_solver::SolverOptions { safety_seconds: None, ..rnl_solver::SolverOptions::without_time_limit() };
    // with the dot that a ROUTE of three pins at one point gets, whose trials read target.inc alone
    // and are checked against the whole reading
    for how in [Uses::Plain, Uses::Dropped] {
        let options = SolveOptions { solver: solver.clone(), ..SolveOptions::default() };
        let run = solve(Path::new("/w/top.sp"), &files(how), &options).expect("the level of target.inc is written");
        assert_eq!(run.errors, 0);
        let target = &run.files.iter().find(|f| f.path.ends_with("target.inc")).expect("target.inc written").text;
        assert!(target.contains("$JUNCTION @ATTACH"), "the dot is written\n{target}");
    }
}
