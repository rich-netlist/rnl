//! An included file's top-level records are records of the level that includes it (6.1): at the
//! place of the include line, in the order of their file (2.2), read with the aliases of their own
//! file (16.5); a later file that binds a name again binds it anew from its place on, with a hint
//! (6.6); a USE-PACKAGE among them is one of that level (6.1, 16.2); the packages of their file's
//! header record fill in for that level (16.3).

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

/// The header record of an included file that uses the package `name` of `version`, found beside it.
fn header(name: &str, version: &str) -> String {
    format!(
        "* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); @USE-PACKAGE(name=\"{name}\", version=\"{version}\", path=\"{name}-{version}.rnl\") }}\n"
    )
}

/// A package file `name` of `version` that defines the style `$<NAME>_<version>`, the major version
/// in the name, such as `$P_1`, and with `rule`.
fn package(name: &str, version: &str, rule: &str) -> String {
    let style = format!("${}_{}", name.to_uppercase(), version.split('.').next().unwrap());
    format!(
        "@RNL(type=\"header\") {{ @VERSION(\"0.4\"); @PACKAGE(name=\"{name}\", version=\"{version}\") }}\n\
         @RNL {{ {style} = @DEFINE-STYLE {{ }}; {rule} }}\n"
    )
}

#[test]
fn an_included_file_s_header_package_fills_in_for_the_level_that_includes_it() {
    // the top file uses no package p: the one of the included file's header record counts as
    // written in the top file's header record, so its names are found in the whole top level, above
    // the include line and below it, by the included file's own records too (16.3)
    let lib = format!("* lib\n{}* @RNL {{ %d = $P_1 }}\n", header("p", "1.0"));
    let p = package("p", "1.0", "");
    let top = "* top\nR1 a b 1k\n* @RNL { %a = $P_1 }\n.include \"sub/lib.inc\"\n* @RNL { %e = $P_1 }\n.end\n";
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", &lib), ("/w/sub/p-1.0.rnl", &p)]);
    assert_eq!(shown(&r), []);
    // a file with only a header record fills in as well
    let lib = format!("* lib\n{}", header("p", "1.0"));
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", &lib), ("/w/sub/p-1.0.rnl", &p)]);
    assert_eq!(shown(&r), []);
    // and so does a file the included file includes, below the level, in the subcircuits of the top
    // file too
    let top = "* top\nX1 a b cell\n.include \"sub/lib.inc\"\n.subckt cell p n\nR1 p n 1k\n\
               * @RNL { %e = $P_1 }\n.ends cell\n.end\n";
    let lib = "* lib\n.include \"inner.inc\"\n";
    let inner = format!("* inner\n{}", header("p", "1.0"));
    let r =
        read(&[("/w/top.sp", top), ("/w/sub/lib.inc", lib), ("/w/sub/inner.inc", &inner), ("/w/sub/p-1.0.rnl", &p)]);
    assert_eq!(shown(&r), []);
}

#[test]
fn a_package_filled_in_gives_its_rules_to_the_level_that_includes_the_file_as_defaults() {
    // the rule of the package gives R1 of the top level its symbol: the package acts there, at the
    // root, so the top file's own statement overrides it, above the include line or below (16.3)
    let rule = "$S = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1); (4, 0) @PIN(terminal=2) }; \
                # @SELECT-INSTANCE(name=\"R*\") => @SET-SYMBOL $S";
    let p = package("p", "1.0", rule);
    let lib = format!("* lib\n{}", header("p", "1.0"));
    let symbol = |r: &Interpretation| {
        let o = r.model.levels[0].objects.iter().find(|o| o.kind == "instance" && o.id == "#R1").unwrap();
        o.symbol.as_ref().map_or("-".to_string(), |s| s.name.clone())
    };
    let top = "* top\nR1 a b 1k\n.include \"sub/lib.inc\"\n.end\n";
    let r = read(&[("/w/top.sp", top), ("/w/sub/lib.inc", &lib), ("/w/sub/p-1.0.rnl", &p)]);
    assert_eq!(shown(&r), []);
    assert_eq!(symbol(&r), "$S");
    let own = "%T = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1); (0, 4) @PIN(terminal=2) }; #R1 @SET-SYMBOL %T";
    for top in [
        format!("* top\nR1 a b 1k\n* @RNL {{ {own} }}\n.include \"sub/lib.inc\"\n.end\n"),
        format!("* top\nR1 a b 1k\n.include \"sub/lib.inc\"\n* @RNL {{ {own} }}\n.end\n"),
    ] {
        let r = read(&[("/w/top.sp", &top), ("/w/sub/lib.inc", &lib), ("/w/sub/p-1.0.rnl", &p)]);
        assert_eq!(shown(&r), [], "{top}");
        assert_eq!(symbol(&r), "%T", "{top}");
    }
}

