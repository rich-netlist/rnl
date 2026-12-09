//! An included file's top-level records are records of the level that includes it (6.1): at the
//! place of the include line, in the order of their file (2.2), read with the aliases of their own
//! file (16.5); a later file that binds a name again binds it anew from its place on, with a hint
//! (6.6); a USE-PACKAGE among them is one of that level (6.1, 16.2); the packages of their file's
//! header record reach their names (16.3).

use std::path::Path;

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

fn read(files: &[(&str, &str)]) -> Interpretation {
    let provider = files.iter().fold(MemoryProvider::new(), |p, (path, text)| p.with(path, text));
    let entry = Path::new(files[0].0);
    interpret_file(entry, None, &provider, &Options { std: false, ..Options::default() }).unwrap()
}

/// The diagnostics but the hints that every such document gives, as (severity, code, file, line).
fn shown(r: &Interpretation) -> Vec<(Severity, String, String, u32)> {
    let quiet = [codes::HEADER_RECORD_MISSING, codes::UNPLACED_OBJECTS];
    r.diagnostics()
        .into_iter()
        .filter(|d| !quiet.contains(&d.code) && d.code.to_string() != "RNL7005")
        .map(|d| {
            let (file, line) = d.loc.as_ref().map_or((String::new(), 0), |l| (l.file.clone(), l.line));
            (d.severity, d.code.to_string(), file, line)
        })
        .collect()
}

/// The position of an instance of the top level as drawn.
fn at(r: &Interpretation, name: &str) -> Option<(f64, f64)> {
    let level = &r.model.levels[0];
    level.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).and_then(|o| o.at)
}

const TOP: &str = "* top\nR1 a b 1k\nR2 b 0 1k\n\
                   * @RNL { #R1 @PLACE(0, 0) }\n\
                   .include \"lib.inc\"\n\
                   * @RNL { #R2 @PLACE(0, 8) }\n\
                   .end\n";

#[test]
fn the_records_of_an_included_file_act_in_the_level_that_includes_it_at_the_include_line() {
    // the included file places what the top level has: host references find it (6.1); its records
    // come after those above the include line and before those below it (2.2)
    let lib = "* lib\n* @RNL { #R1 @PLACE(4, 0); #R2 @PLACE(0, 4) }\n";
    let r = read(&[("/w/top.sp", TOP), ("/w/lib.inc", lib)]);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert_eq!(at(&r, "R2"), Some((0.0, 8.0)));
}

#[test]
fn a_later_file_binds_a_name_anew_from_its_place_on() {
    // a.inc binds %s, b.inc beside it binds it again, c.inc that b.inc includes uses b.inc's, and
    // the top file binds it again after both, within a record: each statement sees the binding in
    // effect where it is written (6.6)
    let top = "* top\nR1 a b 1k\nR2 b 0 1k\nR3 a 0 1k\n\
               * @RNL { #R1 @ASSERT-IN %s }\n\
               .include \"a.inc\"\n\
               .include \"b.inc\"\n\
               * @RNL { #R2 @ASSERT-IN %s; %s = {#R3}; #R3 @ASSERT-IN %s }\n\
               * @RNL { #R3 @ASSERT-IN %s }\n\
               .end\n";
    let a = "* a\n* @RNL { %s = {#R1}; #R1 @ASSERT-IN %s }\n";
    let b = "* b\n* @RNL { %s = {#R2} }\n.include \"c.inc\"\n";
    let c = "* c\n* @RNL { #R2 @ASSERT-IN %s }\n";
    let r = read(&[("/w/top.sp", top), ("/w/a.inc", a), ("/w/b.inc", b), ("/w/c.inc", c)]);
    let rebound = codes::NAME_REBOUND_BY_FILE.to_string();
    assert_eq!(
        shown(&r),
        [
            (Severity::Hint, rebound.clone(), "b.inc".to_string(), 2),
            (Severity::Hint, rebound.clone(), "top.sp".to_string(), 8)
        ]
    );
    let hint = r.diagnostics().into_iter().find(|d| d.code == codes::NAME_REBOUND_BY_FILE).unwrap();
    assert_eq!(
        hint.message,
        "%s is bound again here, in b.inc, after a.inc bound it at a.inc:2: this binding takes effect from here on (6.6)"
    );
    // a statement after the top file's binding sees it: #R1 is not in it
    let wrong = top.replace("* @RNL { #R3 @ASSERT-IN %s }", "* @RNL { #R1 @ASSERT-IN %s }");
    let r = read(&[("/w/top.sp", &wrong), ("/w/a.inc", a), ("/w/b.inc", b), ("/w/c.inc", c)]);
    let violations: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Violation).collect();
    assert_eq!(violations, [(Severity::Violation, codes::VIOLATION_IN.to_string(), "top.sp".to_string(), 9)]);
}

