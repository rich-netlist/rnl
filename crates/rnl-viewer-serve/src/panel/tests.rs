use super::*;
use crate::test_dir;
use rnl_runtime::numbering::{hex, sha256};
use std::fs;
use std::io::Read;
use std::net::TcpStream;

const KEY: &str = "test_key-101";
const NONCE: &str = "0123abcd4567ef89";

fn options(mode: &str, args: &[&str]) -> Result<Options, String> {
    parse(mode, args.iter().map(|s| s.to_string()), Some(KEY.into()))
}

#[test]
fn a_panel_uses_explicit_inputs_and_the_same_command_arguments_as_control() {
    for mode in ["--panel-exec", "--panel-pull"] {
        assert!(options(mode, &[]).is_err());
        assert!(parse(mode, ["--port".into(), "80".into()].into_iter(), None).is_err());
        assert!(options(mode, &["--port", "80", "--key", "bad key!"]).is_err());
    }
    let o =
        options("--panel-exec", &["--port", "1234", "show", "--arg", "a=true", "--json", "b=[1,2]", "--arg", "num=2"])
            .unwrap();
    let Task::Exec { command, args } = o.task else { panic!() };
    assert_eq!(command, "show");
    assert_eq!(json!(args), json!({"a":true,"b":[1,2],"num":"2"}));
    assert_eq!(o.timeout, Duration::from_secs(15));
    assert_eq!(o.key, KEY);
    assert!(options("--panel-push", &["--settings", "settings", "x.sp"]).is_err());
    assert!(options("--panel-push", &["--out", "out.sp", "x.sp"]).is_err());
    let push = parse("--panel-push", ["x.sp".into()].into_iter(), None).unwrap();
    assert_eq!(push.timeout, Duration::from_secs(60));
    assert_eq!(push.port, 0);
    assert!(token(&push.key) && (16..=24).contains(&push.key.len()));
}

#[test]
fn partial_manifest_finds_packages_in_version_directories_without_recursion() {
    let (_guard, dir) = test_dir("panel-version");
    let path = dir.join("design.json");
    std::fs::create_dir_all(dir.join("pkg/1.0")).unwrap();
    let manifest = serde_json::json!({"format":3,"paths":["pkg"],"files":{
        "top.sp":{"text":"* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"device\") }\n.end\n"},
        "pkg/1.0/device.rnl":{"text":"* package\n"}, "pkg/other/device.rnl":{"text":"* unrelated\n"}
    }});
    std::fs::write(&path, manifest.to_string()).unwrap();
    let (_, _, files, _) = super::files::collect_manifest(&path, Some("top.sp")).unwrap();
    assert_eq!(files.len(), 2);
    assert!(serde_json::to_value(&files).unwrap()[1]["path"].as_str().unwrap().ends_with("/pkg/1.0/device.rnl"));
}

#[test]
fn partial_manifest_finds_includes_in_search_subfolders() {
    let (_guard, dir) = test_dir("panel-recursive");
    let path = dir.join("design.json");
    std::fs::create_dir_all(dir.join("models/tt")).unwrap();
    let manifest = serde_json::json!({"format":3,"paths":[{"path":"models","subfolders":true}],"files":{
        "top.sp":{"text":"* top\n.include leaf.inc\n.end\n"},
        "models/tt/leaf.inc":{"text":"* leaf\n"}, "models2/tt/leaf.inc":{"text":"* unrelated\n"}
    }});
    std::fs::write(&path, manifest.to_string()).unwrap();
    let (_, _, files, _) = super::files::collect_manifest(&path, Some("top.sp")).unwrap();
    assert_eq!(files.len(), 2);
    assert!(serde_json::to_value(&files).unwrap()[1]["path"].as_str().unwrap().ends_with("/models/tt/leaf.inc"));
}

#[test]
fn partial_manifest_resolves_explicit_netlist_formats_and_package_paths() {
    let (_guard, dir) = test_dir("panel-packages");
    let path = dir.join("design.json");
    std::fs::create_dir_all(dir.join("pkg/nested")).unwrap();
    for package in ["pkg/device.rnl", "pkg/nested/device.rnl"] {
        let manifest = serde_json::json!({"format":3,"paths":[{"path":"pkg","subfolders":true}],"files":{
            "top.rnl":{"format":"spice","text":"* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"device\") }\n.include leaf.inc\n.end\n"},
            "leaf.inc":{"text":"* leaf\n"}, (package):{"text":"* package\n"}, "other.sp":{"text":"* unrelated"}
        }});
        std::fs::write(&path, manifest.to_string()).unwrap();
        let (_, _, files, _) = super::files::collect_manifest(&path, Some("top.rnl")).unwrap();
        let paths = serde_json::to_value(&files).unwrap();
        for suffix in ["/leaf.inc", package] {
            assert!(paths.as_array().unwrap().iter().any(|f| f["path"].as_str().unwrap().ends_with(suffix)), "{paths}");
        }
        assert_eq!(files.len(), 3);
    }
}