#[test]
fn an_included_file_s_header_package_never_replaces_one_the_level_uses() {
    // the top file uses p 2.0: the pin of 1.0 in the included file does not take effect in the top
    // level, without a hint, and still does in the included file's subcircuit (16.3)
    let lib = format!("* lib\n{}.subckt cell p n\nR1 p n 1k\n* @RNL {{ %d = $P_1 }}\n.ends cell\n", header("p", "1.0"));
    let top = format!(
        "* top\n{}X1 a b cell\n.include \"sub/lib.inc\"\n* @RNL {{ %e = $P_2 }}\n.end\n",
        header("p", "2.0").replace("path=\"", "path=\"sub/")
    );
    let files = |top: &str| {
        read(&[
            ("/w/top.sp", top),
            ("/w/sub/lib.inc", &lib),
            ("/w/sub/p-1.0.rnl", &package("p", "1.0", "")),
            ("/w/sub/p-2.0.rnl", &package("p", "2.0", "")),
        ])
    };
    assert_eq!(shown(&files(&top)), []);
    // the top level does not see 1.0
    let top = top.replace("%e = $P_2", "%e = $P_1");
    assert_eq!(shown(&files(&top)), [(Severity::Error, codes::REF_NOT_FOUND.to_string(), "top.sp".to_string(), 5)]);
}

#[test]
fn of_two_included_files_that_pin_one_package_the_first_read_fills_it_in() {
    // a.inc pins q 1.0 and b.inc, read after it, q 2.0: 1.0 fills in for the top level, and b.inc's
    // pin gives a hint there; each file's own subcircuit keeps its own pin (16.3)
    let a = format!("* a\n{}.subckt ca p n\nR1 p n 1k\n* @RNL {{ %d = $Q_1 }}\n.ends ca\n", header("q", "1.0"));
    let b = format!("* b\n{}.subckt cb p n\nR1 p n 1k\n* @RNL {{ %d = $Q_2 }}\n.ends cb\n", header("q", "2.0"));
    let top = "* top\nX1 a b ca\nX2 a b cb\n.include \"a.inc\"\n.include \"b.inc\"\n* @RNL { %e = $Q_1 }\n.end\n";
    let read_with = |top: &str, b: &str| {
        read(&[
            ("/w/top.sp", top),
            ("/w/a.inc", &a),
            ("/w/b.inc", b),
            ("/w/q-1.0.rnl", &package("q", "1.0", "")),
            ("/w/q-2.0.rnl", &package("q", "2.0", "")),
        ])
    };
    let r = read_with(top, &b);
    assert_eq!(shown(&r), [(Severity::Hint, codes::PACKAGE_FILL_IN_TAKEN.to_string(), "b.inc".to_string(), 2)]);
    let hint = r.diagnostics().into_iter().find(|d| d.code == codes::PACKAGE_FILL_IN_TAKEN).unwrap();
    let text = r.sink.render(hint);
    assert!(text.contains("b.inc uses package q, version 2.0") && text.contains("version 1.0 of a.inc"), "{text}");
    // the top level does not see 2.0
    let r = read_with(&top.replace("$Q_1 }", "$Q_2 }"), &b);
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).collect();
    assert_eq!(errors, [(Severity::Error, codes::REF_NOT_FOUND.to_string(), "top.sp".to_string(), 6)]);
    // the same version pinned twice is one package: no hint
    let b = b.replace("version=\"2.0\", path=\"q-2.0.rnl", "version=\"1.0\", path=\"q-1.0.rnl").replace("$Q_2", "$Q_1");
    assert_eq!(shown(&read_with(top, &b)), []);
}

