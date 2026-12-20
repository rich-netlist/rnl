//! End-to-end integration tests for `--manifest` (Format 1/2/3 JSON, project ZIPs, repeatable
//! patch merging, `--entry`, `--confine`, `--allow-network`, `--offline`, and `--in-place` safety).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread;

use flate2::write::DeflateEncoder;
use flate2::{Compression, Crc};
use rnl_files::path_str;
use rnl_runtime::numbering::{hex, sha256};

fn rnl(args: &[&str]) -> (i32, String, String) {
    rnl_env(args, &[])
}

fn rnl_env(args: &[&str], env: &[(&str, &str)]) -> (i32, String, String) {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rnl"));
    cmd.args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rnl-manifest-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_file(root: &Path, rel: &str, content: &str) -> PathBuf {
    let path = root.join(rel);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(&path, content).unwrap();
    path
}

/// Build a valid ZIP archive from `(member_name, data, deflate)` tuples.
fn build_zip(entries: &[(&str, &[u8], bool)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();

    for &(name, data, deflate) in entries {
        let name_bytes = name.as_bytes();
        let mut crc = Crc::new();
        crc.update(data);
        let crc32 = crc.sum();

        let (method, compressed): (u16, Vec<u8>) = if deflate {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            (8, enc.finish().unwrap())
        } else {
            (0, data.to_vec())
        };

        let local_offset = out.len() as u32;
        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc32.to_le_bytes());
        out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&compressed);

        // Central directory header
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc32.to_le_bytes());
        central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);

    // End of central directory record
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

type HitCounter = Arc<Mutex<HashMap<String, usize>>>;

/// Start a tiny loopback HTTP/1.1 server that serves a static path map and counts every request.
fn start_http_server(routes: HashMap<String, Vec<u8>>) -> (String, HitCounter, Arc<std::sync::atomic::AtomicBool>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let hits: Arc<Mutex<HashMap<String, usize>>> = Arc::new(Mutex::new(HashMap::new()));
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let hits_bg = Arc::clone(&hits);
    let stop_bg = Arc::clone(&stop);

    thread::spawn(move || {
        while !stop_bg.load(std::sync::atomic::Ordering::Relaxed) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let mut buf = [0u8; 4096];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let path = req.lines().next().and_then(|l| l.split_whitespace().nth(1)).unwrap_or("/").to_string();
                    *hits_bg.lock().unwrap().entry(path.clone()).or_insert(0) += 1;
                    if let Some(body) = routes.get(&path) {
                        let header =
                            format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len());
                        let _ = stream.write_all(header.as_bytes());
                        let _ = stream.write_all(body);
                    } else {
                        let _ = stream.write_all(
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nnot found",
                        );
                    }
                    let _ = stream.flush();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });

    (format!("http://{addr}"), hits, stop)
}

