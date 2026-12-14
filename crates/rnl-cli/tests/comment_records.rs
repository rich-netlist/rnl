//! Comment records, `type="comment"` (2.8, 2.10): their fields are read, the fields of other
//! records are errors in them and theirs in other records, and they are not interpreted as RNL of
//! the level, so they draw nothing and are no input of the solver.

use std::path::Path;

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

fn read(text: &str, problems: bool) -> Interpretation {
    let provider = MemoryProvider::new().with("/w/top.sp", text);
    let options = Options { std: false, problems, ..Options::default() };
    interpret_file(Path::new("/w/top.sp"), None, &provider, &options).unwrap()
}

/// The diagnostics but the hints that every such document gives, as (severity, code, line).
fn shown(r: &Interpretation) -> Vec<(Severity, String, u32)> {
    let quiet = [codes::HEADER_RECORD_MISSING, codes::UNPLACED_OBJECTS];
    r.diagnostics()
        .into_iter()
        .filter(|d| !quiet.contains(&d.code) && d.code.to_string() != "RNL7005")
        .map(|d| (d.severity, d.code.to_string(), d.loc.as_ref().map_or(0, |l| l.line)))
        .collect()
}

const PLAIN: &str = "* top\nR1 a b 1k\nR2 b 0 1k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(0, 8) }\n.end\n";

/// The same netlist with a thread of two comments, one with marks in its body.
const COMMENTED: &str = "* top\nR1 a b 1k\nR2 b 0 1k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(0, 8) }\n\
    * @RNL(type=\"comment\", anchor=\"#R1\", id=\"k3f9ab\", by=\"reviewer\", time=\"2026-12-07T10:02Z\", text=\"Why 1k here?\") {\n\
    *   @RECTANGLE {(-2, -3) (10, 6)};\n\
    *   (12, 0) @TEXT(\"here\")\n\
    * }\n\
    * @RNL(type=\"comment\", reply=\"k3f9ab\", by=\"agent\", time=\"2026-12-07T10:20Z\", status=\"resolved\", text=\"Kept: \\\\ it sets the gain\") {}\n\
    .end\n";

#[test]
fn a_comment_record_reads_without_diagnostics_and_draws_nothing() {
    let (plain, commented) = (read(PLAIN, false), read(COMMENTED, false));
    assert!(shown(&commented).is_empty(), "{:?}", shown(&commented));
    // no object, graphic, name or fact comes of it: the level is drawn as without it (2.10)
    let mut levels = commented.model.levels.clone();
    assert_eq!(levels[0].comments.len(), 2);
    levels[0].comments.clear();
    assert_eq!(format!("{levels:?}"), format!("{:?}", plain.model.levels));
    assert!(commented.failed.is_empty(), "{:?}", commented.failed);
}

#[test]
fn a_comment_record_is_no_input_of_the_solver() {
    let (plain, commented) = (read(PLAIN, true), read(COMMENTED, true));
    assert_eq!(plain.problems.len(), 1);
    // the same problem but for the lines the level spans, and so the same hash of chapter 17
    let digest = |r: &Interpretation| rnl_runtime::problem::input_digest(&r.problems[0]);
    assert_eq!(digest(&commented), digest(&plain));
    let mut same = commented.problems[0].clone();
    same.end_line = plain.problems[0].end_line;
    assert_eq!(format!("{same:?}"), format!("{:?}", plain.problems[0]));
}

