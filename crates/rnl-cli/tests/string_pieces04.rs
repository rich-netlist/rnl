//! A long string written in pieces (3.7): inside brackets, strings separated only by white space,
//! line breaks included, and comments are one string. Each piece is closed on its line, so a record
//! still ends where 2.4 says, and a piece left open makes the record incomplete at its line.
use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

const PIECES: &str = "* pieces\n\
    * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
    R1 a 0 1k\n\
    * @RNL { (0, 0) @TEXT(\"first \"\n\
    *   \"second\") }\n\
    * @RNL { (0, 4) @TEXT(\"a long \"\n\
    *   /* the rest */ \"label, \"\n\
    *\n\
    *   \"on three lines\") }\n\
    * @RNL(type=\"comment\", anchor=\"#R1\", by=\"re\"\n\
    *   \"viewer\", text=\"Why \"\n\
    *   \"1k?\") {}\n\
    * @RNL { (7, 0) @TEXT(\"open \"\n\
    *   \"piece) }\n\
    * @RNL { (9, 0) @TEXT(\"next\") }\n\
    .end\n";

fn read(text: &str) -> Interpretation {
    let files = MemoryProvider::new().with("t.sp", text);
    interpret_file(Path::new("t.sp"), None, &files, &Options { std: false, ..Options::solver() }).unwrap()
}

#[test]
fn the_pieces_of_a_string_are_one_string_in_the_body_and_in_the_head() {
    let r = read(PIECES);
    let level = &r.model.levels[0];
    let texts: Vec<&str> = level.texts.iter().map(|t| t.markup.as_str()).collect();
    assert_eq!(texts, ["first second", "a long label, on three lines", "next"]);
    let comment = &level.comments[0];
    assert_eq!((comment.by.as_deref(), comment.text.as_str()), (Some("reviewer"), "Why 1k?"));
    // the piece left open is the one error, at its own line, and only its record fails
    let errors: Vec<_> = r
        .diagnostics()
        .into_iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| (d.code, d.loc.as_ref().map_or(0, |l| l.line)))
        .collect();
    assert_eq!(errors, [(codes::RECORD_STRING_NOT_CLOSED, 14)], "{:?}", r.diagnostics());
}

#[test]
fn a_string_written_in_pieces_numbers_its_objects_as_one_written_whole() {
    let whole = PIECES.replace("\"first \"\n*   \"second\"", "\"first second\"").replace(
        "\"a long \"\n*   /* the rest */ \"label, \"\n*\n*   \"on three lines\"",
        "\"a long label, on three lines\"",
    );
    assert_ne!(whole, PIECES);
    let (pieces, whole) = (read(PIECES), read(&whole));
    assert_eq!(pieces.numbering[0].authored, whole.numbering[0].authored);
    assert_eq!(pieces.numbering[0].check, whole.numbering[0].check);
}
