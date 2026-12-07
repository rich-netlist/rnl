//! `--request` and `--confine` for `check`, `dump`, `view` and `preview` (issue #1023).

use std::path::{Path, PathBuf};
use std::process::Command;

use rnl_files::path_str;

fn rnl(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rnl")).args(args).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rnl-request-confine-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Extract the diagnostic key fields (`severity`, `code`, `name`, `file`, `line`, `message`) from
/// a JSON diagnostic object produced by `view`, `preview`, or `dump`.
fn diag_fields(d: &serde_json::Value) -> (String, String, String, String, u64, String) {
    (
        d["severity"].as_str().unwrap_or("").to_string(),
        d["code"].as_str().unwrap_or("").to_string(),
        d["name"].as_str().unwrap_or("").to_string(),
        d["file"].as_str().unwrap_or("").to_string(),
        d["line"].as_u64().unwrap_or(0),
        d["message"].as_str().unwrap_or("").to_string(),
    )
}

/// Create a link at `link_path` pointing to directory `target_dir` outside the confined root:
/// a symlink on Unix and a directory junction on Windows (which requires no admin privilege).
fn link_dir(target_dir: &Path, link_path: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(target_dir, link_path).unwrap();
    #[cfg(windows)]
    {
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let out =
            Command::new("cmd").args(["/C", "mklink", "/J", &native(link_path), &native(target_dir)]).output().unwrap();
        assert!(out.status.success(), "mklink /J failed: {}", String::from_utf8_lossy(&out.stderr));
    }
}

#[test]
fn request_does_not_read_existing_absolute_include_from_disk() {
    let dir = scratch("abs-include");
    let secret = dir.join("secret.inc");
    std::fs::write(&secret, "* secret\n.subckt secret a b\nR1 a b 1k\n.ends\n").unwrap();
    let abs_secret = path_str(&std::path::absolute(&secret).unwrap());

    let top = format!(
        "* top\n\
         * @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n\
         .include \"{abs_secret}\"\n\
         X1 a 0 secret\n\
         R1 a 0 1k\n\
         .end\n"
    );
    let request = serde_json::json!({
        "entry": "/w/top.sp",
        "files": {
            "/w/top.sp": top
        }
    });
    let req_file = dir.join("request.json");
    std::fs::write(&req_file, request.to_string()).unwrap();
    let req = path_str(&req_file);

    // Reference: `preview --request` does not read the file on disk.
    let (code, stdout, stderr) = rnl(&["preview", &req, "--request", "--solver-config", "limit=\"work\",work=1000000"]);
    assert_eq!(code, 0, "{stderr}");
    let preview: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let preview_diags = preview["document"]["diagnostics"].as_array().unwrap();
    let preview_missing_diag = preview_diags
        .iter()
        .find(|d| d["message"].as_str().unwrap_or("").contains(&abs_secret))
        .unwrap_or_else(|| panic!("expected include-not-found diagnostic in preview: {preview_diags:?}"));
    let expected = diag_fields(preview_missing_diag);
    assert!(
        preview["document"]["files"].as_array().unwrap().len() == 1,
        "secret.inc must not be read from disk: {}",
        preview["document"]["files"]
    );

    // `view --request --no-svg`: same diagnostic, no SVG, nothing read from disk.
    let (code, stdout, stderr) = rnl(&["view", &req, "--request", "--no-svg"]);
    assert_eq!(code, 0, "{stderr}");
    let view: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(view["levels"].as_array().unwrap().iter().all(|l| l.get("svg").is_none()));
    assert_eq!(view["files"].as_array().unwrap().len(), 1, "{}", view["files"]);
    let view_diags = view["diagnostics"].as_array().unwrap();
    let view_missing_diag = view_diags
        .iter()
        .find(|d| d["message"].as_str().unwrap_or("").contains(&abs_secret))
        .unwrap_or_else(|| panic!("expected include-not-found diagnostic in view: {view_diags:?}"));
    assert_eq!(diag_fields(view_missing_diag), expected);
    assert_eq!(view["missing"], preview["document"]["missing"]);

    // `check --request`: same diagnostic text and code, and exit status matching error/violation count.
    let (code, stdout, stderr) = rnl(&["check", &req, "--request"]);
    assert!(stderr.is_empty(), "{stderr}");
    let expected_exit = if expected.0 == "error" || expected.0 == "violation" { 1 } else { 0 };
    assert_eq!(code, expected_exit, "{stdout}");
    let expected_line =
        format!("{} {}:{}: {} {}: {}", expected.0, expected.3, expected.4, expected.1, expected.2, expected.5);
    assert!(
        stdout.lines().any(|line| line.starts_with(&expected_line) || line == expected_line),
        "expected diagnostic `{expected_line}` in check output:\n{stdout}"
    );

    // `dump --request`: same diagnostic in JSON.
    let (code, stdout, stderr) = rnl(&["dump", &req, "--request"]);
    assert_eq!(code, 0, "{stderr}");
    let dump: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let dump_diags = dump["diagnostics"].as_array().unwrap();
    let dump_missing_diag = dump_diags
        .iter()
        .find(|d| d["message"].as_str().unwrap_or("").contains(&abs_secret))
        .unwrap_or_else(|| panic!("expected include-not-found diagnostic in dump: {dump_diags:?}"));
    assert_eq!(diag_fields(dump_missing_diag), expected);
}

#[test]
fn request_reads_pool_package_dirs_search_paths_auto_include_and_formats() {
    let dir = scratch("request-workspace");
    let top = "* top\n\
               * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\") }\n\
               .include \"part.inc\"\n\
               .include \"cells.scs\"\n\
               X1 a 0 cell\n\
               X2 a 0 part\n\
               X3 a 0 amp\n\
               * @RNL { #X1 @PLACE(0, 0); #X2 @PLACE(4, 0); #X3 @PLACE(8, 0) }\n\
               .end\n";
    let acme = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\") }\n\
                @RNL { $ACME_SYM = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1, direction=\"up\") } }\n";
    let request = serde_json::json!({
        "entry": "/w/top.sp",
        "files": {
            "/w/top.sp": top,
            "/w/cells.scs": "* cells\n.subckt amp p n\nR1 p n 1k\n.ends\n",
            "/<pool>/lib/cell.inc": "* cell\n.subckt cell a b\nR1 a b 1k\n.ends\n",
            "/P/part.inc": "* part\n.subckt part a b\nR1 a b 1k\n.ends\n",
            "/PK/acme.rnl": acme
        },
        "pool": ["/<pool>/lib/cell.inc"],
        "library_prefix": "/<pool>",
        "package_dirs": ["/PK"],
        "search_paths": ["/P"],
        "auto_include": true,
        "formats": {
            "/w/cells.scs": "spice"
        }
    });
    let req_file = dir.join("request.json");
    std::fs::write(&req_file, request.to_string()).unwrap();
    let req = path_str(&req_file);

    // `check --request` resolves package_dirs, search_paths, auto_include from pool, and formats.
    let (code, stdout, stderr) = rnl(&["check", &req, "--request"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("0 errors, 0 violations"), "{stdout}");

    // `view --request --no-svg` sees all resolved files and subcircuit levels.
    let (code, stdout, stderr) = rnl(&["view", &req, "--request", "--no-svg"]);
    assert_eq!(code, 0, "{stderr}");
    let view: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let titles: Vec<&str> = view["levels"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    for expected_title in ["cell", "part", "amp"] {
        assert!(titles.contains(&expected_title), "missing level {expected_title} in {titles:?}");
    }
    let cells = view["files"].as_array().unwrap().iter().find(|f| f["name"] == "cells.scs").unwrap();
    // its lines tell SPICE, whatever its `.scs` name
    assert_eq!((&cells["format"], &cells["default_format"]), (&"spice".into(), &"spice".into()));

    // `dump --request` sees the same levels and zero errors.
    let (code, stdout, stderr) = rnl(&["dump", &req, "--request"]);
    assert_eq!(code, 0, "{stderr}");
    let dump: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let dump_titles: Vec<&str> =
        dump["levels"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    for expected_title in ["cell", "part", "amp"] {
        assert!(dump_titles.contains(&expected_title), "missing level {expected_title} in {dump_titles:?}");
    }

    // Invalid JSON request fails with exit 2 and `cannot read` for check, view and dump.
    let bad = dir.join("bad.json");
    std::fs::write(&bad, "{").unwrap();
    let bad = path_str(&bad);
    for cmd in ["check", "view", "dump"] {
        let (code, _, stderr) = rnl(&[cmd, &bad, "--request"]);
        assert_eq!(code, 2, "{cmd}: {stderr}");
        assert!(stderr.contains("cannot read"), "{cmd}: {stderr}");
    }
}

#[test]
fn confine_blocks_absolute_include_and_link_outside_dir() {
    let dir = scratch("confine");
    let inside = dir.join("inside");
    let outside = dir.join("outside");
    let outside_sub = outside.join("sub");
    std::fs::create_dir_all(&inside).unwrap();
    std::fs::create_dir_all(&outside_sub).unwrap();

    std::fs::write(inside.join("ok.inc"), "* ok\n.subckt ok a b\nR1 a b 1k\n.ends\n").unwrap();
    let outside_abs = outside.join("abs.inc");
    std::fs::write(&outside_abs, "* abs\n.subckt outside_abs a b\nR1 a b 1k\n.ends\n").unwrap();
    std::fs::write(outside_sub.join("escaped.inc"), "* escaped\n.subckt escaped a b\nR1 a b 1k\n.ends\n").unwrap();
    link_dir(&outside_sub, &inside.join("linkdir"));

    let abs_path = path_str(&std::path::absolute(&outside_abs).unwrap());
    let mut top = format!(
        "* top\n\
         * @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n\
         .include \"ok.inc\"\n\
         .include \"{abs_path}\"\n\
         .include \"linkdir/escaped.inc\"\n"
    );
    #[cfg(unix)]
    {
        let outside_file = outside.join("linked_file.inc");
        std::fs::write(&outside_file, "* linked\n.subckt linked_file a b\nR1 a b 1k\n.ends\n").unwrap();
        std::os::unix::fs::symlink(&outside_file, inside.join("link.inc")).unwrap();
        top.push_str(".include \"link.inc\"\n");
    }
    top.push_str("X1 a 0 ok\nR1 a 0 1k\n.end\n");

    let top_path = inside.join("top.sp");
    std::fs::write(&top_path, &top).unwrap();
    let top_str = path_str(&top_path);
    let inside_str = path_str(&inside);

    // Without `--confine`, all includes are found and read.
    let (code, stdout, stderr) = rnl(&["view", &top_str, "--no-svg"]);
    assert_eq!(code, 0, "{stderr}");
    let unconfined: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let titles: Vec<&str> =
        unconfined["levels"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    assert!(titles.contains(&"ok") && titles.contains(&"outside_abs") && titles.contains(&"escaped"), "{titles:?}");

    // With `--confine inside`: ok.inc is found, but the absolute include and the link out of DIR are not found.
    let (code, stdout, stderr) = rnl(&["view", &top_str, "--confine", &inside_str, "--no-svg"]);
    assert_eq!(code, 0, "{stderr}");
    let view: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let confined_titles: Vec<&str> =
        view["levels"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    assert!(confined_titles.contains(&"ok"), "{confined_titles:?}");
    assert!(!confined_titles.contains(&"outside_abs"), "{confined_titles:?}");
    assert!(!confined_titles.contains(&"escaped"), "{confined_titles:?}");
    let view_msgs: Vec<&str> =
        view["diagnostics"].as_array().unwrap().iter().filter_map(|d| d["message"].as_str()).collect();
    assert!(view_msgs.iter().any(|m| m.contains(&abs_path)), "missing abs include diag: {view_msgs:?}");
    assert!(view_msgs.iter().any(|m| m.contains("linkdir/escaped.inc")), "missing link diag: {view_msgs:?}");
    #[cfg(unix)]
    assert!(view_msgs.iter().any(|m| m.contains("link.inc")), "missing file symlink diag: {view_msgs:?}");

    // `check --confine inside`: reports the same not-found diagnostics and exits with 1 for the errors.
    let (code, check_out, stderr) = rnl(&["check", &top_str, "--confine", &inside_str]);
    assert!(stderr.is_empty(), "{stderr}");
    assert_eq!(code, 1, "{check_out}");
    assert!(check_out.contains("RNL9003 host-include-not-found"), "{check_out}");
    assert!(check_out.contains(&abs_path), "{check_out}");
    assert!(check_out.contains("linkdir/escaped.inc"), "{check_out}");
    #[cfg(unix)]
    assert!(check_out.contains("link.inc"), "{check_out}");

    // `dump --confine inside`: reports the same not-found diagnostics and omits outside levels.
    let (code, dump_out, stderr) = rnl(&["dump", &top_str, "--confine", &inside_str]);
    assert_eq!(code, 0, "{stderr}");
    let dump: serde_json::Value = serde_json::from_str(&dump_out).unwrap();
    let dump_titles: Vec<&str> =
        dump["levels"].as_array().unwrap().iter().map(|l| l["title"].as_str().unwrap()).collect();
    assert!(dump_titles.contains(&"ok"), "{dump_titles:?}");
    assert!(!dump_titles.contains(&"outside_abs"), "{dump_titles:?}");
    assert!(!dump_titles.contains(&"escaped"), "{dump_titles:?}");
    let dump_msgs: Vec<&str> =
        dump["diagnostics"].as_array().unwrap().iter().filter_map(|d| d["message"].as_str()).collect();
    assert!(dump_msgs.iter().any(|m| m.contains(&abs_path)), "{dump_msgs:?}");
    assert!(dump_msgs.iter().any(|m| m.contains("linkdir/escaped.inc")), "{dump_msgs:?}");

    // Clean up junction before remove_dir_all (Windows).
    let _ = std::fs::remove_dir(inside.join("linkdir"));

    // `--confine` with a non-existent directory fails with exit 2 for check, view and dump.
    let missing_dir = path_str(&dir.join("no-such-dir"));
    for cmd in ["check", "view", "dump"] {
        let (code, _, stderr) = rnl(&[cmd, &top_str, "--confine", &missing_dir]);
        assert_eq!(code, 2, "{cmd}: {stderr}");
        assert!(stderr.contains("--confine"), "{cmd}: {stderr}");
    }
}

#[test]
fn request_supports_file_each_file_and_cli_format_options() {
    let dir = scratch("request-options");
    let top = "* top\n\
               * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
               .include \"lib/parts.inc\"\n\
               .include \"lib/cells.scs\"\n\
               X1 a b part\n\
               X2 b 0 amp\n\
               .end\n";
    let parts = "* parts\n.subckt part p q\nR1 p q 1k\n.ends\n";
    let cells = "* cells\n.subckt amp p n\nR1 p n 1k\n.ends\n";
    let request = serde_json::json!({
        "entry": "/w/top.sp",
        "files": {
            "/w/top.sp": top,
            "/w/lib/parts.inc": parts,
            "/w/lib/cells.scs": cells,
            "/w/lib/unused.txt": "* unused\n"
        },
        "formats": {
            "/w/lib/unused.txt": "spectre"
        }
    });
    let req_file = dir.join("request.json");
    std::fs::write(&req_file, request.to_string()).unwrap();
    let req = path_str(&req_file);

    // Unused formats inside the request JSON produce no CLI warning; CLI `--format` applies to the request.
    let (code, stdout, stderr) = rnl(&["check", &req, "--request", "--format", "/w/lib/cells.scs=spice"]);
    assert_eq!(code, 0, "{stdout}{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    assert!(stdout.contains("status amp:"), "{stdout}");

    // `view --request --file` reads only that file of the request, in the context of its entry.
    let (code, stdout, stderr) =
        rnl(&["view", &req, "--request", "--file", "lib/parts.inc", "--no-svg", "--format", "/w/lib/cells.scs=spice"]);
    assert_eq!(code, 0, "{stderr}");
    let file_view: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(file_view["file"], "lib/parts.inc");
    assert_eq!(file_view["levels"][0]["title"], "part");

    // `dump --request --file` and `dump --request --each-file` work against the request workspace.
    let (code, stdout, stderr) =
        rnl(&["dump", &req, "--request", "--file", "lib/parts.inc", "--format", "/w/lib/cells.scs=spice"]);
    assert_eq!(code, 0, "{stderr}");
    let file_dump: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(file_dump["levels"][0]["title"], "part");

    let (code, stdout, stderr) = rnl(&["dump", &req, "--request", "--each-file", "--format", "/w/lib/cells.scs=spice"]);
    assert_eq!(code, 0, "{stderr}");
    let each_dump: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(each_dump["differences"], 0);
}

#[test]
fn request_diagnostics_equal_disk_diagnostics_for_multi_file_cases() {
    let dir = scratch("multi-file-parity");
    let cases_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/conformance/cases-0.4");
    let cases: &[(&str, &[&str])] = &[
        ("from-0.2", &["04-hierarchy.sp", "04-hierarchy-lib.inc"]),
        ("from-0.2", &["11-header-alias-device.sp", "11-acme-style.rnl"]),
        ("from-0.3", &["02-dialect-rules.scs", "02-dialect-rules-sp.inc"]),
        ("from-0.3", &["18-dialect-switch.scs", "18-dialect-switch-sp.inc", "18-dialect-switch-sec.inc"]),
    ];

    for (subdir, names) in cases {
        let case_dir = cases_root.join(subdir);
        let entry_disk = path_str(&case_dir.join(names[0]));
        let mut files = serde_json::Map::new();
        for name in *names {
            let text = std::fs::read_to_string(case_dir.join(name)).unwrap();
            files.insert(format!("/w/{name}"), serde_json::Value::String(text));
        }
        let req_path = dir.join(format!("{}.request.json", names[0]));
        let req_json = serde_json::json!({
            "entry": format!("/w/{}", names[0]),
            "files": files,
        });
        std::fs::write(&req_path, req_json.to_string()).unwrap();
        let req = path_str(&req_path);

        // `check` output and exit code match byte-for-byte.
        let (disk_code, disk_out, disk_err) = rnl(&["check", &entry_disk]);
        let (req_code, req_out, req_err) = rnl(&["check", &req, "--request"]);
        assert_eq!((req_code, req_err), (disk_code, disk_err), "{}", names[0]);
        assert_eq!(req_out, disk_out, "{}", names[0]);

        // `view --no-svg` diagnostics match exactly.
        let (disk_code, disk_out, disk_err) = rnl(&["view", &entry_disk, "--no-svg"]);
        let (req_code, req_out, req_err) = rnl(&["view", &req, "--request", "--no-svg"]);
        assert_eq!((req_code, req_err), (disk_code, disk_err), "{}", names[0]);
        let disk_view: serde_json::Value = serde_json::from_str(&disk_out).unwrap();
        let req_view: serde_json::Value = serde_json::from_str(&req_out).unwrap();
        assert_eq!(req_view["diagnostics"], disk_view["diagnostics"], "{}", names[0]);

        // `dump` diagnostics match exactly.
        let (disk_code, disk_out, disk_err) = rnl(&["dump", &entry_disk]);
        let (req_code, req_out, req_err) = rnl(&["dump", &req, "--request"]);
        assert_eq!((req_code, req_err), (disk_code, disk_err), "{}", names[0]);
        let disk_dump: serde_json::Value = serde_json::from_str(&disk_out).unwrap();
        let req_dump: serde_json::Value = serde_json::from_str(&req_out).unwrap();
        assert_eq!(req_dump["diagnostics"], disk_dump["diagnostics"], "{}", names[0]);
    }
}

#[test]
fn help_and_rejected_commands_reflect_request_and_confine_scope() {
    let (code, help, stderr) = rnl(&["--help"]);
    assert_eq!(code, 0, "{stderr}");
    assert!(!help.contains("preview only"), "help still says preview only:\n{help}");
    assert!(help.contains("--confine DIR"), "{help}");
    assert!(help.contains("--request"), "{help}");

    // Commands that do not accept `--request` or `--confine` still reject them with exit 2.
    let (code, _, stderr) = rnl(&["solve", "x.json", "--request", "-o", "out"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("RNL8011"), "{stderr}");
    let (code, _, stderr) = rnl(&["solve", "x.sp", "--confine", ".", "-o", "out"]);
    assert_eq!(code, 2, "{stderr}");
    assert!(stderr.contains("RNL8011"), "{stderr}");
}
