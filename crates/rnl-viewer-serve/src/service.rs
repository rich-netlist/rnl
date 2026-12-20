//! The solver service of the page (the same the development server of the web viewer offers, apps/web/solver-service.mjs):
//!
//!   GET  /rnl-solver        {"service": "rnl-solver", "version": ..., "path": ..., "config": ...}
//!   GET  /rnl-solver/table  the table of the solver's settings (docs/solver-settings-table.md), which the page's settings
//!                           dialog is drawn from: what `rnl solver-defaults --json` prints
//!   POST /rnl-solver/check  {"config"}  ->  what `rnl solve --check --json` prints of those settings, with no file
//!   POST /rnl-solver/solve  {"entry", "files", "pool", "package_dirs", "search_paths", "auto_include", "std", "include_std", "library_prefix",
//!                            "library_edits", "formats", "config", "timeall", "level", "file", "respace", "stream"}
//!                           ->  {"solve_id", "document", "report", "files"}
//!
//! `config` is the settings that differ from the defaults, as RNL named parameters, as `--solver-config` takes them.
//! The files are those of the page's build request, read as the core reads them for every frontend
//! (`rnl_view::RequestFiles`): the pool first, then the PATH folders, and Auto Include.
//! `formats` is the format set for each file, by its path, as the page read the netlist with (`rnl --format`).
//! The answer's `files` are the texts the solve wrote, by the request's paths, which the page draws the preview again
//! from (Export Image), as `rnl preview --request` and the WebAssembly solver give them.
//!
//! `level` is the title of the one level to solve (`rnl solve --level`), none for every level; `file`, with `level`, the file
//! of the document it is written in, as the document names it, when the page shows that file read alone: only that file is
//! read for the level, and the answer's Document is that file's (`rnl solve --file`). With `"stream": true` the
//! answer is lines of JSON (`application/x-ndjson`): the events of the solve as they happen (docs/solver-progress.md), then
//! `{"result": {"document", "report", "files"}}`, or `{"error": message}` if the solve fails after the first line was sent; a request
//! that is wrong is answered as it is without `stream`, as a 400 with `{"error"}`. The page going away stops the solve.
//!
//! The page sends the files of the netlist, with what it has applied over them, and the program solves them in memory
//! with the core's own `rnl_solve::preview`, as the desktop viewer does (decision 0010): nothing is read from or written
//! to disk, and the core runs here, not in the browser, so that the solver has the machine's cores and its memory.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rnl_runtime::source::MemoryProvider;
use rnl_solve::preview::{preview, preview_progress, respace, Copy, StoppableClock};
use rnl_solve::progress::Event;
use rnl_solve::solve::{check_settings, Progress, SolveOptions, ToolSettings};
use rnl_solver::SolverOptions;
use serde::Deserialize;

fn allow_standard() -> bool {
    true
}

/// What the page sends for a solve.
#[derive(Debug, Deserialize)]
pub struct Request {
    pub entry: String,
    #[serde(flatten)]
    pub context: rnl_view::BuildContext,
    /// As in the WebAssembly solver, an explicit false vetoes the implicit package only.
    #[serde(default = "allow_standard")]
    pub std: bool,
    /// The viewer sends its choice explicitly. Older clients did not request a standard package.
    #[serde(default)]
    pub include_std: bool,
    /// The format set for each file by its path, such as `spectre`, as the page opened it with: the solve reads the files
    /// as the page did (`rnl --format`).
    #[serde(default)]
    pub formats: BTreeMap<String, String>,
    /// The unit's aliases and leaf names, as in the page's build and the WebAssembly solver.
    #[serde(default)]
    pub bindings: Vec<rnl_view::RequestBinding>,
    #[serde(default)]
    pub leaves: Vec<String>,
    /// The solver's settings, written as RNL named parameters as `rnl solve --solver-config` takes them.
    #[serde(default)]
    pub config: String,
    /// The seconds that all levels of a time limit share (`rnl solve --timeall`): none, each level has its own.
    #[serde(default)]
    pub timeall: Option<f64>,
    /// The title of the one level to solve: none, or empty, solves every level.
    #[serde(default)]
    pub level: Option<String>,
    /// With `level`, the file of the document the level is written in, as the document names it: only that file is read
    /// for the level (`rnl solve --file`), and the Document answered is that file's, as the page reads it alone.
    #[serde(default)]
    pub file: Option<String>,
    /// Each level as the record of the solver in the file last drew it, spaced again as the settings say, nothing
    /// searched (`rnl preview --respace`).
    #[serde(default)]
    pub respace: bool,
    /// Whether the answer is the events of the solve, as lines of JSON, and then the result.
    #[serde(default)]
    pub stream: bool,
}

