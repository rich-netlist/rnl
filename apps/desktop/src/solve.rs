//! The Solve menu (decision 0010): the netlist solved as `rnl solve` solves it, without its records
//! of the solver, with the options the user set in Solve > Settings, in memory on a thread of its
//! own, its progress sent to the page, and cancelled at the user's word; the result drawn as a
//! preview; and a copy of the files solved saved where the user says. The core does the work
//! (`rnl_solve::preview`); nothing here writes a file the viewer opened.

use std::collections::BTreeMap;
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

use crate::files::Edits;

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

/// A copy and its source provenance: a memory or remote source has UTF-8 text snapshots and never
/// reads original source paths from disk when saving solved copies.
#[derive(Clone)]
struct SavedCopy {
    copy: Copy,
    in_memory: bool,
    snapshots: BTreeMap<String, String>,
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
    remote: bool,
    unit: Option<&crate::units::Unit>,
    bindings: Option<&[rnl_view::RequestBinding]>,
    leaves: Option<&[String]>,
) -> Result<SolveOptions, String> {
    let (resolved_bindings, resolved_leaves) =
        crate::reading::resolve_bindings_and_leaves(remote, unit, bindings, leaves);
    Ok(SolveOptions {
        include_std: include_std.unwrap_or(false),
        level: settings.level.clone().filter(|title| !title.is_empty()),
        file: settings.file.clone().filter(|file| !file.is_empty()),
        solver: settings.solver()?,
        total_seconds: settings.total_seconds()?,
        formats: formats.unwrap_or_default(),
        bindings: resolved_bindings,
        leaves: resolved_leaves,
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
    bindings: Option<Vec<rnl_view::RequestBinding>>,
    leaves: Option<Vec<String>>,
    context: Option<serde_json::Value>,
    remote: Option<bool>,
) -> Result<Solved, String> {
    let is_remote = remote.unwrap_or(false);
    let (paths, library) =
        if is_remote { (Vec::new(), None) } else { (preferences.paths()?, Some(library.snapshot()?)) };
    let pool = pool.unwrap_or_default();
    let in_memory = path.is_none() || is_remote;
    let settings = settings.unwrap_or_default();
    let spaced = settings.respace;
    let options = preview_options(
        &settings,
        include_std,
        formats,
        is_remote,
        unit.as_ref(),
        bindings.as_deref(),
        leaves.as_deref(),
    )?;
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
        let resolved = crate::reading::ResolvedSource {
            path,
            name,
            text,
            edits,
            pool,
            auto_include,
            unit,
            context,
            remote: is_remote,
        };
        crate::reading::with_resolved_provider(
            resolved,
            &options.formats,
            &paths,
            library.as_ref(),
            "nothing to solve: open a netlist first",
            |entry, files| {
                let shown = if spaced {
                    respace(entry, files, &options, &clock, &watch)
                } else {
                    preview_progress(entry, files, &options, &clock, &watch)
                }?;
                let extra = shown.copy.folder_entry(files, &options)?;
                let mut snapshots = BTreeMap::new();
                if in_memory {
                    for read_path in &shown.copy.read {
                        let norm = rnl_runtime::source::normalize(read_path);
                        if let std::collections::btree_map::Entry::Vacant(slot) = snapshots.entry(norm) {
                            if let Some(body) = files.read(read_path).or_else(|| files.read(slot.key())) {
                                slot.insert(body);
                            }
                        }
                    }
                    if let Some(f) = &extra {
                        snapshots.entry(rnl_runtime::source::normalize(&f.path)).or_insert_with(|| f.text.clone());
                    }
                }
                Ok((shown, extra, snapshots))
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?;
    // this solve is no longer the one under way, unless another began meanwhile
    if let Ok(mut running) = solves.running.lock() {
        if running.as_ref().is_some_and(|r| Arc::ptr_eq(r, &stop)) {
            *running = None;
        }
    }
    let (shown, extra, snapshots) = shown?;
    hold_preview(&solves, shown, extra, in_memory, snapshots)
}

/// Only Save Solved Copy gets the additional entry of a child-only solve.
fn hold_preview(
    solves: &Solves,
    mut shown: rnl_solve::preview::Preview,
    extra: Option<rnl_solve::solve::SolvedFile>,
    in_memory: bool,
    snapshots: BTreeMap<String, String>,
) -> Result<Solved, String> {
    let document = serde_json::to_value(shown.shown()).map_err(|e| e.to_string())?;
    let files = shown.copy.written_by(&Default::default());
    shown.copy.files.extend(extra);
    *solves.last.lock().map_err(|e| e.to_string())? = Some(SavedCopy { copy: shown.copy, in_memory, snapshots });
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
    let Some(SavedCopy { copy: run, in_memory, snapshots }) = run else {
        return Err("solve the netlist first: there is no solve to save".to_string());
    };
    // A clipboard or remote source has no original local bytes. Preserve means its UTF-8 text;
    // never read source paths from disk or open the save dialog at a virtual source folder.
    let encoding = if in_memory { rnl_files::codec::OutputEncoding::Utf8 } else { encoding.unwrap_or_default() };
    let entry = PathBuf::from(&run.entry);
    let dialog = window.dialog().file().set_parent(&window);
    let dialog = if in_memory {
        dialog
    } else {
        match entry.parent().filter(|p| p.is_dir()) {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        }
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
    let saved = tauri::async_runtime::spawn_blocking(move || {
        if in_memory {
            save_in_memory_manual(&run, &snapshots, &to).map(|w| (w, to))
        } else {
            save_copy_with_encoding(&run, &to, encoding).map(|w| (w, to))
        }
    })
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
    let Some(SavedCopy { copy, in_memory, snapshots }) = solves.last.lock().map_err(|e| e.to_string())?.clone() else {
        return Err("solve the netlist first: there is no solve to save".into());
    };
    let roots = scope.0.clone();
    let encoding = if in_memory { rnl_files::codec::OutputEncoding::Utf8 } else { encoding };
    tauri::async_runtime::spawn_blocking(move || {
        use rnl_viewer_serve::SavedSolve;
        let result = if in_memory {
            save_in_memory_checked(&roots, &copy, &snapshots, Path::new(&to), overwrite)?
        } else {
            rnl_viewer_serve::save_solved(&roots, &copy, Path::new(&to), encoding, overwrite)?
        };
        Ok(match result {
            SavedSolve::Saved { to, written, copied } => {
                serde_json::json!({ "to": rnl_files::path_str(&to), "written": written, "copied": copied })
            }
            SavedSolve::Exists(path) => serde_json::json!({ "exists": rnl_files::path_str(&path) }),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn in_memory_name_in(path: &str, dir: &str) -> Option<String> {
    let path = rnl_runtime::source::normalize(path);
    if path.is_empty() || path == "." {
        return None;
    }
    if dir.is_empty() {
        let outside =
            path.starts_with('/') || path == ".." || path.starts_with("../") || path.as_bytes().get(1) == Some(&b':');
        return (!outside).then_some(path);
    }
    rnl_runtime::source::relative_to(&path, dir).filter(|rel| !rel.is_empty() && *rel != ".").map(String::from)
}

fn canonical_plain(path: &Path) -> Option<PathBuf> {
    let path = std::fs::canonicalize(path).ok()?;
    #[cfg(windows)]
    {
        let text = path.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            return Some(PathBuf::from(format!(r"\\{rest}")));
        }
        if let Some(rest) = text.strip_prefix(r"\\?\") {
            return Some(PathBuf::from(rest));
        }
    }
    Some(path)
}

fn has_hidden_component(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
}

struct InMemoryPlan<'a> {
    written: Vec<(PathBuf, &'a str)>,
    copied: Vec<(PathBuf, &'a str)>,
    outside: Vec<String>,
}

impl InMemoryPlan<'_> {
    fn destinations(&self) -> impl Iterator<Item = &Path> {
        self.written.iter().chain(&self.copied).map(|(dest, _)| dest.as_path())
    }
}

enum InMemoryPreflight<'a> {
    Ready(InMemoryPlan<'a>),
    Exists(PathBuf),
}

/// Enumerate every destination path of an in-memory/remote copy (`written` and `copied`, for both
/// single-file and folder copies) and verify that every required memory snapshot is present.
/// Shared by destination preflight and writing so both operate on the exact same destination set.
fn plan_in_memory_copy<'a>(
    copy: &'a Copy,
    snapshots: &'a BTreeMap<String, String>,
    to: &Path,
) -> Result<InMemoryPlan<'a>, String> {
    if copy.files.is_empty() {
        return Err("the solve wrote no file: there is nothing to save".to_string());
    }
    if one_file(copy) {
        return Ok(InMemoryPlan {
            written: vec![(to.to_path_buf(), copy.files[0].text.as_str())],
            copied: Vec::new(),
            outside: Vec::new(),
        });
    }
    let base = rnl_runtime::source::dirname(&rnl_runtime::source::normalize(&copy.entry));
    let written: Vec<(PathBuf, &str)> = copy
        .files
        .iter()
        .map(|f| match in_memory_name_in(&f.path, &base) {
            Some(rel) => Ok((to.join(rel), f.text.as_str())),
            None => Err(format!(
                "{} is not in the directory of {}, so it has no name under {}; write it with --in-place",
                f.path,
                copy.entry,
                to.display()
            )),
        })
        .collect::<Result<_, _>>()?;
    let written_norms: std::collections::HashSet<String> =
        copy.files.iter().map(|f| rnl_runtime::source::normalize(&f.path)).collect();
    let mut copied_norms: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut copied: Vec<(PathBuf, &str)> = Vec::new();
    let mut outside: Vec<String> = Vec::new();
    for path in &copy.read {
        let norm = rnl_runtime::source::normalize(path);
        if written_norms.contains(&norm) {
            continue;
        }
        let Some(rel) = in_memory_name_in(path, &base) else {
            outside.push(path.clone());
            continue;
        };
        if !copied_norms.insert(norm.clone()) {
            continue;
        }
        let Some(body) = snapshots.get(&norm) else {
            return Err(format!("missing in-memory snapshot for {path}"));
        };
        copied.push((to.join(rel), body.as_str()));
    }
    Ok(InMemoryPlan { written, copied, outside })
}

/// Write a preflight-validated copy plan solely from memory snapshots (`plan.written` and
/// `plan.copied`), never reading source paths from disk or running `std::fs::copy`.
fn write_in_memory_plan(plan: InMemoryPlan<'_>) -> Result<rnl_solve::solve::Writing, String> {
    let make_parent = |path: &Path| -> Result<(), String> {
        match path.parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(parent) => {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot make {}: {e}", parent.display()))
            }
            None => Ok(()),
        }
    };
    let mut out = rnl_solve::solve::Writing { outside: plan.outside, ..Default::default() };
    for (dest, text) in plan.written {
        make_parent(&dest)?;
        std::fs::write(&dest, text.as_bytes()).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        out.written.push(dest);
    }
    for (dest, body) in plan.copied {
        make_parent(&dest)?;
        std::fs::write(&dest, body.as_bytes()).map_err(|e| format!("cannot write {}: {e}", dest.display()))?;
        out.copied.push(dest);
    }
    Ok(out)
}

/// Plan and validate every destination path of an in-memory/remote copy before any file is written:
/// verifies snapshot completeness, enforces canonical directory boundaries, refuses hidden relative
/// components and non-regular or symlink destinations, and reports existing destinations when
/// `overwrite` is false.
fn preflight_in_memory_destinations<'a>(
    copy: &'a Copy,
    snapshots: &'a BTreeMap<String, String>,
    to: &Path,
    overwrite: bool,
) -> Result<InMemoryPreflight<'a>, String> {
    if copy.files.is_empty() {
        return Err("the solve wrote no file: there is nothing to save".to_string());
    }
    let one = one_file(copy);
    let base_raw = if one {
        to.parent().filter(|p| !p.as_os_str().is_empty()).ok_or("no destination folder")?
    } else {
        if !to.is_dir() {
            return Err(format!("{} is not a folder", to.display()));
        }
        to
    };
    let base = canonical_plain(base_raw)
        .filter(|p| p.is_dir())
        .ok_or_else(|| format!("{} is not a folder", base_raw.display()))?;
    let resolved_to = if one {
        let name = to.file_name().ok_or("the path names no file")?;
        base.join(name)
    } else {
        base.clone()
    };
    let plan = plan_in_memory_copy(copy, snapshots, &resolved_to)?;
    let mut existing: Option<PathBuf> = None;
    for dest in plan.destinations() {
        let relative = dest.strip_prefix(&base).map_err(|_| format!("{} leaves the chosen folder", dest.display()))?;
        if relative.as_os_str().is_empty()
            || relative.components().any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("{} leaves the chosen folder", dest.display()));
        }
        if has_hidden_component(relative) {
            return Err(format!("{} is hidden", dest.display()));
        }
        let parent =
            dest.ancestors().skip(1).find(|p| std::fs::symlink_metadata(p).is_ok()).ok_or("no destination folder")?;
        let Some(real) = canonical_plain(parent).filter(|p| p.is_dir() && p.starts_with(&base)) else {
            return Err(format!("{} leaves the chosen folder", dest.display()));
        };
        if real.strip_prefix(&base).is_ok_and(has_hidden_component) {
            return Err(format!("{} is hidden", dest.display()));
        }
        if let Ok(meta) = std::fs::symlink_metadata(dest) {
            if !meta.is_file() || meta.file_type().is_symlink() {
                return Err(format!("{} is not a regular destination file", dest.display()));
            }
            if !overwrite && existing.is_none() {
                existing = Some(dest.to_path_buf());
            }
        }
    }
    if let Some(path) = existing {
        return Ok(InMemoryPreflight::Exists(path));
    }
    Ok(InMemoryPreflight::Ready(plan))
}

/// Manual Save Solved Copy for in-memory/remote solves: runs the shared destination safety
/// preflight first (refusing silent overwrites in multi-file folder copies, hidden segments,
/// symlinks, and directory-boundary escapes) before writing solely from memory snapshots.
fn save_in_memory_manual(
    copy: &Copy,
    snapshots: &BTreeMap<String, String>,
    to: &Path,
) -> Result<rnl_solve::solve::Writing, String> {
    // A single-file OS save dialog already asks to replace an existing file; a folder picker never
    // asks about existing files inside the folder, so refuse silently overwriting any of them.
    let overwrite = one_file(copy);
    match preflight_in_memory_destinations(copy, snapshots, to, overwrite)? {
        InMemoryPreflight::Ready(plan) => write_in_memory_plan(plan),
        InMemoryPreflight::Exists(existing) => {
            Err(format!("{} exists already: choose another folder", existing.display()))
        }
    }
}

/// Apply the agent scope and shared destination safety checks, then write the in-memory/remote
/// copy purely from memory snapshots.
fn save_in_memory_checked(
    roots: &rnl_viewer_serve::Roots,
    copy: &Copy,
    snapshots: &BTreeMap<String, String>,
    to: &Path,
    overwrite: bool,
) -> Result<rnl_viewer_serve::SavedSolve, String> {
    let one = one_file(copy);
    let to = if one {
        roots.check(to, false)?
    } else {
        let to = roots.check(to, true)?;
        if !to.is_dir() {
            return Err(format!("{} is not a folder", to.display()));
        }
        to
    };
    match preflight_in_memory_destinations(copy, snapshots, &to, overwrite)? {
        InMemoryPreflight::Ready(plan) => {
            let saved = write_in_memory_plan(plan)?;
            Ok(rnl_viewer_serve::SavedSolve::Saved { to, written: saved.written.len(), copied: saved.copied.len() })
        }
        InMemoryPreflight::Exists(existing) => Ok(rnl_viewer_serve::SavedSolve::Exists(existing)),
    }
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
            let options = super::preview_options(&Settings::default(), choice, None, false, None, None, None).unwrap();
            let result = preview("/w/top.sp", &files, &options, &WallClock::new(), &|_| true).unwrap();
            let solves = Solves::default();
            let page = super::hold_preview(&solves, result, None, false, Default::default()).unwrap();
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
        let page = super::hold_preview(&solves, result, None, false, Default::default()).unwrap();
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
        *solves.last.lock().unwrap() = Some(SavedCopy { copy, in_memory: false, snapshots: Default::default() });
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

    #[test]
    fn remote_solve_applies_format3_context_and_leaves_without_local_disk() {
        let dir = std::env::temp_dir().join(format!("rnl-desktop-remote-solve-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("secret.inc");
        std::fs::write(&secret, "* secret\nRSECRET s 0 99k\n").unwrap();
        let secret_path = rnl_files::path_str(&secret);

        let top = format!("* remote\n.include \"{secret_path}\"\nR1 a 0 1k\nM1 a 0 0 0 nch_leaf\n.end\n");
        let leaves = vec!["nch_leaf".to_string()];
        let options = super::preview_options(
            &Settings { config: "limit=\"seed\"".into(), ..Settings::default() },
            Some(true),
            None,
            true,
            None,
            None,
            Some(&leaves),
        )
        .unwrap();
        assert_eq!(options.leaves, vec!["nch_leaf"]);

        let resolved = crate::reading::ResolvedSource {
            path: Some("/remote/top.sp".into()),
            name: None,
            text: None,
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: Some(json!({ "files": { "/remote/top.sp": top } })),
            remote: true,
        };
        let clock = super::StoppableClock::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let shown =
            crate::reading::with_resolved_provider(resolved, &options.formats, &[], None, "missing", |entry, files| {
                super::preview_progress(entry, files, &options, &clock, &|_| true)
            })
            .unwrap();
        let shown_view = shown.shown();
        let doc = &shown_view.document;
        assert!(doc.objects.iter().any(|o| o.name == "R1"));
        assert!(!doc.objects.iter().any(|o| o.name == "RSECRET"));
        assert!(doc.missing.iter().any(|m| m.contains("secret.inc")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_multi_file_save_solved_copy_uses_memory_snapshots_without_reading_disk() {
        let dir = std::env::temp_dir().join(format!("rnl-desktop-remote-save-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let colliding = dir.join("collide");
        let out_virtual = dir.join("out-virtual");
        let out_collide = dir.join("out-collide");
        let out_agent = dir.join("out-agent");
        std::fs::create_dir_all(colliding.join("sub")).unwrap();
        std::fs::create_dir_all(&out_virtual).unwrap();
        std::fs::create_dir_all(&out_collide).unwrap();
        std::fs::create_dir_all(&out_agent).unwrap();

        // Plant a colliding local disk file with different content to prove remote save never reads disk.
        let disk_entry = colliding.join("top.sp");
        let disk_dep = colliding.join("sub/dep.inc");
        std::fs::write(&disk_entry, "* disk entry\nRDISK_ENTRY a 0 1k\n.end\n").unwrap();
        std::fs::write(&disk_dep, "* disk dep\n.subckt cell a b\nRDISK_SECRET a b 99k\n.ends\n").unwrap();

        let remote_top = "* remote top\n.include \"sub/dep.inc\"\nX1 a 0 cell\nR1 a 0 1k\n.end\n";
        let remote_dep = "* remote dep\n.subckt cell a b\nRREMOTE_DEP a b 2k\n.ends\n";

        let run_remote = |entry_path: String, dep_path: String| {
            let options = super::preview_options(
                &Settings { config: "limit=\"seed\"".into(), level: Some("top.sp".into()), ..Settings::default() },
                Some(false),
                None,
                true,
                None,
                None,
                None,
            )
            .unwrap();
            let resolved = crate::reading::ResolvedSource {
                path: Some(entry_path.clone()),
                name: None,
                text: None,
                edits: None,
                pool: Vec::new(),
                auto_include: Some(false),
                unit: None,
                context: Some(json!({
                    "files": {
                        entry_path: remote_top,
                        dep_path: remote_dep
                    }
                })),
                remote: true,
            };
            let clock = super::StoppableClock::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
            let (shown, extra, snapshots) = crate::reading::with_resolved_provider(
                resolved,
                &options.formats,
                &[],
                None,
                "missing",
                |entry, files| {
                    let shown = super::preview_progress(entry, files, &options, &clock, &|_| true)?;
                    let extra = shown.copy.folder_entry(files, &options)?;
                    let mut snapshots = std::collections::BTreeMap::new();
                    for read_path in &shown.copy.read {
                        let norm = rnl_runtime::source::normalize(read_path);
                        if let Some(body) = files.read(read_path).or_else(|| files.read(&norm)) {
                            snapshots.insert(norm, body);
                        }
                    }
                    Ok((shown, extra, snapshots))
                },
            )
            .unwrap();
            let solves = Solves::default();
            super::hold_preview(&solves, shown, extra, true, snapshots).unwrap();
            let saved = solves.last.lock().unwrap().clone().unwrap();
            saved
        };

        // 1. Virtual remote paths that do not exist on disk at all.
        let virtual_saved = run_remote("/virtual-remote/top.sp".into(), "/virtual-remote/sub/dep.inc".into());
        assert!(!super::one_file(&virtual_saved.copy), "must be multi-file folder copy");
        let w1 = super::save_in_memory_manual(&virtual_saved.copy, &virtual_saved.snapshots, &out_virtual).unwrap();
        assert_eq!(w1.written.len(), 1);
        assert_eq!(w1.copied.len(), 1);
        assert_eq!(std::fs::read_to_string(out_virtual.join("sub/dep.inc")).unwrap(), remote_dep);

        // 2. Remote paths colliding with real local disk files must still copy the remote memory snapshot.
        let collide_saved = run_remote(rnl_files::path_str(&disk_entry), rnl_files::path_str(&disk_dep));
        let w2 = super::save_in_memory_manual(&collide_saved.copy, &collide_saved.snapshots, &out_collide).unwrap();
        assert_eq!(w2.written.len(), 1);
        assert_eq!(w2.copied.len(), 1);
        let saved_dep = std::fs::read_to_string(out_collide.join("sub/dep.inc")).unwrap();
        assert!(saved_dep.contains("RREMOTE_DEP"), "must write remote snapshot: {saved_dep}");
        assert!(!saved_dep.contains("RDISK_SECRET"), "must never copy local disk file: {saved_dep}");

        // 3. Agent checked save respects overwrite=false and writes remote memory snapshot on overwrite=true.
        let roots = rnl_viewer_serve::Roots::default();
        roots.allow(&out_agent).unwrap();
        std::fs::create_dir_all(out_agent.join("sub")).unwrap();
        std::fs::write(out_agent.join("sub/dep.inc"), "existing").unwrap();
        assert!(matches!(
            super::save_in_memory_checked(&roots, &collide_saved.copy, &collide_saved.snapshots, &out_agent, false)
                .unwrap(),
            rnl_viewer_serve::SavedSolve::Exists(_)
        ));
        assert_eq!(std::fs::read_to_string(out_agent.join("sub/dep.inc")).unwrap(), "existing");
        assert!(matches!(
            super::save_in_memory_checked(&roots, &collide_saved.copy, &collide_saved.snapshots, &out_agent, true)
                .unwrap(),
            rnl_viewer_serve::SavedSolve::Saved { written: 1, copied: 1, .. }
        ));
        let agent_dep = std::fs::read_to_string(out_agent.join("sub/dep.inc")).unwrap();
        assert!(agent_dep.contains("RREMOTE_DEP"));
        assert!(!agent_dep.contains("RDISK_SECRET"));

        // 4. Manual multi-file save refuses existing destination files, non-regular targets, and hidden paths before writing any file.
        let out_manual_conflict = dir.join("out-manual-conflict");
        std::fs::create_dir_all(out_manual_conflict.join("sub")).unwrap();
        std::fs::write(out_manual_conflict.join("sub/dep.inc"), "keep-manual").unwrap();
        let err_exists =
            super::save_in_memory_manual(&virtual_saved.copy, &virtual_saved.snapshots, &out_manual_conflict)
                .unwrap_err();
        assert!(err_exists.contains("exists already"), "unexpected error: {err_exists}");
        assert!(!out_manual_conflict.join("top.sp").exists(), "preflight must refuse before writing top.sp");
        assert_eq!(std::fs::read_to_string(out_manual_conflict.join("sub/dep.inc")).unwrap(), "keep-manual");

        let out_manual_dir_collision = dir.join("out-manual-dir-collision");
        std::fs::create_dir_all(out_manual_dir_collision.join("sub/dep.inc")).unwrap();
        let err_non_regular =
            super::save_in_memory_manual(&virtual_saved.copy, &virtual_saved.snapshots, &out_manual_dir_collision)
                .unwrap_err();
        assert!(err_non_regular.contains("not a regular destination file"), "unexpected error: {err_non_regular}");
        assert!(!out_manual_dir_collision.join("top.sp").exists());

        let out_manual_hidden = dir.join("out-manual-hidden");
        std::fs::create_dir_all(&out_manual_hidden).unwrap();
        let hidden_copy = rnl_solve::preview::Copy {
            entry: "/virtual-remote/top.sp".into(),
            files: vec![rnl_solve::solve::SolvedFile { path: "/virtual-remote/top.sp".into(), text: "solved".into() }],
            read: vec!["/virtual-remote/top.sp".into(), "/virtual-remote/.hidden/dep.inc".into()],
        };
        let hidden_snapshots = std::collections::BTreeMap::from([
            ("/virtual-remote/top.sp".to_string(), "top".to_string()),
            ("/virtual-remote/.hidden/dep.inc".to_string(), "dep".to_string()),
        ]);
        let err_hidden = super::save_in_memory_manual(&hidden_copy, &hidden_snapshots, &out_manual_hidden).unwrap_err();
        assert!(err_hidden.contains("hidden"), "unexpected error: {err_hidden}");
        assert!(!out_manual_hidden.join("top.sp").exists());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_remote_entry_preflights_and_writes_identical_destinations() {
        assert_eq!(super::in_memory_name_in("", ""), None);
        assert_eq!(super::in_memory_name_in(".", ""), None);
        assert_eq!(super::in_memory_name_in("./", ""), None);
        assert_eq!(super::in_memory_name_in("a/..", ""), None);
        assert_eq!(super::in_memory_name_in("/", "/"), None);
        assert_eq!(super::in_memory_name_in("/.", "/"), None);
        assert_eq!(super::in_memory_name_in("../dep.inc", ""), None);
        assert_eq!(super::in_memory_name_in("/abs/dep.inc", ""), None);
        assert_eq!(super::in_memory_name_in("C:/dep.inc", ""), None);
        assert_eq!(super::in_memory_name_in("sub/dep.inc", ""), Some("sub/dep.inc".into()));
        assert_eq!(super::in_memory_name_in(".hidden/dep.inc", ""), Some(".hidden/dep.inc".into()));

        let dir = std::env::temp_dir().join(format!("rnl-desktop-relative-remote-save-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let out_conflict = dir.join("out-conflict");
        let out_agent = dir.join("out-agent");
        let out_hidden = dir.join("out-hidden");
        let out_missing_snap = dir.join("out-missing-snap");
        let out_empty = dir.join("out-empty");
        std::fs::create_dir_all(out_conflict.join("sub")).unwrap();
        std::fs::create_dir_all(out_agent.join("sub")).unwrap();
        std::fs::create_dir_all(&out_hidden).unwrap();
        std::fs::create_dir_all(&out_missing_snap).unwrap();
        std::fs::create_dir_all(&out_empty).unwrap();

        let remote_top = "* relative remote top\n.include \"sub/dep.inc\"\nX1 a 0 cell\nR1 a 0 1k\n.end\n";
        let remote_dep = "* relative remote dep\n.subckt cell a b\nRREMOTE_REL_DEP a b 3k\n.ends\n";
        let options = super::preview_options(
            &Settings { config: "limit=\"seed\"".into(), level: Some("top.sp".into()), ..Settings::default() },
            Some(false),
            None,
            true,
            None,
            None,
            None,
        )
        .unwrap();
        let resolved = crate::reading::ResolvedSource {
            path: Some("top.sp".into()),
            name: None,
            text: None,
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: Some(json!({
                "files": {
                    "top.sp": remote_top,
                    "sub/dep.inc": remote_dep
                }
            })),
            remote: true,
        };
        let clock = super::StoppableClock::new(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
        let (shown, extra, snapshots) =
            crate::reading::with_resolved_provider(resolved, &options.formats, &[], None, "missing", |entry, files| {
                let shown = super::preview_progress(entry, files, &options, &clock, &|_| true)?;
                let extra = shown.copy.folder_entry(files, &options)?;
                let mut snapshots = std::collections::BTreeMap::new();
                for read_path in &shown.copy.read {
                    let norm = rnl_runtime::source::normalize(read_path);
                    if let Some(body) = files.read(read_path).or_else(|| files.read(&norm)) {
                        snapshots.insert(norm, body);
                    }
                }
                Ok((shown, extra, snapshots))
            })
            .unwrap();
        let solves = Solves::default();
        super::hold_preview(&solves, shown, extra, true, snapshots).unwrap();
        let saved = solves.last.lock().unwrap().clone().unwrap();
        assert_eq!(rnl_runtime::source::dirname(&rnl_runtime::source::normalize(&saved.copy.entry)), "");
        assert!(!super::one_file(&saved.copy), "must be multi-file folder copy");

        // 1. Existing sub/dep.inc in destination folder: manual save refuses before writing top.sp.
        std::fs::write(out_conflict.join("sub/dep.inc"), "keep-manual").unwrap();
        let err_manual = super::save_in_memory_manual(&saved.copy, &saved.snapshots, &out_conflict).unwrap_err();
        assert!(err_manual.contains("exists already"), "unexpected error: {err_manual}");
        assert!(!out_conflict.join("top.sp").exists(), "preflight must refuse before writing top.sp");
        assert_eq!(std::fs::read_to_string(out_conflict.join("sub/dep.inc")).unwrap(), "keep-manual");

        // 2. Existing sub/dep.inc in destination folder: agent save with overwrite=false refuses before writing top.sp,
        //    and overwrite=true writes both top.sp and the remote memory snapshot for sub/dep.inc.
        let roots = rnl_viewer_serve::Roots::default();
        roots.allow(&out_agent).unwrap();
        roots.allow(&out_hidden).unwrap();
        std::fs::write(out_agent.join("sub/dep.inc"), "keep-agent").unwrap();
        assert!(matches!(
            super::save_in_memory_checked(&roots, &saved.copy, &saved.snapshots, &out_agent, false).unwrap(),
            rnl_viewer_serve::SavedSolve::Exists(_)
        ));
        assert!(!out_agent.join("top.sp").exists(), "checked save must refuse before writing top.sp");
        assert_eq!(std::fs::read_to_string(out_agent.join("sub/dep.inc")).unwrap(), "keep-agent");
        assert!(matches!(
            super::save_in_memory_checked(&roots, &saved.copy, &saved.snapshots, &out_agent, true).unwrap(),
            rnl_viewer_serve::SavedSolve::Saved { written: 1, copied: 1, .. }
        ));
        assert!(out_agent.join("top.sp").is_file());
        assert_eq!(std::fs::read_to_string(out_agent.join("sub/dep.inc")).unwrap(), remote_dep);

        // 3. Relative entry including .hidden/dep.inc is refused before writing top.sp in both manual and agent saves.
        let hidden_copy = rnl_solve::preview::Copy {
            entry: "top.sp".into(),
            files: vec![rnl_solve::solve::SolvedFile { path: "top.sp".into(), text: "solved".into() }],
            read: vec!["top.sp".into(), ".hidden/dep.inc".into()],
        };
        let hidden_snapshots = std::collections::BTreeMap::from([
            ("top.sp".to_string(), "top".to_string()),
            (".hidden/dep.inc".to_string(), "dep".to_string()),
        ]);
        let err_manual_hidden = super::save_in_memory_manual(&hidden_copy, &hidden_snapshots, &out_hidden).unwrap_err();
        assert!(err_manual_hidden.contains("hidden"), "unexpected error: {err_manual_hidden}");
        assert!(!out_hidden.join("top.sp").exists());
        let err_agent_hidden =
            super::save_in_memory_checked(&roots, &hidden_copy, &hidden_snapshots, &out_hidden, true).unwrap_err();
        assert!(err_agent_hidden.contains("hidden"), "unexpected error: {err_agent_hidden}");
        assert!(!out_hidden.join("top.sp").exists());

        // 4. Missing snapshot for a relative dependency fails during preflight before writing top.sp.
        let incomplete_snapshots = std::collections::BTreeMap::from([("top.sp".to_string(), remote_top.to_string())]);
        let err_missing =
            super::save_in_memory_manual(&saved.copy, &incomplete_snapshots, &out_missing_snap).unwrap_err();
        assert!(err_missing.contains("missing in-memory snapshot"), "unexpected error: {err_missing}");
        assert!(!out_missing_snap.join("top.sp").exists());

        // 5. Empty destination folder succeeds for manual save and writes both top.sp and sub/dep.inc from memory.
        let writing = super::save_in_memory_manual(&saved.copy, &saved.snapshots, &out_empty).unwrap();
        assert_eq!(writing.written.len(), 1);
        assert_eq!(writing.copied.len(), 1);
        assert!(out_empty.join("top.sp").is_file());
        assert_eq!(std::fs::read_to_string(out_empty.join("sub/dep.inc")).unwrap(), remote_dep);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
