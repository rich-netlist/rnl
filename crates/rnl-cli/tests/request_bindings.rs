//! `bindings` and `leaves` of a `--request`: a library read in place, read and solved as the
//! WebAssembly core and its solver module read and solve it.

use std::path::{Path, PathBuf};
use std::process::Command;

use rnl_files::path_str;

fn rnl(args: &[&str]) -> (i32, String, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_rnl")).args(args).output().unwrap();
    let text = |b: &[u8]| String::from_utf8_lossy(b).replace("\r\n", "\n");
    (out.status.code().unwrap_or(-1), text(&out.stdout), text(&out.stderr))
}

fn scratch(name: &str) -> PathBuf {
    let dir =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rnl-request-bindings-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A unit that instantiates `amp`, with a record that holds only when `#X1` has the ports of the
/// `amp` that `/w/lib/amp.scs` defines.
const TOP: &str = "* top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
* @RNL { #X1:out @ASSERT-TERMINAL(net=\"b\") }
X1 a b amp
R1 a b 1k
.end
";
const AMP: &str = "// amp\nsubckt amp (in out)\nR1 (in out) resistor r=1k\nends amp\n";

fn request(dir: &Path, bound: bool) -> String {
    let mut r = serde_json::json!({
        "entry": "/w/top.sp",
        "files": { "/w/top.sp": TOP, "/w/lib/amp.scs": AMP },
    });
    if bound {
        r["bindings"] = serde_json::json!([{ "name": "amp", "entry": "/w/lib/amp.scs", "definition": "amp" }]);
        r["leaves"] = serde_json::json!(["pdk_cell"]);
    }
    let file = dir.join(if bound { "bound.json" } else { "plain.json" });
    std::fs::write(&file, r.to_string()).unwrap();
    path_str(&file)
}

fn errors(document: &serde_json::Value) -> Vec<String> {
    let all = document["diagnostics"].as_array().unwrap();
    all.iter().filter(|d| d["severity"] == "error").map(|d| d["message"].as_str().unwrap().to_string()).collect()
}

#[test]
fn a_request_binds_its_names_for_check_and_preview() {
    let dir = scratch("check-preview");
    let (bound, plain) = (request(&dir, true), request(&dir, false));
    // check: the record holds only with the binding
    let (code, _, stderr) = rnl(&["check", &bound, "--request"]);
    assert_eq!(code, 0, "{stderr}");
    let (code, _, _) = rnl(&["check", &plain, "--request"]);
    assert_ne!(code, 0);
    // preview: solved with the ports the drawing has, the child bound as the binding names it
    let config = "limit=\"work\",work=1000000";
    let (code, stdout, stderr) = rnl(&["preview", &bound, "--request", "--solver-config", config]);
    assert_eq!(code, 0, "{stderr}");
    let preview: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    let document = &preview["document"];
    assert!(errors(document).is_empty(), "{:?}", errors(document));
    let x1 = document["levels"][0]["children"].as_array().unwrap().iter().find(|c| c["instance"] == "X1").unwrap();
    assert_eq!(x1["bound"], serde_json::json!({ "entry": "/w/lib/amp.scs", "definition": "amp" }));
    let (_, stdout, _) = rnl(&["preview", &plain, "--request", "--solver-config", config]);
    let preview: serde_json::Value = serde_json::from_str(&stdout).unwrap();
    assert!(!errors(&preview["document"]).is_empty());
}