/// What the service says of itself.
pub fn info() -> serde_json::Value {
    serde_json::json!({
        "service": "rnl-solver",
        "version": format!("rnl {} ({})", rnl_solve::CORE_VERSION, rnl_solve::BUILD_COMMIT),
        "path": "built into the program",
        "config": "",
    })
}

/// The table of the solver's settings, which the page's settings dialog is drawn from.
pub fn table() -> serde_json::Value {
    rnl_solve::solver_table::settings_table_json()
}

/// What the page asks to check: settings as named parameters.
#[derive(Debug, Deserialize)]
pub struct Check {
    #[serde(default)]
    pub config: String,
}

/// What `rnl solve --check --json` says of settings written as named parameters, with no file: one level, with each
/// setting in effect and the problems of each, by key. Err when the text does not read at all.
pub fn check(request: &Check) -> Result<serde_json::Value, String> {
    let checked = check_settings(
        None,
        &MemoryProvider::new(),
        &SolveOptions::default(),
        &[ToolSettings::Config(request.config.clone())],
    )?;
    serde_json::to_value(checked).map_err(|e| e.to_string())
}

/// A request that is right: what a solve is made of.
pub struct Prepared {
    entry: String,
    files: rnl_view::Opened,
    options: SolveOptions,
    respace: bool,
    /// The request's paths, by the normal path the solve names each file by.
    asked: std::collections::BTreeMap<String, String>,
}

/// Check a request and make what it solves: an error says what is wrong with it.
pub fn prepare(request: &Request) -> Result<Prepared, String> {
    if !request.entry.starts_with('/')
        || request.entry.contains("/../")
        || !request.context.files.contains_key(&request.entry)
    {
        return Err("the request has no entry file".into());
    }
    let inside = |path: &str| path.starts_with('/') && !path.split('/').any(|part| part == "..");
    // Resolution is confined to the supplied snapshot, never the host's disk or PATH.
    let mut workspace = request.context.clone();
    workspace.files.retain(|path, _| inside(path));
    let solver = SolverOptions::default().with_config(&request.config)?;
    let level = request.level.clone().filter(|title| !title.is_empty());
    if request.timeall.is_some_and(|s| !s.is_finite() || s <= 0.0) {
        return Err("timeall must be a positive number of seconds".into());
    }
    // (the formats of the files the request has; a name the core does not know is its error, as the page's build was)
    let formats = request
        .formats
        .iter()
        .filter(|(path, _)| request.context.files.contains_key(*path))
        .map(|(p, f)| (p.clone(), f.clone()));
    let options = SolveOptions {
        std: request.std,
        include_std: request.include_std,
        solver,
        level,
        file: request.file.clone().filter(|file| !file.is_empty()),
        total_seconds: request.timeall,
        formats: formats.collect(),
        bindings: request.bindings.iter().cloned().map(Into::into).collect(),
        leaves: request.leaves.clone(),
        ..SolveOptions::default()
    };
    let asked = rnl_solve::preview::request_paths(workspace.files.keys())?;
    let files = workspace.open(&options.formats);
    Ok(Prepared { entry: request.entry.clone(), files, options, respace: request.respace, asked })
}

/// Whether the page has closed its connection: asked without waiting for anything.
fn gone(peer: &TcpStream) -> bool {
    if peer.set_nonblocking(true).is_err() {
        return false;
    }
    let mut byte = [0u8; 1];
    let closed = matches!(peer.peek(&mut byte), Ok(0));
    let _ = peer.set_nonblocking(false);
    closed
}