#[test]
fn the_fields_of_a_comment_in_another_record_and_others_in_a_comment_are_errors() {
    let text = "* top\nR1 a b 1k\n\
        * @RNL(text=\"a note\", status=\"open\") { #R1 @PLACE(0, 0) }\n\
        * @RNL(type=\"comment\", anchor=\"#R1\", priority=\"high\", hash=\"sig2:0\", language=\"spice\") {}\n\
        * @RNL(type=\"comment\", status=\"closed\", text=\"done?\") {}\n\
        .end\n";
    let r = read(text, false);
    let comment_field = codes::RECORD_HEADER_COMMENT_FIELD.to_string();
    let in_comment = codes::RECORD_HEADER_FIELD_IN_COMMENT.to_string();
    let bad_value = codes::RECORD_HEADER_FIELD_BAD_VALUE.to_string();
    assert_eq!(
        shown(&r),
        [
            (Severity::Error, comment_field.clone(), 3),
            (Severity::Error, comment_field, 3),
            (Severity::Error, in_comment.clone(), 4),
            (Severity::Error, in_comment.clone(), 4),
            (Severity::Error, in_comment, 4),
            (Severity::Error, bad_value, 5),
        ]
    );
    let messages: Vec<_> = r.diagnostics().into_iter().map(|d| d.message.clone()).collect();
    assert!(messages.contains(
        &"record header field text is written only with type=\"comment\", in a comment record; treated as not written (2.8)"
            .to_string()
    ));
    assert!(messages.contains(
        &"record header field priority is not written in a comment record; treated as not written (2.8)".to_string()
    ));
    // the authored record still takes effect, its comment fields treated as not written
    let r1 = r.model.levels[0].objects.iter().find(|o| o.id == "#R1").unwrap();
    assert_eq!(r1.at, Some((0.0, 0.0)));
}

#[test]
fn a_comment_record_before_the_header_record_leaves_it_out_of_place() {
    // a comment record is a record of its file: the header record comes before it (2.8)
    let text = "* top\nR1 a b 1k\n* @RNL(type=\"comment\", text=\"first\") {}\n\
                * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n.end\n";
    let r = read(text, false);
    assert_eq!(shown(&r), [(Severity::Error, codes::HEADER_RECORD_NOT_FIRST.to_string(), 4)]);
}

#[test]
fn solving_and_stripping_the_records_of_the_solver_keep_the_comment_records() {
    // every tool keeps comment records as they are when it writes a file (2.10)
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("rnl-comment-records");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("top.sp");
    std::fs::write(&input, COMMENTED).unwrap();
    let thread = &COMMENTED[COMMENTED.find("* @RNL(type=\"comment\"").unwrap()..COMMENTED.find(".end").unwrap()];
    let rnl = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_rnl")).args(args).output().unwrap();
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    let (solved, stripped) = (dir.join("solved"), dir.join("stripped.sp"));
    rnl(&["solve", &input.to_string_lossy(), "-o", &solved.to_string_lossy(), "--solver-options", "time_limit=none"]);
    let text = std::fs::read_to_string(solved.join("top.sp")).unwrap().replace("\r\n", "\n");
    assert!(text.contains("type=\"generated\""), "{text}");
    assert!(text.contains(thread), "{text}");
    rnl(&["strip-generated", &solved.join("top.sp").to_string_lossy(), "-o", &stripped.to_string_lossy()]);
    let text = std::fs::read_to_string(&stripped).unwrap().replace("\r\n", "\n");
    assert!(!text.contains("type=\"generated\""), "{text}");
    assert!(text.contains(thread), "{text}");
}

#[test]
fn the_comments_of_a_level_are_listed_with_their_fields_and_marks() {
    let r = read(COMMENTED, false);
    let comments = &r.model.levels[0].comments;
    assert_eq!(comments.len(), 2);
    let (first, answer) = (&comments[0], &comments[1]);
    assert_eq!(first.id.as_deref(), Some("k3f9ab"));
    assert_eq!(first.by.as_deref(), Some("reviewer"));
    assert_eq!(first.text, "Why 1k here?");
    assert!(!first.resolved);
    assert_eq!((first.anchor.as_deref(), first.target.as_deref()), (Some("#R1"), Some("#R1")));
    assert_eq!(first.origin, Some((0.0, 0.0)));
    assert_eq!((first.file.as_str(), first.line), ("top.sp", 5));
    let marks: Vec<_> = first.marks.iter().map(|m| (m.kind, m.points.clone(), m.text.clone())).collect();
    assert_eq!(
        marks,
        [("RECTANGLE", vec![(-2.0, -3.0), (10.0, 6.0)], None), ("TEXT", vec![(12.0, 0.0)], Some("here".to_string()))]
    );
    // the answer: a line break where the text writes \\, and its own status (2.10)
    assert_eq!(answer.reply.as_deref(), Some("k3f9ab"));
    assert_eq!(answer.text, "Kept: \n it sets the gain");
    assert!(answer.resolved);
    assert_eq!((answer.anchor.as_deref(), answer.origin), (None, Some((0.0, 0.0))));
}