#[test]
fn manifest_push_keeps_the_index_and_only_sends_reachable_files_on_request() {
    let (_guard, dir) = test_dir("manifest-push");
    let path = dir.join("design.json");
    std::fs::write(dir.join("board.sp"), "* board\n.include parts.inc\n.end\n").unwrap();
    std::fs::write(dir.join("parts.inc"), b"* caf\xe9\r\n").unwrap();
    std::fs::write(dir.join("unused.sp"), "not sent").unwrap();
    std::fs::write(
        &path,
        r#"{"format":3,"entries":["board.sp"],"files":{"board.sp":{},"parts.inc":{},"unused.sp":{}}}"#,
    )
    .unwrap();
    let file = path.to_str().unwrap();
    assert!(options("--panel-push", &["--entry", "board.sp", file]).is_err());
    assert!(options("--panel-push", &["--manifest", file, file]).is_err());
    for (args, partial) in [(vec!["--manifest", file], false), (vec!["--manifest", file, "--entry", "board.sp"], true)]
    {
        let Task::Push(push) = options("--panel-push", &args).unwrap().task else { panic!() };
        let job = push.job("test", None).unwrap();
        assert_eq!(job["manifest"]["partial"], partial);
        assert!(job["manifest"]["index"]["files"]["unused.sp"].is_object());
        let files = job["files"].as_array().unwrap();
        assert_eq!(files.len(), if partial { 2 } else { 3 });
        let dep = files.iter().find(|f| f["path"].as_str().unwrap().ends_with("/parts.inc")).unwrap();
        assert_eq!(dep["encoding"], "latin-1");
        assert_eq!(dep["baseHash"].as_str().unwrap().len(), 64);
        assert!(!job.to_string().contains(file));
    }
}

#[test]
fn push_keeps_the_explicit_language_separate_from_the_host_locale() {
    let (_guard, dir) = test_dir("panel-language");
    let entry = dir.join("top.sp");
    fs::write(&entry, "* title\nR1 a b 1k\n.end\n").unwrap();
    let file = entry.to_str().unwrap();
    let push = |args: &[&str]| {
        let Task::Push(push) = options("--panel-push", args).unwrap().task else { panic!() };
        push
    };
    let default = push(&[file]);
    assert_eq!(default.url(8123, KEY), format!("http://127.0.0.1:8123/?shell=panel#k={KEY}"));
    let job = default.job("test", Some("zh-CN".into())).unwrap();
    assert_eq!(job.get("lang"), Some(&Value::Null));
    assert_eq!(job["systemLang"], "zh-CN");
    assert_eq!(default.job("test", None).unwrap().get("systemLang"), Some(&Value::Null));

    for tag in ["zh-CN", "zh_CN", "  zh_CN  "] {
        let explicit = push(&["--lang", tag, "--level", "cell", "--include-std", "--auto-include", file]);
        assert_eq!(explicit.lang.as_deref(), Some("zh-CN"));
        assert_eq!(explicit.url(8123, KEY), format!("http://127.0.0.1:8123/?shell=panel&lang=zh-CN#k={KEY}"));
        let job = explicit.job("test", Some("en-US".into())).unwrap();
        assert_eq!(job["lang"], "zh-CN");
        assert_eq!(job["systemLang"], "en-US");
        assert_eq!(job["level"], "cell");
        assert_eq!(job["includeStd"], true);
        assert_eq!(job["autoInclude"], true);
    }
}

#[test]
fn lang_is_checked_and_only_accepted_on_push() {
    for bad in ["", " ", "zh CN", "en&x", "#en", "a?b", "x/y", "..", "中文", "-x", "_x", &"a".repeat(33)] {
        assert!(options("--panel-push", &["--lang", bad, "x.sp"]).is_err(), "{bad:?}");
    }
    for tag in ["a", "es_419", &"a".repeat(32)] {
        assert!(options("--panel-push", &["--lang", tag, "x.sp"]).is_ok());
    }
    assert!(options("--panel-push", &["x.sp", "--lang"]).is_err());
    assert!(options("--panel-push", &["--lang", "--no-browser", "x.sp"]).is_err());
    assert!(options("--panel-pull", &["--port", "8123", "--lang", "zh-CN"]).is_err());
    assert!(options("--panel-exec", &["--port", "8123", "show", "--lang", "zh-CN"]).is_err());
}

