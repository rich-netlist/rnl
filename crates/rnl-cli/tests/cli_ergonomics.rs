//! CLI ergonomics integration tests: `render --skip-empty`, `--solver-opt`, and `solve --with-comments`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn rnl(dir: &Path, args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rnl")).current_dir(dir).args(args).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

fn dir(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-ergonomics").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const SUBCKT_ONLY: &str = "\
* subckt-only test
* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }
.subckt cell a b
R1 a b 1k
* @RNL { #R1 @PLACE(0, 0) }
.ends cell
.end
";

#[test]
fn render_skip_empty_omits_empty_top_level() {
    let d = dir("skip-empty");
    std::fs::write(d.join("top.sp"), SUBCKT_ONLY).unwrap();

    let (code, _, err) = rnl(&d, &["render", "top.sp", "-o", "all"]);
    assert_eq!(code, 0, "{err}");
    let mut all: Vec<String> = std::fs::read_dir(d.join("all"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    all.sort();
    assert!(all.len() == 2, "expected empty top + cell SVGs, got {all:?}");

    let (code, out, err) = rnl(&d, &["render", "top.sp", "-o", "nonempty", "--skip-empty"]);
    assert_eq!(code, 0, "{err}");
    let nonempty: Vec<String> = std::fs::read_dir(d.join("nonempty"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(nonempty.len(), 1, "expected only cell SVG, got {nonempty:?} (stdout: {out})");
    assert!(nonempty[0].contains("cell"), "{nonempty:?}");

    // Rejected on non-render commands
    let (code, _, err) = rnl(&d, &["check", "top.sp", "--skip-empty"]);
    assert_eq!(code, 2, "{err}");
}

#[test]
fn solver_opt_quotes_bare_strings_and_merges_literals() {
    let d = dir("solver-opt");
    let (code, out, err) = rnl(
        &d,
        &[
            "solve",
            "--check",
            "--json",
            "--solver-opt",
            "limit=time",
            "--solver-opt",
            "seconds=12",
            "--solver-opt",
            "nudge_wires=false",
            "--solver-opt",
            "lines_weights=[1,4]",
            "--solver-opt",
            "lines_order=crossings_and_bends,length",
        ],
    );
    assert_eq!(code, 0, "stdout={out}\nstderr={err}");
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(json["ok"], true, "{json}");

    // Invalid empty key or multiple comma-separated pairs in one flag are rejected
    for bad in ["=time", "noequals", "seconds=5,grid=2"] {
        let (code, _, _) = rnl(&d, &["solve", "--check", "--solver-opt", bad]);
        assert_eq!(code, 2, "expected usage error for {bad}");
    }
    // Malformed array literal is not silently converted into a string
    let (code, _, _) = rnl(&d, &["solve", "--check", "--solver-opt", "lines_weights=[[1]]"]);
    assert_ne!(code, 0);
}

#[test]
fn solve_with_comments_copies_only_confirmed_sibling_comment_files() {
    let d = dir("with-comments");
    std::fs::write(
        d.join("top.sp"),
        "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\n.end\n",
    )
    .unwrap();
    let default_sidecar = "* comments for top.sp\n.include \"top.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n* @RNL(type=\"comment\", id=\"c11111\", status=\"resolved\", text=\"done\") {}\n";
    let labeled_sidecar = "* review\n.include \"top.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n* @RNL(type=\"comment\", id=\"c22222\", text=\"alice\") {}\n";
    let wrong_target = "* other\n.include \"other.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n";
    std::fs::write(d.join("other.sp"), "* other\nR2 c d 1k\n.end\n").unwrap();
    std::fs::write(d.join("top.sp.comment.rnl"), default_sidecar).unwrap();
    std::fs::write(d.join("top.sp.alice.comment.rnl"), labeled_sidecar).unwrap();
    std::fs::write(d.join("top.sp.other.comment.rnl"), wrong_target).unwrap();

    // Without --with-comments, sibling comment files are not copied
    let (code, _, err) = rnl(&d, &["solve", "top.sp", "-o", "plain"]);
    assert_eq!(code, 0, "{err}");
    assert!(!d.join("plain/top.sp.comment.rnl").exists());
    assert!(!d.join("plain/top.sp.alice.comment.rnl").exists());

    // With --with-comments, default and confirmed labeled comment files are copied verbatim
    let (code, out, err) = rnl(&d, &["solve", "top.sp", "-o", "kept", "--with-comments"]);
    assert_eq!(code, 0, "stdout={out}\nstderr={err}");
    assert_eq!(std::fs::read_to_string(d.join("kept/top.sp.comment.rnl")).unwrap(), default_sidecar);
    assert_eq!(std::fs::read_to_string(d.join("kept/top.sp.alice.comment.rnl")).unwrap(), labeled_sidecar);
    assert!(!d.join("kept/top.sp.other.comment.rnl").exists());

    // --with-comments is rejected with --check
    let (code, _, _) = rnl(&d, &["solve", "--check", "--with-comments"]);
    assert_eq!(code, 2);
}