#[test]
fn comments_are_ordered_by_time_then_by_text() {
    let text = "* top\nR1 a b 1k\n\
        * @RNL(type=\"comment\", time=\"2026-12-08T09:00Z\", text=\"later\") {}\n\
        * @RNL(type=\"comment\", time=\"2026-12-07T09:00Z\", text=\"b\") {}\n\
        * @RNL(type=\"comment\", time=\"2026-12-07T09:00Z\", text=\"a\") {}\n\
        .end\n";
    let r = read(text, false);
    let texts: Vec<_> = r.model.levels[0].comments.iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["a", "b", "later"]);
}

#[test]
fn a_statement_other_than_a_mark_in_a_comment_is_an_error_and_is_not_drawn() {
    let text = "* top\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n\
        * @RNL(type=\"comment\", anchor=\"#R1\", text=\"marks\") {\n\
        *   #R1 @PLACE(20, 20);\n\
        *   %b = @LINE {(0, 0) (1, 1)};\n\
        *   @LINE {(0, 0) (_, 1)};\n\
        *   (0, 0) @TEXT(\"${name}\");\n\
        *   (0, 0) @CIRCLE(radius=2, fill=\"pink\");\n\
        *   @LINE {(0, 0) (2, 2)}\n\
        * }\n\
        .end\n";
    let r = read(text, false);
    let body = codes::COMMENT_BODY_STATEMENT.to_string();
    let errors: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Error).map(|d| (d.1, d.2)).collect();
    assert_eq!(
        errors,
        [(body.clone(), 5), (body.clone(), 6), (body.clone(), 7), (body, 8), (codes::PARAM_BAD_ENUM.to_string(), 9)]
    );
    // nothing of the body is interpreted: R1 stays where the authored record puts it
    let r1 = r.model.levels[0].objects.iter().find(|o| o.id == "#R1").unwrap();
    assert_eq!(r1.at, Some((0.0, 0.0)));
    // the marks that are graphics are kept, a parameter written wrong left out
    let marks = &r.model.levels[0].comments[0].marks;
    let kinds: Vec<_> = marks.iter().map(|m| m.kind).collect();
    assert_eq!(kinds, ["CIRCLE", "LINE"]);
    let params: Vec<_> = marks[0].params.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(params, ["radius"]);
}

