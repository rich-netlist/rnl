//! The Solve menu (decision 0010): the netlist solved as `rnl solve` solves it, without its records
//! of the solver, with the options the user set in Solve > Settings, in memory on a thread of its
//! own, its progress sent to the page, and cancelled at the user's word; the result drawn as a
//! preview; and a copy of the files solved saved where the user says. The core does the work
//! (`rnl_solve::preview`); nothing here writes a file the viewer opened.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rnl_runtime::source::MemoryProvider;
use rnl_solve::preview::{one_file, preview_progress, respace, save_copy_with_encoding, Copy, Report, StoppableClock};
use rnl_solve::progress::Event;
use rnl_solve::solve::{check_settings, SolveOptions, ToolSettings};
use rnl_solver::SolverOptions;
use serde::{Deserialize, Serialize};
use tauri::{Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use crate::files::{self, Edits};

/// The solve under way, and the last one shown, whose files a copy saves.
#[derive(Clone, Default)]
pub struct Solves {
    /// The stop of the solve under way, if any.
    running: Arc<Mutex<Option<Arc<AtomicBool>>>>,
    /// What a copy of the last solve shown saves.
    last: Arc<Mutex<Option<SavedCopy>>>,
}

impl Solves {
    /// The files the last solve shown wrote, as a provider to lay over the files as they are; none
    /// before any solve.
    pub fn written(&self) -> Result<Option<MemoryProvider>, String> {
        let last = self.last.lock().map_err(|e| e.to_string())?;
        Ok(last.as_ref().map(|saved| {
            let mut written = MemoryProvider::new();
            for file in &saved.copy.files {
                written.insert(&file.path, &file.text);
            }
            written
        }))
    }
}

/// A copy and its source provenance: a memory source has UTF-8 text and no original disk bytes.
#[derive(Clone)]
struct SavedCopy {
    copy: Copy,
    in_memory: bool,
}

/// What a solve gives the page: the netlist drawn as solved, and the report. A level solved in its
/// own file (`Settings::file`) is that file's Document, shaped as the reading of that file alone
/// (`rnl_solve::preview::Preview::shown`).
#[derive(Serialize)]
pub struct Solved {
    document: serde_json::Value,
    report: Report,
    // A per-file Document omits inactive texts. Send the exact write set, including mixed line endings.
    files: std::collections::BTreeMap<String, String>,
}

/// The solver's settings as the page gives them (Solve > Settings): `config` are the settings that
/// differ from the defaults, written as RNL named parameters as `rnl solve --solver-config` takes
/// them, such as `spacing_x=3,grid=2`. `timeall` is the seconds that all levels of a time limit share
/// (`rnl solve --timeall`), none for each level's own. `level` is the title of the one level to solve, the circuit
/// shown; none solves every level (Solve > Solve All Circuits). `file`, with `level`, is the file of the document the
/// level is written in, as the document names it, when the page shows that file read alone: only that file is read for
/// the level, and the preview is that file's (`rnl solve --file`). `respace` draws each level where the record of the
/// solver in the file last put its objects, spaced again as `config` says, nothing searched (Solve > Respace). None
/// given, or an empty text, are the defaults of `rnl solve`.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default)]
    config: String,
    #[serde(default)]
    timeall: Option<f64>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    file: Option<String>,
    #[serde(default)]
    respace: bool,
}

impl Settings {
    /// The whole file's time: a positive number of seconds, or none.
    fn total_seconds(&self) -> Result<Option<f64>, String> {
        match self.timeall {
            Some(s) if !s.is_finite() || s <= 0.0 => Err("timeall must be a positive number of seconds".into()),
            other => Ok(other),
        }
    }

    /// The defaults with these settings over them, as `rnl solve` reads `--solver-config`: a key the
    /// solver does not have, or a value that does not do, is an error that says why.
    fn solver(&self) -> Result<SolverOptions, String> {
        SolverOptions::default().with_config(&self.config)
    }
}

/// The table of the solver's settings, which the settings dialog is drawn from: the page keeps no
/// key, bound or default of its own (docs/solver-settings-table.md).
#[tauri::command]
pub fn solver_table() -> serde_json::Value {
    rnl_solve::solver_table::settings_table_json()
}

