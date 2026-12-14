//! Comment records written at the user's request (2.10): a comment file, adding a comment and a
//! reply, resolving and reopening, new words, deleting, and what is refused.

use std::collections::BTreeMap;

use rnl_edit::comments::{comment_file, edit_comments, new_id, utc_minute, CommentOp, Stamp};
use rnl_edit::replace::{Failure, Reading};
use rnl_runtime::diag::codes;
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::Options;

const AMP: &str = "* amp\n\
* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
.subckt cell a b\n\
R1 a b 1k\n\
.ends\n\
M1 d g 0 0 nmos\n\
X1 d g cell\n\
* @RNL { #M1 @PLACE(0, 0) }\n\
.end\n";

/// The time of the changes, but where a test gives another.
const TIME: &str = "2026-12-09T10:31Z";

/// The comment file of amp.sp and amp.sp beside it.
fn files(comments: &str) -> MemoryProvider {
    MemoryProvider::new().with("/w/amp.sp", AMP).with("/w/amp.sp.comment.rnl", comments)
}

/// Make the change to `entry` of `files`, and give the new text, or the refusal.
fn edit(files: &MemoryProvider, entry: &str, op: &CommentOp, seed: u64) -> Result<(String, String), Failure> {
    edit_at(files, entry, op, seed, TIME)
}

/// [`edit`] at the time `time`.
fn edit_at(
    files: &MemoryProvider,
    entry: &str,
    op: &CommentOp,
    seed: u64,
    time: &str,
) -> Result<(String, String), Failure> {
    let formats = BTreeMap::new();
    let options = Options::default();
    let reading = Reading { entry, dialect: None, formats: &formats, options: &options };
    edit_comments(&reading, files, op, &Stamp { time: time.into(), seed }).map(|w| (w.text, w.id))
}

fn code(result: Result<(String, String), Failure>) -> String {
    match result {
        Err(Failure::Refused(r)) => r.code.to_string(),
        other => panic!("not refused: {other:?}"),
    }
}

fn add(anchor: Option<&str>, text: &str, marks: &[&str]) -> CommentOp {
    CommentOp::AddComment {
        layer: None,
        level: None,
        scope: None,
        anchor: anchor.map(str::to_string),
        text: text.into(),
        by: Some("reviewer".into()),
        marks: marks.iter().map(|m| m.to_string()).collect(),
        marks_at: None,
    }
}

#[test]
fn a_comment_file_includes_its_source_and_has_a_header() {
    assert_eq!(
        comment_file("amp.sp", "spice").unwrap(),
        "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n"
    );
    assert_eq!(
        comment_file("amp.scs", "spectre").unwrap(),
        "* comments for amp.scs\nsimulator lang=spectre\ninclude \"amp.scs\"\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\n"
    );
    assert!(comment_file("a\"b.sp", "spice").is_err());
    assert!(comment_file("amp.sp", "text").is_err());
}

#[test]
fn a_comment_and_its_thread_are_written_into_the_comment_file() {
    let entry = "/w/amp.sp.comment.rnl";
    let start = comment_file("amp.sp", "spice").unwrap();
    let (text, id) = edit(
        &files(&start),
        entry,
        &add(Some("#M1"), "Why W=4u?\nAsk the owner", &["@RECTANGLE {(-2, -3) (10, 6)}"]),
        1,
    )
    .unwrap();
    assert_eq!(
        text,
        format!(
            "{start}* @RNL(type=\"comment\", anchor=\"#M1\", id=\"{id}\", by=\"reviewer\", time=\"2026-12-09T10:31Z\", \
             text=\"Why W=4u?\\\\Ask the owner\") {{\n\
             *   @RECTANGLE {{(-2, -3) (10, 6)}}\n\
             * }}\n"
        )
    );
    let reply = CommentOp::Reply { to: id.clone(), text: "Changed W to 2u".into(), by: Some("agent".into()) };
    let (text, reply_id) = edit(&files(&text), entry, &reply, 2).unwrap();
    assert_ne!(reply_id, id);
    assert!(text.ends_with(&format!(
        "* @RNL(type=\"comment\", reply=\"{id}\", id=\"{reply_id}\", by=\"agent\", time=\"2026-12-09T10:31Z\", \
         text=\"Changed W to 2u\") {{}}\n"
    )));

    // resolved and open again: the record keeps its place, its marks and its time, and `modified`
    // is the time of the change
    let resolve = CommentOp::SetStatus { id: id.clone(), status: "resolved".into() };
    let (resolved, _) = edit_at(&files(&text), entry, &resolve, 3, "2026-12-09T11:05Z").unwrap();
    assert!(resolved.contains(&format!(
        "* @RNL(type=\"comment\", anchor=\"#M1\", id=\"{id}\", by=\"reviewer\", time=\"2026-12-09T10:31Z\", \
         status=\"resolved\",\n\
         *   modified=\"2026-12-09T11:05Z\", text=\"Why W=4u?\\\\Ask the owner\") {{\n\
         *   @RECTANGLE {{(-2, -3) (10, 6)}}\n\
         * }}\n"
    )));
    let reopen = CommentOp::SetStatus { id: id.clone(), status: "open".into() };
    let (reopened, _) = edit_at(&files(&resolved), entry, &reopen, 4, "2026-12-09T11:40Z").unwrap();
    assert!(reopened.contains(&format!(
        "* @RNL(type=\"comment\", anchor=\"#M1\", id=\"{id}\", by=\"reviewer\", time=\"2026-12-09T10:31Z\", \
         modified=\"2026-12-09T11:40Z\",\n\
         *   text=\"Why W=4u?\\\\Ask the owner\") {{\n\
         *   @RECTANGLE {{(-2, -3) (10, 6)}}\n\
         * }}\n"
    )));

    // new words: `time` stays, and `modified` is added, or replaced where it is
    let words = CommentOp::EditText { id: reply_id.clone(), text: "W is 2u now".into() };
    let (edited, _) = edit_at(&files(&text), entry, &words, 5, "2026-12-09T12:00Z").unwrap();
    let head = format!(
        "* @RNL(type=\"comment\", reply=\"{id}\", id=\"{reply_id}\", by=\"agent\", time=\"2026-12-09T10:31Z\", \
         modified=\"2026-12-09T12:00Z\",\n\
         *   text=\"W is 2u now\") {{}}\n"
    );
    assert!(edited.ends_with(&head));
    let words = CommentOp::EditText { id: reply_id.clone(), text: "W is 2u".into() };
    let (again, _) = edit_at(&files(&edited), entry, &words, 6, "2026-12-09T12:30Z").unwrap();
    assert!(again.ends_with(&head.replace("12:00Z", "12:30Z").replace("W is 2u now", "W is 2u")));

    // deleting a reply takes it out alone; deleting the first takes its whole thread, the reply to
    // its reply too, and leaves the other comments
    let answer = CommentOp::Reply { to: reply_id.clone(), text: "Thanks".into(), by: None };
    let (deeper, _) = edit(&files(&text), entry, &answer, 7).unwrap();
    let other = add(Some("#X1"), "Another", &[]);
    let (both, other_id) = edit(&files(&deeper), entry, &other, 8).unwrap();
    let delete_reply = CommentOp::DeleteComment { id: reply_id.clone() };
    let written = edit_comments(
        &Reading { entry, dialect: None, formats: &BTreeMap::new(), options: &Options::default() },
        &files(&text),
        &delete_reply,
        &Stamp { time: TIME.into(), seed: 9 },
    )
    .unwrap();
    assert!(written.text.contains(&format!("id=\"{id}\"")) && written.replies == 0);
    let delete = CommentOp::DeleteComment { id: id.clone() };
    let (deleted, _) = edit(&files(&both), entry, &delete, 10).unwrap();
    assert_eq!(deleted.matches("type=\"comment\"").count(), 1, "{deleted}");
    assert!(deleted.starts_with(&start) && deleted.contains(&format!("id=\"{other_id}\"")), "{deleted}");
    let thread = edit_comments(
        &Reading { entry, dialect: None, formats: &BTreeMap::new(), options: &Options::default() },
        &files(&deeper),
        &delete,
        &Stamp { time: TIME.into(), seed: 11 },
    )
    .unwrap();
    assert_eq!((thread.text, thread.id, thread.replies), (start, id, 2));
}

#[test]
fn deleting_a_comment_of_a_cycle_of_replies_takes_the_cycle_out() {
    let record = |id: &str, to: &str, text: &str| {
        format!("* @RNL(type=\"comment\", reply=\"{to}\", id=\"{id}\", time=\"{TIME}\", text=\"{text}\") {{}}\n")
    };
    let start = comment_file("amp.sp", "spice").unwrap();
    let cycle =
        [record("cyc1a1", "cyc3c3", "one"), record("cyc2b2", "cyc1a1", "two"), record("cyc3c3", "cyc2b2", "three")];
    let other = "* @RNL(type=\"comment\", id=\"oth4d4\", time=\"2026-12-09T10:31Z\", text=\"other\") {}\n";
    let text = format!("{start}{}{other}", cycle.concat());
    let delete = CommentOp::DeleteComment { id: "cyc2b2".into() };
    let (deleted, id) = edit(&files(&text), "/w/amp.sp.comment.rnl", &delete, 1).unwrap();
    assert_eq!((deleted, id), (format!("{start}{other}"), "cyc2b2".to_string()));
}

#[test]
fn a_comment_in_the_comment_file_is_drawn_from_its_anchor_in_the_source() {
    let entry = "/w/amp.sp.comment.rnl";
    let (text, id) = edit(
        &files(&comment_file("amp.sp", "spice").unwrap()),
        entry,
        &add(Some("#M1"), "here", &["@LINE {(0, 0) (2, 3)}"]),
        1,
    )
    .unwrap();
    let read = rnl_view::interpret(entry, None, &files(&text), &Options::default()).unwrap();
    let errors: Vec<_> =
        read.diagnostics().into_iter().filter(|d| d.severity == rnl_runtime::diag::Severity::Error).collect();
    assert!(errors.is_empty(), "{errors:?}");
    let comments: Vec<_> = read.model.levels.iter().flat_map(|lv| &lv.comments).collect();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].id.as_deref(), Some(id.as_str()));
    assert_eq!(comments[0].target.as_deref(), Some("#M1"));
    assert!(comments[0].origin.is_some());
}