#[test]
fn an_anchor_is_found_in_the_level_as_drawn_or_a_hint_says_why_not() {
    let text = "* top\nR1 a b 1k\nR2 b 0 1k\n* @RNL { #R1 @PLACE(10, 20); %p = (4, 5) }\n\
        * @RNL(type=\"comment\", anchor=\"#R1:2\", text=\"terminal\") { (1, 1) @TEXT(\"t\") }\n\
        * @RNL(type=\"comment\", anchor=\"&b\", text=\"net\") { (1, 1) @TEXT(\"n\") }\n\
        * @RNL(type=\"comment\", anchor=\"%p\", text=\"point\") { (1, 1) @TEXT(\"p\") }\n\
        * @RNL(type=\"comment\", anchor=\"#r1\", text=\"instance, case\") {}\n\
        * @RNL(type=\"comment\", anchor=\"#R9\", text=\"gone\") { (1, 1) @TEXT(\"g\") }\n\
        * @RNL(type=\"comment\", anchor=\"#R2\", text=\"not placed\") { (1, 1) @TEXT(\"u\") }\n\
        * @RNL(type=\"comment\", anchor=\"#R2\", text=\"not placed, no marks\") {}\n\
        .end\n";
    let r = read(text, false);
    let level = &r.model.levels[0];
    let by_text = |t: &str| level.comments.iter().find(|c| c.text == t).unwrap();
    let pin = level.objects.iter().find(|o| o.id == "#R1").unwrap().pins.iter().find(|p| p.terminals == ["#R1:2"]);
    assert_eq!(by_text("terminal").target.as_deref(), Some("#R1:2"));
    assert_eq!(by_text("terminal").origin, pin.unwrap().at);
    assert_eq!((by_text("net").target.as_deref(), by_text("net").origin), (Some("&b"), Some((0.0, 0.0))));
    assert_eq!(by_text("point").origin, Some((4.0, 5.0)));
    assert_eq!(by_text("instance, case").target.as_deref(), Some("#R1"));
    assert_eq!((by_text("gone").target.as_deref(), by_text("gone").origin), (None, None));
    assert_eq!((by_text("not placed").target.as_deref(), by_text("not placed").origin), (Some("#R2"), None));
    // one hint for the anchor not found, one for the anchor without a position that has marks
    let hints: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Hint).map(|d| (d.1, d.2)).collect();
    assert_eq!(
        hints,
        [(codes::COMMENT_ANCHOR_NOT_FOUND.to_string(), 9), (codes::COMMENT_ANCHOR_UNPLACED.to_string(), 10)]
    );
}

const AMP: &str = "* top\nX1 a b amp\n.subckt amp in out\nR1 in out 1k\nC1 out 0 1p\n\
    * @RNL { #R1 @PLACE(0, 0); #C1 @PLACE(4, 0) }\n.ends amp\n";

#[test]
fn a_comment_with_scope_is_listed_in_the_subcircuit_and_interpreted_there_neither() {
    let comment =
        "* @RNL(type=\"comment\", scope=\"amp\", anchor=\"#C1\", text=\"why 1p?\") { @RECTANGLE {(-1, -1) (1, 1)} }\n";
    // a comment of the host in place of the record, so that the lines are the same
    let plain = read(&AMP.replace(".subckt", "* @RNL { #X1 @PLACE(0, 0) }\n* a remark\n.subckt"), false);
    let commented = read(&AMP.replace(".subckt", &format!("* @RNL {{ #X1 @PLACE(0, 0) }}\n{comment}.subckt")), false);
    assert!(shown(&commented).is_empty(), "{:?}", shown(&commented));
    let amp = |r: &Interpretation| r.model.levels.iter().position(|l| l.name == "amp").unwrap();
    let (k, j) = (amp(&commented), amp(&plain));
    let comments = &commented.model.levels[k].comments;
    assert_eq!(comments.len(), 1);
    assert_eq!((comments[0].target.as_deref(), comments[0].origin), (Some("#C1"), Some((4.0, 0.0))));
    assert!(commented.model.levels.iter().filter(|l| l.name != "amp").all(|l| l.comments.is_empty()));
    // the subcircuit draws as without it: no graphic, object or fact comes of the record there
    let mut levels = commented.model.levels.clone();
    levels[k].comments.clear();
    assert_eq!(format!("{:?}", levels[k]), format!("{:?}", plain.model.levels[j]));
}

#[test]
fn a_comment_whose_scope_is_not_found_is_kept_with_a_hint() {
    let comment = "* @RNL(type=\"comment\", scope=\"nope\", anchor=\"#C1\", text=\"where?\") {}\n";
    let r = read(&AMP.replace(".subckt", &format!("{comment}.subckt")), false);
    // a hint, not the error of 2.6
    assert_eq!(shown(&r), [(Severity::Hint, codes::COMMENT_SCOPE_NOT_FOUND.to_string(), 3)]);
    let top = r.model.levels.iter().find(|l| l.name != "amp").unwrap();
    assert_eq!(top.comments.len(), 1);
    assert_eq!((top.comments[0].text.as_str(), top.comments[0].target.as_deref()), ("where?", None));
}