#[test]
fn an_included_file_does_not_bind_again_a_name_the_file_that_includes_it_bound() {
    // the top file binds %p above the include line; the included file binding it again is the 6.6
    // error of one level, and the first binding is kept
    let top = "* top\nR1 a b 1k\n* @RNL { %p = {#R1} }\n.include \"lib.inc\"\n.end\n";
    let lib = "* lib\n* @RNL { %p = {} }\n";
    let r = read(&[("/w/top.sp", top), ("/w/lib.inc", lib)]);
    assert_eq!(shown(&r), [(Severity::Error, codes::NAME_BOUND_TWICE.to_string(), "lib.inc".to_string(), 2)]);
}

#[test]
fn a_spliced_record_is_read_with_the_aliases_of_its_own_file() {
    // the alias the included file declares reads its record; the top file does not have it (16.5)
    let lib = "* lib\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @ALIAS(\"@SETZ\", \"@PLACE\") }\n\
               * @RNL { #R1 @SETZ(4, 0) }\n";
    let r = read(&[("/w/top.sp", TOP), ("/w/lib.inc", lib)]);
    assert!(shown(&r).iter().all(|d| d.0 != Severity::Error), "{:?}", shown(&r));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    let top = TOP.replace("#R2 @PLACE(0, 8)", "#R2 @SETZ(0, 8)");
    let r = read(&[("/w/top.sp", &top), ("/w/lib.inc", lib)]);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).collect();
    assert_eq!(errors, [(Severity::Error, codes::KEYWORD_UNKNOWN.to_string(), "top.sp".to_string(), 6)]);
}

#[test]
fn a_spliced_record_finds_the_names_of_its_own_file_s_header_packages() {
    // the package in the included file's header reaches the names of its own top-level records,
    // spliced into the top level, but not the records the top file writes (16.3)
    let lib = "* lib\n\
               * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"p\", version=\"1.0\", path=\"p.rnl\") }\n\
               * @RNL { %d = $P_STYLE }\n";
    let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"p\", version=\"1.0\") }\n\
                   @RNL { $P_STYLE = @DEFINE-STYLE { } }\n";
    let top = "* top\nR1 a b 1k\n.include \"sub/lib.inc\"\n.end\n";
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", lib), ("/w/sub/p.rnl", package)]);
    assert_eq!(shown(&r), []);
    let top = "* top\nR1 a b 1k\n.include \"sub/lib.inc\"\n* @RNL { %e = $P_STYLE }\n.end\n";
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", lib), ("/w/sub/p.rnl", package)]);
    assert_eq!(shown(&r), [(Severity::Error, codes::REF_NOT_FOUND.to_string(), "top.sp".to_string(), 4)]);
}

#[test]
fn a_use_package_of_an_included_file_is_one_of_the_level_that_includes_it() {
    // the package its record uses, found by a path from its own directory, is in effect on the top
    // level: the top file's record below the include line finds its definition (6.1, 16.2)
    let top = "* top\nR1 a b 1k\n.include \"sub/lib.inc\"\n* @RNL { %d = $P_STYLE }\n.end\n";
    let lib = "* lib\n* @RNL { @USE-PACKAGE(name=\"p\", version=\"1.0\", path=\"p.rnl\") }\n";
    let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"p\", version=\"1.0\") }\n\
                   @RNL { $P_STYLE = @DEFINE-STYLE { } }\n";
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", lib), ("/w/sub/p.rnl", package)]);
    assert_eq!(shown(&r), []);
}

#[test]
fn a_library_section_splices_at_its_lib_line() {
    let top = "* top\nR1 a b 1k\n.lib \"cells.lib\" tt\n* @RNL { #R1 @PLACE(0, 8) }\n.end\n";
    let lib =
        "* cells\n.lib tt\n* @RNL { #R1 @PLACE(4, 0); %t = {#R1} }\n.endl\n.lib ff\n* @RNL { %f = {#R1} }\n.endl\n";
    let r = read(&[("/w/top.sp", top), ("/w/cells.lib", lib)]);
    assert!(shown(&r).iter().all(|d| d.0 != Severity::Error), "{:?}", shown(&r));
    assert_eq!(at(&r, "R1"), Some((0.0, 8.0)));
    // the section read places it when the top file does not
    let top = top.replace("* @RNL { #R1 @PLACE(0, 8) }\n", "");
    let r = read(&[("/w/top.sp", &top), ("/w/cells.lib", lib)]);
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
}