#[test]
fn posix_locales_drop_encoding_and_modifier_and_ignore_neutral_locales() {
    assert_eq!(normalize_posix_locale("zh_CN.UTF-8").as_deref(), Some("zh-CN"));
    assert_eq!(normalize_posix_locale("sr_RS@latin").as_deref(), Some("sr-RS"));
    assert_eq!(normalize_posix_locale("sr_RS.UTF-8@latin").as_deref(), Some("sr-RS"));
    for locale in ["C.UTF-8", "c", "POSIX", "posix@latin", "", "bad tag", "bad#tag"] {
        assert_eq!(normalize_posix_locale(locale), None, "{locale:?}");
    }
}

#[test]
fn snapshot_follows_includes_and_keeps_real_encodings_sidecars_and_only_local_packages() {
    let (_guard, dir) = test_dir("panel");
    let entry = dir.join("top.sp");
    fs::write(&entry, "* title\n.include \"parts.inc\"\n.end\n").unwrap();
    fs::write(dir.join("parts.inc"), ".include \"cell.scs\"\n").unwrap();
    let raw = b"\xef\xbb\xbfsimulator lang=spectre\r\nR1 (a 0) resistor r=1k\r\n";
    fs::write(dir.join("cell.scs"), raw).unwrap();
    fs::write(dir.join("top.sp.comment.rnl"), b"* notes \xff\n.include \"top.sp\"\n").unwrap();
    fs::write(dir.join("top.sp.lab.comment.rnl"), "* more\n.include \"top.sp\"\n").unwrap();
    fs::write(dir.join("other.comment.rnl"), "* other\n").unwrap();
    fs::write(dir.join("other.rnl"), "* not a package\n").unwrap();
    fs::write(dir.join("local.rnl"), "@RNL(type=\"header\") { @PACKAGE(\"mine\") }\n").unwrap();
    let (main, comment, list) = files::collect(&entry).unwrap();
    assert_eq!(main, crate::files::page_path(&entry));
    assert_eq!(comment, format!("{main}.comment.rnl"));
    let files = json!(list);
    let all = files.as_array().unwrap();
    assert_eq!(all.len(), 6, "{files}");
    assert_eq!(all[0]["path"], main);
    let named = |name: &str| all.iter().find(|f| f["path"].as_str().unwrap().ends_with(name)).unwrap();
    assert_eq!(named("/cell.scs")["encoding"], "utf-8-bom");
    assert_eq!(named("/cell.scs")["baseHash"], hex(&sha256(raw)));
    assert_eq!(named("/top.sp.comment.rnl")["encoding"], "latin-1");
    assert_eq!(named("/local.rnl")["encoding"], "utf-8");
    assert_eq!(named("/top.sp.lab.comment.rnl")["encoding"], "utf-8");
}

