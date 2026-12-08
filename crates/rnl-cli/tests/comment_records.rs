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
    *   @TEXT(\"here\") @AT (12, 0)\n\
    * }\n\
    * @RNL(type=\"comment\", reply=\"k3f9ab\", by=\"agent\", time=\"2026-12-07T10:20Z\", status=\"resolved\", text=\"Kept: \\\\ it sets the gain\") {}\n\
    .end\n";

#[test]
fn a_comment_record_reads_without_diagnostics_and_draws_nothing() {
    let (plain, commented) = (read(PLAIN, false), read(COMMENTED, false));
    assert!(shown(&commented).is_empty(), "{:?}", shown(&commented));
    // no object, graphic, name or fact comes of it: the level is drawn as without it (2.10)
    assert_eq!(format!("{:?}", commented.model.levels), format!("{:?}", plain.model.levels));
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