#[test]
fn a_pin_named_as_an_anchor_is_found_at_its_place_in_the_symbol() {
    // `#R1::top` is the pin named top in the symbol of R1, `%u::tip` the pin named tip in the symbol
    // of the usage u (6.5, 9.2.4); a pin of an object without a position has none (2.10)
    let text = "* top\nR1 a b 1k\nR2 b 0 1k\n\
        * @RNL {\n\
        *   $BOX = @DEFINE-SYMBOL { %top = (0, 3) @PIN(terminal=1); %bottom = (0, -3) @PIN(terminal=2); @RECTANGLE {(-1, -3) (1, 3)} };\n\
        *   $FLAG = @DEFINE-SYMBOL { %tip = (2, 0) @PIN(terminal=\"t\"); @LINE {(0, 0) (2, 0)} };\n\
        *   $MARK = @DEFINE(roles=[\"t\"]) {};\n\
        *   {#R1 #R2} @SET-SYMBOL $BOX;\n\
        *   #R1 @PLACE(10, 20);\n\
        *   %u = #R1:2 @AS $MARK => @SET-SYMBOL $FLAG => @PLACE(30, 0)\n\
        * }\n\
        * @RNL(type=\"comment\", anchor=\"#R1::top\", text=\"instance pin\") { (1, 1) @TEXT(\"i\") }\n\
        * @RNL(type=\"comment\", anchor=\"#r1::top\", text=\"instance pin, case\") {}\n\
        * @RNL(type=\"comment\", anchor=\"%u::tip\", text=\"usage pin\") { (1, 1) @TEXT(\"u\") }\n\
        * @RNL(type=\"comment\", anchor=\"%u::t\", text=\"usage role\") {}\n\
        * @RNL(type=\"comment\", anchor=\"#R2::top\", text=\"pin, no position\") { (1, 1) @TEXT(\"n\") }\n\
        * @RNL(type=\"comment\", anchor=\"#R1::nope\", text=\"no such pin\") {}\n\
        .end\n";
    let r = read(text, false);
    let errors: Vec<_> =
        r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).map(|d| r.sink.render(d)).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let level = &r.model.levels[0];
    let by_text = |t: &str| level.comments.iter().find(|c| c.text == t).unwrap();
    let pin_at = |id: &str, k: usize| level.objects.iter().find(|o| o.id == id).unwrap().pins[k].at;
    assert_eq!(by_text("instance pin").origin, Some((10.0, 23.0)));
    assert_eq!(by_text("instance pin").origin, pin_at("#R1", 0));
    assert_eq!(by_text("instance pin, case").origin, Some((10.0, 23.0)));
    assert_eq!(by_text("usage pin").target.as_deref(), Some("%u::tip"));
    assert_eq!(by_text("usage pin").origin, pin_at("%u", 0));
    assert!(by_text("usage pin").origin.is_some());
    // a role of a usage is what fills it: the terminal R1:2, at its pin
    assert_eq!(by_text("usage role").origin, Some((10.0, 17.0)));
    assert_eq!(
        (by_text("pin, no position").target.as_deref(), by_text("pin, no position").origin),
        (Some("#R2::top"), None)
    );
    assert_eq!(by_text("no such pin").target, None);
    let hints: Vec<_> = shown(&r).into_iter().filter(|d| d.0 == Severity::Hint).map(|d| (d.1, d.2)).collect();
    assert_eq!(
        hints,
        [(codes::COMMENT_ANCHOR_UNPLACED.to_string(), 16), (codes::COMMENT_ANCHOR_NOT_FOUND.to_string(), 17)]
    );
}