#[test]
fn a_long_text_is_written_in_pieces_and_reads_back_whole() {
    let entry = "/w/amp.sp.comment.rnl";
    let start = comment_file("amp.sp", "spice").unwrap();
    // words, a run with no space, and a doubled quote where a piece could end
    let texts = [
        "word ".repeat(40).trim_end().to_string(),
        "x".repeat(300),
        format!("{}\"q\" {}", "y".repeat(118), "差分对的宽度".repeat(30)),
    ];
    for text in texts {
        let (written, id) = edit(&files(&start), entry, &add(Some("#M1"), &text, &[]), 1).unwrap();
        assert!(written.lines().all(|l| l.chars().count() <= rnl_edit::LINE), "{written}");
        assert!(written.contains("\"\n*   \""), "{written}");
        // and the same when the comment is written again with a new status
        let resolve = CommentOp::SetStatus { id: id.clone(), status: "resolved".into() };
        let (again, _) = edit(&files(&written), entry, &resolve, 1).unwrap();
        assert!(again.lines().all(|l| l.chars().count() <= rnl_edit::LINE), "{again}");
        for written in [&written, &again] {
            let read = rnl_view::interpret(entry, None, &files(written), &Options::default()).unwrap();
            let errors: Vec<_> =
                read.diagnostics().into_iter().filter(|d| d.severity == rnl_runtime::diag::Severity::Error).collect();
            assert!(errors.is_empty(), "{errors:?}");
            let comments: Vec<_> = read.model.levels.iter().flat_map(|lv| &lv.comments).collect();
            assert_eq!(comments[0].text, text);
        }
    }
}