/// The result and the ID used to save this exact preview. Publish only after serialization succeeds.
fn solved_json(
    mut shown: rnl_solve::preview::Preview,
    sources: &dyn rnl_runtime::source::Provider,
    options: &SolveOptions,
    last: &LastSolve,
    asked: &std::collections::BTreeMap<String, String>,
) -> Result<String, String> {
    #[derive(serde::Serialize)]
    struct Solved<'a> {
        solve_id: &'a str,
        document: rnl_solve::preview::Shown<'a>,
        report: &'a rnl_solve::preview::Report,
        files: std::collections::BTreeMap<String, String>,
    }
    let files = shown.copy.written_by(asked);
    let id = crate::security::random_hex();
    let answer =
        serde_json::to_string(&Solved { solve_id: &id, document: shown.shown(), report: &shown.report, files })
            .map_err(|e| e.to_string())?;
    let entry = shown.copy.folder_entry(sources, options)?;
    shown.copy.files.extend(entry);
    // A solve request supplies text, not permission to re-open paths on the server.
    // Keep dependencies out of the response's edits but freeze them for Save Solved Copy.
    let mut dependencies = BTreeMap::new();
    let written: std::collections::HashSet<_> = shown.copy.files.iter().map(|file| &file.path).collect();
    for path in &shown.copy.read {
        if !written.contains(path) {
            let text = sources.read(path).ok_or_else(|| format!("missing preview input {path}"))?;
            dependencies.insert(path.clone(), text);
        }
    }
    last.store(id, shown.copy, dependencies);
    Ok(answer)
}

/// Solve a request: the JSON text of `{document, report, files}`. `peer` is the connection of the page, which is watched for the
/// page going away, as a cancel is: the solve stops at its next level.
pub fn solve(request: &Request, peer: &TcpStream, last: &LastSolve) -> Result<String, String> {
    let Prepared { entry, files, options, respace: spaced, asked } = prepare(request)?;
    let stop = Arc::new(AtomicBool::new(false));
    let clock = StoppableClock::new(stop.clone());
    // the page going away is a cancel: asked at each level, without waiting for anything
    let watch = |_: &Progress| {
        if gone(peer) {
            stop.store(true, Ordering::Relaxed);
        }
        !stop.load(Ordering::Relaxed)
    };
    let shown = if spaced {
        // (a respace tells its events, not the steps of a search: the page going away is asked at each)
        respace(&entry, &files, &options, &clock, &|_: &Event| {
            if gone(peer) {
                stop.store(true, Ordering::Relaxed);
            }
            !stop.load(Ordering::Relaxed)
        })?
    } else {
        preview(&entry, &files, &options, &clock, &watch)?
    };
    solved_json(shown, &files, &options, last, &asked)
}

/// Several tabs can have previews at once. Never substitute another preview for an expired one.
#[derive(Clone, Default)]
pub struct LastSolve {
    copies: Arc<Mutex<std::collections::VecDeque<Arc<SavedPreview>>>>,
    local: Arc<Mutex<BTreeMap<String, LocalInput>>>,
}

/// Only a read through the authenticated file route establishes a local encoding.
/// The codec needs only a representative prefix, never the original file contents.
#[derive(Clone)]
pub struct LocalInput {
    pub real: std::path::PathBuf,
    pub encoding: &'static [u8],
}

pub struct SavedPreview {
    id: String,
    pub copy: Copy,
    pub dependencies: BTreeMap<String, String>,
    pub local: BTreeMap<String, LocalInput>,
    bytes: usize,
}

impl LastSolve {
    pub fn note_read(&self, path: &str, real: &std::path::Path, bytes: &[u8]) {
        let encoding: &[u8] = if std::str::from_utf8(bytes).is_err() {
            &[0xff]
        } else if bytes.starts_with(b"\xef\xbb\xbf") {
            b"\xef\xbb\xbf"
        } else {
            &[]
        };
        let mut local = self.local.lock().unwrap_or_else(|e| e.into_inner());
        let input = LocalInput { real: real.to_owned(), encoding };
        local.insert(path.into(), input.clone());
        local.insert(crate::files::page_path(real), input);
    }

    #[cfg(test)]
    pub(crate) fn keep(&self, id: String, copy: Copy) {
        self.store(id, copy, BTreeMap::new());
    }