#[test]
fn the_standard_package_an_included_file_pins_counts_as_the_main_file_s() {
    // with the setting that adds the standard package, the main file's header record writes none;
    // the included file's pin fills it in, so the setting adds nothing (16.3)
    let top = "* top\nR1 a b 1k\n.include \"lib.inc\"\n.end\n";
    let lib =
        "* lib\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n";
    let provider = MemoryProvider::new().with("/w/top.sp", top).with("/w/lib.inc", lib);
    let options = Options { include_std: true, ..Options::default() };
    let r = interpret_file(Path::new("/w/top.sp"), None, &provider, &options).unwrap();
    assert_eq!(r.included_standard, None);
    let provider = MemoryProvider::new().with("/w/top.sp", top).with("/w/lib.inc", "* lib\n");
    let r = interpret_file(Path::new("/w/top.sp"), None, &provider, &options).unwrap();
    assert!(r.included_standard.is_some());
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

#[test]
fn a_comment_file_that_includes_a_netlist_draws_it_as_the_netlist_alone() {
    // a comment file uses no package of its own: the packages of the netlist's header record fill
    // in for it, their rules too, so each level is drawn as when the netlist is opened (16.3, 2.10)
    let rule = "$S = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1); (4, 0) @PIN(terminal=2) }; \
                # @SELECT-INSTANCE(name=\"R*\") => @SET-SYMBOL $S";
    let netlist = format!(
        "* amp\n{}X1 a b cell\nR1 a b 1k\n.subckt cell p n\nR2 p n 1k\n* @RNL {{ #R2 @PLACE(0, 0) }}\n.ends cell\n\
         * @RNL {{ #R1 @PLACE(0, 0); #X1 @PLACE(10, 0) }}\n.end\n",
        header("p", "1.0")
    );
    let comments = "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n\
                    * @RNL(type=\"comment\", anchor=\"#R1\", id=\"k3f9ab\", text=\"why 1k?\") {}\n";
    let p = package("p", "1.0", rule);
    let alone = read(&[("/w/amp.sp", &netlist), ("/w/p-1.0.rnl", &p)]);
    let through = read(&[("/w/amp.sp.comment.rnl", comments), ("/w/amp.sp", &netlist), ("/w/p-1.0.rnl", &p)]);
    assert_eq!(shown(&alone), []);
    assert_eq!(shown(&through), []);
    assert_eq!(alone.model.levels.len(), through.model.levels.len());
    for (a, b) in alone.model.levels.iter().zip(&through.model.levels) {
        assert_eq!(format!("{:?}", a.objects), format!("{:?}", b.objects), "{}", a.title);
    }
    let o = through.model.levels[0].objects.iter().find(|o| o.id == "#R1").unwrap();
    assert_eq!(o.symbol.as_ref().map(|s| s.name.as_str()), Some("$S"));
}

#[test]
fn an_included_file_s_header_package_fills_in_for_the_subcircuit_its_include_line_is_in() {
    // the include line is in the subcircuit cell, so cell is the level that includes the file: the
    // package fills in there and below, and not in the top level or in another subcircuit (16.3, 6.1)
    let rule = "$S = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1); (4, 0) @PIN(terminal=2) }; \
                # @SELECT-INSTANCE(name=\"R*\") => @SET-SYMBOL $S";
    let p = package("p", "1.0", rule);
    let lib = format!("* lib\n{}", header("p", "1.0"));
    let top = |top_record: &str, other_record: &str| {
        format!(
            "* top\nX1 a b cell\nX2 a b other\nR9 a b 1k\n{top_record}.subckt cell p n\nR1 p n 1k\n\
             .include \"sub/lib.inc\"\n* @RNL {{ %e = $P_1 }}\n.ends cell\n.subckt other p n\nR2 p n 1k\n\
             {other_record}.ends other\n.end\n"
        )
    };
    let files = |top: &str| read(&[("/w/top.sp", top), ("/w/sub/lib.inc", &lib), ("/w/sub/p-1.0.rnl", &p)]);
    let r = files(&top("", ""));
    assert_eq!(shown(&r), []);
    // its rule acts in cell, and not in the top level or in other
    let symbol = |r: &Interpretation, level: &str, name: &str| {
        let level = r.model.levels.iter().find(|l| l.title == level).unwrap();
        let o = level.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).unwrap();
        o.symbol.as_ref().map_or("-".to_string(), |s| s.name.clone())
    };
    assert_eq!(symbol(&r, "cell", "R1"), "$S");
    assert_ne!(symbol(&r, "top.sp", "R9"), "$S");
    assert_ne!(symbol(&r, "other", "R2"), "$S");
    // nor are its names found there
    let r = files(&top("* @RNL { %t = $P_1 }\n", ""));
    assert_eq!(shown(&r), [(Severity::Error, codes::REF_NOT_FOUND.to_string(), "top.sp".to_string(), 5)]);
    let r = files(&top("", "* @RNL { %o = $P_1 }\n"));
    assert_eq!(shown(&r), [(Severity::Error, codes::REF_NOT_FOUND.to_string(), "top.sp".to_string(), 12)]);
}