#[test]
fn a_file_without_a_header_gets_one_first() {
    let plain = "* top\nR1 a b 1k\n.end\n";
    let files = MemoryProvider::new().with("/w/top.sp", plain);
    let (text, id) = edit(&files, "/w/top.sp", &add(Some("#R1"), "too big", &[]), 1).unwrap();
    assert_eq!(
        text,
        format!(
            "* top\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\")}}\nR1 a b 1k\n\
             * @RNL(type=\"comment\", anchor=\"#R1\", id=\"{id}\", by=\"reviewer\", time=\"2026-12-09T10:31Z\", \
             text=\"too big\") {{}}\n.end\n"
        )
    );
}

#[test]
fn a_comment_goes_at_the_end_of_its_level_or_names_a_subcircuit_with_scope() {
    // in the netlist itself, a comment in the subcircuit goes before its .ends
    let files = files("");
    let at = |level: Option<&str>, scope: Option<&str>| CommentOp::AddComment {
        layer: None,
        level: level.map(str::to_string),
        scope: scope.map(str::to_string),
        anchor: Some("#R1".into()),
        text: "check".into(),
        by: None,
        marks: Vec::new(),
        marks_at: None,
    };
    let op = at(Some("CELL"), None);
    let (text, id) = edit(&files, "/w/amp.sp", &op, 1).unwrap();
    assert!(text.contains(&format!(
        "R1 a b 1k\n* @RNL(type=\"comment\", anchor=\"#R1\", id=\"{id}\", time=\"2026-12-09T10:31Z\", text=\"check\") {{}}\n.ends\n"
    )));

    // the comment file has no subcircuit of its own: the level is refused, and scope= names it
    let entry = "/w/amp.sp.comment.rnl";
    let files = self::files(&comment_file("amp.sp", "spice").unwrap());
    assert_eq!(code(edit(&files, entry, &op, 1)), codes::WRITEBACK_COMMENT_LEVEL_ELSEWHERE.to_string());
    let missing = at(Some("nope"), None);
    assert_eq!(code(edit(&files, entry, &missing, 1)), codes::WRITEBACK_REPLACE_LEVEL_NOT_FOUND.to_string());
    let scoped = at(None, Some("cell"));
    let (text, id) = edit(&files, entry, &scoped, 1).unwrap();
    assert!(text.ends_with(&format!(
        "* @RNL(type=\"comment\", scope=\"cell\", anchor=\"#R1\", id=\"{id}\", time=\"2026-12-09T10:31Z\", \
         text=\"check\") {{}}\n"
    )));
    let read = rnl_view::interpret(entry, None, &self::files(&text), &Options::default()).unwrap();
    let cell = read.model.levels.iter().find(|lv| lv.name.eq_ignore_ascii_case("cell")).unwrap();
    assert_eq!(cell.comments.len(), 1);

    // a reply keeps the scope of the comment it answers
    let reply = CommentOp::Reply { to: id.clone(), text: "done".into(), by: None };
    let (text, _) = edit(&self::files(&text), entry, &reply, 2).unwrap();
    assert!(text
        .lines()
        .last()
        .unwrap()
        .starts_with(&format!("* @RNL(type=\"comment\", scope=\"cell\", reply=\"{id}\"")));
}