#[test]
fn a_bundle_is_found_by_its_name_and_its_terminals_at_its_pins() {
    // a bundle is an object the level names: `%x`, compared as written (3.6); its terminals are those
    // of its first member (11.8)
    let text = "* top\n.subckt unit in out\nR1 in out 1k\n.ends unit\n\
        XI0<1> D<1> out unit\nXI0<0> D<0> out unit\n\
        * @RNL { #XI0<1:0> @BUNDLE => @PLACE(30, 10) => %x }\n\
        * @RNL(type=\"comment\", anchor=\"%x\", text=\"bundle\") {}\n\
        * @RNL(type=\"comment\", anchor=\"%x:out\", text=\"bundle terminal\") {}\n\
        * @RNL(type=\"comment\", anchor=\"%X\", text=\"bundle, other case\") {}\n\
        .end\n";
    let r = read(text, false);
    let level = r.model.levels.iter().find(|l| l.kind == "file").unwrap();
    let by_text = |t: &str| level.comments.iter().find(|c| c.text == t).unwrap();
    let bundle = level.objects.iter().find(|o| o.kind == "bundle").unwrap();
    assert_eq!((by_text("bundle").target.as_deref(), by_text("bundle").origin), (Some("%x"), Some((30.0, 10.0))));
    let pin = bundle.pins.iter().find(|p| p.terminals.iter().any(|t| t.ends_with(":2"))).unwrap();
    assert_eq!(by_text("bundle terminal").origin, pin.at);
    assert!(by_text("bundle terminal").origin.is_some());
    assert_eq!(by_text("bundle, other case").target, None);
}

#[test]
fn a_graphic_or_a_text_as_an_anchor_draws_the_marks_from_its_own_point() {
    // a graphic from its first point, a text from the point it is drawn at, a key text of an object
    // too, as a named point from its position (2.10)
    let text = "* top\nR1 a b 1k\n\
        * @RNL {\n\
        *   #R1 @PLACE(10, 20);\n\
        *   %f1 = @RECTANGLE {(2, 3) (6, 7)};\n\
        *   (50, 18) @TEXT(\"note\") => %n1;\n\
        *   #R1 @TEXT(\"R\", key=\"name\", dx=1, dy=2)\n\
        * }\n\
        * @RNL(type=\"comment\", anchor=\"%f1\", text=\"graphic\") { (1, 1) @TEXT(\"g\") }\n\
        * @RNL(type=\"comment\", anchor=\"%n1\", text=\"text\") { (1, 1) @TEXT(\"t\") }\n\
        * @RNL(type=\"comment\", anchor=\"#R1::name\", text=\"key text\") { (1, 1) @TEXT(\"k\") }\n\
        .end\n";
    let r = read(text, false);
    assert!(shown(&r).iter().all(|d| d.0 != Severity::Error), "{:?}", shown(&r));
    let level = &r.model.levels[0];
    let by_text = |t: &str| level.comments.iter().find(|c| c.text == t).unwrap();
    assert_eq!((by_text("graphic").target.as_deref(), by_text("graphic").origin), (Some("%f1"), Some((2.0, 3.0))));
    assert_eq!((by_text("text").target.as_deref(), by_text("text").origin), (Some("%n1"), Some((50.0, 18.0))));
    let label = level.texts.iter().find(|t| t.object_id == "#R1::name").unwrap();
    assert_eq!(by_text("key text").target.as_deref(), Some("#R1::name"));
    assert_eq!(by_text("key text").origin, Some(label.anchor));
    assert_ne!(label.anchor, (0.0, 0.0));
}

