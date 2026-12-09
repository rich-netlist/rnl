//! `rnl comments` and `rnl comment` (2.10, 17): the threads of each level, and one change to the
//! comments of the file `--into` names, or a new comment file.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The exit code, the standard output and the standard error of `rnl ARGS`, run in `dir`.
fn rnl(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rnl")).current_dir(dir).args(args).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

/// A new, empty directory of the test's own.
fn dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("comment-cli").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const AMP: &str = "* amp\nR1 a b 1k\nR2 b 0 1k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(0, 8) }\n.end\n";

/// The `id`s of the comment records of `file`, in order.
fn ids(file: &str) -> Vec<String> {
    file.split("id=\"").skip(1).map(|rest| rest[..6].to_string()).collect()
}

/// `text` with each of `ids` made `ID`, and each time, as `2026-12-07T10:02Z`, made `TIME`.
fn masked(text: &str, ids: &[String]) -> String {
    let mut text = text.to_string();
    for id in ids {
        text = text.replace(id.as_str(), "ID");
    }
    let is_time = |s: &str| {
        s.len() == 17
            && s.char_indices().all(|(k, c)| match k {
                4 | 7 => c == '-',
                10 => c == 'T',
                13 => c == ':',
                16 => c == 'Z',
                _ => c.is_ascii_digit(),
            })
    };
    let mut out = String::new();
    let mut k = 0;
    while k < text.len() {
        if text.is_char_boundary(k) && text.get(k..k + 17).is_some_and(is_time) {
            out.push_str("TIME");
            k += 17;
        } else {
            let c = text[k..].chars().next().unwrap();
            out.push(c);
            k += c.len_utf8();
        }
    }
    out
}

#[test]
fn a_thread_is_written_into_a_comment_file_and_listed() {
    let d = dir("thread");
    std::fs::write(d.join("amp.sp"), AMP).unwrap();
    let (code, out, err) = rnl(&d, &["comment", "new", "amp.sp", "--out", "review.sp"]);
    assert_eq!((code, out.as_str(), err.as_str()), (0, "wrote review.sp\n", ""));
    let made = std::fs::read_to_string(d.join("review.sp")).unwrap();
    assert_eq!(made, "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n");

    let into = ["--into", "review.sp"];
    let mark = "@RECTANGLE {(-2, -3) (10, 6)}";
    let add = ["comment", "add", "--anchor", "#R1", "--text", "Why 1k here?", "--by", "reviewer", "--mark", mark];
    let (code, out, err) = rnl(&d, &[&add[..], &into].concat());
    assert_eq!(code, 0, "{err}");
    let id = out.trim().strip_prefix("added the comment ").unwrap().strip_suffix(" to review.sp").unwrap();
    assert!(id.len() == 6 && id.chars().all(|c| c.is_ascii_digit() || c.is_ascii_lowercase()), "{id}");
    let (code, out, err) =
        rnl(&d, &[&["comment", "reply", id, "--text", "It sets the gain", "--by", "agent"][..], &into].concat());
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("added the reply ") && out.trim().ends_with(&format!(" to {id} in review.sp")), "{out}");
    let (code, out, _) = rnl(&d, &[&["comment", "resolve", id][..], &into].concat());
    assert_eq!((code, out), (0, format!("resolved {id} in review.sp\n")));
    rnl(&d, &[&["comment", "add", "--text", "A note on the level"][..], &into].concat());

    // the netlist is as it was; the records are in the comment file, the level's at its end
    assert_eq!(std::fs::read_to_string(d.join("amp.sp")).unwrap(), AMP);
    let file = std::fs::read_to_string(d.join("review.sp")).unwrap();
    let ids = ids(&file);
    assert_eq!(ids.len(), 3, "{file}");
    let written = masked(&file, &ids);
    assert_eq!(
        written,
        "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n\
         * @RNL(type=\"comment\", anchor=\"#R1\", id=\"ID\", by=\"reviewer\", time=\"TIME\", status=\"resolved\",\n\
         *   modified=\"TIME\", text=\"Why 1k here?\") {\n\
         *   @RECTANGLE {(-2, -3) (10, 6)}\n\
         * }\n\
         * @RNL(type=\"comment\", reply=\"ID\", id=\"ID\", by=\"agent\", time=\"TIME\", text=\"It sets the gain\") {}\n\
         * @RNL(type=\"comment\", id=\"ID\", time=\"TIME\", text=\"A note on the level\") {}\n"
    );

    // the threads, the level's note first by its time, then by its text
    let (code, out, err) = rnl(&d, &["comments", "review.sp"]);
    assert_eq!(code, 0, "{err}");
    let listed = masked(&out, &ids);
    assert_eq!(
        listed,
        "review.sp · 3 comments, 2 open\n\
         \x20 ID · open · the level · TIME · review.sp:9\n\
         \x20   A note on the level\n\
         \x20 ID · resolved · #R1 at (0, 0) · reviewer · TIME · review.sp:4 · 1 mark\n\
         \x20   Why 1k here?\n\
         \x20   ID · open · agent · TIME · review.sp:8\n\
         \x20     It sets the gain\n"
    );
    let (code, out, _) = rnl(&d, &["comments", "review.sp", "--json"]);
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json[0]["level"], "review.sp");
    let first = json[0]["comments"].as_array().unwrap().iter().find(|c| c["id"] == id).unwrap();
    assert_eq!(first["target"], "#R1");
    assert_eq!(first["origin"], serde_json::json!([0.0, 0.0]));
    assert_eq!(first["marks"][0]["kind"], "RECTANGLE");
    assert_eq!(first["resolved"], true);

    // reopened, its words edited; then deleted, with its reply
    let (code, out, _) = rnl(&d, &[&["comment", "reopen", id][..], &into].concat());
    assert_eq!((code, out), (0, format!("reopened {id} in review.sp\n")));
    let (code, out, _) = rnl(&d, &[&["comment", "edit", id, "--text", "Why not 2k?"][..], &into].concat());
    assert_eq!((code, out), (0, format!("edited {id} in review.sp\n")));
    let text = std::fs::read_to_string(d.join("review.sp")).unwrap();
    assert!(text.contains("text=\"Why not 2k?\"") && !text.contains("status="), "{text}");
    let (code, out, _) = rnl(&d, &[&["comment", "delete", id][..], &into].concat());
    assert_eq!((code, out), (0, format!("deleted {id} and the reply to it from review.sp\n")));
    // the note on the level is all that is left
    let (code, out, _) = rnl(&d, &["comments", "review.sp"]);
    assert_eq!(code, 0);
    assert!(out.starts_with("review.sp · 1 comment, 1 open\n") && out.contains("A note on the level"), "{out}");
    let text = std::fs::read_to_string(d.join("review.sp")).unwrap();
    assert_eq!(text.matches("type=\"comment\"").count(), 1, "{text}");
}