#[test]
fn format3_local_manifest_across_subcommands() {
    let dir = scratch("f3-all-cmds");

    write_file(
        &dir,
        "adc/top.sp",
        "* Top ADC\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"custom-pkg\") }\n\
         .include \"bias.sp\"\n\
         .lib \"models.scs\" tt\n\
         R1 in mid 1k\n\
         X1 mid out AMP\n\
         X2 out inv_out INV\n\
         X3 inv_out 0 LEAF_CELL\n\
         * @RNL { #R1 @PLACE(0, 0) }\n\
         .end\n",
    );
    write_file(
        &dir,
        "adc/alt.sp",
        "* Alternate Entry\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         R_ALT a 0 2k\n\
         * @RNL { #R_ALT @PLACE(0, 0) }\n\
         .end\n",
    );
    write_file(
        &dir,
        "blocks/bias.sp",
        "* Bias subcircuit\n\
         .subckt BIAS_GEN p n\n\
         RB p n 10k\n\
         .ends\n",
    );
    write_file(
        &dir,
        "pdk/models_v2.scs",
        "* Models v2\n\
         .lib ff\n\
         .subckt MOD_FF a b\n\
         RFF a b 500\n\
         .ends\n\
         .endl ff\n",
    );
    write_file(
        &dir,
        "pkgs/custom_v2.rnl",
        "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"custom-pkg\", version=\"1.0\") }\n\
         @RNL { $custom_style = @DEFINE-STYLE(linecolor=\"#0000ff\") {} }\n",
    );
    write_file(
        &dir,
        "blocks/amp_v1.sp",
        "* AMP version 1\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt AMP_V1 inp outp\n\
         RA1 inp outp 1k\n\
         .ends\n",
    );
    write_file(
        &dir,
        "blocks/amp_v2.sp",
        "* AMP version 2\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt AMP_V2 inp outp\n\
         RA2 inp outp 2k\n\
         .ends\n",
    );
    write_file(
        &dir,
        "cells/inv.sp",
        "* Inverter\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt INV a y\n\
         RI a y 1k\n\
         .ends\n",
    );
    write_file(
        &dir,
        "cells/leaf.sp",
        "* Leaf cell that must be skipped by autoInclude because it is in leaves\n\
         .subckt LEAF_CELL a b\n\
         RL a b 1k\n\
         .ends\n",
    );

    let manifest = serde_json::json!({
        "format": 3,
        "kind": "library",
        "id": "demo-adc",
        "name": "Demo ADC",
        "entries": ["adc/top.sp", "adc/alt.sp"],
        "leaves": ["LEAF_CELL"],
        "paths": [
            { "path": "cells", "for": ["autoInclude"] }
        ],
        "redirects": {
            "include": {
                "models.scs": {
                    "sections": {
                        "tt": { "to": "pdk/models_v2.scs", "section": "ff" }
                    }
                }
            },
            "package": {
                "custom-pkg": "pkgs/custom_v2.rnl"
            },
            "subckt": {
                "AMP": [
                    { "to": "blocks/amp_v1.sp", "definition": "AMP_V1", "label": "v1" },
                    { "to": "blocks/amp_v2.sp", "definition": "AMP_V2", "label": "v2" }
                ]
            }
        },
        "files": {
            "adc/top.sp": { "baseDir": "blocks" },
            "adc/alt.sp": {},
            "blocks/bias.sp": {},
            "pdk/models_v2.scs": { "format": "spice" },
            "pkgs/custom_v2.rnl": {},
            "blocks/amp_v1.sp": { "definitions": ["AMP_V1"] },
            "blocks/amp_v2.sp": { "definitions": ["AMP_V2"] },
            "cells/inv.sp": { "definitions": ["INV"] },
            "cells/leaf.sp": { "definitions": ["LEAF_CELL"] }
        },
        "config": {
            "autoInclude": true,
            "includeStd": true
        }
    });
    let mf_path = write_file(&dir, "rnl-manifest.json", &serde_json::to_string_pretty(&manifest).unwrap());
    let mf = path_str(&mf_path);

    // 1. check
    let (code, stdout, stderr) = rnl(&["check", "--manifest", &mf]);
    assert_eq!(code, 0, "check failed:\nstdout: {stdout}\nstderr: {stderr}");

    // 2. view --no-svg: verify includes, section rewrite, multi-version candidates, Auto Include & leaves
    let (code, stdout, stderr) = rnl(&["view", "--manifest", &mf, "--no-svg"]);
    assert_eq!(code, 0, "view failed:\nstderr: {stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let files: Vec<&str> = doc["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(files.iter().any(|p| p.ends_with("top.sp")), "files: {files:?}");
    assert!(files.iter().any(|p| p.ends_with("bias.sp")), "baseDir include missing: {files:?}");
    assert!(files.iter().any(|p| p.ends_with("models_v2.scs")), "redirected lib missing: {files:?}");
    assert!(files.iter().any(|p| p.ends_with("inv.sp")), "auto-included INV missing: {files:?}");
    assert!(!files.iter().any(|p| p.ends_with("leaf.sp")), "LEAF_CELL must not be auto-included: {files:?}");

    let children = doc["levels"][0]["children"].as_array().unwrap();
    let amp_child = children.iter().find(|c| c["master"].as_str() == Some("AMP")).expect("expected AMP child");
    assert_eq!(amp_child["bound"]["entry"].as_str(), Some("blocks/amp_v1.sp"));
    assert_eq!(amp_child["bound"]["definition"].as_str(), Some("AMP_V1"));
    let cands = amp_child["bound_candidates"].as_array().expect("expected bound_candidates");
    assert_eq!(cands.len(), 2);
    assert_eq!(cands[0]["label"].as_str(), Some("v1"));
    assert_eq!(cands[1]["label"].as_str(), Some("v2"));

    // 3. dump, groups, explain, snapshot, problem, comments, catalog
    let (code, _, stderr) = rnl(&["dump", "--manifest", &mf]);
    assert_eq!(code, 0, "dump failed: {stderr}");

    let (code, _, stderr) = rnl(&["groups", "--manifest", &mf]);
    assert_eq!(code, 0, "groups failed: {stderr}");

    let (code, stdout, stderr) = rnl(&["explain", "--manifest", &mf, "#R1"]);
    assert_eq!(code, 0, "explain failed: {stderr}");
    assert!(stdout.contains("R1"), "explain stdout: {stdout}");

    let (code, _, stderr) = rnl(&["snapshot", "--manifest", &mf]);
    assert_eq!(code, 0, "snapshot failed: {stderr}");

    let (code, _, stderr) = rnl(&["problem", "--manifest", &mf]);
    assert_eq!(code, 0, "problem failed: {stderr}");

    let (code, _, stderr) = rnl(&["comments", "--manifest", &mf, "--json"]);
    assert_eq!(code, 0, "comments failed: {stderr}");

    let (code, stdout, stderr) = rnl(&["catalog", "--manifest", &mf]);
    assert_eq!(code, 0, "catalog failed: {stderr}");
    assert!(stdout.contains("custom-pkg"), "catalog should include manifest package: {stdout}");

    // 4. render -o DIR
    let render_out = dir.join("rendered");
    let render_dir = path_str(&render_out);
    let (code, _, stderr) = rnl(&["render", "--manifest", &mf, "-o", &render_dir]);
    assert_eq!(code, 0, "render failed: {stderr}");
    assert!(std::fs::read_dir(&render_out).unwrap().count() > 0);

    // 5. preview
    let (code, stdout, stderr) = rnl(&["preview", "--manifest", &mf, "--solver-config", "limit=\"work\",work=1000000"]);
    assert_eq!(code, 0, "preview failed: {stderr}");
    let prev: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(prev["document"]["levels"].is_array());

    // 6. --entry selection
    let (code, stdout, stderr) = rnl(&["view", "--manifest", &mf, "--entry", "adc/alt.sp", "--no-svg"]);
    assert_eq!(code, 0, "--entry view failed: {stderr}");
    let alt_doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let alt_files: Vec<&str> = alt_doc["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert_eq!(alt_files.len(), 1);
    assert!(alt_files[0].ends_with("alt.sp"));
}

#[test]
fn format3_repeatable_manifest_patch_merge() {
    let dir = scratch("f3-patch-merge");
    write_file(
        &dir,
        "top.sp",
        "* Top\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         X1 a b AMP\n\
         .end\n",
    );
    write_file(
        &dir,
        "amp_v1.sp",
        "* AMP v1\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt AMP_V1 a b\n\
         R1 a b 1k\n\
         .ends\n",
    );
    write_file(
        &dir,
        "amp_v2.sp",
        "* AMP v2\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt AMP_V2 a b\n\
         R2 a b 2k\n\
         .ends\n",
    );

    let base = serde_json::json!({
        "format": 3,
        "kind": "library",
        "entries": ["top.sp"],
        "redirects": {
            "subckt": {
                "AMP": { "to": "amp_v1.sp", "definition": "AMP_V1" }
            }
        },
        "files": {
            "top.sp": {},
            "amp_v1.sp": {},
            "amp_v2.sp": {}
        }
    });
    let patch = serde_json::json!({
        "format": 3,
        "redirects": {
            "subckt": {
                "AMP": { "to": "amp_v2.sp", "definition": "AMP_V2" }
            }
        }
    });

    let base_p = path_str(&write_file(&dir, "base.json", &base.to_string()));
    let patch_p = path_str(&write_file(&dir, "patch.json", &patch.to_string()));

    let (code, stdout, stderr) = rnl(&["view", "--manifest", &base_p, "--manifest", &patch_p, "--no-svg"]);
    assert_eq!(code, 0, "patched view failed: {stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let amp =
        doc["levels"][0]["children"].as_array().unwrap().iter().find(|c| c["master"].as_str() == Some("AMP")).unwrap();
    assert_eq!(amp["bound"]["entry"].as_str(), Some("amp_v2.sp"));
    assert_eq!(amp["bound"]["definition"].as_str(), Some("AMP_V2"));
}

#[test]
fn format2_compat_unit_entry_and_document_wide_uses() {
    let dir = scratch("f2-compat");
    write_file(
        &dir,
        "top/main.sp",
        "* F2 Top\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .include \"helper.sp\"\n\
         .end\n",
    );
    write_file(
        &dir,
        "top/helper.sp",
        "* Included helper that instantiates unit-bound SUB\n\
         X1 in out SUB\n",
    );
    write_file(
        &dir,
        "sub/cell.sp",
        "* Sub unit\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .subckt SUB_IMPL a b\n\
         R1 a b 1k\n\
         .ends\n",
    );
    let f2 = serde_json::json!({
        "format": 2,
        "entries": ["top_unit"],
        "units": {
            "top_unit": {
                "dir": "top",
                "entry": "main.sp",
                "definitions": [],
                "uses": {
                    "SUB": { "unit": "sub_unit", "definition": "SUB_IMPL" }
                }
            },
            "sub_unit": {
                "dir": "sub",
                "entry": "cell.sp",
                "definitions": ["SUB_IMPL"]
            }
        }
    });
    let f2_p = path_str(&write_file(&dir, "rnl-manifest.json", &f2.to_string()));

    // Select explicitly by Format 2 unit id.
    let (code, stdout, stderr) = rnl(&["view", "--manifest", &f2_p, "--entry", "top_unit", "--no-svg"]);
    assert_eq!(code, 0, "F2 view failed: {stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    // Document-wide `uses` must apply inside the included `helper.sp` level too.
    let helper_has_bound = doc["levels"].as_array().unwrap().iter().any(|lv| {
        lv["children"]
            .as_array()
            .is_some_and(|cs| cs.iter().any(|c| c["master"].as_str() == Some("SUB") && c["bound"].is_object()))
    });
    assert!(helper_has_bound, "expected Format 2 unit uses to bind SUB inside helper.sp: {doc}");
}

#[test]
fn cli_flag_mutual_exclusions_and_overrides() {
    let dir = scratch("cli-flags");
    write_file(
        &dir,
        "top.sp",
        "* Top\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         R1 a 0 1k\n\
         .end\n",
    );
    let mf = serde_json::json!({
        "format": 3,
        "entries": ["top.sp"],
        "files": { "top.sp": {} },
        "config": { "includeStd": true }
    });
    let mf_p = path_str(&write_file(&dir, "m.json", &mf.to_string()));

    let (code, _, stderr) = rnl(&["check", "--request", "req.json", "--manifest", &mf_p]);
    assert_eq!(code, 2, "expected exit 2 for --request + --manifest: {stderr}");

    let (code, _, stderr) = rnl(&["check", "--manifest", &mf_p, "--allow-network", "--offline"]);
    assert_eq!(code, 2, "expected exit 2 for --allow-network + --offline: {stderr}");

    let (code, _, stderr) = rnl(&["check", "top.sp", "--entry", "top.sp"]);
    assert_eq!(code, 2, "expected exit 2 for --entry without --manifest: {stderr}");

    let (code, _, stderr) = rnl(&["check", "--manifest", &mf_p, "--entry", "top.sp", "extra.sp"]);
    assert_eq!(code, 2, "expected exit 2 for --entry + positional FILE: {stderr}");

    let (code, _, stderr) = rnl(&["check", "--manifest", &mf_p, "--entry", "nonexistent.sp"]);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8043"), "expected RNL8043 for unknown --entry: {stderr}");

    // Explicit --no-std overrides manifest config.includeStd: true.
    let (code, _, stderr) = rnl(&["check", "--manifest", &mf_p, "--no-std"]);
    assert_eq!(code, 0, "--no-std override should succeed: {stderr}");
}

#[test]
fn confine_enforcement_with_manifest() {
    let dir = scratch("confine");
    let root = dir.join("confined");
    std::fs::create_dir_all(&root).unwrap();
    write_file(&dir, "outside.sp", "* Outside\n.subckt OUT a b\nR1 a b 1k\n.ends\n");
    write_file(
        &root,
        "top.sp",
        "* Top\n\
         * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
         .include \"secret.sp\"\n\
         R1 a 0 1k\n\
         .end\n",
    );
    let mf_inside = serde_json::json!({
        "format": 3,
        "entries": ["top.sp"],
        "files": {
            "top.sp": {},
            "secret.sp": { "src": "../outside.sp" }
        }
    });
    let mf_inside_p = path_str(&write_file(&root, "m.json", &mf_inside.to_string()));
    let mf_outside_p = path_str(&write_file(&dir, "outer.json", &mf_inside.to_string()));
    let root_p = path_str(&root);

    for command in ["check", "dump", "view", "preview"] {
        let (code, _, err) = rnl(&[command, "--manifest", &mf_outside_p, "--confine", &root_p]);
        assert_eq!(code, 2, "{command}: {err}");
        assert!(err.contains("outside --confine"), "{command}: {err}");
    }
    let (code, _, err) = rnl(&["solve", "--manifest", &mf_inside_p, "--confine", &root_p, "-o", &root_p]);
    assert_eq!(code, 2);
    assert!(err.contains("RNL8011"), "{err}");

    // Local src escaping --confine must not be read.
    let (code, stdout, stderr) = rnl(&["view", "--manifest", &mf_inside_p, "--confine", &root_p, "--no-svg"]);
    assert_eq!(code, 0, "view with missing confined include still renders document: {stderr}");
    let doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let files = doc["files"].as_array().unwrap();
    assert_eq!(files.len(), 1, "outside.sp must not be read under --confine: {files:?}");
}

#[test]
fn zip_archive_format1_and_format3_plus_in_place_guard() {
    let dir = scratch("zip-archives");

    let top_sp = "* Top ZIP\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nR1 a 0 1k\n.end\n";
    let unused_sp = "* Unused\nR2 x y 2k\n";

    // 1. Format 1 valid ZIP (deflated)
    let f1_manifest = serde_json::json!({
        "format": 1,
        "id": "zip-f1",
        "file": "unused.sp",
        "entry": "top.sp",
        "files": [
            { "path": "top.sp", "sha256": hex(&sha256(top_sp.as_bytes())), "size": top_sp.len() },
            { "path": "unused.sp", "sha256": hex(&sha256(unused_sp.as_bytes())), "size": unused_sp.len() }
        ]
    });
    let f1_json = f1_manifest.to_string();
    let f1_zip = dir.join("proj1.zip");
    std::fs::write(
        &f1_zip,
        build_zip(&[
            ("rnl-project.json", f1_json.as_bytes(), false),
            ("top.sp", top_sp.as_bytes(), true),
            ("unused.sp", unused_sp.as_bytes(), true),
        ]),
    )
    .unwrap();
    let f1_zip_p = path_str(&f1_zip);
    let (code, _, stderr) = rnl(&["check", "--manifest", &f1_zip_p]);
    assert_eq!(code, 0, "Format 1 ZIP check failed: {stderr}");

    // 2. Format 1 tampered ZIP (corrupted unused file must still fail upfront!)
    let f1_bad_zip = dir.join("proj1_bad.zip");
    std::fs::write(
        &f1_bad_zip,
        build_zip(&[
            ("rnl-project.json", f1_json.as_bytes(), false),
            ("top.sp", top_sp.as_bytes(), false),
            ("unused.sp", b"* TAMPERED!\n", false),
        ]),
    )
    .unwrap();
    let (_, stdout, _) = rnl(&["view", "--manifest", &f1_zip_p, "--no-svg"]);
    let view: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(view["files"][0]["path"], "top.sp");
    let f1_bad_p = path_str(&f1_bad_zip);
    let (code, _, stderr) = rnl(&["check", "--manifest", &f1_bad_p]);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8046"), "Format 1 must upfront verify unused file (RNL8046): {stderr}");

    let patch =
        path_str(&write_file(&dir, "patch.json", r#"{"format":3,"files":{"unused.sp":null},"config":{"file":null}}"#));
    let (code, _, err) = rnl(&["check", "--manifest", &f1_bad_p, "--manifest", &patch]);
    assert_ne!(code, 0);
    assert!(err.contains("RNL8046"), "{err}");

    // 3. Format 3 ZIP with member indirection + solve -o DIR + --in-place refusal
    let f3_manifest = serde_json::json!({
        "format": 3,
        "kind": "session",
        "entries": ["design/top.sp"],
        "files": {
            "design/top.sp": {
                "member": "members/top_file.sp",
                "sha256": hex(&sha256(top_sp.as_bytes())),
                "size": top_sp.len()
            }
        }
    });
    let f3_json = f3_manifest.to_string();
    let f3_zip = dir.join("proj3.zip");
    std::fs::write(
        &f3_zip,
        build_zip(&[("rnl-project.json", f3_json.as_bytes(), true), ("members/top_file.sp", top_sp.as_bytes(), true)]),
    )
    .unwrap();
    let f3_zip_p = path_str(&f3_zip);

    let (code, _, stderr) = rnl(&["check", "--manifest", &f3_zip_p]);
    assert_eq!(code, 0, "Format 3 ZIP check failed: {stderr}");

    // --in-place must be refused with RNL8047 on archive
    let (code, _, stderr) = rnl(&["solve", "--manifest", &f3_zip_p, "--in-place"]);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8047"), "expected RNL8047 on archive --in-place: {stderr}");

    // solve -o DIR must succeed
    let solve_out = dir.join("zip_solved");
    let solve_out_p = path_str(&solve_out);
    let (code, _, stderr) =
        rnl(&["solve", "--manifest", &f3_zip_p, "-o", &solve_out_p, "--solver-config", "limit=\"work\",work=1000000"]);
    assert_eq!(code, 0, "Format 3 ZIP solve -o failed: {stderr}");
    assert!(solve_out.join("design/top.sp").is_file());
}

#[test]
fn remote_http_default_off_offline_lazy_integrity_and_trust_isolation() {
    let dir = scratch("remote-http");
    let secret_dir = dir.join("local_secrets");
    let secret_file = write_file(&secret_dir, "secret.sp", "* SECRET\n.subckt SEC a b\nR1 a b 1k\n.ends\n");
    let abs_secret = path_str(&std::path::absolute(&secret_file).unwrap());
    let secret_dir_p = path_str(&secret_dir);

    let top_sp = "* Remote Top\n\
                  * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
                  .include \"sub.sp\"\n\
                  R1 a 0 1k\n\
                  .end\n";
    let sub_sp = "* Remote Sub\n.subckt SUB a b\nRS a b 1k\n.ends\n";
    let unused_sp = "* Never downloaded!\nR9 a b 1k\n";
    let bad_sp = "* Bad hash\nR1 a 0 1k\n.end\n";
    let evil_sp = format!(
        "* Remote trying to probe local disk & CLI --path\n\
         * @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n\
         .include \"{abs_secret}\"\n\
         .include \"secret.sp\"\n\
         R1 a 0 1k\n\
         .end\n"
    );

    let remote_manifest = serde_json::json!({
        "format": 3,
        "kind": "library",
        "entries": ["top.sp"],
        "files": {
            "top.sp": {
                "sha256": hex(&sha256(top_sp.as_bytes())),
                "size": top_sp.len()
            },
            "sub.sp": {
                "sha256": hex(&sha256(sub_sp.as_bytes())),
                "size": sub_sp.len()
            },
            "unused.sp": {
                "sha256": hex(&sha256(unused_sp.as_bytes())),
                "size": unused_sp.len()
            },
            "bad.sp": {
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
            },
            "evil.sp": {}
        }
    });

    let mut routes = HashMap::new();
    routes.insert("/manifest.json".to_string(), remote_manifest.to_string().into_bytes());
    routes.insert("/top.sp".to_string(), top_sp.as_bytes().to_vec());
    routes.insert("/sub.sp".to_string(), sub_sp.as_bytes().to_vec());
    routes.insert("/unused.sp".to_string(), unused_sp.as_bytes().to_vec());
    routes.insert("/bad.sp".to_string(), bad_sp.as_bytes().to_vec());
    routes.insert("/evil.sp".to_string(), evil_sp.into_bytes());

    let (base_url, hits, stop) = start_http_server(routes);
    let mf_url = format!("{base_url}/manifest.json");
    let env = [("RNL_ALLOW_LOOPBACK_HTTP", "1")];

    // a. Default-off (without --allow-network): fails with RNL8044, zero HTTP hits
    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mf_url], &env);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8044"), "expected RNL8044 network-denied: {stderr}");
    assert!(hits.lock().unwrap().is_empty(), "default-off must make 0 HTTP requests");

    // b. --offline: fails with RNL8045, zero HTTP hits
    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mf_url, "--offline"], &env);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8045"), "expected RNL8045 offline: {stderr}");
    assert!(hits.lock().unwrap().is_empty(), "--offline must make 0 HTTP requests");

    // c. Local manifest containing an UNUSED remote URL succeeds offline, and fails with RNL8044 only when included
    write_file(&dir, "local_only.sp", "* Local only\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nR1 a 0 1k\n.end\n");
    write_file(
        &dir,
        "uses_remote.sp",
        "* Uses remote\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n.include \"remote_sub.sp\"\nR1 a 0 1k\n.end\n",
    );
    let mixed_local = serde_json::json!({
        "format": 3,
        "entries": ["local_only.sp", "uses_remote.sp"],
        "files": {
            "local_only.sp": {},
            "uses_remote.sp": {},
            "remote_sub.sp": { "src": format!("{base_url}/sub.sp") }
        }
    });
    let mixed_p = path_str(&write_file(&dir, "mixed.json", &mixed_local.to_string()));
    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mixed_p], &env);
    assert_eq!(code, 0, "unused remote URL in local manifest must succeed offline: {stderr}");
    assert!(hits.lock().unwrap().is_empty());

    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mixed_p, "--entry", "uses_remote.sp"], &env);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8044"), "including remote URL without --allow-network must fail RNL8044: {stderr}");

    // d. --allow-network: lazy fetch downloads top.sp + sub.sp ONLY (unused.sp = 0 hits!)
    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mf_url, "--allow-network"], &env);
    assert_eq!(code, 0, "remote check with --allow-network failed: {stderr}");
    {
        let h = hits.lock().unwrap();
        assert_eq!(h.get("/unused.sp").copied().unwrap_or(0), 0, "unused.sp must not be eagerly downloaded");
        assert_eq!(h.get("/bad.sp").copied().unwrap_or(0), 0, "bad.sp must not be eagerly downloaded");
        assert!(h.get("/top.sp").copied().unwrap_or(0) >= 1);
        assert!(h.get("/sub.sp").copied().unwrap_or(0) >= 1);
    }

    // e. Integrity mismatch -> RNL8046
    let (code, _, stderr) = rnl_env(&["check", "--manifest", &mf_url, "--entry", "bad.sp", "--allow-network"], &env);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8046"), "expected RNL8046 integrity-mismatch: {stderr}");

    // f. TrustOrigin::Remote isolation: evil.sp cannot read local disk or CLI --path!
    let (code, stdout, stderr) = rnl_env(
        &["view", "--manifest", &mf_url, "--entry", "evil.sp", "--allow-network", "--path", &secret_dir_p, "--no-svg"],
        &env,
    );
    assert_eq!(code, 0, "view renders error diagnostics cleanly: {stderr}");
    let evil_doc: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(
        evil_doc["files"].as_array().unwrap().len(),
        1,
        "remote manifest must never read local disk or CLI --path files: {}",
        evil_doc["files"]
    );

    // g. solve --in-place refused on remote manifest (RNL8047)
    let (code, _, stderr) = rnl_env(&["solve", "--manifest", &mf_url, "--allow-network", "--in-place"], &env);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8047"), "expected RNL8047 for remote --in-place: {stderr}");

    // h. solve -o DIR succeeds on remote manifest
    let out_remote = dir.join("remote_solved");
    let out_remote_p = path_str(&out_remote);
    let (code, _, stderr) = rnl_env(
        &[
            "solve",
            "--manifest",
            &mf_url,
            "--allow-network",
            "-o",
            &out_remote_p,
            "--solver-config",
            "limit=\"work\",work=1000000",
        ],
        &env,
    );
    assert_eq!(code, 0, "remote solve -o DIR failed: {stderr}");
    assert!(out_remote.join("top.sp").is_file());
    assert!(out_remote.join("sub.sp").is_file());

    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn solve_in_place_local_unique_vs_shared_physical() {
    let dir = scratch("in-place-local");

    // 1. Unique local file: --in-place succeeds and updates file on disk.
    let top_sp = "* Unique local\n\
                  * @RNL(type=\"header\") { @VERSION(\"0.4\") }\n\
                  R1 a 0 1k\n\
                  R2 a 0 2k\n\
                  .end\n";
    let top_path = write_file(&dir, "unique/top.sp", top_sp);
    let mf_unique = serde_json::json!({
        "format": 3,
        "entries": ["unique/top.sp"],
        "files": { "unique/top.sp": {} }
    });
    let mf_unique_p = path_str(&write_file(&dir, "unique.json", &mf_unique.to_string()));
    let (code, _, stderr) =
        rnl(&["solve", "--manifest", &mf_unique_p, "--in-place", "--solver-config", "limit=\"work\",work=1000000"]);
    assert_eq!(code, 0, "unique local --in-place failed: {stderr}");
    let updated = std::fs::read_to_string(&top_path).unwrap();
    assert!(updated.contains("@PLACE("), "expected solver records written in-place:\n{updated}");

    // 2. Shared physical file (two logical paths point to the same local file): --in-place refused with RNL8047!
    let shared_path = write_file(&dir, "shared/only.sp", top_sp);
    let mf_shared = serde_json::json!({
        "format": 3,
        "entries": ["alias_a.sp"],
        "files": {
            "alias_a.sp": { "src": "shared/only.sp" },
            "alias_b.sp": { "src": "shared/only.sp" }
        }
    });
    let mf_shared_p = path_str(&write_file(&dir, "shared.json", &mf_shared.to_string()));
    let (code, _, stderr) =
        rnl(&["solve", "--manifest", &mf_shared_p, "--in-place", "--solver-config", "limit=\"work\",work=1000000"]);
    assert_ne!(code, 0);
    assert!(stderr.contains("RNL8047"), "shared physical file must refuse --in-place (RNL8047): {stderr}");
    assert_eq!(std::fs::read_to_string(&shared_path).unwrap(), top_sp, "original file must remain untouched");
}