#[test]
fn comment_layers_are_metadata_and_only_apply_to_comments() {
    let with = |fields: &str| {
        PLAIN.replace(".end", &format!("* @RNL(type=\"comment\", {fields}) {{ @LINE {{(0,0) (1,1)}} }}\n.end"))
    };
    let plain = read(PLAIN, true);
    for layer in ["default", "red", "bias-check", "blue"] {
        let r = read(&with(&format!("layer=\"{layer}\", modified=\"now\"")), true);
        assert!(shown(&r).is_empty(), "{:?}", shown(&r));
        let c = &r.model.levels[0].comments[0];
        assert_eq!(c.layer.as_deref(), (layer != "default").then_some(layer));
        assert_eq!(c.modified.as_deref(), Some("now"));
        assert_eq!(
            rnl_runtime::problem::input_digest(&plain.problems[0]),
            rnl_runtime::problem::input_digest(&r.problems[0])
        );
    }
    for (fields, code) in [
        ("layer=\"\"", codes::RECORD_HEADER_FIELD_BAD_VALUE),
        ("layer=\"red \"", codes::RECORD_HEADER_FIELD_BAD_VALUE),
        ("layer=\"r\ted\"", codes::RECORD_HEADER_FIELD_BAD_VALUE),
        ("layer=1", codes::RECORD_HEADER_FIELD_NOT_STRING),
        ("layer=\"red\", layer=\"blue\"", codes::RECORD_HEADER_FIELD_TWICE),
    ] {
        let r = read(&with(fields), false);
        assert!(r.diagnostics().iter().any(|d| d.code == code), "{fields}: {:?}", shown(&r));
        assert!(r.model.levels[0].comments[0].layer.is_none());
    }
    let r = read(&PLAIN.replace("@RNL {", "@RNL(layer=\"green\") {"), false);
    assert!(r.diagnostics().iter().any(|d| d.code == codes::RECORD_HEADER_COMMENT_FIELD));
}

#[test]
fn long_strokes_and_many_marks_have_bounded_readings() {
    let line = |n| format!("@LINE {{{}}}", "(1,2) ".repeat(n));
    let record = |body: &str| format!("* @RNL(type=\"comment\",layer=\"green\") {{ {body} }}\n");
    let exact = line(4096);
    let full = [exact.as_str(); 8].join("; ");
    let text = PLAIN.replace(".end", &(record(&full).repeat(8) + &record(&line(2)) + ".end"));
    let r = read(&text, false);
    let comments = &r.model.levels[0].comments;
    assert_eq!(comments.len(), 9);
    assert_eq!(comments[7].marks.len(), 8);
    assert!(!comments[7].incomplete);
    assert!(comments[8].marks.is_empty());
    assert!(comments[8].incomplete);
    assert!(r.diagnostics().iter().any(|d| d.message.contains("262144")));
    drop(r);
    for (body, count) in [(line(4097), 0), (format!("{full}; {}", line(2)), 8), (vec![line(2); 1025].join("; "), 1024)]
    {
        let r = read(&PLAIN.replace(".end", &(record(&body) + ".end")), false);
        assert_eq!(r.model.levels[0].comments[0].marks.len(), count);
        assert!(r.model.levels[0].comments[0].incomplete);
        assert!(r.diagnostics().iter().any(|d| d.code == codes::COMMENT_BODY_STATEMENT));
    }
}

#[test]
fn incomplete_only_marks_the_record_that_lost_body_data() {
    for bad in [
        "#R1 @PLACE(0, 0)",
        "@LINE {(1, 2) (3, $Y)}",
        "@LINE {(1, 2); (3, $Y); (4, 5)}",
        "@LINE(unknown=1) {(0, 0) (1, 1)}",
        "@LINE(arrow=\"bad\") {(0, 0) (1, 1)}",
        "@LINE(arrow=\"end\", arrow=\"start\") {(0, 0) (1, 1)}",
        "(0, 0) @RECTANGLE(width=1)",
    ] {
        let text = format!(
            "* @RNL(type=\"comment\", text=\"A\") {{ {bad}; @LINE {{(0, 0) (1, 1)}} }}\n\
            * @RNL(type=\"comment\", text=\"B\", anchor=\"#gone\") {{ (1, 2) @TEXT(\"label\") }}\n.end"
        );
        let r = read(&PLAIN.replace(".end", &text), false);
        let comments = &r.model.levels[0].comments;
        assert_eq!(comments.len(), 2, "{bad}");
        assert!(comments[0].incomplete, "{bad}: {:?}", comments[0]);
        assert!(!comments[0].marks.is_empty());
        assert!(!comments[1].incomplete, "{bad}");
    }
}