#[test]
fn what_is_refused_writes_nothing() {
    let entry = "/w/amp.sp.comment.rnl";
    let start = comment_file("amp.sp", "spice").unwrap();
    let files = files(&start);
    let missing = CommentOp::SetStatus { id: "zzzzzz".into(), status: "resolved".into() };
    assert_eq!(code(edit(&files, entry, &missing, 1)), codes::WRITEBACK_COMMENT_NOT_FOUND.to_string());
    let bad = CommentOp::SetStatus { id: "zzzzzz".into(), status: "done".into() };
    assert_eq!(code(edit(&files, entry, &bad, 1)), codes::EDIT_FIELD_INVALID.to_string());
    assert_eq!(code(edit(&files, entry, &add(None, " \n ", &[]), 1)), codes::EDIT_FIELD_MISSING.to_string());

    // a token that no line holds and that is not a string value, which alone is written in pieces
    let wide = format!("@LINE {{(0, 0) (1{}, 1)}}", "0".repeat(130));
    assert_eq!(
        code(edit(&files, entry, &add(None, "too wide", &[&wide]), 1)),
        codes::WRITEBACK_COMMENT_TOKEN_TOO_LONG.to_string()
    );

    // a mark that is not a graphic at literal coordinates
    let placed = add(Some("#M1"), "move it", &["#M1 @PLACE(1, 1)"]);
    assert_eq!(code(edit(&files, entry, &placed, 1)), codes::WRITEBACK_COMMENT_UNREAD.to_string());

    // a comment of the source is changed in the source, not through the comment file
    let (source, id) = edit(&files, "/w/amp.sp", &add(Some("#M1"), "in the source", &[]), 1).unwrap();
    let both = MemoryProvider::new().with("/w/amp.sp", &source).with(entry, &start);
    let resolve = CommentOp::SetStatus { id: id.clone(), status: "resolved".into() };
    assert_eq!(code(edit(&both, entry, &resolve, 1)), codes::WRITEBACK_COMMENT_ELSEWHERE.to_string());
    let reply = CommentOp::Reply { to: id, text: "seen".into(), by: None };
    assert_eq!(code(edit(&both, entry, &reply, 1)), codes::WRITEBACK_COMMENT_ELSEWHERE.to_string());
}

#[test]
fn a_spectre_comment_file_carries_its_comments_in_spectre_comments() {
    let source = "// amp\nsimulator lang=spectre\nM1 (d g 0 0) nmos\n";
    let entry = "/w/amp.scs.comment.rnl";
    let files =
        MemoryProvider::new().with("/w/amp.scs", source).with(entry, &comment_file("amp.scs", "spectre").unwrap());
    let (text, id) = edit(&files, entry, &add(Some("#M1"), "why", &[]), 1).unwrap();
    assert!(text.ends_with(&format!(
        "// @RNL(type=\"header\") {{ @VERSION(\"0.4\")}}\n// @RNL(type=\"comment\", anchor=\"#M1\", id=\"{id}\", \
         by=\"reviewer\", time=\"2026-12-09T10:31Z\", text=\"why\") {{}}\n"
    )));
}

#[test]
fn ids_are_new_and_times_are_utc_minutes() {
    let first = new_id(7, &[]);
    assert_eq!(first.len(), 6);
    assert!(first.chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()));
    assert_eq!(new_id(7, &[]), first);
    assert_ne!(new_id(7, std::slice::from_ref(&first)), first);
    assert_eq!(utc_minute(0), "1970-01-01T00:00Z");
    assert_eq!(utc_minute(1_796_811_720), "2026-12-09T10:22Z");
    assert_eq!(utc_minute(951_782_400 + 59), "2000-02-29T00:00Z");
}