fn manifest_file(dir: &Path, name: &str, value: serde_json::Value) -> String {
    path_str(&write_file(dir, name, &value.to_string()))
}

fn document(mf: &str, options: &[&str]) -> serde_json::Value {
    let mut args = vec!["view", "--no-svg", "--manifest", mf];
    args.extend_from_slice(options);
    let (code, out, err) = rnl(&args);
    assert_eq!(code, 0, "{err}");
    serde_json::from_str(&out).unwrap()
}

#[test]
fn unused_scoped_and_shadowed_bindings_never_fetch_even_during_preflight() {
    let dir = scratch("unused-bindings");
    let (base, hits, stop) = start_http_server(HashMap::new());
    let mf = manifest_file(
        &dir,
        "芯片设计.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"leaves":["OTHER"],"config":{"autoInclude":true},
            "files":{
                "top.sp":{"text":"* top\nX1 a b CELL\nX2 a b OTHER\n.end\n","redirects":{"subckt":{"CELL":{"to":"good.sp"}}}},
                "good.sp":{"text":"* header\n.subckt CELL a b\nR1 a b 1k\n.ends\n"},
                "not-read.sp":{"text":"* other\n","redirects":{"subckt":{"CELL":{"to":"unused-file.sp"}}}},
                "unused-file.sp":{"src":format!("{base}/file")},
                "unused.sp":{"src":format!("{base}/unused")},
                "shadow.sp":{"src":format!("{base}/shadow")},
                "catalog.sp":{"definitions":["CELL","OTHER"],"src":format!("{base}/catalog")}
            },
            "redirects":{"subckt":{"NEVER":{"to":"unused.sp"},"CELL":{"to":"shadow.sp"}}}
        }),
    );
    for cmd in ["check", "dump", "view", "preview"] {
        let mut args = vec![cmd, "--manifest", &mf, "--allow-network", "--format", "top.sp=spice"];
        if cmd != "check" {
            args.extend(["--file", "top.sp"]);
        }
        let (code, out, err) = rnl_env(&args, &[("RNL_ALLOW_LOOPBACK_HTTP", "1")]);
        assert_eq!(code, 0, "{cmd}: {err} {out}");
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(hits.lock().unwrap().is_empty());
}