#[test]
fn a_comment_file_includes_its_netlist_from_its_own_directory() {
    let d = dir("new");
    std::fs::create_dir_all(d.join("notes")).unwrap();
    std::fs::write(d.join("amp.sp"), AMP).unwrap();
    let (code, _, err) = rnl(&d, &["comment", "new", "amp.sp", "--out", "notes/amp.sp"]);
    assert_eq!(code, 0, "{err}");
    let made = std::fs::read_to_string(d.join("notes/amp.sp")).unwrap();
    assert!(made.contains(".include \"../amp.sp\"\n"), "{made}");
    // what is written reads, with the netlist's levels and comments added to it
    let (code, _, err) = rnl(&d, &["comment", "add", "--into", "notes/amp.sp", "--anchor", "#R2", "--text", "ok"]);
    assert_eq!(code, 0, "{err}");
    let (_, out, _) = rnl(&d, &["comments", "notes/amp.sp"]);
    assert!(out.contains(" · #R2 at (0, 8) · "), "{out}");

    // a Spectre netlist gets a comment file that goes into Spectre's language
    std::fs::write(d.join("amp.scs"), "simulator lang=spectre\nR1 (a b) resistor r=1k\n").unwrap();
    let (code, _, err) = rnl(&d, &["comment", "new", "amp.scs", "--out", "amp.notes"]);
    assert_eq!(code, 0, "{err}");
    let made = std::fs::read_to_string(d.join("amp.notes")).unwrap();
    assert_eq!(
        made,
        "* comments for amp.scs\nsimulator lang=spectre\ninclude \"amp.scs\"\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\n"
    );

    // a file that is there is not written over
    let (code, _, err) = rnl(&d, &["comment", "new", "amp.sp", "--out", "amp.notes"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("error: RNL8042 cli-out-exists: amp.notes is there already"), "{err}");
    assert_eq!(std::fs::read_to_string(d.join("amp.notes")).unwrap(), made);
}

#[test]
fn a_comment_in_the_netlist_keeps_its_line_endings() {
    let d = dir("crlf");
    std::fs::write(d.join("amp.sp"), AMP.replace('\n', "\r\n")).unwrap();
    let (code, _, err) = rnl(&d, &["comment", "add", "--into", "amp.sp", "--text", "here"]);
    assert_eq!(code, 0, "{err}");
    let text = std::fs::read_to_string(d.join("amp.sp")).unwrap();
    // a header record first, as a file without one gets, then the comment
    assert_eq!(text.matches('\n').count(), text.matches("\r\n").count(), "{text:?}");
    assert!(text.contains("@RNL(type=\"header\")") && text.contains("text=\"here\") {}\r\n"), "{text:?}");
}

#[test]
fn what_is_refused_writes_nothing() {
    let d = dir("refused");
    std::fs::write(d.join("amp.sp"), AMP).unwrap();
    let into = ["--into", "amp.sp"];
    let cases: &[(&[&str], i32, &str)] = &[
        (&["comment", "resolve", "zzzzzz"], 1, "error: RNL8412 writeback-comment-not-found: "),
        (&["comment", "add", "--text", ""], 1, "error: RNL8604 "),
        (&["comment", "add", "--text", "x", "--mark", "#R1 @PLACE(0, 0)"], 1, "error: RNL8417 "),
        (&["comment", "add", "--text", "x", "--level", "nope"], 1, "error: RNL84"),
    ];
    for (args, code, said) in cases {
        let (got, _, err) = rnl(&d, &[args, &into[..]].concat());
        assert_eq!(got, *code, "{args:?}: {err}");
        assert!(err.starts_with(said), "{args:?}: {err}");
        assert_eq!(std::fs::read_to_string(d.join("amp.sp")).unwrap(), AMP, "{args:?}");
    }
    let usage: &[(&[&str], &str)] = &[
        (&["comment"], "RNL8041 cli-comment-args: rnl comment takes one of new, add, reply"),
        (&["comment", "frob", "--into", "amp.sp"], "RNL8041 cli-comment-args: "),
        (&["comment", "resolve", "--into", "amp.sp"], "RNL8041 cli-comment-args: rnl comment resolve takes ID"),
        (&["comment", "add", "k3f9ab", "--into", "amp.sp", "--text", "x"], "RNL8041 cli-comment-args: "),
        (&["comment", "add", "--text", "x"], "RNL8036 cli-command-needs-option: rnl comment add needs --into FILE"),
        (&["comment", "reply", "k3f9ab", "--into", "amp.sp"], "RNL8036 cli-command-needs-option: "),
        (&["comment", "new", "amp.sp"], "RNL8036 cli-command-needs-option: rnl comment new needs --out FILE"),
        (&["comment", "resolve", "k3f9ab", "--into", "amp.sp", "--text", "x"], "RNL8011 "),
        (&["comment", "reply", "k3f9ab", "--into", "amp.sp", "--text", "x", "--anchor", "#R1"], "RNL8011 "),
        (&["comment", "new", "amp.sp", "--out", "c.sp", "--into", "amp.sp"], "RNL8011 "),
        (&["check", "amp.sp", "--into", "amp.sp"], "RNL8011 cli-option-wrong-command: --into is an option of comment"),
        (&["comments", "amp.sp", "--level", "nope"], "RNL8005 "),
    ];
    for (args, said) in usage {
        let (code, _, err) = rnl(&d, args);
        assert_eq!(code, 2, "{args:?}: {err}");
        assert!(err.starts_with(&format!("error: {said}")), "{args:?}: {err}");
    }
    assert_eq!(std::fs::read_to_string(d.join("amp.sp")).unwrap(), AMP);
    assert!(!d.join("c.sp").exists());
    // a file without comments lists nothing
    assert_eq!(rnl(&d, &["comments", "amp.sp"]), (0, String::new(), String::new()));
    let (_, out, _) = rnl(&d, &["comments", "amp.sp", "--level", "amp.sp"]);
    assert_eq!(out, "amp.sp · 0 comments, 0 open\n");
}

#[test]
fn the_comments_of_a_cycle_of_replies_are_listed_as_threads_of_their_own() {
    let d = dir("cycle");
    let record = |id: &str, to: &str, minute: u32, text: &str| {
        format!("* @RNL(type=\"comment\", reply=\"{to}\", id=\"{id}\", time=\"2026-12-07T10:0{minute}Z\", text=\"{text}\") {{}}\n")
    };
    let text = [
        "* top\nR1 a b 1k\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n".to_string(),
        record("cyc1a1", "cyc2b2", 1, "one"),
        record("cyc2b2", "cyc1a1", 2, "two"),
        record("tri1a1", "tri3c3", 3, "three"),
        record("tri2b2", "tri1a1", 4, "four"),
        record("tri3c3", "tri2b2", 5, "five"),
        ".end\n".to_string(),
    ]
    .concat();
    std::fs::write(d.join("top.sp"), text).unwrap();
    let (code, out, err) = rnl(&d, &["comments", "top.sp"]);
    assert_eq!(code, 0, "{err}");
    // each cycle is headed by its first comment, which answers one of the cycle
    assert_eq!(
        out,
        "top.sp · 5 comments, 5 open\n\
         \x20 cyc1a1 · open · reply to cyc2b2 · 2026-12-07T10:01Z · top.sp:4\n\
         \x20   one\n\
         \x20   cyc2b2 · open · 2026-12-07T10:02Z · top.sp:5\n\
         \x20     two\n\
         \x20 tri1a1 · open · reply to tri3c3 · 2026-12-07T10:03Z · top.sp:6\n\
         \x20   three\n\
         \x20   tri2b2 · open · 2026-12-07T10:04Z · top.sp:7\n\
         \x20     four\n\
         \x20     tri3c3 · open · 2026-12-07T10:05Z · top.sp:8\n\
         \x20       five\n"
    );
}