#[test]
fn ops_are_read_from_json() {
    let op: CommentOp = serde_json::from_str(
        r##"{"op": "add-comment", "anchor": "#M1", "text": "why", "marks": ["@LINE {(0, 0) (1, 1)}"]}"##,
    )
    .unwrap();
    assert_eq!(
        op,
        CommentOp::AddComment {
            layer: None,
            level: None,
            scope: None,
            anchor: Some("#M1".into()),
            text: "why".into(),
            by: None,
            marks: vec!["@LINE {(0, 0) (1, 1)}".into()],
            marks_at: None,
        }
    );
    let op: CommentOp = serde_json::from_str(r#"{"op": "set-status", "id": "k3f9x2", "status": "resolved"}"#).unwrap();
    assert_eq!(op, CommentOp::SetStatus { id: "k3f9x2".into(), status: "resolved".into() });
    assert!(serde_json::from_str::<CommentOp>(r#"{"op": "delete-comment", "id": "a", "extra": 1}"#).is_err());
}

/// A comment on `anchor` with `marks` in the coordinates of the level.
fn add_in_scene(anchor: Option<&str>, marks: &[&str]) -> CommentOp {
    match add(anchor, "here", marks) {
        CommentOp::AddComment { level, scope, anchor, text, by, marks, .. } => {
            CommentOp::AddComment { level, scope, anchor, layer: None, text, by, marks, marks_at: Some("scene".into()) }
        }
        _ => unreachable!(),
    }
}

#[test]
fn marks_in_the_coordinates_of_the_level_are_written_as_offsets_from_the_anchor() {
    // M1 is drawn at (10, 20): the marks are written from there, and drawn where they were given
    let placed = AMP.replace("#M1 @PLACE(0, 0)", "#M1 @PLACE(10, 20)");
    let files = MemoryProvider::new().with("/w/amp.sp", &placed);
    let marks = [
        "@RECTANGLE(fill=\"fillcolor\", fillcolor=\"#ff0000\") {(8, 18) (16.5, 24)}",
        "(12, 26) @TEXT(\"here (see)\")",
    ];
    let (text, id) = edit(&files, "/w/amp.sp", &add_in_scene(Some("#M1"), &marks), 1).unwrap();
    assert!(text.contains("@RECTANGLE(fill=\"fillcolor\", fillcolor=\"#ff0000\") {(-2, -2) (6.5, 4)};"), "{text}");
    assert!(text.contains("(2, 6) @TEXT(\"here (see)\")"), "{text}");
    let read =
        rnl_view::interpret("/w/amp.sp", None, &MemoryProvider::new().with("/w/amp.sp", &text), &Options::default())
            .unwrap();
    let comment = read.model.levels.iter().flat_map(|lv| &lv.comments).find(|c| c.id.as_deref() == Some(&id)).unwrap();
    let origin = comment.origin.unwrap();
    let drawn: Vec<(f64, f64)> =
        comment.marks.iter().flat_map(|m| &m.points).map(|p| (p.0 + origin.0, p.1 + origin.1)).collect();
    assert_eq!(drawn, [(8.0, 18.0), (16.5, 24.0), (12.0, 26.0)]);
    // "anchor", the default, writes them as they are
    let op = match add_in_scene(Some("#M1"), &marks) {
        CommentOp::AddComment { level, scope, anchor, text, by, marks, .. } => CommentOp::AddComment {
            level,
            scope,
            anchor,
            layer: None,
            text,
            by,
            marks,
            marks_at: Some("anchor".into()),
        },
        _ => unreachable!(),
    };
    let (text, _) = edit(&files, "/w/amp.sp", &op, 1).unwrap();
    assert!(text.contains("{(8, 18) (16.5, 24)}"), "{text}");
}

#[test]
fn marks_in_the_coordinates_of_the_level_on_a_net_or_the_level_are_written_as_given() {
    // a net and the level are drawn from (0, 0): the marks keep their text
    let files = files(&comment_file("amp.sp", "spice").unwrap());
    let entry = "/w/amp.sp.comment.rnl";
    for anchor in [Some("&d"), None] {
        let (text, _) = edit(&files, entry, &add_in_scene(anchor, &["@LINE {(3,4) (5, 6)}"]), 1).unwrap();
        assert!(text.contains("@LINE {(3,4) (5, 6)}"), "{text}");
    }
}

#[test]
fn marks_in_the_coordinates_of_the_level_need_an_anchor_with_a_position() {
    // X1 has no position: its marks cannot be made offsets, and nothing is written
    let files = files(&comment_file("amp.sp", "spice").unwrap());
    let entry = "/w/amp.sp.comment.rnl";
    let op = add_in_scene(Some("#X1"), &["@LINE {(0, 0) (1, 1)}"]);
    assert_eq!(code(edit(&files, entry, &op, 1)), codes::WRITEBACK_COMMENT_NO_ORIGIN.to_string());
    let op = add_in_scene(Some("#NOPE"), &["@LINE {(0, 0) (1, 1)}"]);
    assert_eq!(code(edit(&files, entry, &op, 1)), codes::WRITEBACK_COMMENT_NO_ORIGIN.to_string());
    // without marks there is nothing to place, and the comment is written
    assert!(edit(&files, entry, &add_in_scene(Some("#X1"), &[]), 1).is_ok());
    // a place other than anchor or scene is refused
    let op = match add_in_scene(Some("#M1"), &[]) {
        CommentOp::AddComment { level, scope, anchor, text, by, marks, .. } => {
            CommentOp::AddComment { level, scope, anchor, layer: None, text, by, marks, marks_at: Some("page".into()) }
        }
        _ => unreachable!(),
    };
    assert_eq!(code(edit(&files, entry, &op, 1)), codes::EDIT_FIELD_INVALID.to_string());
}

#[test]
fn marks_in_the_coordinates_of_the_level_with_a_point_not_of_two_numbers_are_refused() {
    // a point with a name, an expression or `_` in it cannot be moved by the anchor's origin:
    // nothing is written
    let placed = AMP.replace("#M1 @PLACE(0, 0)", "#M1 @PLACE(10, 20)");
    let files = MemoryProvider::new().with("/w/amp.sp", &placed);
    for mark in ["@LINE {(10, $Y) (12, 22)}", "@LINE {(10, 1+2) (12, 22)}", "@LINE {(10, 20) (_, 22)}"] {
        match edit(&files, "/w/amp.sp", &add_in_scene(Some("#M1"), &[mark]), 1) {
            Err(Failure::Refused(r)) => {
                assert_eq!(r.code, codes::EDIT_FIELD_INVALID);
                // a point the reader cannot read does not read as a statement in either mode
                let why = ["is not two numbers", "does not read: a point is written"];
                assert!(why.iter().any(|w| r.message.contains(w)), "{}", r.message);
            }
            other => panic!("not refused: {other:?}"),
        }
    }
}

#[test]
fn a_mark_that_is_not_one_graphic_is_refused_before_anything_is_written() {
    // free text alone is an empty member (3.3, 4.1), and would be written as a body with no mark;
    // two statements are two marks; neither is one mark
    let files = files(&comment_file("amp.sp", "spice").unwrap());
    let entry = "/w/amp.sp.comment.rnl";
    for scene in [false, true] {
        for mark in ["hello", "@LINE {(0, 0) (1, 1)}; @LINE {(1, 1) (2, 2)}", ""] {
            let op = if scene { add_in_scene(Some("#M1"), &[mark]) } else { add(Some("#M1"), "here", &[mark]) };
            match edit(&files, entry, &op, 1) {
                Err(Failure::Refused(r)) => {
                    assert_eq!(r.code, codes::EDIT_FIELD_INVALID, "{mark}");
                    assert!(r.message.contains("is not one graphic"), "{}", r.message);
                }
                other => panic!("`{mark}` not refused: {other:?}"),
            }
        }
    }
    // a mark followed by `;`, or with free text before it, is one graphic
    for mark in ["@LINE {(0, 0) (1, 1)};", "the gate @LINE {(0, 0) (1, 1)}"] {
        assert!(edit(&files, entry, &add(Some("#M1"), "here", &[mark]), 1).is_ok(), "{mark}");
    }
}

#[test]
fn a_mark_that_does_not_read_is_refused_with_the_reader_s_error() {
    // an unclosed set would cut off the record; it is refused as the mark it is, in both modes, and
    // not as an anchor without a position
    let placed = AMP.replace("#M1 @PLACE(0, 0)", "#M1 @PLACE(10, 20)");
    let files = MemoryProvider::new().with("/w/amp.sp", &placed);
    let mark = "@RECTANGLE {(0, 0)";
    for op in [add(Some("#M1"), "here", &[mark]), add_in_scene(Some("#M1"), &[mark])] {
        match edit(&files, "/w/amp.sp", &op, 1) {
            Err(Failure::Refused(r)) => {
                assert_eq!(r.code, codes::EDIT_FIELD_INVALID);
                assert!(r.message.starts_with("the mark `@RECTANGLE {(0, 0)` does not read: "), "{}", r.message);
            }
            other => panic!("not refused: {other:?}"),
        }
    }
}

#[test]
fn an_ink_update_keeps_identity_metadata_and_replies_in_place() {
    let path = "/w/amp.sp.comment.rnl";
    let source = comment_file("amp.sp", "spice").unwrap();
    let ink = ["@LINE {(1, 2) (2, 3) (3, 4)}", "@BEZIER {(1, 1) (2, 1) (2, 2) (3, 2)}"];
    let op: CommentOp = serde_json::from_value(serde_json::json!({
        "op":"add-comment","anchor":"#M1","layer":"red","by":"Pat","marks":ink
    }))
    .unwrap();
    let (added, id) = edit(&files(&source), path, &op, 5).unwrap();
    assert!(!added.contains("text="));
    assert!(added.contains("layer=\"red\""));
    assert!(added.contains(&format!("*   {};\n*   {}", ink[0], ink[1])));
    let extension = added.replace("layer=\"red\"", "layer=\"red\", extra=\"preserved\", data=[1, 2]");
    let reply = CommentOp::Reply { to: id.clone(), text: "OK".into(), by: None };
    let (thread, reply_id) = edit(&files(&extension), path, &reply, 6).unwrap();
    let status = |status: &str| CommentOp::SetStatus { id: id.clone(), status: status.into() };
    let (resolved, _) = edit(&files(&thread), path, &status("resolved"), 7).unwrap();
    let update: CommentOp = serde_json::from_value(serde_json::json!({
        "op":"update-comment","id":id,"text":"move","layer":"blue","marks":["@LINE {(1, 2) (2, 3)}"],"marks_at":"scene"
    }))
    .unwrap();
    let (changed, same) = edit_at(&files(&resolved), path, &update, 8, "2026-12-10T11:33Z").unwrap();
    assert_eq!(same, id);
    for expected in [
        "by=\"Pat\"",
        "layer=\"blue\"",
        "status=\"resolved\"",
        "extra=\"preserved\"",
        "data=[1, 2]",
        "time=\"2026-12-09T10:31Z\"",
        "modified=\"2026-12-10T11:33Z\"",
        "text=\"move\"",
        "@LINE {(1, 2) (2, 3)}",
    ] {
        assert!(changed.contains(expected), "{expected}: {changed}");
    }
    assert!(!changed.contains("@BEZIER"));
    assert_eq!(changed.split("reply=").last(), resolved.split("reply=").last());
    assert!(changed.contains(&reply_id));
    let (reopened, _) = edit(&files(&changed), path, &status("open"), 9).unwrap();
    let (edited, _) =
        edit(&files(&reopened), path, &CommentOp::EditText { id: id.clone(), text: "".into() }, 10).unwrap();
    assert!(edited.contains("layer=\"blue\"") && edited.contains("@LINE {(1, 2) (2, 3)}"));
    let erase =
        CommentOp::UpdateComment { id: id.clone(), text: None, layer: None, marks: Some(vec![]), marks_at: None };
    assert!(edit(&files(&edited), path, &erase, 11).is_err());
    let (empty, _) = edit(&files(&reopened), path, &erase, 12).unwrap();
    assert!(!empty.contains("@LINE") && empty.contains("text=\"move\""));
    let reset = CommentOp::UpdateComment { id, text: None, layer: Some("".into()), marks: None, marks_at: None };
    let (default, _) = edit(&files(&edited), path, &reset, 13).unwrap();
    assert!(!default.contains("layer=") && default.contains("@LINE"));
}

#[test]
fn scene_strokes_on_a_moved_anchor_are_replaced_atomically() {
    let path = "/w/amp.sp";
    let source = AMP.replace("@PLACE(0, 0)", "@PLACE(10, 20)");
    let (added, id) =
        edit(&MemoryProvider::new().with(path, &source), path, &add(Some("#M1"), "", &["@LINE {(0,0) (1,1)}"]), 1)
            .unwrap();
    let op = |marks: Vec<String>| CommentOp::UpdateComment {
        id: id.clone(),
        text: Some("".into()),
        layer: Some("green".into()),
        marks: Some(marks),
        marks_at: Some("scene".into()),
    };
    let files = MemoryProvider::new().with(path, &added);
    let (changed, _) = edit(&files, path, &op(vec!["@LINE {(11,22) (12,23)}".into()]), 2).unwrap();
    assert!(changed.contains("@LINE {(1, 2) (2, 3)}"), "{changed}");
    assert!(!changed.contains("text="));
    assert!(edit(&files, path, &op(vec!["@LINE {(1,2) (3,4)}".into(), "bare".into()]), 3).is_err());
}

#[test]
fn a_replacement_uses_only_origins_of_the_record_file() {
    let path = "/w/amp.sp.comment.rnl";
    let main="* review\n.include \"child.sp\"\n* @RNL(type=\"comment\",id=\"same01\",anchor=\"#R1\",text=\"review\") {}\n.end\n";
    let child="* source\nR1 a b 1k\n* @RNL { #R1 @PLACE(5,9) }\n* @RNL(type=\"comment\",id=\"same01\",text=\"child\") {}\n.end\n";
    let files = MemoryProvider::new().with(path, main).with("/w/child.sp", child);
    let change = CommentOp::UpdateComment {
        id: "same01".into(),
        text: None,
        marks: Some(vec!["@LINE {(5,9) (6,11)}".into()]),
        layer: None,
        marks_at: Some("scene".into()),
    };
    let (text, _) = edit(&files, path, &change, 42).unwrap();
    assert!(text.contains("@LINE {(0, 0) (1, 2)}") && text.contains("text=\"review\""), "{text}");
}

#[test]
fn header_edits_keep_an_incomplete_body_even_when_the_head_wraps() {
    let entry = "/w/amp.sp.comment.rnl";
    let long = "(1,2) ".repeat(4097);
    let body = format!("{{ @LINE {{{long}}};\n*   @LINE {{(7,8) (9,10)}}\n* }}\n");
    let mut text = format!(
        "{}* @RNL(type=\"comment\", id=\"ink\", text=\"原稿\") {body}",
        comment_file("amp.sp", "spice").unwrap()
    );
    for op in [
        CommentOp::SetStatus { id: "ink".into(), status: "resolved".into() },
        CommentOp::EditText { id: "ink".into(), text: "notes ".repeat(80) },
        CommentOp::UpdateComment {
            id: "ink".into(),
            text: Some("updated".into()),
            layer: Some("red".into()),
            marks: None,
            marks_at: None,
        },
        CommentOp::SetStatus { id: "ink".into(), status: "open".into() },
    ] {
        let (new, id) = edit(&files(&text), entry, &op, 1).unwrap();
        assert_eq!(id, "ink");
        assert!(new.ends_with(&body));
        assert!(new.contains("modified="));
        text = new;
    }
    assert!(text.contains("layer=\"red\"") && text.contains("text=\"updated\"") && !text.contains("status="));
    let status = CommentOp::SetStatus { id: "ink".into(), status: "resolved".into() };
    let duplicate = format!("{text}* @RNL(type=\"comment\", id=\"ink\", text=\"duplicate\") {{}}\n");
    assert_eq!(code(edit(&files(&duplicate), entry, &status, 1)), codes::WRITEBACK_COMMENT_UNREAD.to_string());
    let blank = CommentOp::EditText { id: "ink".into(), text: String::new() };
    let only_long = text.replace(";\n*   @LINE {(7,8) (9,10)}", "");
    assert_eq!(code(edit(&files(&only_long), entry, &blank, 1)), codes::EDIT_FIELD_MISSING.to_string());
    let invalid = CommentOp::UpdateComment {
        id: "ink".into(),
        text: None,
        layer: Some(" red".into()),
        marks: None,
        marks_at: None,
    };
    assert_eq!(code(edit(&files(&text), entry, &invalid, 1)), codes::WRITEBACK_COMMENT_UNREAD.to_string());
    let replace = CommentOp::UpdateComment {
        id: "ink".into(),
        text: None,
        layer: None,
        marks: Some(vec![format!("@LINE {{{long}}}")]),
        marks_at: None,
    };
    assert_eq!(code(edit(&files(&text), entry, &replace, 1)), codes::WRITEBACK_COMMENT_UNREAD.to_string());
}

#[test]
fn a_mark_edit_must_respect_the_budget_of_each_affected_level_only() {
    let entry = "/w/amp.sp";
    let line = format!("@LINE {{{}}}", "(1,2) ".repeat(4096));
    let full = format!("* @RNL(type=\"comment\") {{ {} }}\n", [line.as_str(); 8].join("; ")).repeat(8);
    let source = format!(
        "* amp\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n\
        R1 a b 1k\n* @RNL(type=\"comment\", id=\"top\", text=\"change\") {{}}\n\
        .subckt cell a b\nR2 a b 1k\n* @RNL(type=\"comment\", id=\"first\", text=\"first\") {{}}\n\
        {full}* @RNL(type=\"comment\", id=\"last\") {{ @LINE {{(0,0) (1,1)}} }}\n.ends\n.end\n"
    );
    let change = |id: &str| CommentOp::UpdateComment {
        id: id.into(),
        text: None,
        layer: None,
        marks: Some(vec!["@LINE {(1,2) (3,4)}".into()]),
        marks_at: None,
    };
    let provider = MemoryProvider::new().with(entry, &source);
    let (updated, _) = edit(&provider, entry, &change("top"), 1).unwrap();
    assert!(updated.contains("@LINE {(1,2) (3,4)}"));
    assert_eq!(updated.split_once(".subckt").unwrap().1, source.split_once(".subckt").unwrap().1);
    // The first comment still fits, but adding to it displaces a later comment.
    assert_eq!(code(edit(&provider, entry, &change("first"), 1)), codes::WRITEBACK_COMMENT_UNREAD.to_string());
    let at_limit = source.replace("* @RNL(type=\"comment\", id=\"last\") { @LINE {(0,0) (1,1)} }\n", "");
    assert_eq!(
        code(edit(&MemoryProvider::new().with(entry, &at_limit), entry, &change("first"), 1)),
        codes::WRITEBACK_COMMENT_UNREAD.to_string()
    );
    let status = CommentOp::SetStatus { id: "last".into(), status: "resolved".into() };
    assert!(edit(&provider, entry, &status, 1).unwrap().0.contains("status=\"resolved\""));
    let scoped = source.replace("id=\"top\"", "id=\"top\", scope=\"cell\"");
    assert_eq!(
        code(edit(&MemoryProvider::new().with(entry, &scoped), entry, &change("top"), 1)),
        codes::WRITEBACK_COMMENT_UNREAD.to_string()
    );
}