#[test]
fn manifest_entry_format_yields_to_explicit_dialect_and_then_per_file_format() {
    let dir = scratch("dialect");
    let mf = manifest_file(
        &dir,
        "回路図.json",
        serde_json::json!({
            "format":3,"entries":["top.scs"],"files":{"top.scs":{"format":"spectre","text":"* input\nR1 a 0 1k\n.end\n"}}
        }),
    );
    for (args, expected) in [
        (&[][..], "spectre"),
        (&["--dialect", "spice"][..], "spice"),
        (&["--format", "top.scs=spectre", "--dialect", "spice"][..], "spectre"),
    ] {
        assert_eq!(document(&mf, args)["files"][0]["format"], expected);
    }
    for cmd in ["check", "view", "render", "problem", "solve", "preview"] {
        let mut args = vec![cmd, "--manifest", &mf, "--dialect", "spice"];
        let output = path_str(&dir.join(cmd));
        if matches!(cmd, "render" | "solve") {
            args.extend(["-o", &output]);
        }
        let (code, out, err) = rnl(&args);
        assert_eq!(code, 0, "{cmd}: {err} {out}");
        match cmd {
            "preview" => assert_eq!(
                serde_json::from_str::<serde_json::Value>(&out).unwrap()["document"]["files"][0]["format"],
                "spice"
            ),
            "solve" => assert!(std::fs::read_to_string(dir.join(cmd).join("top.scs")).unwrap().contains("* @RNL")),
            _ => {}
        }
    }
}

#[test]
fn path_order_for_include_package_and_auto_include() {
    let dir = scratch("path-order");
    let pkg = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"pdk\", version=\"1.0\") }\n";
    let mf = manifest_file(
        &dir,
        "paths.json",
        serde_json::json!({
          "format":3,"entries":["top.sp"],"paths":[{"path":"scope"}],"pool":["shared/v.sp","shared/pdk.rnl"],
          "config":{"autoInclude":true},"files":{
             "top.sp":{"text":"* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\") }\n.include v.sp\nX1 a b CELL\nX2 b c CAT\nX3 c d GLOBAL\n.end\n","paths":[{"path":"file"}]},
             "shared/v.sp":{"text":"R1 a b 1k\n"},"shared/pdk.rnl":{"text":format!("{pkg}@RNL {{ $style = @DEFINE-STYLE(linecolor=\"#0000ff\") {{}} }}\n")},
             "scope/v.sp":{"text":".include missing.sp\n"},"scope/pdk.rnl":{"text":pkg,"format":"rnl"},
             "scope/amb.sp":{"text":".subckt CELL a b\n.ends\n"},
             "file/cell.sp":{"text":".subckt CELL a b\n.ends\n"},
             "defs/nested.sp":{"text":".subckt CAT a b\n.ends\n","definitions":["CAT"]}
          }
        }),
    );
    write_file(&dir, "global/third.sp", ".subckt GLOBAL a b\n.ends\n");
    let doc = document(&mf, &["--path", &path_str(&dir.join("global"))]);
    let names: Vec<_> = doc["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    for suffix in ["shared/v.sp", "file/cell.sp", "defs/nested.sp", "third.sp"] {
        assert!(names.iter().any(|p| p.ends_with(suffix)), "{suffix} missing from {names:?}");
    }
    assert!(!names.iter().any(|p| p.starts_with("scope/")));
    // The scope copy with the same name and version is an alias package.
    // Only the pool copy can satisfy USE-PACKAGE.
    let (code, out, err) = rnl(&["check", "--manifest", &mf, "--path", &path_str(&dir.join("global"))]);
    assert_eq!(code, 0, "{err} {out}");
    let (code, out, err) =
        rnl(&["check", "--manifest", &mf, "--format", "scope/pdk.rnl=rnl", "--path", &path_str(&dir.join("global"))]);
    assert_ne!(code, 0);
    assert!(out.contains("RNL2304"), "{out} {err}");
}

