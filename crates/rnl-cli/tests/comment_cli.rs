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
        "review.sp · 2 threads (1 open), 3 comments\n\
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
    assert!(
        out.starts_with("review.sp · 1 thread (1 open), 1 comment\n") && out.contains("A note on the level"),
        "{out}"
    );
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
    assert_eq!(out, "amp.sp · 0 threads (0 open), 0 comments\n");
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
        "top.sp · 2 threads (2 open), 5 comments\n\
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

#[test]
fn ink_has_compact_context_full_detail_and_a_cropped_picture() {
    let d = dir("ink");
    let path = d.join("amp.sp");
    std::fs::write(&path, AMP.replace("@PLACE(0, 8)", "@PLACE(0, 40); &b @WIRE {#R1:2 #R2:1}")).unwrap();
    let run = |args: &[&str]| {
        let (code, out, err) = rnl(&d, args);
        assert_eq!(code, 0, "{args:?}: {out} {err}");
        out
    };
    run(&[
        "comment",
        "add",
        "--into",
        "amp.sp",
        "--layer",
        "red",
        "--anchor",
        "#R1",
        "--mark",
        "@LINE {(-3,0) (3,0)}",
        "--mark",
        "@BEZIER {(0,0) (0,4) (3,4) (3,0)}",
    ]);
    let id = &ids(&std::fs::read_to_string(&path).unwrap())[0];
    run(&[
        "comment",
        "add",
        "--into",
        "amp.sp",
        "--layer",
        "green",
        "--mark",
        "@LINE {(-5,37) (5,37) (5,43) (-5,43) (-5,37)}",
    ]);
    run(&["comment", "add", "--into", "amp.sp", "--layer", "blue", "--mark", "@LINE {(-5,20) (5,20)}"]);
    let list: serde_json::Value = serde_json::from_str(&run(&["comments", "amp.sp", "--summary", "--json"])).unwrap();
    let rows = list[0]["comments"].as_array().unwrap();
    let find = |name: &str| rows.iter().find(|row| row["layer"] == name).unwrap();
    let c = find("red");
    assert!(c.get("marks").is_none());
    assert_eq!(c["explicit_anchor"]["ref"], "#R1");
    assert_eq!(c["bounds"], serde_json::json!([-3., 0., 3., 3.]));
    assert_eq!(c["point_count"], 6);
    assert_eq!(c["mark_count"], 2);
    assert!(c["length"].as_f64().unwrap() > 6.);
    assert!(find("blue")["intersects"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["ref"] == "&b" && v["evidence"] == "wire segment"));
    assert!(find("green")["encloses"].as_array().unwrap().iter().any(|v| v["ref"] == "#R2"));
    assert!(run(&["comments", "amp.sp", "--summary", "--id", id]).contains("6 points"));
    let detail: serde_json::Value = serde_json::from_str(&run(&["comments", "amp.sp", "--id", id, "--json"])).unwrap();
    assert_eq!(detail[0]["comments"].as_array().unwrap().len(), 1);
    assert_eq!(detail[0]["comments"][0]["marks"][1]["kind"], "BEZIER");
    run(&["render", "amp.sp", "-o", "all", "--comments"]);
    let all = std::fs::read_to_string(d.join("all/amp.svg")).unwrap();
    assert!(all.contains("#d6334c") && all.contains("#2b8a3e") && all.contains("#0b7285"));
    run(&["render", "amp.sp", "-o", "single", "--comment", id, "--crop", "context"]);
    let svg = std::fs::read_to_string(d.join("single/amp.svg")).unwrap();
    let height = |s: &str| {
        s.split("viewBox=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .split_whitespace()
            .nth(3)
            .unwrap()
            .parse::<f64>()
            .unwrap()
    };
    assert!(height(&svg) < height(&all));
    assert!(svg.contains("comment-badge") && svg.contains("#d6334c") && !svg.contains("#2b8a3e"));
    run(&["render", "amp.sp", "-o", "single", "--comment", id, "--crop", "context", "--png"]);
    assert!(std::fs::read(d.join("single/amp.png")).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    run(&["render", "amp.sp", "-o", "dark", "--layer", "blue", "--dark"]);
    let svg = std::fs::read_to_string(d.join("dark/amp.svg")).unwrap();
    assert!(svg.contains("#3bc9db") && !svg.contains("#ff6b7f"));
    assert_ne!(rnl(&d, &["render", "amp.sp", "-o", "bad", "--comment", "missing", "--crop", "context"]).0, 0);
    let before = std::fs::read(&path).unwrap();
    assert_ne!(rnl(&d, &["comment", "edit", id, "--into", "amp.sp", "--clear-marks"]).0, 0);
    assert_eq!(std::fs::read(&path).unwrap(), before);
    run(&["comment", "edit", id, "--into", "amp.sp", "--layer", "orange", "--text", "Keep", "--clear-marks"]);
    let detail: serde_json::Value = serde_json::from_str(&run(&["comments", "amp.sp", "--id", id, "--json"])).unwrap();
    let updated = &detail[0]["comments"][0];
    assert_eq!(updated["marks"], serde_json::json!([]));
    assert_eq!(updated["layer"], "orange");
    assert_eq!(updated["text"], "Keep");
    assert_eq!(updated["id"], id.as_str());
}

#[test]
fn context_selects_an_unambiguous_record_and_keeps_roles_distinct() {
    let d = dir("context");
    let net = r#"* subcircuit
.subckt sample a b
R1 a b 1k
* @RNL { #R1 @PLACE(7,5); $Sense = @DEFINE(roles=["sense"]) {}; %u = #R1 @AS $Sense }
* @RNL(type="comment", id="same01", text="local") {}
.ends
.end
"#;
    std::fs::write(d.join("child.sp"), net).unwrap();
    let main = r##"* review
.include "child.sp"
* @RNL(type="comment", scope="sample", id="same01", layer="bias-check", anchor="#R1") {
*   @LINE {(-0.5,0) (0.5,0)}
* }
* @RNL(type="comment", scope="sample", layer="green") { @LINE {(7,7) (7,8)} }
.end
"##;
    std::fs::write(d.join("review.sp"), main).unwrap();
    let (code, _, err) = rnl(&d, &["comments", "review.sp", "--id", "same01", "--summary"]);
    assert_ne!(code, 0);
    assert!(err.contains("multiple matches"), "{err}");
    let (code, out, err) =
        rnl(&d, &["comments", "review.sp", "--source", "review.sp", "--level", "sample", "--json", "--summary"]);
    assert_eq!(code, 0, "{err}");
    let list: serde_json::Value = serde_json::from_str(&out).unwrap();
    let rows = list[0]["comments"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let c = rows.iter().find(|c| c["id"] == "same01").unwrap();
    assert_eq!(c["scope"], "sample");
    assert_eq!(c["bounds"], serde_json::json!([6.5, 5., 7.5, 5.]));
    assert!(
        c["intersects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["ref"] == "%u" && v["evidence"].as_str().unwrap().contains("sense")),
        "{out}"
    );
    let other = rows.iter().find(|c| c["layer"] == "green").unwrap();
    assert!(other["nearby"].as_array().unwrap().iter().any(|v| v["ref"] == "#R1"), "{out}");
    let key = other["id"].as_str().unwrap();
    assert!(key.starts_with("review.sp:"));
    let (code, out, err) = rnl(&d, &["comments", "review.sp", "--id", key, "--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("green") && !out.contains("same01"));
}

#[test]
fn a_summary_warns_when_the_short_stroke_is_only_part_of_the_comment() {
    let d = dir("incomplete");
    let long = "(1,2) ".repeat(4097);
    let text = format!(
        "* @RNL(type=\"comment\", id=\"ink\", text=\"A\") {{ @LINE {{{long}}}; @LINE {{(1,2) (3,4)}} }}\n\
        * @RNL(type=\"comment\", id=\"ok\", text=\"B\") {{ @LINE {{(1,2) (3,4)}} }}\n.end"
    );
    std::fs::write(d.join("amp.sp"), AMP.replace(".end", &text)).unwrap();
    for summary in [false, true] {
        let mut args = vec!["comments", "amp.sp", "--json"];
        if summary {
            args.push("--summary");
        }
        let (code, out, err) = rnl(&d, &args);
        assert_eq!(code, 0, "{err}");
        let rows: serde_json::Value = serde_json::from_str(&out).unwrap();
        let comments = &rows[0]["comments"];
        assert_eq!(comments[0]["id"], "ink");
        assert_eq!(comments[0]["incomplete"], true);
        assert!(comments[1].get("incomplete").is_none());
        if summary {
            assert_eq!(comments[0]["mark_count"], 1);
            assert_eq!(comments[0]["point_count"], 2);
        } else {
            assert_eq!(comments[0]["marks"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn reply_resolve_writes_reply_and_resolves_target_in_one_step() {
    let d = dir("reply-resolve");
    std::fs::write(d.join("amp.sp"), AMP).unwrap();
    let (code, _, err) = rnl(&d, &["comment", "new", "amp.sp", "--out", "amp.sp.comment.rnl"]);
    assert_eq!(code, 0, "{err}");
    let (code, out, err) =
        rnl(&d, &["comment", "add", "--into", "amp.sp.comment.rnl", "--anchor", "#R1", "--text", "Change to 2k?"]);
    assert_eq!(code, 0, "{err}");
    let root_id = out
        .trim()
        .strip_prefix("added the comment ")
        .unwrap()
        .strip_suffix(" to amp.sp.comment.rnl")
        .unwrap()
        .to_string();

    let (code, out, err) = rnl(
        &d,
        &[
            "comment",
            "reply",
            &root_id,
            "--into",
            "amp.sp.comment.rnl",
            "--text",
            "Updated to 2k.",
            "--by",
            "agent",
            "--resolve",
        ],
    );
    assert_eq!(code, 0, "{err}");
    assert!(
        out.contains("added the reply ") && out.contains(&format!("and resolved {root_id} in amp.sp.comment.rnl")),
        "{out}"
    );

    // Header counts 1 thread (0 open), 2 comments (reply does not inflate open threads)
    let (code, out, err) = rnl(&d, &["comments", "amp.sp.comment.rnl"]);
    assert_eq!(code, 0, "{err}");
    assert!(out.starts_with("amp.sp.comment.rnl · 1 thread (0 open), 2 comments\n"), "{out}");

    // --resolve is rejected on other actions
    let (code, _, err) = rnl(&d, &["comment", "add", "--into", "amp.sp.comment.rnl", "--text", "bad", "--resolve"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--resolve is an option of rnl comment reply"), "{err}");

    // Nonexistent target leaves the file untouched
    let before = std::fs::read_to_string(d.join("amp.sp.comment.rnl")).unwrap();
    let (code, _, _) =
        rnl(&d, &["comment", "reply", "no0000", "--into", "amp.sp.comment.rnl", "--text", "nope", "--resolve"]);
    assert_eq!(code, 1);
    assert_eq!(std::fs::read_to_string(d.join("amp.sp.comment.rnl")).unwrap(), before);
}

#[test]
fn render_filters_threads_and_paints_native_graphics_in_svg_and_png() {
    let d = dir("thread-status");
    std::fs::write(
        d.join("ink.sp"),
        r##"* Diagram
R1 a b 1k
* @RNL { #R1 @PLACE(0, 0) }
* @RNL(type="comment", id="root01", layer="red", anchor="#R1") {
*   (0,0) @CIRCLE(radius=0.5);
*   @RECTANGLE(fill="linecolor") {(-2,-1) (2,1)};
*   @CIRCLE {(0,0) (3,0)};
*   (0,0) @ELLIPSE(width=6, height=2, fill="fillcolor");
*   @LINE(cap="round", join="bevel", arrow="both") {(0,0) (3,1) (4,0)};
*   @LINE(cap="round") {(0,0) (0,0)};
*   @ARC(arrow="end") {(0,0) (2,2) (4,0)};
*   @ARC {(0,0) (1,0) (2,0)};
*   @BEZIER(cap="round",arrow="both") {(0,0) (0,0) (2,1) (4,0)};
*   (5,3) @TEXT("Ink & labels", halign="middle", valign="top", rotate=90)
* }
* @RNL(type="comment", id="reply1", status="resolved", reply="root01", text="Done") {}
* @RNL(type="comment", id="open01", layer="bias-check") { @LINE {(0,0) (2,1)} }
.end
"##,
    )
    .unwrap();
    let draw = |name: &str, flags: &[&str]| {
        let args = [&["render", "ink.sp", "-o", name][..], flags].concat();
        let (code, _, err) = rnl(&d, &args);
        assert_eq!(code, 0, "{args:?}: {err}");
        assert!(!err.contains("warning:"), "{err}");
        std::fs::read_to_string(d.join(name).join("ink.svg")).unwrap()
    };
    let all = draw("all", &["--comments"]);
    assert_eq!(all, draw("explicit", &["--comment-status", "all"]));
    assert_eq!(all.matches("class=\"comment-badge").count(), 2);
    assert!(all.contains("class=\"comment-marks\" pointer-events=\"none\""));
    assert_eq!(draw("base", &[]).matches("comment-marks").count(), 0);
    let open = draw("open", &["--comment-status", "open"]);
    assert!(!open.contains("root01") && open.contains("open01"));
    assert_eq!(open, draw("custom", &["--layer", "bias-check"]));
    let svg = draw("resolved", &["--comment-status", "resolved", "--dark"]);
    assert!(!svg.contains("open01"));
    for item in [
        "class=\"comment resolved\"",
        "opacity=\"0.35\"",
        "class=\"comment-badge resolved\"",
        "opacity=\"0.45\"",
        "data-thread=\"root01\"",
        "fill=\"#111317\"",
        ">2</text>",
        "class=\"comment-point\"",
        "M-8 0H8M0 -8V8",
        "<circle cx=",
        "<ellipse cx=",
        "<rect x=",
        "fill=\"#ff6b7f\" fill-opacity=\"0.18\"",
        "stroke-linecap=\"round\"",
        "stroke-linejoin=\"bevel\"",
        "stroke-width=\"2.2\"",
        "stroke-width=\"1.6\"",
        "dominant-baseline=\"hanging\"",
        "rotate(-90 ",
        "Ink &amp; labels",
        " C ",
        " A",
    ] {
        assert!(svg.contains(item), "missing {item} in {svg}");
    }
    assert_eq!(svg.matches("class=\"head\"").count(), 5);
    assert_eq!(all.matches("fill-opacity=\"0.12\"").count(), 2);
    let (code, _, err) = rnl(&d, &["render", "ink.sp", "-o", "png", "--png", "--comment-status", "all"]);
    assert_eq!(code, 0, "{err}");
    assert!(!err.contains("warning:"), "{err}");
    assert!(std::fs::read(d.join("png/ink.png")).unwrap().starts_with(b"\x89PNG\r\n\x1a\n"));
    for args in [
        &["render", "ink.sp", "-o", "bad", "--comment-status", "closed"][..],
        &["comments", "ink.sp", "--comment-status", "open"],
        &["render", "ink.sp", "-o", "bad", "--comment", "root01", "--comment-status", "open"],
    ] {
        assert_ne!(rnl(&d, args).0, 0, "{args:?}");
    }
}

#[test]
fn net_labels_sit_between_usages_and_comments_below_currents() {
    let d = dir("comment-layers");
    std::fs::write(
        d.join("layers.sp"),
        r##"* Diagram
R1 a b 1k
R2 b c 2k
* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(10, 0); %pair = {#R1 #R2} @GROUP; #R1:1 @CURRENT("in"); &b @WIRE {#R1:2 #R2:1} }
* @RNL(type="comment", id="root01", anchor="#R1") { (0,0) @CIRCLE(radius=0.5) }
.end
"##,
    )
    .unwrap();
    let (code, _, err) =
        rnl(&d, &["render", "layers.sp", "-o", "out", "--usages", "all", "--net-names", "--comments", "--currents"]);
    assert_eq!(code, 0, "{err}");
    let svg = std::fs::read_to_string(d.join("out/layers.svg")).unwrap();
    let order =
        ["usage-overlays", "net-labels", "comment-marks", "current-overlays"].map(|name| svg.find(name).unwrap());
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{order:?}");
}

#[test]
fn json_out_writes_the_same_comments_with_or_without_summary() {
    let d = dir("review-bundle");
    let source = r##"* review
R1 a b 1k
* @RNL { #R1 @PLACE(10, 20) }
* @RNL(type="comment", id="sample", text="Check Ω", anchor="#R1") { @LINE {(0,0) (4,2)} }
.end
"##;
    std::fs::write(d.join("top.sp"), source).unwrap();
    for flags in [&[][..], &["--summary"], &["--summary", "--with-marks", "--with-context"]] {
        let args = [&["comments", "top.sp"][..], flags].concat();
        let (code, expected, err) = rnl(&d, &[&args[..], &["--json"]].concat());
        assert_eq!(code, 0, "{err}");
        for output in [&["--json-out", "review.json"][..], &["--json", "--json-out", "review.json"]] {
            let (code, stdout, err) = rnl(&d, &[&args[..], output].concat());
            assert_eq!(code, 0, "{err}");
            assert!(stdout.is_empty());
            let bytes = std::fs::read(d.join("review.json")).unwrap();
            assert_eq!(bytes, expected.as_bytes());
            assert!(!bytes.contains(&b'\r') && bytes.ends_with(b"\n"));
            let rows: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
            let c = &rows[0]["comments"][0];
            assert_eq!(c["text"], "Check Ω");
            if flags.contains(&"--with-marks") {
                assert_eq!(c["marks"][0]["scene_points"][1], serde_json::json!([14., 22.]));
                assert_eq!(c["context"]["objects"][0]["source"]["text"], "R1 a b 1k");
                assert_eq!(rows[0]["revision"]["comment_files"], serde_json::json!(["top.sp"]));
            }
        }
    }
    let (code, text, err) = rnl(&d, &["comments", "top.sp", "--summary", "--with-context", "--with-marks"]);
    assert_eq!(code, 0, "{err}");
    assert!(text.contains("@LINE") && text.contains("top.sp:2-2") && text.contains("revision "), "{text}");
    for option in ["--with-marks", "--with-context"] {
        let (code, _, err) = rnl(&d, &["comments", "top.sp", option]);
        assert_eq!(code, 2);
        assert!(err.contains("RNL8036") && err.contains("--summary"), "{err}");
    }
    for args in [
        &["view", "top.sp", "--json-out", "bad.json"][..],
        &["comments", "top.sp", "--json-out"],
        &["comments", "top.sp", "--json-out", "top.sp"],
    ] {
        let (code, _, err) = rnl(&d, args);
        assert_eq!(code, 2, "{args:?} {err}");
        assert!(err.contains("--json-out"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(d.join("top.sp")).unwrap(), source);
    assert!(!d.join("bad.json").exists());
}

#[test]
fn json_out_cannot_replace_an_include_outside_the_entry_directory() {
    let d = dir("review-outside");
    std::fs::create_dir(d.join("notes")).unwrap();
    let source = "* circuit\nR1 a b 1k\n.end\n";
    std::fs::write(d.join("top.sp"), source).unwrap();
    std::fs::write(d.join("notes/review.sp"), "* review\n.include ../top.sp\n.end\n").unwrap();
    let (code, _, err) = rnl(&d, &["comments", "notes/review.sp", "--summary", "--json-out", "top.sp"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("--json-out must not overwrite an input file"), "{err}");
    assert_eq!(std::fs::read_to_string(d.join("top.sp")).unwrap(), source);
}

#[test]
fn review_context_locates_a_numbered_terminal_on_a_standard_symbol() {
    let d = dir("review-standard-pin");
    std::fs::write(
        d.join("top.sp"),
        r##"* circuit
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }
R1 a b 1k
* @RNL { #R1 @PLACE(10,20) }
* @RNL(type="comment",id="pin001",anchor="#R1:1",text="pin") {}
.end
"##,
    )
    .unwrap();
    let (code, out, err) = rnl(&d, &["comments", "top.sp", "--summary", "--with-context", "--json"]);
    assert_eq!(code, 0, "{err}");
    let levels: serde_json::Value = serde_json::from_str(&out).unwrap();
    let row = &levels[0]["comments"][0];
    assert_eq!(row["explicit_anchor"]["kind"], "terminal");
    let pin = &row["context"]["objects"][0];
    assert_eq!(pin["ref"], "#R1:1");
    assert_eq!(pin["kind"], "pin");
    assert_eq!(pin["at"], serde_json::json!([10., 22.]));
    assert_eq!(pin["source"]["text"], "R1 a b 1k");
}