/// What `rnl solve --check --json` says of settings written as RNL named parameters, with no file:
/// one level, with each setting in effect and the problems of each, by key. Err when the text does
/// not read at all.
#[tauri::command]
pub fn check_solver_settings(config: String) -> Result<serde_json::Value, String> {
    let checked =
        check_settings(None, &MemoryProvider::new(), &SolveOptions::default(), &[ToolSettings::Config(config)])?;
    serde_json::to_value(checked).map_err(|e| e.to_string())
}

fn preview_options(
    settings: &Settings,
    include_std: Option<bool>,
    formats: Option<crate::formats::Formats>,
    unit: Option<&crate::units::Unit>,
) -> Result<SolveOptions, String> {
    Ok(SolveOptions {
        include_std: include_std.unwrap_or(false),
        level: settings.level.clone().filter(|title| !title.is_empty()),
        file: settings.file.clone().filter(|file| !file.is_empty()),
        solver: settings.solver()?,
        total_seconds: settings.total_seconds()?,
        formats: formats.unwrap_or_default(),
        bindings: unit.map(crate::units::Unit::bindings).unwrap_or_default(),
        leaves: unit.map(|u| u.leaves.clone()).unwrap_or_default(),
        ..SolveOptions::default()
    })
}

/// Solve the netlist the page shows, a file by its path or a text held in memory as the file
/// `name`, and give it drawn as solved, nothing written; a unit of a library read in place with its
/// bindings, leaves and library folders, as it is drawn (units.rs). The page is told of every step of the solve
/// as it goes, as the events of docs/solver-progress.md (`solve-progress`); a solve started while
/// another runs stops that one first.
#[tauri::command]
// Tauri injects the window and managed state alongside the separate IPC arguments.
#[allow(clippy::too_many_arguments)]
pub async fn solve_preview(
    window: WebviewWindow,
    solves: State<'_, Solves>,
    preferences: State<'_, crate::settings::Settings>,
    library: State<'_, crate::library::Library>,
    auto_include: Option<bool>,
    include_std: Option<bool>,
    pool: Option<Vec<String>>,
    path: Option<String>,
    name: Option<String>,
    text: Option<String>,
    settings: Option<Settings>,
    edits: Option<Edits>,
    formats: Option<crate::formats::Formats>,
    unit: Option<crate::units::Unit>,
    context: Option<serde_json::Value>,
    remote: Option<bool>,
) -> Result<Solved, String> {
    let paths = preferences.paths()?;
    let library = library.snapshot()?;
    let pool = pool.unwrap_or_default();
    let is_remote = remote.unwrap_or(false);
    let in_memory = path.is_none() || is_remote;
    let settings = settings.unwrap_or_default();
    let spaced = settings.respace;
    let options = preview_options(&settings, include_std, formats, unit.as_ref())?;
    let stop = Arc::new(AtomicBool::new(false));
    if let Some(before) = solves.running.lock().map_err(|e| e.to_string())?.replace(stop.clone()) {
        before.store(true, Ordering::Relaxed);
    }
    let solves = solves.inner().clone();
    let running = stop.clone();
    let shown = tauri::async_runtime::spawn_blocking(move || {
        let watch = |event: &Event| {
            let _ = window.emit("solve-progress", event);
            !running.load(Ordering::Relaxed)
        };
        let clock = StoppableClock::new(running.clone());
        let solve = |entry: &str, files: &dyn rnl_runtime::source::Provider| -> Result<_, String> {
            let shown = if spaced {
                respace(entry, files, &options, &clock, &watch)
            } else {
                preview_progress(entry, files, &options, &clock, &watch)
            }?;
            let extra = shown.copy.folder_entry(files, &options)?;
            Ok((shown, extra))
        };
        if is_remote {
            let entry = path
                .or_else(|| name.as_ref().map(|n| format!("/{n}")))
                .ok_or_else(|| "nothing to solve: open a netlist first".to_string())?;
            let held = match text {
                Some(text) => files::held_text(&entry, &text, &edits.unwrap_or_default()),
                None => files::held(&entry, &edits.unwrap_or_default()),
            };
            let ctx: rnl_view::BuildContext = match context {
                Some(val) => serde_json::from_value(val).map_err(|e| format!("invalid build context: {e}"))?,
                None => rnl_view::BuildContext::default(),
            };
            let opened = ctx.open(&options.formats);
            let layered = files::layered(&held, &opened);
            return solve(&entry, &layered);
        }
        let disk = crate::units::Unit::provider(unit.as_ref(), &paths);
        let disk = rnl_runtime::source::FilePool { files: &disk, paths: &pool };
        let opened = match context {
            Some(val) => {
                let ctx: rnl_view::BuildContext =
                    serde_json::from_value(val).map_err(|e| format!("invalid build context: {e}"))?;
                Some(ctx.open(&options.formats))
            }
            None => None,
        };
        match (path, name, text) {
            (Some(path), _, _) => {
                let path = std::path::absolute(&path).map_err(|e| format!("{path}: {e}"))?;
                let entry = path.to_string_lossy().into_owned();
                // the text applied is what is solved, over the files on disk
                let held = files::held(&entry, &edits.unwrap_or_default());
                let layered = match &opened {
                    Some(ctx) => rnl_runtime::source::Layered { layers: vec![&held, ctx, &disk] },
                    None => files::layered(&held, &disk),
                };
                let index = library.with_edits(&held, &layered);
                let files = rnl_view::LibraryProvider {
                    files: &layered,
                    index: &index,
                    enabled: auto_include.unwrap_or(false),
                };
                solve(&entry, &files)
            }
            (None, Some(name), Some(text)) => {
                let entry = format!("/{name}");
                let held = files::held_text(&entry, &text, &edits.unwrap_or_default());
                let layered = match &opened {
                    Some(ctx) => rnl_runtime::source::Layered { layers: vec![&held, ctx, &disk] },
                    None => files::layered(&held, &disk),
                };
                let index = library.with_edits(&held, &layered);
                let files = rnl_view::LibraryProvider {
                    files: &layered,
                    index: &index,
                    enabled: auto_include.unwrap_or(false),
                };
                solve(&entry, &files)
            }
            _ => Err("nothing to solve: open a netlist first".to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    // this solve is no longer the one under way, unless another began meanwhile
    if let Ok(mut running) = solves.running.lock() {
        if running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &stop)) {
            *running = None;
        }
    }
    let (shown, extra) = shown?;
    hold_preview(&solves, shown, extra, in_memory)
}

/// Only Save Solved Copy gets the additional entry of a child-only solve.
fn hold_preview(
    solves: &Solves,
    mut shown: rnl_solve::preview::Preview,
    extra: Option<rnl_solve::solve::SolvedFile>,
    in_memory: bool,
) -> Result<Solved, String> {
    let document = serde_json::to_value(shown.shown()).map_err(|e| e.to_string())?;
    let files = shown.copy.written_by(&Default::default());
    shown.copy.files.extend(extra);
    *solves.last.lock().map_err(|e| e.to_string())? = Some(SavedCopy { copy: shown.copy, in_memory });
    Ok(Solved { document, report: shown.report, files })
}

/// Stop the solve under way, if any: it gives back the word that it was cancelled.
#[tauri::command]
pub fn cancel_solve(solves: State<'_, Solves>) {
    if let Ok(running) = solves.running.lock() {
        if let Some(stop) = running.as_ref() {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// Save a copy of the last solve shown where the user says: a file for a netlist that reads no
/// other file, else a folder, which gets every file written and read, in their places. A place
/// that would replace a file that was read is refused. None when the dialog is cancelled; else
/// what was saved ([`SavedSolve`]), which the page says in the user's language.
#[tauri::command]
pub async fn save_solved_copy(
    window: WebviewWindow,
    solves: State<'_, Solves>,
    encoding: Option<rnl_files::codec::OutputEncoding>,
) -> Result<Option<SavedSolve>, String> {
    let run = solves.last.lock().map_err(|e| e.to_string())?.clone();
    let Some(SavedCopy { copy: run, in_memory }) = run else {
        return Err("solve the netlist first: there is no solve to save".to_string());
    };
    // A clipboard source has no original bytes. Preserve means its native UTF-8 text; a named
    // disk source must remain distinguishable from one that has disappeared since the preview.
    let encoding = if in_memory { rnl_files::codec::OutputEncoding::Utf8 } else { encoding.unwrap_or_default() };
    let entry = PathBuf::from(&run.entry);
    let dialog = window.dialog().file().set_parent(&window);
    let dialog = match entry.parent().filter(|p| p.is_dir()) {
        Some(dir) => dialog.set_directory(dir),
        None => dialog,
    };
    let one = one_file(&run);
    let title = if one {
        crate::menu::text(window.app_handle(), "Save Solved Copy As")
    } else {
        crate::menu::text(window.app_handle(), "Save the Solved Files Into a Folder")
    };
    let dialog = dialog.set_title(title);
    let chosen = tauri::async_runtime::spawn_blocking(move || {
        if one {
            dialog.set_file_name(copy_name(&entry)).blocking_save_file()
        } else {
            dialog.blocking_pick_folder()
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some(chosen) = chosen else { return Ok(None) };
    let to = chosen.into_path().map_err(|e| e.to_string())?;
    let saved =
        tauri::async_runtime::spawn_blocking(move || save_copy_with_encoding(&run, &to, encoding).map(|w| (w, to)))
            .await
            .map_err(|e| e.to_string())??;
    Ok(Some(SavedSolve::of(&saved.0, &saved.1)))
}

/// Save the last solve to a checked agent path, with the same copy rules as the local program.
#[tauri::command]
pub async fn agent_save_solved(
    solves: State<'_, Solves>,
    scope: State<'_, crate::agent::Scope>,
    to: String,
    encoding: rnl_files::codec::OutputEncoding,
    overwrite: bool,
) -> Result<serde_json::Value, String> {
    let Some(SavedCopy { copy, in_memory }) = solves.last.lock().map_err(|e| e.to_string())?.clone() else {
        return Err("solve the netlist first: there is no solve to save".into());
    };
    let roots = scope.0.clone();
    let encoding = if in_memory { rnl_files::codec::OutputEncoding::Utf8 } else { encoding };
    tauri::async_runtime::spawn_blocking(move || {
        use rnl_viewer_serve::SavedSolve;
        Ok(match rnl_viewer_serve::save_solved(&roots, &copy, Path::new(&to), encoding, overwrite)? {
            SavedSolve::Saved { to, written, copied } => {
                serde_json::json!({ "to": rnl_files::path_str(&to), "written": written, "copied": copied })
            }
            SavedSolve::Exists(path) => serde_json::json!({ "exists": rnl_files::path_str(&path) }),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The name a copy of one file is offered under: the file's, with `-solved` before its extension.
fn copy_name(entry: &Path) -> String {
    let stem = entry.file_stem().map_or("netlist".into(), |s| s.to_string_lossy().into_owned());
    match entry.extension() {
        Some(ext) => format!("{stem}-solved.{}", ext.to_string_lossy()),
        None => format!("{stem}-solved"),
    }
}

/// What a Save Solved Copy saved, for the page to say: where (`to`, the file of a netlist that
/// reads no other file, else the folder), how many solved files were written there, and how many
/// other files read by the netlist were copied beside them. One file written and none copied is
/// the solved copy saved as `to`.
#[derive(Serialize, Debug, PartialEq)]
pub struct SavedSolve {
    to: String,
    written: usize,
    copied: usize,
}

impl SavedSolve {
    fn of(w: &rnl_solve::solve::Writing, to: &Path) -> Self {
        SavedSolve { to: to.display().to_string(), written: w.written.len(), copied: w.copied.len() }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rnl_solver::SolverOptions;
    use serde_json::json;

    use super::{check_solver_settings, copy_name, solver_table, SavedCopy, SavedSolve, Settings, Solves};

    #[test]
    fn a_saved_copy_is_told_to_the_page_as_where_and_how_many() {
        let saved = SavedSolve { to: "/w/out".into(), written: 2, copied: 1 };
        assert_eq!(serde_json::to_value(&saved).unwrap(), json!({ "to": "/w/out", "written": 2, "copied": 1 }));
    }

    #[test]
    fn the_standard_choice_reaches_the_preview_and_its_saved_copy() {
        use rnl_runtime::source::MemoryProvider;
        use rnl_solve::preview::preview;
        use rnl_solve::solve::WallClock;

        let text = "* top\nR1 a b 1k\nC1 b 0 2p\n.end\n";
        let files = MemoryProvider::new().with("/w/top.sp", text);
        for choice in [None, Some(false), Some(true)] {
            let options = super::preview_options(&Settings::default(), choice, None, None).unwrap();
            let result = preview("/w/top.sp", &files, &options, &WallClock::new(), &|_| true).unwrap();
            let solves = Solves::default();
            let page = super::hold_preview(&solves, result, None, false).unwrap();
            let written = &page.files["/w/top.sp"];
            assert_eq!(written.contains("@USE-PACKAGE"), choice == Some(true));
            assert_eq!(&solves.last.lock().unwrap().as_ref().unwrap().copy.files[0].text, written);
        }
    }

    #[test]
    fn the_page_gets_the_texts_of_the_solved_copy_with_their_line_endings() {
        use rnl_runtime::source::MemoryProvider;
        use rnl_solve::preview::preview;
        use rnl_solve::solve::{SolveOptions, WallClock};

        let top = "* top\r\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
                   .include cell.inc\nX1 a b cell\nR1 a b 2k\n.end\n";
        let files = MemoryProvider::new()
            .with("/w/top.sp", top)
            .with("/w/cell.inc", "* cell\r\n.subckt cell a b\r\nR2 a b 1k\r\n.ends\r\n");
        let result = preview("/w/top.sp", &files, &SolveOptions::default(), &WallClock::new(), &|_| true).unwrap();
        let solves = Solves::default();
        let page = super::hold_preview(&solves, result, None, false).unwrap();
        let last = solves.last.lock().unwrap();
        let copy = &last.as_ref().unwrap().copy;
        assert_eq!(page.files.len(), 2);
        for file in &copy.files {
            assert_eq!(page.files[&file.path], file.text);
        }
        assert!(page.files["/w/top.sp"].starts_with("* top\r\n"));
        assert!(page.files["/w/cell.inc"].contains("1k\r\n"));
    }

    /// Export Image draws a preview from the files the last solve wrote: there are none before a
    /// solve, and after one they are what a read of that file gives, not the file as written.
    #[test]
    fn the_files_the_last_solve_wrote_are_held_for_export_image() {
        use rnl_runtime::source::Provider;
        use rnl_solve::preview::Copy;
        use rnl_solve::solve::SolvedFile;

        let solves = Solves::default();
        assert!(solves.written().unwrap().is_none());
        let copy = Copy {
            entry: "/w/amp.sp".into(),
            files: vec![SolvedFile { path: "/w/amp.sp".into(), text: "solved text".into() }],
            read: vec![],
        };
        *solves.last.lock().unwrap() = Some(SavedCopy { copy, in_memory: false });
        let written = solves.written().unwrap().unwrap();
        assert_eq!(written.read("/w/amp.sp").as_deref(), Some("solved text"));
        assert_eq!(written.read("/w/other.sp"), None);
    }

    /// The settings the page gives: none, or an empty text, are the defaults of `rnl solve`; a text
    /// is read over them as `--solver-config` reads it.
    #[test]
    fn the_settings_the_page_gives() {
        let given = |v: serde_json::Value| serde_json::from_value::<Settings>(v).unwrap().solver();
        assert_eq!(Settings::default().solver(), Ok(SolverOptions::default()));
        assert_eq!(given(json!({})), Ok(SolverOptions::default()));
        assert_eq!(given(json!({ "config": "" })), Ok(SolverOptions::default()));
        let set = given(json!({ "config": "spacing_x=3,grid=false,astar_expansions=7,report_hints=true" })).unwrap();
        // the settings given are the tool's overrides, which the solve applies over the file's own
        let keys: Vec<_> = set.settings.overrides.iter().map(|s| s.key.as_str()).collect();
        assert_eq!(keys, ["astar_expansions", "grid", "report_hints", "spacing_x"]);
        let set = given(json!({ "config": "objectives=\"overlaps+misleading*2~0.5,crowding\"" })).unwrap();
        assert_eq!(set.settings.overrides.len(), 1);
        assert_eq!(set.settings.overrides[0].key, "objectives");
        // what does not read says why, in the solver's words, and so does the check, by the key
        for (text, key, why) in [
            ("grid=0", "grid", "the grid must be a number above 0"),
            ("tolerance=\"x\"", "tolerance", "must be a finite number"),
            ("objectives=\"beauty\"", "objectives", "beauty"),
        ] {
            let e = given(json!({ "config": text })).unwrap_err();
            assert!(e.contains(why), "{text}: {e}");
            let checked = check_solver_settings(text.to_string()).unwrap();
            assert_eq!(checked["ok"], json!(false), "{text}");
            let errors = checked["levels"][0]["errors"].as_array().unwrap();
            assert!(errors.iter().any(|p| p["key"] == json!(key)), "{text}: {errors:?}");
        }
        // a key the solver does not have is a warning of the check: nothing is refused, and the key says which
        let checked = check_solver_settings("speed=3".to_string()).unwrap();
        assert_eq!(checked["ok"], json!(true));
        assert_eq!(checked["levels"][0]["warnings"][0]["key"], json!("speed"));
        let checked = check_solver_settings(String::new()).unwrap();
        assert_eq!(checked["ok"], json!(true));
        let checked = check_solver_settings("grid=2,spacing_x=3".to_string()).unwrap();
        assert_eq!(checked["ok"], json!(true));
        assert_eq!(checked["levels"][0]["settings"]["spacing_x"]["from"], json!("command-line"));
    }

    /// The dialog is drawn from the table the solver gives; the page keeps nothing of it itself.
    #[test]
    fn the_table_the_dialog_is_drawn_from_is_the_solvers() {
        let t = solver_table();
        assert_eq!(t["version"], json!(2));
        let keys: Vec<&str> = t["settings"].as_array().unwrap().iter().map(|s| s["key"].as_str().unwrap()).collect();
        for key in ["spacing_x", "objectives", "grid", "limit", "seconds", "report_hints"] {
            assert!(keys.contains(&key), "{key}");
        }
        let o = SolverOptions::default();
        let grid = t["settings"].as_array().unwrap().iter().find(|s| s["key"] == "grid").unwrap();
        // the table writes a whole number as an integer
        assert_eq!(grid["default"].as_f64(), o.grid);
        assert!(!t["objectives"].as_array().unwrap().is_empty());
        assert!(!t["groups"].as_array().unwrap().is_empty());
    }

    /// The whole file's time is a positive number of seconds, or none.
    #[test]
    fn the_whole_files_time_is_a_positive_number_or_none() {
        let time = |v: serde_json::Value| serde_json::from_value::<Settings>(v).unwrap().total_seconds();
        assert_eq!(time(json!({})), Ok(None));
        assert_eq!(time(json!({ "timeall": null })), Ok(None));
        assert_eq!(time(json!({ "timeall": 90 })), Ok(Some(90.0)));
        assert!(time(json!({ "timeall": 0 })).is_err());
        assert!(time(json!({ "timeall": -1 })).is_err());
    }

    /// A respace is asked for by the page, and a solve is the default.
    #[test]
    fn a_respace_is_asked_for_by_the_page() {
        let respace = |v: serde_json::Value| serde_json::from_value::<Settings>(v).unwrap().respace;
        assert!(!respace(json!({})));
        assert!(!respace(json!({ "respace": false })));
        assert!(respace(json!({ "config": "spacing_x=2", "respace": true })));
    }

    /// The circuit shown is solved alone when the page names it; none, or an empty title, solve every one.
    #[test]
    fn a_level_is_given_by_its_title() {
        let level = |v: serde_json::Value| serde_json::from_value::<Settings>(v).unwrap().level;
        assert_eq!(level(json!({})), None);
        assert_eq!(level(json!({ "config": "", "level": null })), None);
        assert_eq!(level(json!({ "level": "amp" })).as_deref(), Some("amp"));
    }

    #[test]
    fn a_copy_is_offered_beside_its_file_with_solved_in_its_name() {
        assert_eq!(copy_name(Path::new("D:/w/amp.sp")), "amp-solved.sp");
        assert_eq!(copy_name(Path::new("/w/top")), "top-solved");
    }
}