#[test]
fn relative_directories_follow_the_declaring_manifest_and_base_dir_patch() {
    let dir = scratch("roots");
    let base = manifest_file(
        &dir,
        "a/base.json",
        serde_json::json!({
            "format":3,"entries":["adc/top.sp"],"files":{"adc/top.sp":{"baseDir":"common"}}
        }),
    );
    write_file(&dir, "a/adc/top.sp", "* input\n.include parts/cell.sp\n.end\n");
    write_file(&dir, "a/common/parts/cell.sp", ".include missing.sp\n");
    write_file(&dir, "b/common/parts/cell.sp", ".include next/child.inc\n");
    write_file(&dir, "b/common/parts/next/child.inc", "RB a b 1k\n");
    let patch = manifest_file(
        &dir,
        "b/patch.json",
        serde_json::json!({
            "format":3,"files":{"adc/top.sp":{"baseDir":"common"}}
        }),
    );
    let doc = document(&base, &["--manifest", &patch]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().filter_map(|f| f["path"].as_str()).collect();
    assert!(paths.iter().any(|p| p.ends_with("next/child.inc")), "{paths:?}");
}

#[test]
fn same_member_name_in_two_archives_retains_archive_identity() {
    let dir = scratch("zip-identity");
    let mut args = Vec::new();
    for (name, json, text) in [
        (
            "first",
            serde_json::json!({"format":3,"entries":["top.sp"],"files":{"top.sp":{"member":"entry.sp"}}}),
            "* top\n.include sub.sp\n.end\n",
        ),
        (
            "second",
            serde_json::json!({"format":3,"files":{"sub.sp":{"member":"entry.sp"}}}),
            ".subckt CHILD a b\n.ends\n",
        ),
    ] {
        let path = dir.join(format!("{name}.zip"));
        std::fs::write(
            &path,
            build_zip(&[("rnl-project.json", json.to_string().as_bytes(), true), ("entry.sp", text.as_bytes(), false)]),
        )
        .unwrap();
        args.push(path_str(&path));
    }
    let doc = document(&args[0], &["--manifest", &args[1]]);
    assert!(doc["levels"].as_array().unwrap().iter().any(|l| l["title"] == "CHILD"), "{}", doc["diagnostics"]);
}

#[test]
fn solve_plans_unmodified_dependencies_and_physical_sidecars_before_writing() {
    let dir = scratch("planned");
    let mf = manifest_file(
        &dir,
        "files.json",
        serde_json::json!({
            "format":3,"entries":["nested/top.sp"],"files":{
                "nested/top.sp":{"src":"disk/top.sp"},"nested/part.sp":{"src":"disk/part.sp"}
            }
        }),
    );
    write_file(&dir, "disk/top.sp", "* root\n.include part.sp\nR1 a 0 1k\n.end\n");
    let part = write_file(&dir, "disk/part.sp", "* unchanged\n");
    write_file(&dir, "disk/top.sp.comment.rnl", "* sidecar\n");
    let out = dir.join("out");
    std::fs::create_dir_all(out.join("nested")).unwrap();
    let conflict = out.join("nested/part.sp");
    std::fs::hard_link(&part, &conflict).unwrap();
    let target = path_str(&out);
    let args = ["solve", "--manifest", &mf, "--with-comments", "-o", &target];
    let (code, _, err) = rnl(&args);
    assert_ne!(code, 0, "{err}");
    assert!(err.contains("destination"), "{err}");
    assert!(!out.join("nested/top.sp").exists());
    assert_eq!(std::fs::read_to_string(&part).unwrap(), "* unchanged\n");
    std::fs::remove_file(&conflict).unwrap();
    let (code, _, err) = rnl(&args);
    assert_eq!(code, 0, "{err}");
    assert_eq!(std::fs::read_to_string(out.join("nested/top.sp.comment.rnl")).unwrap(), "* sidecar\n");
    assert_eq!(std::fs::read_to_string(conflict).unwrap(), "* unchanged\n");
}

#[test]
fn preflight_errors_end_json_progress() {
    for cmd in ["preview", "solve"] {
        let mut args = vec![cmd, "--manifest", "https://example.org/project.json", "--offline", "--progress=json"];
        if cmd == "solve" {
            args.extend(["-o", "out"]);
        }
        let (code, _, err) = rnl(&args);
        assert_eq!(code, 2, "{err}");
        let events: Vec<_> = err.lines().filter_map(|s| serde_json::from_str::<serde_json::Value>(s).ok()).collect();
        assert_eq!(events.len(), 2, "{err}");
        assert!(events[0].to_string().contains("error") && events[1].to_string().contains("done"), "{err}");
    }
}

#[test]
fn zip_structure_and_payload_limits_are_independent() {
    let dir = scratch("zip-limits");
    let archive = dir.join("inputs.zip");
    let mf = path_str(&archive);
    let json = br#"{"format":3,"entries":["top.sp"],"files":{"top.sp":{}}}"#;
    let files =
        [("rnl-project.json", json.as_slice(), false), ("top.sp", b"* ok\nR1 a b 1k\n.end\n".as_slice(), false)];
    let run = |bytes: Vec<u8>, expected: &str| {
        std::fs::write(&archive, bytes).unwrap();
        let (code, out, err) = rnl(&["check", "--manifest", &mf]);
        assert_eq!(code == 0, expected.is_empty(), "{expected}: {out} {err}");
        assert!(err.contains(expected), "{err} (expected {expected})");
    };
    let basic = build_zip(&files);
    let cd = basic.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    let end = basic.len() - 22;
    let mut zip = basic.clone();
    zip[end + 10..end + 12].fill(255);
    run(zip, "ZIP64");
    let mut zip = basic.clone();
    zip[cd + 16] ^= 1;
    run(zip, "CRC-32");
    let mut zip = basic.clone();
    zip[cd + 46] = 255;
    run(zip, "UTF-8");
    run(basic[..basic.len() - 1].to_vec(), "Central Directory");
    run(build_zip(&[files[0], files[1], files[1]]), "duplicate");
    let mut zip = basic.clone();
    zip[cd + 24..cd + 28].copy_from_slice(&(256u32 * 1024 * 1024 + 1).to_le_bytes());
    run(zip, "exceeding");
    let mut zip = basic.clone();
    let last = cd + 46 + files[0].0.len();
    let off = u32::from_le_bytes(zip[last + 42..last + 46].try_into().unwrap()) as usize;
    zip[off + 6] |= 8;
    zip[last + 8] |= 8;
    let mut descriptor = b"PK\x07\x08".to_vec();
    descriptor.extend_from_slice(&zip[off + 14..off + 26]);
    zip[off + 14..off + 26].fill(0);
    zip[end + 16..end + 20].copy_from_slice(&((cd + 16) as u32).to_le_bytes());
    zip.splice(cd..cd, descriptor);
    run(zip, "");
    let names: Vec<_> = (0..5000).map(|i| format!("dir/{i}.sp")).collect();
    let mut entries = files.to_vec();
    entries.push(("dir/", b"", false));
    entries.extend(names.iter().map(|n| (n.as_str(), b"".as_slice(), false)));
    run(build_zip(&entries), "5000");
    entries.pop();
    run(build_zip(&entries), "");
    let mut zip = build_zip(&entries[..8]);
    let mut cursor = zip.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
    for (name, _, _) in &entries[..3] {
        cursor += 46 + name.len();
    }
    for (name, _, _) in &entries[3..7] {
        zip[cursor + 24..cursor + 28].copy_from_slice(&(256u32 << 20).to_le_bytes());
        cursor += 46 + name.len();
    }
    run(zip, "total uncompressed");
}

#[test]
fn remote_files_cannot_inherit_a_local_manifest_pool_binding_or_search_path() {
    let dir = scratch("mixed-trust");
    let local = manifest_file(
        &dir,
        "base.json",
        serde_json::json!({
            "format":3,"entries":["secret.sp"],"files":{"secret.sp":{},"local/secret.sp":{},"pdk.rnl":{"format":"rnl"}},
            "pool":["local/secret.sp","pdk.rnl"],"paths":[{"path":"local"}],
            "redirects":{"subckt":{"LOCAL":{"to":"secret.sp"}}}
        }),
    );
    for file in ["secret.sp", "local/secret.sp", "local/other.sp"] {
        write_file(&dir, file, "* local\n.subckt LOCAL a b\nR_PRIVATE a b 1k\n.ends\n");
    }
    write_file(
        &dir,
        "pdk.rnl",
        "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"pdk\", version=\"1.0\") }\n",
    );
    let patch = serde_json::json!({"format":3,"files":{"remote.sp":{}},"config":{"autoInclude":true}});
    let (url,_,stop)=start_http_server(HashMap::from([
        ("/patch.json".into(),patch.to_string().into_bytes()),
        ("/remote.sp".into(),b"* remote\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"pdk\") }\n.include secret.sp\n.include other.sp\nX1 a b LOCAL\n.end\n".to_vec()),
    ]));
    let (code, out, err) = rnl_env(
        &[
            "view",
            "--no-svg",
            "--manifest",
            &local,
            "--manifest",
            &format!("{url}/patch.json"),
            "--entry",
            "remote.sp",
            "--allow-network",
            "--path",
            &path_str(&dir.join("local")),
            "--confine",
            &path_str(&dir),
        ],
        &[("RNL_ALLOW_LOOPBACK_HTTP", "1")],
    );
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(code, 0, "{err}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["files"].as_array().unwrap().len(), 1);
    assert!(!out.contains("R_PRIVATE"));
    assert!(out.contains("permission boundary"), "{}", doc["diagnostics"]);
    assert!(!out.contains("use-package-alias-package"));
}

#[test]
fn external_format_one_ignores_auto_include_while_project_archives_apply_it() {
    let dir = scratch("format1-auto");
    let top = b"* top\nX1 a b CELL\n.end\n";
    let child = b"* child\n.subckt CELL a b\nR1 a b 1k\n.ends\n";
    let (base, _, stop) =
        start_http_server(HashMap::from([("/top.sp".into(), top.to_vec()), ("/cell.sp".into(), child.to_vec())]));
    let mf = serde_json::json!({
        "format":1,"entry":"top.sp","base":format!("{base}/"),"settings":{"autoInclude":true},"pool":["cell.sp"],
        "files":[{"path":"top.sp","size":top.len(),"sha256":hex(&sha256(top))},
                 {"path":"cell.sp","size":child.len(),"sha256":hex(&sha256(child))}]
    });
    let ext = manifest_file(&dir, "external.json", mf.clone());
    let (code, out, err) =
        rnl_env(&["view", "--manifest", &ext, "--allow-network", "--no-svg"], &[("RNL_ALLOW_LOOPBACK_HTTP", "1")]);
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(code, 0, "{err}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["files"].as_array().unwrap().len(), 1);
    let mut project = mf;
    project.as_object_mut().unwrap().remove("base");
    let file = dir.join("project.zip");
    std::fs::write(
        &file,
        build_zip(&[
            ("rnl-project.json", project.to_string().as_bytes(), false),
            ("top.sp", top, false),
            ("cell.sp", child, true),
        ]),
    )
    .unwrap();
    let doc = document(&path_str(&file), &[]);
    assert_eq!(doc["files"].as_array().unwrap().len(), 2, "{}", doc["diagnostics"]);
}

#[test]
fn in_place_rejects_distinct_names_of_one_file() {
    let dir = scratch("hard-links");
    let bytes = "* root\nR1 a 0 1k\n.end\n";
    let a = write_file(&dir, "main.sp", bytes);
    let b = dir.join("also.sp");
    std::fs::hard_link(&a, &b).unwrap();
    let mf = manifest_file(
        &dir,
        "two.json",
        serde_json::json!({
            "format":3,"entries":["main.sp"],"files":{"main.sp":{},"also.sp":{}}
        }),
    );
    let (code, _, err) = rnl(&["solve", "--manifest", &mf, "--in-place"]);
    assert_eq!(code, 2);
    assert!(err.contains("RNL8047"), "{err}");
    for path in [a, b] {
        assert_eq!(std::fs::read_to_string(path).unwrap(), bytes);
    }
}

#[test]
fn nested_unit_retains_an_unlisted_sibling_in_a_solve_copy() {
    let dir = scratch("unit-copy");
    let mf = manifest_file(
        &dir,
        "units.json",
        serde_json::json!({
            "format":2,"entries":["main"],"units":{
                "main":{"dir":"bench","entry":"core/top.sp","definitions":[]},
                "other":{"dir":"cells","entry":"cell.sp","definitions":["CELL"]}
            }
        }),
    );
    let patch = manifest_file(&dir, "patch.json", serde_json::json!({"format":3,"files":{"cells/cell.sp":null}}));
    let (code, _, err) = rnl(&["view", "--manifest", &mf, "--manifest", &patch, "--entry", "other"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("RNL8043") && err.contains("cells/cell.sp"), "{err}");
    write_file(&dir, "bench/core/top.sp", "* root\n.include part.inc\nR1 a 0 1k\n.end\n");
    write_file(&dir, "bench/core/part.inc", ".include nested/sub.inc\n");
    write_file(&dir, "bench/core/nested/sub.inc", "* child\n");
    let out = dir.join("out");
    let (code, log, err) = rnl(&["solve", "--manifest", &mf, "-o", &path_str(&out)]);
    assert_eq!(code, 0, "{log} {err}");
    for name in ["part.inc", "nested/sub.inc"] {
        assert!(out.join("bench/core").join(name).is_file(), "{log} {err}");
    }
    let (code, log, err) = rnl(&["check", &path_str(&out.join("bench/core/top.sp"))]);
    assert_eq!(code, 0, "{log} {err}");
}

#[test]
fn catalog_accepts_a_pool_and_search_paths_without_an_entry() {
    let dir = scratch("catalog-no-entry");
    for name in ["pool-pkg", "scope-pkg"] {
        let text = format!(
            "@RNL(type=\"header\") {{ @VERSION(\"0.4\"); @PACKAGE(name=\"{name}\", version=\"1.0\") }}\n\
             @RNL {{ $item = @DEFINE-STYLE(linecolor=\"#0000ff\") {{}} }}\n"
        );
        write_file(&dir, &format!("{name}/{name}.rnl"), &text);
    }
    let mf = manifest_file(
        &dir,
        "pkgs.json",
        serde_json::json!({
            "format":3,"files":{"pool-pkg/pool-pkg.rnl":{},"scope-pkg/scope-pkg.rnl":{}},
            "pool":["pool-pkg/pool-pkg.rnl"],"paths":[{"path":"scope-pkg","for":["package"]}]
        }),
    );
    let (code, out, err) = rnl(&["catalog", "--manifest", &mf]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pool-pkg") && out.contains("scope-pkg"));
    for cmd in ["view", "check"] {
        let (code, _, err) = rnl(&[cmd, "--manifest", &mf]);
        assert_eq!(code, 2);
        assert!(err.contains("RNL8043"), "{err}");
    }
}

#[test]
fn explicit_mappings_win_across_roots_and_readded_files_get_new_parents() {
    let dir = scratch("remap");
    let base = manifest_file(
        &dir,
        "a/base.json",
        serde_json::json!({
            "format":3,"entries":["adc/main.sp"],"files":{"adc/main.sp":{},"adc/part.inc":{"baseDir":"old"}}
        }),
    );
    write_file(&dir, "a/adc/main.sp", "* top\n.include part.inc\n.end\n");
    write_file(&dir, "a/adc/part.inc", ".include wrong.inc\n");
    write_file(&dir, "b/adc/part.inc", ".include child.inc\n");
    write_file(&dir, "b/adc/child.inc", ".subckt NEW_CELL p n\n.ends\n");
    let replace = manifest_file(
        &dir,
        "b/replace.json",
        serde_json::json!({"format":3,"files":{"adc/part.inc":{"src":"adc/part.inc"}}}),
    );
    let delete = manifest_file(&dir, "a/delete.json", serde_json::json!({"format":3,"files":{"adc/part.inc":null}}));
    let add = manifest_file(&dir, "b/add.json", serde_json::json!({"format":3,"files":{"adc/part.inc":{}}}));
    for args in [vec!["--manifest", replace.as_str()], vec!["--manifest", &delete, "--manifest", &add]] {
        let doc = document(&base, &args);
        assert!(doc["levels"].as_array().unwrap().iter().any(|l| l["title"] == "NEW_CELL"), "{}", doc["diagnostics"]);
    }
}

#[test]
fn stale_file_catalog_falls_back_to_the_scope() {
    let dir = scratch("stale");
    let mf = manifest_file(
        &dir,
        "library.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/real.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n Cell\n.end\n","paths":[{"path":"first"}]},
                "first/stale.sp":{"text":".subckt STRAY a b\n.ends\n","definitions":["CELL"]},
                "pool/real.sp":{"text":".subckt CELL a b\nR1 a b 1k\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "pool/real.sp"], "{}", doc["diagnostics"]);
    let diag = doc["diagnostics"].to_string();
    assert!(diag.contains("pool/real.sp") && !diag.contains("first/stale.sp"), "{diag}");
}

#[test]
fn external_project_cross_search_survives_a_config_patch() {
    let dir = scratch("cross-search");
    let top = b"* top\n.include nested.inc\n.end\n";
    let dep = b".subckt IN_POOL p n\n.ends\n";
    let (url, _, stop) = start_http_server(HashMap::from([
        ("/top.sp".into(), top.to_vec()),
        ("/cells/nested.inc".into(), dep.to_vec()),
    ]));
    let base = manifest_file(
        &dir,
        "base.json",
        serde_json::json!({"format":1,"base":format!("{url}/"),"entry":"top.sp",
        "files":[{"path":"top.sp","sha256":hex(&sha256(top)),"size":top.len()},
                 {"path":"cells/nested.inc","sha256":hex(&sha256(dep)),"size":dep.len()}]}),
    );
    let patch =
        manifest_file(&dir, "display.json", serde_json::json!({"format":3,"config":{"file":"cells/nested.inc"}}));
    let mut args = vec!["view", "--manifest", &base, "--no-svg", "--allow-network"];
    for _ in 0..2 {
        let (code, out, err) = rnl_env(&args, &[("RNL_ALLOW_LOOPBACK_HTTP", "1")]);
        assert_eq!(code, 0, "{err}");
        let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(doc["files"][1]["path"], "cells/nested.inc", "{}", doc["diagnostics"]);
        args.extend(["--manifest", &patch]);
    }
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
}

#[test]
fn renamed_comment_owner_is_rejected_before_writing() {
    let dir = scratch("sidecar-rename");
    let mf = manifest_file(
        &dir,
        "owner.json",
        serde_json::json!({
            "format":3,"entries":["logical.sp"],"files":{"logical.sp":{"src":"physical.sp"}}
        }),
    );
    write_file(&dir, "physical.sp", "* root\nR1 a 0 1k\n.end\n");
    write_file(
        &dir,
        "physical.sp.comment.rnl",
        "* comments\n.include physical.sp\n* @RNL(type=\"comment\", text=\"keep\") {}\n",
    );
    let out = dir.join("out");
    let (code, _, err) = rnl(&["solve", "--manifest", &mf, "--with-comments", "-o", &path_str(&out)]);
    assert_eq!(code, 2);
    assert!(err.contains("--with-comments") && err.contains("physical.sp") && err.contains("logical.sp"), "{err}");
    assert!(!out.exists());
}

#[test]
fn in_place_protects_a_link_outside_the_manifest() {
    let dir = scratch("external-link");
    let original = b"* circuit\nR1 a b 10k\n.end\n";
    let main = dir.join("main.sp");
    let backup = dir.join("backup.sp");
    std::fs::write(&main, original).unwrap();
    std::fs::hard_link(&main, &backup).unwrap();
    let mf = manifest_file(
        &dir,
        "input.json",
        serde_json::json!({
            "format":3,"entries":["main.sp"],"files":{"main.sp":{}}
        }),
    );
    let (code, _, err) = rnl(&["solve", "--manifest", &mf, "--in-place"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("RNL8047") && err.contains("hard links"), "{err}");
    for p in [main, backup] {
        assert_eq!(std::fs::read(p).unwrap(), original);
    }
}

#[test]
fn stale_catalog_retries_only_the_missing_name() {
    let dir = scratch("partial-catalog");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n A\nX2 p n b\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt A p n\n.ends\n","definitions":["A","B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "first/a.sp", "pool/b.sp"], "{}", doc["diagnostics"]);
    let diag = doc["diagnostics"].to_string();
    assert!(diag.contains("first/a.sp") && diag.contains("pool/b.sp"), "{diag}");
    assert!(!diag.contains("unresolved") && !diag.contains("path-conflict"), "{diag}");
}

fn catalog_reservation(name: &str, a: &str, request_b: bool) -> serde_json::Value {
    let dir = scratch(name);
    let mut manifest = serde_json::json!({
        "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["C.sp"],
        "files":{"top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n"},
            "A.sp":{"text":a,"definitions":["A","B"]},
            "C.sp":{"text":".subckt C p n\n.ends\n.subckt B p n\n.ends\n"}}
    });
    if request_b {
        manifest["files"]["top.sp"]["text"] = "* top\nX1 p n A\nX2 p n B\nX3 p n C\n.end\n".into();
        manifest["files"]["C.sp"] = serde_json::json!({"text":".subckt C p n\n.ends\n","definitions":["C","B"]});
        manifest["files"]["pool/b.sp"] = serde_json::json!({"text":".subckt B p n\n.ends\n"});
        manifest["pool"] = serde_json::json!(["pool/b.sp"]);
    }
    document(&manifest_file(&dir, "manifest.json", manifest), &[])
}

fn assert_reservation_cleared(doc: &serde_json::Value, expected: &[&str]) {
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, expected, "{}", doc["diagnostics"]);
    for d in doc["diagnostics"].as_array().unwrap() {
        assert_ne!(d["severity"], "error", "{d}");
        assert!(!matches!(d["code"].as_str(), Some("RNL8701" | "RNL8702" | "RNL9400")), "{d}");
    }
}

#[test]
fn a_false_catalog_reservation_releases_an_indexed_file() {
    let doc = catalog_reservation("indexed", ".subckt A p n\n.ends\n", false);
    assert_reservation_cleared(&doc, &["top.sp", "A.sp", "C.sp"]);
}

#[test]
fn clearing_a_catalog_reservation_can_resolve_an_ambiguity_on_the_next_read() {
    let doc = catalog_reservation("cascade", ".subckt A p n\n.ends\n", true);
    assert_reservation_cleared(&doc, &["top.sp", "A.sp", "C.sp", "pool/b.sp"]);
}

#[test]
fn a_confirmed_catalog_reservation_still_blocks_a_duplicate_definition() {
    let doc = catalog_reservation("confirmed", ".subckt A p n\n.ends\n.subckt B p n\n.ends\n", false);
    let conflicts: Vec<_> = doc["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "RNL8702").collect();
    assert_eq!(conflicts.len(), 1, "{}", doc["diagnostics"]);
    let message = conflicts[0]["message"].as_str().unwrap();
    assert!(message.contains("C.sp") && message.contains("definition of B"), "{message}");
    assert!(!doc["files"].as_array().unwrap().iter().any(|f| f["path"] == "C.sp"));
}

#[test]
fn a_disproved_reservation_stays_rejected_after_the_file_leaves_the_reading() {
    let dir = scratch("removed-reservation");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n"},
                "A.sp":{"text":".subckt other p n\n.ends\n","definitions":["A","B"]},
                "C.sp":{"text":".subckt C p n\nX3 p n B\n.ends\n","definitions":["C","B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "C.sp", "pool/b.sp"], "{}", doc["diagnostics"]);
    let diag = doc["diagnostics"].to_string();
    assert_eq!(diag.matches("RNL9400").count(), 1, "{diag}");
    assert!(!diag.contains("RNL8701") && !diag.contains("RNL8702"), "{diag}");
}

fn retry_after_catalog_exit(name: &str, actual: &str, nested: bool) -> serde_json::Value {
    let dir = scratch(name);
    let mut manifest = serde_json::json!({
        "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["real.sp","C.sp"],
        "files":{
            "top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n","paths":[{"path":"first"}]},
            "first/a.sp":{"text":actual,"definitions":["A","B"]},
            "real.sp":{"text":".subckt A p n\n.ends\n"},
            "C.sp":{"text":".subckt C p n\n.ends\n.subckt B p n\n.ends\n"}}
    });
    if nested {
        manifest["files"]["first/a.sp"]["definitions"] = serde_json::json!(["A", "B", "D"]);
        manifest["files"]["C.sp"]["text"] = ".subckt C p n\nX3 p n D\n.ends\n.subckt B p n\n.ends\n".into();
    }
    document(&manifest_file(&dir, "manifest.json", manifest), &[])
}

#[test]
fn a_catalog_exit_releases_even_a_true_reservation() {
    let doc = retry_after_catalog_exit("release-true", ".subckt B p n\n.ends\n", false);
    assert_reservation_cleared(&doc, &["top.sp", "real.sp", "C.sp"]);
}

#[test]
fn a_catalog_exit_cannot_restore_a_false_primary_claim_on_reentry() {
    let doc = retry_after_catalog_exit("reenter", ".subckt D p n\n.ends\n", true);
    assert_reservation_cleared(&doc, &["top.sp", "real.sp", "C.sp", "first/a.sp"]);
}

#[test]
fn a_catalog_exit_does_not_hide_a_true_collision_on_reentry() {
    let doc = retry_after_catalog_exit("reenter-duplicate", ".subckt B p n\n.ends\n.subckt D p n\n.ends\n", true);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "real.sp", "C.sp"], "{}", doc["diagnostics"]);
    let conflicts: Vec<_> = doc["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "RNL8702").collect();
    assert_eq!(conflicts.len(), 1, "{}", doc["diagnostics"]);
    let message = conflicts[0]["message"].as_str().unwrap();
    assert!(
        message.contains("first/a.sp") && message.contains("subcircuit D") && message.contains("definition of B"),
        "{message}"
    );
}

#[test]
fn an_earlier_read_withdrawn_for_a_path_conflict_releases_its_collateral_name() {
    let dir = scratch("withdrawn-blocker");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["S.sp","C.sp","T.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n S\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt A p n\n.ends\n.subckt B p n\n.ends\n"},
                "S.sp":{"text":".subckt S p n\nX3 p n C\nX4 p n T\n.ends\n"},
                "C.sp":{"text":".subckt C p n\n.ends\n.subckt B p n\n.ends\n"},
                "T.sp":{"text":".subckt T p n\nX5 p n A\n.ends\n","paths":[{"path":"second"}]},
                "second/a.sp":{"text":".subckt A p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "S.sp", "T.sp", "C.sp"], "{}", doc["diagnostics"]);
    let diag = doc["diagnostics"].to_string();
    assert_eq!(diag.matches("RNL8722").count(), 1, "{diag}");
    assert!(!diag.contains("RNL8702"), "{diag}");
}

#[test]
fn a_section_does_not_keep_a_withdrawn_whole_file_blocker_alive() {
    let dir = scratch("section-blocker");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["S.sp","C.sp","T.sp"],
            "files":{
                "top.sp":{"text":"* top\n.lib first/a.sp tt\nX1 p n A\nX2 p n S\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt A p n\n.ends\n.subckt B p n\n.ends\n.lib tt\n.subckt Z p n\n.ends\n.endl tt\n"},
                "S.sp":{"text":".subckt S p n\nX3 p n C\nX4 p n T\n.ends\n"},
                "C.sp":{"text":".subckt C p n\n.ends\n.subckt B p n\n.ends\n"},
                "T.sp":{"text":".subckt T p n\nX5 p n A\n.ends\n","paths":[{"path":"second"}]},
                "second/a.sp":{"text":".subckt A p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "first/a.sp", "S.sp", "T.sp", "C.sp"], "{}", doc["diagnostics"]);
    let levels = doc["levels"].as_array().unwrap();
    assert!(levels.iter().any(|l| l["title"] == "Z"));
    assert!(levels.iter().any(|l| l["title"] == "C"));
    let diag = doc["diagnostics"].to_string();
    assert_eq!(diag.matches("RNL8722").count(), 1, "{diag}");
    assert!(!diag.contains("RNL8702"), "{diag}");
}

#[test]
fn a_section_does_not_add_declarations_to_whole_file_evidence() {
    let dir = scratch("section-evidence");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["real.sp","C.sp","realx.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n X\nX3 p n C\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt D p n\n.ends\n.lib tt\n.subckt E p n\n.ends\n.endl tt\n","definitions":["A","B","D"]},
                "first/x.sp":{"text":".lib a.sp tt\n","definitions":["X"]},
                "realx.sp":{"text":".subckt X p n\n.ends\n"},
                "real.sp":{"text":".subckt A p n\n.ends\n"},
                "C.sp":{"text":".subckt C p n\nX3 p n D\n.ends\n.subckt B p n\n.ends\n.subckt E p n\n.ends\n"}}
        }),
    );
    assert_reservation_cleared(&document(&mf, &[]), &["top.sp", "real.sp", "realx.sp", "C.sp", "first/a.sp"]);
}

#[test]
fn an_unlisted_definition_uses_the_callers_path_before_the_pool() {
    let dir = scratch("unlisted-primary");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["real.sp","C.sp","pool/e.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt D p n\n.ends\n.subckt E p n\n.ends\n","definitions":["A","B","D"]},
                "real.sp":{"text":".subckt A p n\n.ends\n"},
                "C.sp":{"text":".subckt C p n\nX3 p n E\n.ends\n.subckt B p n\n.ends\n","paths":[{"path":"first"}]},
                "pool/e.sp":{"text":".subckt E p n\n.ends\n"}}
        }),
    );
    assert_reservation_cleared(&document(&mf, &[]), &["top.sp", "real.sp", "C.sp", "first/a.sp"]);
}