    fn store(&self, id: String, copy: Copy, dependencies: BTreeMap<String, String>) {
        let known = self.local.lock().unwrap_or_else(|e| e.into_inner());
        let mut local = BTreeMap::new();
        for path in copy.read.iter().chain(copy.files.iter().map(|f| &f.path)) {
            let key = path.strip_prefix("/<pool>").unwrap_or(path);
            if let Some(input) = known.get(key) {
                local.insert(path.clone(), input.clone());
            }
        }
        drop(known);
        let bytes = copy.files.iter().map(|f| f.path.len() + f.text.len()).sum::<usize>()
            + copy.read.iter().map(String::len).sum::<usize>()
            + dependencies.iter().map(|(p, t)| p.len() + t.len()).sum::<usize>()
            + local.iter().map(|(p, i)| p.len() + i.real.as_os_str().len()).sum::<usize>();
        let mut copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
        copies.push_back(Arc::new(SavedPreview { id, copy, dependencies, local, bytes }));
        // Bound memory across tabs, keeping at least the newest result even for a very large solve.
        while copies.len() > 8
            || (copies.len() > 1 && copies.iter().map(|c| c.bytes).sum::<usize>() > crate::app::MAX_BODY)
        {
            copies.pop_front();
        }
    }

    pub(crate) fn get(&self, id: &str) -> Option<Arc<SavedPreview>> {
        let copies = self.copies.lock().unwrap_or_else(|e| e.into_inner());
        copies.iter().find(|c| c.id == id).cloned()
    }
}