#[test]
fn the_objects_a_spliced_record_makes_are_numbered_with_the_level_at_their_place() {
    // the text without a name, made in the included file, is numbered between the top file's two,
    // in the order of the include line (5.9, 6.1)
    let top = "* top\nR1 a b 1k\n* @RNL { (0, 0) @TEXT(\"first\") }\n.include \"lib.inc\"\n\
               * @RNL { (0, 2) @TEXT(\"third\") }\n.end\n";
    let lib = "* lib\n* @RNL { (0, 1) @TEXT(\"second\") }\n";
    let r = read(&[("/w/top.sp", top), ("/w/lib.inc", lib)]);
    let top_level = r.numbering.iter().find(|n| n.level == 0).unwrap();
    let texts: Vec<&str> = ["first", "second", "third"]
        .into_iter()
        .filter(|t| top_level.authored.iter().any(|line| line.contains(t)))
        .collect();
    assert_eq!(texts, ["first", "second", "third"], "{:?}", top_level.authored);
    let at = |t: &str| top_level.authored.iter().position(|line| line.contains(t)).unwrap();
    assert!(at("first") < at("second") && at("second") < at("third"), "{:?}", top_level.authored);
}

#[test]
fn records_spliced_from_an_include_line_above_do_not_come_before_the_header_record_of_the_file() {
    // the order of header records is that of each file (2.8): the main file's header record below an
    // include line is still its first record, though the included file's records come before it in
    // the level (6.1, 2.2)
    let top = "* top\n.include \"lib.inc\"\nR1 a b 1k\nR2 b 0 1k\n\
               * @RNL(type=\"header\") { @VERSION(\"0.4\"); @ALIAS(\"@SETZ\", \"@PLACE\") }\n\
               * @RNL { #R2 @SETZ(0, 8) }\n.end\n";
    let lib = "* lib\n* @RNL { #R1 @PLACE(4, 0) }\n";
    let r = read(&[("/w/top.sp", top), ("/w/lib.inc", lib)]);
    let all: Vec<_> = r.diagnostics().into_iter().map(|d| d.code).collect();
    assert!(!all.contains(&codes::HEADER_RECORD_NOT_FIRST) && !all.contains(&codes::HEADER_RECORD_MISSING), "{all:?}");
    assert_eq!(shown(&r), []);
    assert_eq!((at(&r, "R1"), at(&r, "R2")), (Some((4.0, 0.0)), Some((0.0, 8.0))));
    // a record of the file itself above its header record still puts it out of order
    let wrong = top.replace("R2 b 0 1k\n", "R2 b 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n");
    let r = read(&[("/w/top.sp", &wrong), ("/w/lib.inc", lib)]);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).map(|d| (d.1, d.3)).collect();
    assert!(errors.contains(&(codes::HEADER_RECORD_NOT_FIRST.to_string(), 6)), "{errors:?}");
}

/// A record of the solver placing an instance, from line 2 of its file.
fn solved(name: &str, at: (i32, i32)) -> String {
    format!("* solved\n* @RNL(type=\"generated\") {{ #{name} @PLACE({}, {}) }}\n", at.0, at.1)
}

#[test]
fn the_records_of_the_solver_of_the_topmost_file_of_an_include_chain_take_effect() {
    // lib.inc was solved on its own; once the top file has records of the solver of its own, the two
    // of lib.inc are left out, with one hint at the first (17)
    let top =
        "* top\nR1 a b 1k\nR2 b 0 1k\n.include \"lib.inc\"\n* @RNL(type=\"generated\") { #R2 @PLACE(0, 8) }\n.end\n";
    let lib = format!(
        "{}* @RNL(type=\"generated\") {{ #R1 @TEXT(\"r\") }}
",
        solved("R1", (4, 0))
    );
    let r = read(&[("/w/top.sp", top), ("/w/lib.inc", &lib)]);
    let lower = codes::GENERATED_OF_LOWER_FILE.to_string();
    assert_eq!(shown(&r), [(Severity::Hint, lower.clone(), "lib.inc".to_string(), 2)]);
    let hint = r.diagnostics().into_iter().find(|d| d.code == codes::GENERATED_OF_LOWER_FILE).unwrap();
    assert_eq!(
        hint.message,
        "the records of the solver of lib.inc take no effect in this level, 2 from this one on: top.sp, which includes it, has its own (17)"
    );
    assert_eq!(at(&r, "R1"), None);
    assert_eq!(at(&r, "R2"), Some((0.0, 8.0)));
    // without them, or with only those whose circuit has changed, lib.inc's take effect
    for top in [
        top.replace("* @RNL(type=\"generated\") { #R2 @PLACE(0, 8) }\n", ""),
        top.replace("type=\"generated\"", "type=\"generated\", circuit=\"0000000000000000\""),
    ] {
        let r = read(&[("/w/top.sp", &top), ("/w/lib.inc", &lib)]);
        assert!(shown(&r).iter().all(|d| d.1 != lower), "{:?}", shown(&r));
        assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    }
}