#[test]
fn a_catalog_reentry_checks_real_definitions_absent_from_the_catalog() {
    let dir = scratch("unlisted-collision");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["real.sp","C.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt D p n\n.ends\n.subckt E p n\n.ends\n","definitions":["A","B","D"]},
                "real.sp":{"text":".subckt A p n\n.ends\n"},
                "C.sp":{"text":".subckt C p n\nX3 p n D\n.ends\n.subckt B p n\n.ends\n.subckt E p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "real.sp", "C.sp"], "{}", doc["diagnostics"]);
    let conflicts: Vec<_> = doc["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "RNL8702").collect();
    assert_eq!(conflicts.len(), 1, "{}", doc["diagnostics"]);
    let message = conflicts[0]["message"].as_str().unwrap();
    assert!(
        message.contains("first/a.sp") && message.contains("subcircuit D") && message.contains("definition of E"),
        "{message}"
    );
}

#[test]
fn an_unlisted_definition_from_an_empty_catalog_still_checks_collisions() {
    let dir = scratch("empty-catalog-collision");
    let mf = manifest_file(
        &dir,
        "manifest.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["real.sp","C.sp","pool/e.sp"],
            "files":{
                "top.sp":{"text":"* top\nX1 p n A\nX2 p n C\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".include e.sp\n","definitions":["A","B"]},
                "first/e.sp":{"text":".subckt E p n\n.ends\n.subckt F p n\n.ends\n","definitions":[]},
                "real.sp":{"text":".subckt A p n\n.ends\n"},
                "C.sp":{"text":".subckt C p n\nX3 p n E\n.ends\n.subckt B p n\n.ends\n.subckt F p n\n.ends\n","paths":[{"path":"first"}]},
                "pool/e.sp":{"text":".subckt E p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "real.sp", "C.sp"], "{}", doc["diagnostics"]);
    let conflicts: Vec<_> = doc["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == "RNL8702").collect();
    assert_eq!(conflicts.len(), 1, "{}", doc["diagnostics"]);
    let message = conflicts[0]["message"].as_str().unwrap();
    assert!(message.contains("first/e.sp") && message.contains("definition of F"), "{message}");
}

fn check_catalog_conflict(mut manifest: serde_json::Value, code: &str) {
    let dir = scratch(code);
    let read = |value| document(&manifest_file(&dir, "manifest.json", value), &[]);
    let doc = read(manifest.clone());
    let files = doc["files"].as_array().unwrap();
    for path in ["first/a.sp", "pool/b.sp"] {
        assert!(files.iter().any(|f| f["path"] == path), "{}", doc["diagnostics"]);
    }
    let diagnostics = doc["diagnostics"].to_string();
    for absent in ["RNL8701", "RNL8722", "RNL9400"] {
        assert!(!diagnostics.contains(absent), "{diagnostics}");
    }

    // A real second definition must still conflict, but the stale hint
    // must disappear from the reported candidates.
    manifest["pool"] = serde_json::json!(["pool/b.sp", "first/real.sp"]);
    manifest["files"]["first/real.sp"] = serde_json::json!({"text":".subckt B p n\n.ends\n"});
    let doc = read(manifest);
    let conflicts: Vec<_> = doc["diagnostics"].as_array().unwrap().iter().filter(|d| d["code"] == code).collect();
    assert_eq!(conflicts.len(), 1, "{}", doc["diagnostics"]);
    let message = conflicts[0]["message"].as_str().unwrap();
    assert!(
        message.contains("pool/b.sp") && message.contains("first/real.sp") && !message.contains("first/a.sp"),
        "{message}"
    );
}

#[test]
fn a_stale_hint_disproved_in_a_later_pass_resolves_a_same_tier_ambiguity() {
    check_catalog_conflict(
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n A\nX2 p n b\n.end\n"},
                "first/a.sp":{"text":".subckt A p n\n.ends\n","definitions":["A","B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
        "RNL8701",
    );
}

#[test]
fn a_stale_hint_disproved_in_a_later_pass_resolves_a_path_conflict() {
    check_catalog_conflict(
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\n.include other.sp\nX1 p n A\nX2 p n b\n.end\n","paths":[{"path":"first"}]},
                "other.sp":{"text":"X3 p n B\n","paths":[{"path":"pool"}]},
                "first/a.sp":{"text":".subckt A p n\n.ends\n","definitions":["A","B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
        "RNL8722",
    );
}

#[test]
fn another_file_cannot_validate_a_stale_catalog_entry() {
    let dir = scratch("masked-catalog");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},
            "files":{"top.sp":{"text":"* top\nX1 p n A\nX2 p n B\n.end\n"},
                "wrong.sp":{"text":".subckt STRAY p n\n.ends\n","definitions":["A"]},
                "real.sp":{"text":".subckt A p n\n.ends\n.subckt B p n\n.ends\n","definitions":["B"]}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "real.sp"], "{}", doc["diagnostics"]);
    assert!(!doc["diagnostics"].to_string().contains("wrong.sp"));
}

#[test]
fn empty_base_directory_belongs_to_the_patch_root() {
    let dir = scratch("empty-base");
    let mf = manifest_file(
        &dir,
        "a/base.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"files":{"top.sp":{}}
        }),
    );
    write_file(&dir, "a/top.sp", "* top\n.include dep.sp\n.end\n");
    write_file(&dir, "a/dep.sp", ".subckt OLD a b\n.ends\n");
    write_file(&dir, "b/dep.sp", ".subckt NEW a b\n.ends\n");
    let patch = manifest_file(&dir, "b/patch.json", serde_json::json!({"format":3,"files":{"top.sp":{"baseDir":""}}}));
    let doc = document(&mf, &["--manifest", &patch]);
    assert_eq!(doc["files"][1]["path"], "dep.sp");
    let levels = doc["levels"].as_array().unwrap();
    assert!(levels.iter().any(|l| l["title"] == "NEW") && !levels.iter().any(|l| l["title"] == "OLD"));
}

#[test]
fn catalog_uses_explicit_package_registration_and_format_exclusions() {
    let dir = scratch("catalog-formats");
    let package = |name: &str| {
        format!(
            "@RNL(type=\"header\") {{ @VERSION(\"0.4\"); @PACKAGE(name=\"{name}\", version=\"1.0\") }}\n\
         @RNL {{ $item = @DEFINE-STYLE(linecolor=\"#0000ff\") {{}} }}\n"
        )
    };
    let extra = write_file(&dir, "extra.pkg", &package("explicit-extra"));
    let pooled = write_file(&dir, "pool/item.rnl", &package("pool-item"));
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"pool":["pool/item.rnl"],"files":{
                "pool/item.rnl":{},"extra.pkg":{"format":"rnl"}
            }
        }),
    );
    let (code, out, err) = rnl(&["catalog", "--manifest", &mf]);
    assert_eq!(code, 0, "{err}");
    assert!(out.contains("pool-item") && !out.contains("explicit-extra"));
    let directory = path_str(&dir.join("pool"));
    for (flag, input, add, remove) in [
        ("--manifest", mf, "extra.pkg".into(), "pool/item.rnl".into()),
        ("--package-dir", directory, path_str(&extra), path_str(&pooled)),
    ] {
        let (code, out, err) =
            rnl(&["catalog", flag, &input, "--format", &format!("{add}=rnl"), "--format", &format!("{remove}=text")]);
        assert_eq!(code, 0, "{err}");
        assert!(out.contains("explicit-extra") && !out.contains("pool-item"));
        let (code, _, err) = rnl(&["catalog", flag, &input, "--format", "file=unknown"]);
        assert_eq!(code, 2, "{err}");
    }
}

#[test]
fn a_name_first_requested_inside_a_loaded_unit_can_fall_back() {
    let dir = scratch("nested-stale");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n A\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt A p n\nX2 p n b\n.ends\n","definitions":["A","B"],"paths":[{"path":"first"}]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    assert_eq!(doc["files"][2]["path"], "pool/b.sp", "{}", doc["diagnostics"]);
    assert!(!doc["diagnostics"].to_string().contains("RNL9400"));
}

#[test]
fn a_disproved_hint_in_the_same_tier_does_not_make_a_nested_request_ambiguous() {
    let dir = scratch("same-tier");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n A\n.end\n","paths":[{"path":"first"}]},
                "first/a.sp":{"text":".subckt A p n\nX2 p n b\n.ends\n","definitions":["A","B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "first/a.sp", "pool/b.sp"], "{}", doc["diagnostics"]);
    let diagnostics = doc["diagnostics"].to_string();
    assert!(!diagnostics.contains("RNL8701") && !diagnostics.contains("RNL9400"), "{diagnostics}");
}

#[test]
fn the_last_global_definition_does_not_disqualify_the_file_defining_the_requested_name() {
    let dir = scratch("file-definitions");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"entries":["top.sp"],"config":{"autoInclude":true},"pool":["pool/b.sp"],
            "files":{"top.sp":{"text":"* top\nX1 p n A\nX2 p n B\n.end\n","paths":[{"path":"first"}]},
                "first/good.sp":{"text":".subckt a p n\n.ends\n","definitions":["A"]},
                "first/wrong.sp":{"text":".subckt A p n\n.ends\n","definitions":["B"]},
                "pool/b.sp":{"text":".subckt B p n\n.ends\n"}}
        }),
    );
    let doc = document(&mf, &[]);
    let paths: Vec<_> = doc["files"].as_array().unwrap().iter().map(|f| f["path"].as_str().unwrap()).collect();
    assert_eq!(paths, ["top.sp", "first/good.sp", "pool/b.sp"], "{}", doc["diagnostics"]);
    let diagnostics = doc["diagnostics"].to_string();
    assert!(!diagnostics.contains("wrong.sp") && !diagnostics.contains("RNL9400"), "{diagnostics}");
}

#[test]
fn catalog_validates_the_effective_format_after_overrides() {
    let dir = scratch("unknown-catalog-format");
    let mf = manifest_file(
        &dir,
        "catalog.json",
        serde_json::json!({
            "format":3,"files":{"part.rnl":{"format":"unknown","text":"* empty\n"}}
        }),
    );
    let (code, _, err) = rnl(&["catalog", "--manifest", &mf]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("unknown format") && err.contains("part.rnl"), "{err}");
    let (code, _, err) = rnl(&["catalog", "--manifest", &mf, "--format", "part.rnl=text"]);
    assert_eq!(code, 0, "{err}");
}

#[test]
fn catalog_matches_absolute_and_relative_paths_under_the_working_directory() {
    let dir = std::path::absolute(scratch("catalog-cwd")).unwrap();
    let file = write_file(
        &dir,
        "pkgs/test.rnl",
        "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"cwd-item\", version=\"1.0\") }\n\
         @RNL { $item = @DEFINE-STYLE(linecolor=\"#0000ff\") {} }\n",
    );
    let run = |directory: &str, exclude: Option<&str>| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_rnl"));
        cmd.current_dir(&dir).args(["catalog", "--package-dir", directory, "--package", "cwd-item"]);
        if let Some(path) = exclude {
            cmd.arg("--format").arg(format!("{path}=text"));
        }
        let output = cmd.output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        String::from_utf8(output.stdout).unwrap().contains("cwd-item")
    };
    for directory in [path_str(&dir.join("pkgs")), "pkgs".into()] {
        assert!(run(&directory, None));
        assert!(!run(&directory, Some(&path_str(&file))));
        assert!(!run(&directory, Some("pkgs/test.rnl")));
    }
}