#[test]
fn pull_writes_only_the_chosen_file_and_reports_the_new_hash_even_when_kept() {
    let (_guard, dir) = test_dir("panel-save");
    let target = dir.join("out");
    let other = dir.join("never");
    let task = Task::Pull { force: false, keep: true };
    let mut ack = json!({"ack":false});
    let mut one = json!({"path":other, "text":"hello", "created":true,"encoding":"utf-8-bom"});
    let result = |f: &Value| json!({"files":[f],"pendingCount":1});
    let save = |value, ack: &mut Value| task.finish(123, Some(&target), value, ack);
    assert!(save(json!({"files":[]}), &mut ack).is_ok());
    assert!(save(json!({"files":[one,one]}), &mut ack).is_err());
    assert!(!target.exists());
    let first = save(result(&one), &mut ack).unwrap();
    assert_eq!(first["bytes"], 8);
    let bytes = b"\xef\xbb\xbfhello";
    assert_eq!(fs::read(&target).unwrap(), bytes);
    let hash = hex(&sha256(bytes));
    assert_eq!(ack["baseHashes"][other.to_str().unwrap()], hash);
    assert_eq!(ack["ack"], false);
    assert_eq!(save(result(&one), &mut ack).unwrap_err(), files::CONFLICT);
    one["created"] = false.into();
    one["baseHash"] = hash.into();
    one["text"] = "next".into();
    save(result(&one), &mut ack).unwrap();
    fs::write(&target, "changed").unwrap();
    assert_eq!(save(result(&one), &mut ack).unwrap_err(), files::CONFLICT);
    assert_eq!(fs::read(&target).unwrap(), b"changed");
    files::save_comment(&target, &one, true).unwrap();
    assert_eq!(fs::read(&target).unwrap(), b"\xef\xbb\xbfnext");
    assert!(!other.exists());
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn a_busy_or_missing_pull_target_is_a_conflict_but_a_missing_folder_is_not() {
    let (_guard, dir) = test_dir("panel-busy");
    let path = dir.join("notes");
    let change = json!({"text":"proposed", "baseHash":hex(&sha256(b"original"))});
    let failure = |p: &Path| files::save_comment(p, &change, false).unwrap_err();
    assert_ne!(failure(&path.join("missing")), files::CONFLICT);
    assert_eq!(failure(&path), files::CONFLICT);
    fs::create_dir(&path).unwrap();
    assert_eq!(failure(&path), files::CONFLICT);
    fs::remove_dir(&path).unwrap();
    fs::write(&path, b"original").unwrap();
    let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    #[cfg(unix)]
    writer.try_lock().unwrap();
    assert_eq!(failure(&path), files::CONFLICT);
    drop(writer);
    assert_eq!(fs::read(&path).unwrap(), b"original");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn exports_check_padding_before_touching_the_destination() {
    let (_guard, dir) = test_dir("panel-export");
    let path = dir.join("image.png");
    for (data, raw) in [("AA==", &[0u8][..]), ("+/8=", &[251, 255]), ("YWJj", b"abc")] {
        let result = json!({"name":"elsewhere", "mime":"image/png","base64":data});
        assert_eq!(files::export(&path, &result).unwrap(), raw.len());
        assert_eq!(fs::read(&path).unwrap(), raw);
    }
    for bad in ["!", "=AAA", "A===", "AA==AA==", "AB==", "AAB=", "AAAA="] {
        assert!(files::export(&path, &json!({"base64":bad})).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"abc");
    }
}

fn request(port: u16, method: &str, path: &str, host: &str, headers: &str, data: &str) -> String {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Content-Length: {}\r\n\r\n{data}", data.len())
        .unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response
}

fn auth_headers() -> String {
    format!(
        "X-RNL: 1\r\nX-RNL-Panel-Key: {}\r\nX-RNL-Panel-Nonce: {NONCE}\r\n",
        server::hmac(KEY.as_bytes(), format!("request:{NONCE}").as_bytes())
    )
}

#[test]
fn the_panel_serves_only_the_site_and_one_authenticated_transaction() {
    let (_guard, dir) = test_dir("panel-http");
    fs::write(dir.join("index.html"), "viewer").unwrap();
    fs::write(dir.join("panel-sw.js"), "worker").unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut opts = options("--panel-pull", &["--port", "80", "--keep"]).unwrap();
    opts.site = Site::Directory(dir);
    let handle = std::thread::spawn(move || server::serve(listener, opts, port, json!({"id":"test","op":"pull"})));
    let _idle = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    let auth = auth_headers();
    let proof = format!("X-RNL-Panel-Proof: {}", server::hmac(KEY.as_bytes(), NONCE.as_bytes()));
    let ask = |method: &str, path: &str, headers: &str, data: &str| {
        request(port, method, path, "localhost:8080", headers, data)
    };
    let get = |path: &str, headers: &str| ask("GET", path, headers, "");
    assert!(get("/?shell=panel", "").ends_with("viewer"));
    let sw = get("/panel-sw.js", "");
    assert!(
        sw.contains("Service-Worker-Allowed: /") && sw.contains("Cache-Control: no-cache") && !sw.contains("no-store")
    );
    for path in ["/api/open", "/api/write", "/api/save", "/f/a.sp", "/../Cargo.toml"] {
        assert!(get(path, "").starts_with("HTTP/1.1 404"));
    }
    let job = "/panel/job";
    for host in ["[::1]invalid", "other", "localhost:99999"] {
        assert!(request(port, "GET", job, host, &auth, "").starts_with("HTTP/1.1 403"));
    }
    assert!(ask("OPTIONS", job, &auth, "").starts_with("HTTP/1.1 403"));
    let duplicate_host = get(job, &format!("{auth}Host: localhost:8080\r\n"));
    assert!(duplicate_host.starts_with("HTTP/1.1 400") && !duplicate_host.contains("X-RNL-Panel-Proof"));
    for bad in [
        String::new(),
        format!("{auth}Origin: http://localhost:1234\r\n"),
        format!("{auth}Origin: http://[::1]:8080\r\n"),
        format!("{auth}Origin: http://127.0.0.1:8080\r\n"),
        format!("{auth}Origin: http://localhost:8080\r\nOrigin: http://localhost:8080\r\n"),
        format!("{auth}Sec-Fetch-Site: cross-site\r\n"),
        format!("{auth}Sec-Fetch-Site: same-site\r\n"),
        format!("{auth}Sec-Fetch-Site: same-origin\r\nSec-Fetch-Site: same-origin\r\n"),
        format!("{auth}Origin: https://other\r\n"),
        format!("{auth}X-RNL: 1\r\n"),
        auth.replace(NONCE, "short"),
        auth.replace("X-RNL: 1", "X-RNL: 0"),
        format!("X-RNL: 1\r\nX-RNL-Panel-Key: {KEY}\r\nX-RNL-Panel-Nonce: {NONCE}\r\n"),
    ] {
        let reply = get(job, &bad);
        assert!(
            reply.starts_with("HTTP/1.1 403")
                && !reply.contains("Access-Control-Allow-Origin")
                && !reply.contains("X-RNL-Panel-Proof")
        );
    }
    let done = "/panel/result";
    let result = r#"{"id":"test","ok":true,"result":{"files":[],"pendingCount":0}}"#;
    assert!(ask("POST", done, &auth, result).starts_with("HTTP/1.1 409"));
    let first = get(job, &format!("{auth}Origin: http://LOCALHOST:8080\r\nSec-Fetch-Site: same-origin\r\n"));
    assert!(first.starts_with("HTTP/1.1 200") && first.contains(&proof) && first.contains("X-RNL-Panel: 1"));
    let again = get(job, &auth);
    assert!(again.starts_with("HTTP/1.1 204") && again.contains(&proof));
    assert!(ask("POST", done, &auth, &result.replace("test", "wrong")).starts_with("HTTP/1.1 409"));
    let ack = ask("POST", done, &auth, result);
    assert!(ack.starts_with("HTTP/1.1 200") && ack.contains(&proof) && ack.contains("\"ack\":false"));
    handle.join().unwrap().unwrap();
}

#[test]
fn a_concurrent_update_during_pull_is_not_acknowledged_or_overwritten() {
    let (_guard, dir) = test_dir("panel-race");
    let path = dir.join("out");
    fs::write(&path, b"original").unwrap();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let mut opts = options("--panel-pull", &["--port", "8080"]).unwrap();
    opts.out = Some(path.clone());
    let (ready, wait) = std::sync::mpsc::channel();
    let (done, resume) = std::sync::mpsc::channel();
    let handle = std::thread::spawn(move || {
        files::BEFORE_PUBLISH.set(Some(Box::new(move || {
            ready.send(()).unwrap();
            resume.recv_timeout(Duration::from_secs(5)).unwrap();
        })));
        server::serve(listener, opts, port, json!({"id":"test","op":"pull"}))
    });
    let auth = format!("{}Origin: http://127.0.0.1:8080\r\nSec-Fetch-Site: same-origin\r\n", auth_headers());
    let host = "127.0.0.1:8080";
    let alias = request(port, "GET", "/panel/job", host, &auth.replace("127.0.0.1", "[::1]"), "");
    assert!(alias.starts_with("HTTP/1.1 403") && !alias.contains("X-RNL-Panel-Proof"));
    assert!(request(port, "GET", "/panel/job", host, &auth, "").starts_with("HTTP/1.1 200"));
    let writer = std::thread::spawn(move || {
        wait.recv_timeout(Duration::from_secs(5)).unwrap();
        fs::write(path, b"EXTERNAL UPDATE").unwrap();
        done.send(()).unwrap();
    });
    let body = json!({"id":"test","ok":true,"result":{"files":[
        {"path":"/notes", "text":"proposed", "baseHash":hex(&sha256(b"original"))}
    ]}});
    let ack = request(port, "POST", "/panel/result", host, &auth, &body.to_string());
    writer.join().unwrap();
    assert!(ack.starts_with("HTTP/1.1 409"));
    let reply: Value = serde_json::from_str(ack.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(reply, json!({"ok":false,"ack":false,"error":"file changed on disk"}));
    assert_eq!(handle.join().unwrap().unwrap_err()["code"], "conflict");
    assert_eq!(fs::read(dir.join("out")).unwrap(), b"EXTERNAL UPDATE");
    assert_eq!(fs::read_dir(dir).unwrap().count(), 1);
}

#[test]
fn hmac_sha256_matches_rfc_4231_short_and_long_keys() {
    assert_eq!(
        server::hmac(&[0x0b; 20], b"Hi There"),
        "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
    );
    assert_eq!(
        server::hmac(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First"),
        "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
    );
}