#[test]
fn the_topmost_file_with_records_of_the_solver_overrides_every_file_below_it() {
    // b.inc includes c.inc: b.inc's override c.inc's; the top file's, when it has them, override both
    let top = "* top\nR1 a b 1k\nR2 b 0 1k\n.include \"b.inc\"\n.end\n";
    let b = format!("{}.include \"c.inc\"\n", solved("R1", (4, 0)));
    let c = solved("R2", (0, 4));
    let r = read(&[("/w/top.sp", top), ("/w/b.inc", &b), ("/w/c.inc", &c)]);
    let hints: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::GENERATED_OF_LOWER_FILE).collect();
    assert_eq!(hints.len(), 1, "{:?}", shown(&r));
    assert!(hints[0]
        .message
        .starts_with("the records of the solver of c.inc take no effect in this level, 1 from this one on: b.inc,"));
    assert_eq!((at(&r, "R1"), at(&r, "R2")), (Some((4.0, 0.0)), None));
    let top = top.replace(".end", "* @RNL(type=\"generated\") { #R2 @PLACE(0, 8) }\n.end");
    let r = read(&[("/w/top.sp", &top), ("/w/b.inc", &b), ("/w/c.inc", &c)]);
    let hints: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::GENERATED_OF_LOWER_FILE).collect();
    assert_eq!(hints.len(), 2, "{:?}", shown(&r));
    assert!(hints.iter().all(|h| h.message.contains(": top.sp, which includes it")));
    assert!(hints[0].message.contains("of b.inc") && hints[1].message.contains("of c.inc"));
    assert_eq!((at(&r, "R1"), at(&r, "R2")), (None, Some((0.0, 8.0))));
}

#[test]
fn the_records_of_the_solver_of_files_side_by_side_all_take_effect() {
    // neither file includes the other: both take effect, in the order of their include lines (2.2)
    let top = "* top\nR1 a b 1k\nR2 b 0 1k\n.include \"a.inc\"\n.include \"b.inc\"\n.end\n";
    let r = read(&[("/w/top.sp", top), ("/w/a.inc", &solved("R1", (4, 0))), ("/w/b.inc", &solved("R2", (0, 4)))]);
    assert!(shown(&r).is_empty(), "{:?}", shown(&r));
    assert_eq!((at(&r, "R1"), at(&r, "R2")), (Some((4.0, 0.0)), Some((0.0, 4.0))));
}

#[test]
fn an_include_line_in_a_subcircuit_splices_into_that_subcircuit() {
    // the nearest level above the included file with a circuit is the subcircuit: host references
    // find its instances, and its records come at the place of the include line in its text (6.1, 2.2)
    let top = "* top\nX1 a b cell\n.subckt cell p n\nR5 p m 1k\nR6 m n 1k\n* @RNL { #R5 @PLACE(0, 0) }\n\
               .include \"cell.inc\"\n* @RNL { #R6 @PLACE(0, 8) }\n.ends cell\n.end\n";
    let inc = "* cell\n* @RNL { #R5 @PLACE(4, 0); #R6 @PLACE(0, 4) }\n";
    let r = read(&[("/w/top.sp", top), ("/w/cell.inc", inc)]);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let cell = r.model.levels.iter().find(|l| l.title == "cell").expect("the level of the subcircuit");
    let at = |name: &str| {
        cell.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).and_then(|o| o.at)
    };
    assert_eq!(at("R5"), Some((4.0, 0.0)));
    assert_eq!(at("R6"), Some((0.0, 8.0)));
    // the same file included above the subcircuit splices into the top level, which has neither
    let top = top.replace(
        ".subckt cell p n\nR5 p m 1k\nR6 m n 1k\n* @RNL { #R5 @PLACE(0, 0) }\n.include \"cell.inc\"\n",
        ".include \"cell.inc\"\n.subckt cell p n\nR5 p m 1k\nR6 m n 1k\n",
    );
    let r = read(&[("/w/top.sp", &top), ("/w/cell.inc", inc)]);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).map(|d| (d.2, d.3)).collect();
    assert_eq!(errors, [("cell.inc".to_string(), 2), ("cell.inc".to_string(), 2)], "{:?}", shown(&r));
}