/// Solve a prepared request and tell the page, on its connection, a line of JSON for each event of the solve as it
/// happens, then the result, or the error. A line that cannot be written is the page gone, as its closing the connection
/// is: the solve stops at its next step.
pub fn stream(prepared: Prepared, out: &mut TcpStream, last: &LastSolve) -> io::Result<()> {
    let Prepared { entry, files, options, respace: spaced, asked } = prepared;
    let stop = Arc::new(AtomicBool::new(false));
    let clock = StoppableClock::new(stop.clone());
    let out = RefCell::new(out);
    let tell = |line: &str| -> io::Result<()> {
        let mut out = out.borrow_mut();
        out.write_all(line.as_bytes())?;
        out.write_all(
            b"
",
        )?;
        out.flush()
    };
    let sink = |event: &Event| {
        let sent = serde_json::to_string(event).map_err(io::Error::other).and_then(|line| tell(&line));
        if sent.is_err() || gone(&out.borrow()) {
            stop.store(true, Ordering::Relaxed);
        }
        !stop.load(Ordering::Relaxed)
    };
    let shown = if spaced {
        respace(&entry, &files, &options, &clock, &sink)
    } else {
        preview_progress(&entry, &files, &options, &clock, &sink)
    };
    let end = match shown.and_then(|shown| solved_json(shown, &files, &options, last, &asked)) {
        // (the document is already JSON: it is put in the line as it is)
        Ok(result) => format!("{{\"result\":{result}}}"),
        Err(message) => serde_json::json!({ "error": message }).to_string(),
    };
    tell(&end)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{TcpListener, TcpStream};

    fn pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        (client, server)
    }

    fn request(entry: &str, text: &str) -> Request {
        Request {
            entry: entry.into(),
            context: rnl_view::BuildContext {
                files: BTreeMap::from([(entry.to_string(), text.to_string())]),
                ..Default::default()
            },
            std: true,
            include_std: false,
            config: String::new(),
            timeall: None,
            level: None,
            file: None,
            respace: false,
            stream: false,
            formats: BTreeMap::new(),
            bindings: Vec::new(),
            leaves: Vec::new(),
        }
    }

    #[test]
    fn the_page_opts_in_to_standard_packages_independently_of_auto_include() {
        let (_client, server) = pair();
        let text = "* top\nR1 a b 1k\nC1 b 0 2p\n.end\n";
        let mut wire = serde_json::json!({"entry": "/top.sp", "files": {"/top.sp": text}, "auto_include": true});
        let check = |input: &serde_json::Value, enabled: bool| {
            let request: Request = serde_json::from_value(input.clone()).unwrap();
            let last = LastSolve::default();
            let result: serde_json::Value = serde_json::from_str(&solve(&request, &server, &last).unwrap()).unwrap();
            let written = result["files"]["/top.sp"].as_str().unwrap();
            assert_eq!(written.contains("@USE-PACKAGE"), enabled);
            assert_eq!(result["document"]["files"][0]["text"], written);
            let snapshot = last.get(result["solve_id"].as_str().unwrap()).unwrap();
            assert_eq!(snapshot.copy.files.iter().find(|f| f.path == "/top.sp").unwrap().text, written);
            assert_eq!(request.context.files["/top.sp"], text);
        };
        check(&wire, false);
        wire["include_std"] = false.into();
        check(&wire, false);
        wire["auto_include"] = false.into();
        wire["include_std"] = true.into();
        check(&wire, true);
        wire["std"] = false.into();
        check(&wire, false);
        wire["include_std"] = "false".into();
        assert!(serde_json::from_value::<Request>(wire).is_err());
    }

    #[test]
    fn standard_packages_are_written_only_in_the_solved_entry() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", "* top\n.include cells.inc\nX1 a b cell\nR9 b 0 1k\n.end\n");
        r.include_std = true;
        r.context.files.insert("/cells.inc".into(), "* cells\n.subckt cell p n\nR1 p m 1k\nR2 m n 1k\n.ends\n".into());
        let solved = |r: &Request| -> serde_json::Value {
            serde_json::from_str(&solve(r, &server, &LastSolve::default()).unwrap()).unwrap()
        };
        let all = solved(&r);
        assert_eq!(all["files"]["/top.sp"].as_str().unwrap().matches("@USE-PACKAGE").count(), 1);
        assert!(!all["files"]["/cells.inc"].as_str().unwrap().contains("@USE-PACKAGE"));
        r.level = Some("cell".into());
        r.file = Some("cells.inc".into());
        let last = LastSolve::default();
        let child: serde_json::Value = serde_json::from_str(&solve(&r, &server, &last).unwrap()).unwrap();
        assert!(child["files"].get("/top.sp").is_none());
        let snapshot = last.get(child["solve_id"].as_str().unwrap()).unwrap();
        let entry = snapshot.copy.files.iter().find(|f| f.path == "/top.sp").unwrap();
        assert_eq!(entry.text.matches("@USE-PACKAGE").count(), 1);
        assert!(!child["files"]["/cells.inc"].as_str().unwrap().contains("@USE-PACKAGE"));
        assert_eq!(child["document"]["file"], "cells.inc");
        assert!(child["document"]["levels"][0]["svg"].as_str().unwrap().contains("1k"));
    }

    #[test]
    fn a_preview_keeps_the_units_alias_and_leaf_names() {
        let (_client, server) = pair();
        let r: Request = serde_json::from_value(serde_json::json!({
            "entry": "/tb.sp",
            "files": {
                "/tb.sp": "* bench\nX1 a b dut\nX2 b 0 pad\n.end\n",
                "/units/cell.sp": "* unit\n.subckt comparator p n\nR1 p n 1k\n.ends\n"
            },
            "bindings": [{ "name": "dut", "entry": "/units/cell.sp", "definition": "comparator" }],
            "leaves": ["pad"]
        }))
        .unwrap();
        assert_eq!(prepare(&r).unwrap().options.leaves, ["pad"]);
        let answer: serde_json::Value =
            serde_json::from_str(&solve(&r, &server, &LastSolve::default()).unwrap()).unwrap();
        let children = answer["document"]["levels"][0]["children"].as_array().unwrap();
        let child = children.iter().find(|c| c["instance"] == "X1").unwrap();
        assert_eq!(child["bound"]["entry"], "/units/cell.sp");
        assert_eq!(child["bound"]["definition"], "comparator");
    }

    #[test]
    fn unit_lists_are_optional_but_checked_when_present() {
        let mut input = serde_json::json!({ "entry": "/top.sp", "files": { "/top.sp": "* top\n.end\n" } });
        for key in ["bindings", "leaves"] {
            let request: Request = serde_json::from_value(input.clone()).unwrap();
            assert!(request.bindings.is_empty() && request.leaves.is_empty());
            for invalid in [serde_json::Value::Null, serde_json::json!({}), serde_json::json!([{}])] {
                input[key] = invalid;
                assert!(serde_json::from_value::<Request>(input.clone()).is_err());
            }
            input[key] = serde_json::json!([]);
        }
        assert!(serde_json::from_value::<Request>(input).is_ok());
    }

    #[test]
    fn a_file_is_read_in_the_format_the_page_set_for_it() {
        let (_client, server) = pair();
        // Spectre written in a .sp file, which its lines tell; read as SPICE, its nets are `(a` and `0)`
        let text = "* t\nr1 (a 0) resistor r=1k\n";
        let nets = |r: &Request| {
            let json: serde_json::Value =
                serde_json::from_str(&solve(r, &server, &LastSolve::default()).unwrap()).unwrap();
            let mut nets: Vec<String> = json["document"]["objects"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|o| o["kind"] == "net")
                .map(|o| o["name"].as_str().unwrap().to_string())
                .collect();
            nets.sort();
            (nets, json["document"]["files"][0]["format"].as_str().map(str::to_string))
        };
        let mut r = request("/top.sp", text);
        r.formats.insert("/top.sp".into(), "spice".into());
        assert_eq!(nets(&r).1.as_deref(), Some("spice"));
        assert!(nets(&r).0.iter().any(|n| n.contains('(')), "{:?}", nets(&r).0);
        r.formats.clear();
        assert_eq!(nets(&r).1.as_deref(), Some("spectre"));
        assert!(!nets(&r).0.iter().any(|n| n.contains('(') || n.contains(')')), "{:?}", nets(&r).0);
    }

    #[test]
    fn a_level_solved_with_its_file_comes_back_as_the_reading_of_that_file() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", "* top\n.include \"cells.inc\"\nX1 a b cell\nR9 b 0 1k\n.end\n");
        r.context.files.insert("/cells.inc".into(), "* cells\n.subckt cell p n\nR1 p m 1k\nR2 m n 1k\n.ends\n".into());
        r.level = Some("cell".into());
        let solved = |r: &Request| -> serde_json::Value {
            serde_json::from_str(&solve(r, &server, &LastSolve::default()).unwrap()).unwrap()
        };
        let titles = |json: &serde_json::Value| -> Vec<String> {
            json["document"]["levels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["title"].as_str().unwrap().to_string())
                .collect()
        };
        // the whole document, as without the file
        let whole = solved(&r);
        assert!(whole["document"].get("file").is_none());
        assert!(titles(&whole).len() > 1, "{:?}", titles(&whole));
        // the file the level is written in: that file's reading, its levels alone
        r.file = Some("cells.inc".into());
        let one = solved(&r);
        assert_eq!(one["document"]["file"], "cells.inc");
        assert_eq!(titles(&one), ["cell"]);
        assert_eq!(one["files"], whole["files"]);
    }

    #[test]
    fn a_netlist_is_solved_in_memory_and_the_document_and_the_report_come_back() {
        let (_client, server) = pair();
        let text = "R1 a b 1k\nR2 b 0 1k\n* @RNL(type=\"header\") { @VERSION(\"0.3\") }\n* @RNL { {#R1 #R2} @ALIGN(\"y\") }\n.end\n";
        let last = LastSolve::default();
        let answer = solve(&request("/top.sp", text), &server, &last).unwrap();
        let json: serde_json::Value = serde_json::from_str(&answer).unwrap();
        assert!(json["document"]["levels"].as_array().is_some_and(|l| !l.is_empty()));
        assert!(json["report"]["levels"].as_array().is_some());
        // kept for Save Solved Copy As, as the desktop keeps it
        assert_eq!(last.get(json["solve_id"].as_str().unwrap()).unwrap().copy.entry, "/top.sp");
    }

    #[test]
    fn a_solve_reads_the_library_and_auto_include_as_the_pages_build() {
        let (_client, server) = pair();
        let top = "* top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
X1 a 0 cell
X2 a 0 part
.include part.inc
.end
";
        let mut r = request("/w/top.sp", top);
        r.context.files.insert(
            "/<pool>/lib/cell.inc".into(),
            "* cell
.subckt cell a b
R1 a b 1k
.ends
"
            .into(),
        );
        r.context.files.insert(
            "/P/part.inc".into(),
            "* part
.subckt part a b
R1 a b 1k
.ends
"
            .into(),
        );
        r.context.pool = vec!["/<pool>/lib/cell.inc".into()];
        r.context.library_prefix = "/<pool>".into();
        r.context.search_paths = vec!["/P".into()];
        let read = |r: &Request| {
            let json: serde_json::Value =
                serde_json::from_str(&solve(r, &server, &LastSolve::default()).unwrap()).unwrap();
            let files = json["document"]["files"].as_array().unwrap().clone();
            let has = |name: &str| files.iter().any(|f| f["path"].as_str().unwrap().ends_with(name));
            (has("cell.inc"), has("part.inc"))
        };
        // a bare include from a PATH folder; a subcircuit from the Library with Auto Include, not without
        assert_eq!(read(&r), (false, true));
        r.context.auto_include = true;
        assert_eq!(read(&r), (true, true));
    }

    #[test]
    fn solve_keeps_package_registration_separate_from_format_selection() {
        use rnl_runtime::source::Provider;
        let path = "/other/pdk.rnl";
        let mut input = serde_json::json!({
            "entry": "/top.sp", "files": {"/top.sp": "* top\n.end\n", (path): "* package"},
            "formats": {(path): "rnl"}
        });
        let check = |body: &serde_json::Value, registered| {
            let request: Request = serde_json::from_value(body.clone()).unwrap();
            let prepared = prepare(&request).unwrap();
            assert_eq!(prepared.options.formats[path], "rnl");
            assert_eq!(prepared.files.registers_package(path), registered);
        };
        check(&input, true);
        input["registered_packages"] = serde_json::json!([]);
        check(&input, false);
        input["registered_packages"] = serde_json::json!(["/unused.rnl"]);
        check(&input, false);
        input["registered_packages"] = serde_json::json!([path]);
        check(&input, true);
    }

    #[test]
    fn solve_uses_the_flat_build_context_without_a_disk_fallback() {
        use rnl_runtime::source::Provider;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("private.inc");
        std::fs::write(&path, "* private").unwrap();
        let local = crate::files::page_path(&path);
        let request: Request = serde_json::from_value(serde_json::json!({
            "entry":"/board.sp", "files":{"/board.sp":"* top\n.end\n","/parts/a.inc":"* part"},
            "base_dirs":{"/board.sp":"/parts"},
            "include_redirects":{"/board.sp":{"alias.inc":{"kind":"direct","to":"/parts/a.inc"}}},
            "search_paths":[crate::files::page_path(dir.path())]
        }))
        .unwrap();
        let files = prepare(&request).unwrap().files;
        assert_eq!(files.base_dir("/board.sp").as_deref(), Some("/parts"));
        assert_eq!(files.redirect_include("/board.sp", "alias.inc", None).unwrap().path, "/parts/a.inc");
        assert!(files.read(&local).is_none());
        // Search paths generate candidate names even when there is no text in the snapshot.
        let candidates = files.include_candidates("private.inc");
        assert!(candidates.contains(&local));
        assert!(candidates.iter().all(|path| files.read(path).is_none()));
    }

    #[test]
    fn a_request_without_its_entry_or_with_a_path_that_climbs_is_refused() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", "R1 a b 1k\n.end\n");
        r.entry = "/other.sp".into();
        assert!(solve(&r, &server, &LastSolve::default()).is_err());
        let mut r = request("/a/../top.sp", "R1 a b 1k\n.end\n");
        assert!(solve(&r, &server, &LastSolve::default()).is_err());
        r.entry = "top.sp".into();
        assert!(solve(&r, &server, &LastSolve::default()).is_err());
    }

    #[test]
    fn a_solver_setting_that_is_wrong_is_an_error_in_the_solvers_words() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", "R1 a b 1k\n.end\n");
        r.config = "grid=0".into();
        let error = solve(&r, &server, &LastSolve::default()).unwrap_err();
        assert!(error.contains("the grid must be a number above 0"), "{error}");
    }

    #[test]
    fn the_table_of_settings_and_the_check_are_the_solvers() {
        let table = table();
        assert_eq!(table["version"], 2);
        assert!(table["settings"].as_array().is_some_and(|s| s.iter().any(|row| row["key"] == "grid")));
        // settings that do: ok, and each says where it comes from
        let checked = check(&Check { config: "grid=2,spacing_x=3".into() }).unwrap();
        assert_eq!(checked["ok"], true);
        assert_eq!(checked["levels"][0]["settings"]["grid"]["from"], "command-line");
        // settings that do not: not ok, and the error says which setting
        let checked = check(&Check { config: "grid=0".into() }).unwrap();
        assert_eq!(checked["ok"], false);
        assert_eq!(checked["levels"][0]["errors"][0]["key"], "grid");
    }

    /// The lines a streamed solve of `request` tells, read as the page reads them.
    fn streamed(request: &Request) -> Vec<serde_json::Value> {
        use std::io::Read;
        let (mut client, mut server) = pair();
        let prepared = prepare(request).unwrap();
        // (on a thread: the answer is larger than the connection holds until it is read)
        let writer = std::thread::spawn(move || stream(prepared, &mut server, &LastSolve::default()).unwrap());
        let mut text = String::new();
        client.read_to_string(&mut text).unwrap();
        writer.join().unwrap();
        text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    const HIERARCHY: &str = include_str!("../../../tests/conformance/cases-0.4/from-0.2/04-hierarchy.sp");

    #[test]
    fn a_streamed_solve_tells_its_events_and_then_the_result() {
        let mut r = request("/top.sp", HIERARCHY);
        r.stream = true;
        let lines = streamed(&r);
        assert_eq!(lines[0]["event"], "run");
        assert_eq!(lines[0]["levels"], 2);
        assert!(lines.iter().any(|l| l["event"] == "level"));
        assert!(lines.iter().filter(|l| l["event"] == "level-done").count() >= 2);
        let last = lines.last().unwrap();
        assert!(last["result"]["document"]["levels"].as_array().is_some_and(|l| !l.is_empty()));
        assert!(last["result"]["report"]["levels"].as_array().is_some());
        // the events come before the result, which is the last line
        assert_eq!(lines.iter().filter(|l| l.get("result").is_some()).count(), 1);
    }

    #[test]
    fn the_whole_files_time_is_a_positive_number_or_none() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", "R1 a b 1k\n.end\n");
        r.timeall = Some(60.0);
        assert!(solve(&r, &server, &LastSolve::default()).is_ok());
        for bad in [0.0, -3.0, f64::INFINITY] {
            r.timeall = Some(bad);
            let error = solve(&r, &server, &LastSolve::default()).unwrap_err();
            assert!(error.contains("timeall must be a positive number"), "{bad}: {error}");
        }
    }

    #[test]
    fn a_respace_is_a_preview_with_its_mode_and_leaves_a_level_without_a_record() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", HIERARCHY);
        r.config = "spacing_x=3".into();
        r.respace = true;
        let json: serde_json::Value =
            serde_json::from_str(&solve(&r, &server, &LastSolve::default()).unwrap()).unwrap();
        assert_eq!(json["report"]["mode"], "respace");
        // (no level of this netlist has a record of the solver to respace from: each is left as it is, with the reason)
        assert!(
            json["report"]["notes"].as_array().is_some_and(|n| n
                .iter()
                .any(|t| t.as_str().is_some_and(|t| t.contains("not solved") && t.contains("no hash")))),
            "{}",
            json["report"]["notes"]
        );
        // and a solve says it is one
        r.respace = false;
        let json: serde_json::Value =
            serde_json::from_str(&solve(&r, &server, &LastSolve::default()).unwrap()).unwrap();
        assert_eq!(json["report"]["mode"], "solve");
    }

    #[test]
    fn a_level_given_by_its_title_is_the_only_one_solved() {
        let mut r = request("/top.sp", HIERARCHY);
        r.stream = true;
        r.level = Some("amp".into());
        let lines = streamed(&r);
        assert_eq!(lines[0]["levels"], 1);
        let titles: Vec<_> =
            lines.iter().filter(|l| l["event"] == "level").map(|l| l["title"].as_str().unwrap().to_string()).collect();
        // (the same level may be told more than once)
        assert!(!titles.is_empty() && titles.iter().all(|t| t == "amp"), "{titles:?}");
        assert!(lines.last().unwrap().get("result").is_some());
        // an empty title is none
        r.level = Some(String::new());
        assert_eq!(streamed(&r)[0]["levels"], 2);
    }

    #[test]
    fn a_solve_that_fails_after_its_first_line_ends_with_the_error() {
        let mut r = request("/top.sp", HIERARCHY);
        r.stream = true;
        r.level = Some("no such level".into());
        let lines = streamed(&r);
        let last = lines.last().unwrap();
        assert!(last["error"].as_str().is_some_and(|e| !e.is_empty()), "{last}");
    }

    #[test]
    fn the_answer_to_a_request_without_stream_is_the_result_alone_and_takes_a_level() {
        let (_client, server) = pair();
        let mut r = request("/top.sp", HIERARCHY);
        r.level = Some("amp".into());
        let json: serde_json::Value =
            serde_json::from_str(&solve(&r, &server, &LastSolve::default()).unwrap()).unwrap();
        assert_eq!(json["report"]["levels"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_service_says_what_it_is() {
        let i = info();
        assert_eq!(i["service"], "rnl-solver");
        assert!(i["version"].as_str().unwrap().starts_with("rnl "));
    }
}
