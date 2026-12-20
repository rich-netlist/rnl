//! What the page reads a netlist with, file by file (apps/viewer-ui/file-reading.js, the desktop shell's `reader`): the
//! outline of the whole document, the reading of one file alone in the context of its entry, the hashes and texts of
//! its files as the core reads them, and the symbols of a file's subcircuits. The page keeps the readings, in memory,
//! by the rules every shell keeps them by; the app keeps nothing of them but the drawings of what the reading shown
//! has with no position, which the page asks for as it scrolls (`unplaced_drawings`). Only a reading that keeps them,
//! and the outline of the document it is of, run on the core thread, through its reading cache (`Drawn::cache`); the
//! others, the page's preloading and Check All Files among them, run beside it, so that they never hold up the reading
//! the page is to show. Its answer may be the smaller one, without the texts, which the page asks for apart, the spans
//! and the geometry hints, which the page asks for right after it (`read_rest`), from what the cache kept of that
//! reading: the page draws before they come. The texts it left out are kept in memory until the page asks for them
//! (`KeptTexts`), so that they are those the reading was made from, also when a file is saved in between.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use rnl_runtime::numbering::{hex, sha256};
use rnl_runtime::source::Provider;
use rnl_view::{Bind, BuildOptions};
use tauri::{State, WebviewWindow};

use crate::core_thread::{Core, Drawn};
use crate::files::{self, Edits};
use crate::units::Unit;
use crate::{formats, library, load_progress, settings};

/// The source a reading is of, as the page names it: the netlist at `path`, or the text held as the file `name`; the
/// edits over its files; the file pool, Auto Include, the standard package and the formats set for files; when it is a unit of a library read
/// in place, what the unit's builds take besides its files (units.rs); and whether a record of the solver made for a
/// circuit that has changed takes effect all the same (Solve > Use Outdated Layouts, 17).
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    path: Option<String>,
    name: Option<String>,
    text: Option<String>,
    edits: Option<Edits>,
    pool: Option<Vec<String>>,
    auto_include: Option<bool>,
    #[serde(default)]
    include_std: bool,
    formats: Option<formats::Formats>,
    unit: Option<Unit>,
    ignore_circuit: Option<bool>,
    /// Optional serialized `rnl_view::BuildContext` (Format 3 rules, redirects, base_dirs, overlays).
    context: Option<serde_json::Value>,
    /// True when the source belongs to a remote trust origin (never reads local disk or global PATH).
    #[serde(default)]
    remote: bool,
}

/// The texts of the files that the answer of the reading to show left out (`read_file` with `keep` and `later`), by path
/// as the document names them, kept for the open that made it, by its id, until the page asks for them (`file_texts`):
/// the netlist pane then shows the texts that the objects and the spans were read from, not those of a file saved in
/// between. Only those of the last reading to show are kept, in memory; they are given once, and dropped when the next
/// reading to show starts, so that an open taken over keeps none.
#[derive(Clone, Default)]
pub struct KeptTexts(Arc<Mutex<Option<Kept>>>);

/// The id of an open and the texts kept for it, by path.
type Kept = (String, HashMap<String, String>);

impl KeptTexts {
    fn lock(&self) -> MutexGuard<'_, Option<Kept>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Drop the texts kept, as another reading to show starts.
    fn clear(&self) {
        *self.lock() = None;
    }

    /// Keep `texts` for the open `id`, in place of any kept before.
    fn keep(&self, id: String, texts: HashMap<String, String>) {
        *self.lock() = Some((id, texts));
    }

    /// The texts kept for the open `id`, which are kept no longer; None when none are kept for it, and those of another
    /// open stay.
    fn take(&self, id: &str) -> Option<HashMap<String, String>> {
        let mut kept = self.lock();
        if kept.as_ref().is_some_and(|(of, _)| of == id) {
            kept.take().map(|(_, texts)| texts)
        } else {
            None
        }
    }
}

/// The text of each of `paths`: the one `kept`, else as `read` reads it.
fn texts_of(
    paths: &[String],
    mut kept: HashMap<String, String>,
    read: impl Fn(&str) -> Option<String>,
) -> Vec<Option<String>> {
    paths.iter().map(|p| kept.remove(p).or_else(|| read(p))).collect()
}

/// The settings of a reading of `source` besides the texts of its files, which the reading cache is used for: the entry,
/// the file pool, Auto Include, the standard package, the formats, the unit and Use Outdated Layouts.
fn cache_key(source: &Source) -> String {
    serde_json::json!([
        source.path,
        source.name,
        source.pool,
        source.auto_include,
        source.include_std,
        source.formats,
        source.unit,
        source.ignore_circuit.unwrap_or(false),
        source.remote,
        source.context
    ])
    .to_string()
}

/// What every reading of a source is made with: the formats set for its files, a unit's bindings and leaves, and
/// whether a record of the solver made for a circuit that has changed takes effect all the same.
fn base_options(
    formats: formats::Formats,
    unit: Option<&Unit>,
    ignore_circuit: bool,
    include_std: bool,
) -> BuildOptions {
    let mut base = BuildOptions { formats, ..BuildOptions::default() };
    base.runtime.ignore_circuit = ignore_circuit;
    base.runtime.include_std = include_std;
    if let Some(unit) = unit {
        base.runtime.bindings = unit.bindings();
        base.runtime.leaves = unit.leaves.clone();
    }
    base
}

/// The options of a reading over `base` ([`base_options`]): those the page's readings are made with, flylines and the
/// layout hints asked for, not left to the core's default (View > Show Flylines hides the flylines, and the problems
/// list has the hints).
fn options(base: &BuildOptions, bind: Option<Bind>, constraints: bool) -> BuildOptions {
    BuildOptions { bind, constraints, flylines: true, hints: true, ..base.clone() }
}

/// Run `job` with the drawings of the reading shown, the entry as the core names it, the files of `source` as a
/// reading reads them, and the options every reading of it is made with ([`base_options`]): its edits over the disk,
/// the file pool, a unit's library folders, PATH and the public packages, and the Library, Auto Include when it is on.
/// With `drawn`, it runs on the core thread, which holds the drawings; otherwise on a thread of its own, with none. With `progress`, the window is told when the first file is read (`load-stage`).
pub(crate) async fn with_files<T: Send + 'static>(
    core: &Core,
    settings: &settings::Settings,
    library: &library::Library,
    source: Source,
    (drawn, progress): (bool, Option<(WebviewWindow, String)>),
    job: impl FnOnce(&mut Drawn, &str, &dyn Provider, &BuildOptions) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let core = core.clone();
    let paths = settings.paths()?;
    let library = library.snapshot()?;
    tauri::async_runtime::spawn_blocking(move || {
        let read = move |drawn: &mut Drawn| {
            let Source {
                path,
                name,
                text,
                edits,
                pool,
                auto_include,
                include_std,
                formats,
                unit,
                ignore_circuit,
                context,
                remote,
            } = source;
            let base =
                base_options(formats.unwrap_or_default(), unit.as_ref(), ignore_circuit.unwrap_or(false), include_std);
            if remote {
                let entry = path
                    .or_else(|| name.as_ref().map(|n| format!("/{n}")))
                    .ok_or_else(|| "a remote source needs a logical path".to_string())?;
                let held = match text {
                    Some(text) => files::held_text(&entry, &text, &edits.unwrap_or_default()),
                    None => files::held(&entry, &edits.unwrap_or_default()),
                };
                let ctx: rnl_view::BuildContext = match context {
                    Some(val) => serde_json::from_value(val).map_err(|e| format!("invalid build context: {e}"))?,
                    None => rnl_view::BuildContext::default(),
                };
                let opened = ctx.open(&base.formats);
                let layered = files::layered(&held, &opened);
                return match &progress {
                    Some((window, id)) => {
                        let provider = load_progress::LoadingProvider::new(&layered, window, Some(id));
                        job(drawn, &entry, &provider, &base)
                    }
                    None => job(drawn, &entry, &layered, &base),
                };
            }
            let (entry, held) = files::entry_held(path, name, text, &edits.unwrap_or_default())?;
            let pool = pool.unwrap_or_default();
            let disk = Unit::provider(unit.as_ref(), &paths);
            let disk = rnl_runtime::source::FilePool { files: &disk, paths: &pool };
            let opened = match context {
                Some(val) => {
                    let ctx: rnl_view::BuildContext =
                        serde_json::from_value(val).map_err(|e| format!("invalid build context: {e}"))?;
                    Some(ctx.open(&base.formats))
                }
                None => None,
            };
            let layered = match &opened {
                Some(ctx) => rnl_runtime::source::Layered { layers: vec![&held, ctx, &disk] },
                None => files::layered(&held, &disk),
            };
            let index = library.with_edits(&held, &layered);
            let files =
                rnl_view::LibraryProvider { files: &layered, index: &index, enabled: auto_include.unwrap_or(false) };
            match &progress {
                Some((window, id)) => {
                    let provider = load_progress::LoadingProvider::new(&files, window, Some(id));
                    job(drawn, &entry, &provider, &base)
                }
                None => job(drawn, &entry, &files, &base),
            }
        };
        if drawn {
            core.run(read)?
        } else {
            read(&mut Drawn::default())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The version of the core and of the shape of its readings, which the key of a reading kept has.
#[tauri::command]
pub fn reading_core() -> serde_json::Value {
    serde_json::json!({ "version": rnl_view::core_version(), "format": rnl_view::FILE_RESULT_FORMAT })
}

/// Prepare the entry snapshot only. The existing save commands check the original disk
/// baseline and write only after the page accepts this text.
#[tauri::command]
pub async fn prepare_save(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    mut source: Source,
) -> Result<String, String> {
    source.include_std = true;
    with_files(&core, &settings, &library, source, (false, None), |_, entry, files, base| {
        let reading = rnl_edit::replace::Reading {
            entry,
            dialect: base.dialect.as_deref(),
            formats: &base.formats,
            options: &base.runtime,
        };
        rnl_edit::replace::prepare_save(&reading, files).map_err(|e| e.to_string())
    })
    .await
}

/// Check only the proposed archive, without the displayed reading, PATH or library.
/// A single comment candidate is read without even the public packages.
#[tauri::command]
pub async fn project_outline(
    entry: String,
    mut workspace: rnl_view::RequestFiles,
    formats: std::collections::BTreeMap<String, String>,
    include_std: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let json = tauri::async_runtime::spawn_blocking(move || {
        if include_std.is_some() {
            let packages = crate::public_packages::public_packages();
            workspace.package_dirs.extend(packages.dirs);
            for package in packages.packages {
                if let Ok(text) = rnl_files::read_text_bounded(&package.path) {
                    workspace.files.entry(package.path).or_insert(text);
                }
            }
        }
        let outline = archive_outline(&entry, workspace, formats, include_std.unwrap_or(false))?;
        serde_json::to_string(&outline).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(tauri::ipc::Response::new(json))
}

fn archive_outline(
    entry: &str,
    workspace: rnl_view::RequestFiles,
    formats: std::collections::BTreeMap<String, String>,
    include_std: bool,
) -> Result<rnl_view::Outline, String> {
    let mut options = BuildOptions { formats, ..Default::default() };
    options.runtime.include_std = include_std;
    let files = workspace.open(&options.formats);
    rnl_view::outline(entry, &files, &options)
}

/// The outline of the document of `source` (`rnl_view::Outline`). With `cache`, the outline of the document the page is
/// to show: it runs on the core thread, through the reading cache, for the reading that keeps the drawings to take.
#[tauri::command]
pub async fn read_outline(
    window: WebviewWindow,
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    source: Source,
    cache: Option<bool>,
    request_id: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let progress = request_id.map(|id| (window, id));
    let cache = cache.unwrap_or(false);
    let key = cache_key(&source);
    let json = with_files(&core, &settings, &library, source, (cache, progress), move |drawn, entry, files, base| {
        let options = options(base, None, false);
        let outline = if cache {
            rnl_view::outline_cached(entry, files, &options, drawn.cache(&key))?
        } else {
            rnl_view::outline(entry, files, &options)?
        };
        serde_json::to_string(&outline).map_err(|e| e.to_string())
    })
    .await?;
    Ok(tauri::ipc::Response::new(json))
}

/// The reading of `file` of the document of `source`, alone in the context of its entry (`rnl_view::FileResult`). With
/// `keep`, the drawings of the objects it lists without a position are kept for `unplaced_drawings`, in place of those
/// of the last reading kept: the reading is the one the page shows, made through the reading cache; with `later` too,
/// its answer is without the texts of the files, the spans and the geometry hints, which `read_rest` gives next (the
/// spans when the cache could keep them, else they stay in the answer). With `bind`, the parameters of a subcircuit
/// are built with those values, to show; with `constraints`, the levels have their constraints, which the Solve view
/// lists. The texts the answer leaves out are kept for the open of `request_id` (`KeptTexts`); a reading with `keep`
/// drops those kept before.
// Tauri injects the window and managed state alongside the separate IPC arguments.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn read_file(
    window: WebviewWindow,
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    kept: State<'_, KeptTexts>,
    source: Source,
    file: String,
    keep: Option<bool>,
    later: Option<bool>,
    bind: Option<Bind>,
    constraints: Option<bool>,
    request_id: Option<String>,
) -> Result<tauri::ipc::Response, String> {
    let open = request_id.clone();
    let progress = request_id.map(|id| (window, id));
    let drawn = keep.unwrap_or(false);
    let key = cache_key(&source);
    let kept = kept.inner().clone();
    let json = with_files(&core, &settings, &library, source, (drawn, progress), move |drawn, entry, files, base| {
        let mut options = options(base, bind, constraints.unwrap_or(false));
        let result = if keep.unwrap_or(false) {
            // (on the core thread, as the readings to show are made in order)
            kept.clear();
            let later = later.unwrap_or(false);
            options.hints = !later;
            let (mut result, drawings) =
                rnl_view::build_file_drawn_cached(entry, &file, files, &options, drawn.cache(&key))?;
            drawn.keep(drawings);
            if later {
                drawn.cache(&key).keep_spans(&mut result);
                let texts = rnl_view::leave_out_texts(&mut result);
                if let Some(open) = open {
                    kept.keep(open, texts);
                }
            }
            result
        } else {
            rnl_view::build_file(entry, &file, files, &options)?
        };
        serde_json::to_string(&result).map_err(|e| e.to_string())
    })
    .await?;
    Ok(tauri::ipc::Response::new(json))
}

/// What the answer of `file` that `read_file` with `keep` and `later` just made through the reading cache was left
/// without (`rnl_view::FileRest`): its spans and the geometry hints of its levels, from what the cache kept of that
/// reading, with the same `source`, `bind` and `constraints`; the error "not kept" when the cache keeps no such
/// reading over the same files, and the page reads the file again with them. It gives them once.
#[tauri::command]
pub async fn read_rest(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    source: Source,
    file: String,
    bind: Option<Bind>,
    constraints: Option<bool>,
) -> Result<tauri::ipc::Response, String> {
    let key = cache_key(&source);
    let json = with_files(&core, &settings, &library, source, (true, None), move |drawn, entry, files, base| {
        let options = BuildOptions { hints: false, ..options(base, bind, constraints.unwrap_or(false)) };
        let rest = rnl_view::file_rest_cached(entry, &file, files, &options, drawn.cache(&key))?;
        serde_json::to_string(&rest).map_err(|e| e.to_string())
    })
    .await?;
    Ok(tauri::ipc::Response::new(json))
}

/// The file `path` of the document of `entry`, as the document names it, or a package by its own path, as the core
/// reads it; None for a bundled one, which the page does not ask about, or one that is not there.
fn read_named(entry: &str, path: &str, files: &dyn Provider) -> Option<String> {
    if path.starts_with('<') {
        return None;
    }
    files.read(&files::located(entry, path))
}

/// The hash of each of `paths`, files of the document of `source` as it names them, or packages by their paths, as the
/// core makes it (`OutlineFile::text_hash`): the first 16 hexadecimal digits of the SHA-256 of the text; None for one
/// that is not there.
#[tauri::command]
pub async fn file_hashes(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    source: Source,
    paths: Vec<String>,
) -> Result<Vec<Option<String>>, String> {
    with_files(&core, &settings, &library, source, (false, None), move |_, entry, files, _| {
        Ok(paths
            .iter()
            .map(|p| read_named(entry, p, files).map(|text| hex(&sha256(text.as_bytes()))[..16].to_string()))
            .collect())
    })
    .await
}

/// The text of each of `paths`, files of the document of `source` as it names them, as the core reads them; None for
/// one that is not there. For the netlist pane: a reading of one file leaves out the texts of the others. Those that
/// the reading to show of the open `request_id` left out are the texts it was made from (`KeptTexts`), given once.
#[tauri::command]
pub async fn file_texts(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    kept: State<'_, KeptTexts>,
    source: Source,
    paths: Vec<String>,
    request_id: Option<String>,
) -> Result<Vec<Option<String>>, String> {
    let kept = request_id.and_then(|id| kept.take(&id)).unwrap_or_default();
    with_files(&core, &settings, &library, source, (false, None), move |_, entry, files, _| {
        Ok(texts_of(&paths, kept, |p| read_named(entry, p, files)))
    })
    .await
}

/// The symbols the subcircuits of `file`, a file of the document of `source`, give themselves (`rnl_view::FileSymbols`),
/// for the entry page.
#[tauri::command]
pub async fn file_symbols(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    source: Source,
    file: String,
) -> Result<tauri::ipc::Response, String> {
    let json = with_files(&core, &settings, &library, source, (false, None), move |_, entry, files, base| {
        let symbols = rnl_view::symbols(entry, &file, files, &options(base, None, false))?;
        serde_json::to_string(&symbols).map_err(|e| e.to_string())
    })
    .await?;
    Ok(tauri::ipc::Response::new(json))
}

#[cfg(test)]
mod tests {
    use rnl_view::{FileResult, MemoryProvider};

    use super::*;

    const FIRST: &str = "* first\n.include 'cell.inc'\nR1 a 0 1k\nX1 a 0 cell\n.end\n";
    const CELL: &str = "* cell\n.subckt cell p q\nR1 p q 1k\n.ends\n";

    #[test]
    fn archive_outline_resolves_only_members_of_the_selected_project() {
        let mut request = rnl_view::RequestFiles::default();
        let entry = "/project/top.sp";
        let part = "/project/models/cell.inc";
        request.files.insert(entry.into(), FIRST.into());
        let read = |files| archive_outline(entry, files, Default::default(), true).unwrap();
        assert!(read(request.clone()).missing.contains(&"/project/cell.inc".to_owned()));
        request.files.insert(part.into(), CELL.into());
        request.pool.push(part.into());
        let pooled = read(request.clone());
        assert!(pooled.files.iter().any(|file| file.path == "models/cell.inc"));
        request.files.insert("/project/cell.inc".into(), CELL.replace("1k", "2k"));
        let beside = read(request);
        assert!(beside.files.iter().any(|file| file.path == "cell.inc"));
        assert!(!beside.files.iter().any(|file| file.path == "models/cell.inc"));
    }

    /// The answer of the reading to show, with the texts it leaves out kept for the open `id`, as `read_file` makes it.
    fn read(kept: &KeptTexts, id: &str, files: &MemoryProvider) -> FileResult {
        kept.clear();
        let mut result = rnl_view::build_file("/w/top.sp", "top.sp", files, &Default::default()).unwrap();
        let texts = rnl_view::leave_out_texts(&mut result);
        kept.keep(id.to_string(), texts);
        result
    }

    #[test]
    fn the_texts_left_out_are_those_the_reading_was_made_from_though_a_file_is_saved_after() {
        let kept = KeptTexts::default();
        let disk = MemoryProvider::new().with("/w/top.sp", FIRST).with("/w/cell.inc", CELL);
        let result = read(&kept, "open-1", &disk);
        // the answer has none of the texts, as rnl_view::leave_out_texts leaves them out
        let paths: Vec<String> = result.document.files.iter().map(|f| f.path.clone()).collect();
        assert_eq!(paths, ["top.sp", "cell.inc"]);
        assert!(result.document.files.iter().all(|f| f.text.is_empty()));
        // the file is saved before the page asks: a line before R1
        let after = format!("* saved\n{FIRST}");
        let saved = MemoryProvider::new().with("/w/top.sp", &after).with("/w/cell.inc", CELL);
        let from_disk = |p: &str| saved.read(&format!("/w/{p}"));
        let texts = texts_of(&paths, kept.take("open-1").unwrap(), from_disk);
        // (the file included is not read by the reading of the entry: its text is read from the disk)
        assert_eq!(texts, [Some(FIRST.to_string()), Some(CELL.to_string())]);
        // given once: asked again, they are read from the disk
        assert!(kept.take("open-1").is_none());
        let again = texts_of(&paths, kept.take("open-1").unwrap_or_default(), from_disk);
        assert_eq!(again[0].as_deref(), Some(after.as_str()));
        // a path not left out is read from the disk too
        let disk_only = texts_of(&["other.inc".to_string()], HashMap::new(), |_| Some("x".to_string()));
        assert_eq!(disk_only, [Some("x".to_string())]);
    }

    #[test]
    fn the_standard_setting_changes_the_reading_and_cache_key_but_not_the_source() {
        const TEXT: &str = "* example\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
        let disk = MemoryProvider::new().with("/w/main.sp", TEXT);
        let mut wire = serde_json::json!({"path": "/w/main.sp", "autoInclude": false});
        let read = |value: &serde_json::Value| {
            let source: Source = serde_json::from_value(value.clone()).unwrap();
            let base = base_options(Default::default(), None, false, source.include_std);
            let doc =
                rnl_view::build_file("/w/main.sp", "main.sp", &disk, &options(&base, None, false)).unwrap().document;
            assert_eq!(doc.files[0].text, TEXT);
            (cache_key(&source), doc.levels[0].svg.clone().unwrap())
        };
        let old = read(&wire);
        wire["includeStd"] = false.into();
        assert_eq!(read(&wire), old);
        wire["includeStd"] = true.into();
        let (key, svg) = read(&wire);
        assert_ne!(key, old.0);
        assert_ne!(svg, old.1);
        assert!(svg.contains("1k"));
    }

    #[test]
    fn a_unit_is_read_with_its_bindings_and_leaves_and_a_netlist_of_none_without() {
        const TB: &str = "* tb\nX1 a b dut\nM1 a b 0 0 nch\n.end\n";
        const CMP: &str = "* cmp\n.subckt comp p q\nR1 p q 1k\n.ends\n";
        let disk = MemoryProvider::new().with("/w/tb/tb.sp", TB).with("/w/cmp/cmp.sp", CMP);
        let unit: Unit = serde_json::from_str(
            r#"{ "bindings": [{ "name": "dut", "entry": "/w/cmp/cmp.sp", "definition": "comp" }], "leaves": ["nch"] }"#,
        )
        .unwrap();
        let read = |unit: Option<&Unit>| {
            let options = options(&base_options(Default::default(), unit, false, false), None, false);
            rnl_view::build_file("/w/tb/tb.sp", "tb.sp", &disk, &options).unwrap().document
        };
        let bound = |d: &rnl_view::Document| -> Vec<_> {
            d.levels.iter().flat_map(|l| &l.children).filter_map(|c| c.bound.clone()).collect()
        };
        let doc = read(Some(&unit));
        assert_eq!(bound(&doc).len(), 1, "{:?}", doc.diagnostics);
        assert_eq!(bound(&doc)[0].entry, "/w/cmp/cmp.sp");
        assert!(doc.diagnostics.iter().all(|d| d.severity != "error"), "{:?}", doc.diagnostics);
        // the same netlist opened alone binds nothing
        assert!(bound(&read(None)).is_empty());
    }

    #[test]
    fn a_layout_solved_for_a_circuit_that_has_changed_is_shown_only_with_use_outdated_layouts() {
        // R1's place, written by the solver for another circuit
        const SOLVED: &str = "* t\nR1 a b 1k\nR2 b 0 1k\n\
            * @RNL(type=\"generated\", priority=\"high\", circuit=\"0000000000000000\") {\n*   #R1 @PLACE(4, 0)\n* }\n.end\n";
        let disk = MemoryProvider::new().with("/w/t.sp", SOLVED);
        let read = |ignore_circuit: bool| {
            let options = options(&base_options(Default::default(), None, ignore_circuit, false), None, false);
            rnl_view::build_file("/w/t.sp", "t.sp", &disk, &options).unwrap().document
        };
        let r1_unplaced =
            |d: &rnl_view::Document| d.levels[0].unplaced.iter().any(|u| u.name.eq_ignore_ascii_case("r1"));
        let outdated = |d: &rnl_view::Document| d.diagnostics.iter().any(|d| d.name == "generated-circuit-changed");
        // as the language reads it: the record takes no effect, with the hint
        let doc = read(false);
        assert!(r1_unplaced(&doc) && outdated(&doc), "{:?}", doc.diagnostics);
        // with Use Outdated Layouts: R1 is where the record puts it, with no hint
        let doc = read(true);
        assert!(!r1_unplaced(&doc) && !outdated(&doc), "{:?}", doc.diagnostics);
    }

    #[test]
    fn only_the_texts_of_the_last_reading_to_show_are_kept_and_only_for_its_open() {
        let kept = KeptTexts::default();
        let disk = MemoryProvider::new().with("/w/top.sp", FIRST).with("/w/cell.inc", CELL);
        read(&kept, "open-1", &disk);
        // another open does not take them, and they stay for their own
        assert!(kept.take("open-2").is_none());
        // the next reading to show starts: those of the open taken over are dropped
        kept.clear();
        assert!(kept.take("open-1").is_none());
        // the next reading's own, kept for its open alone
        read(&kept, "open-2", &disk);
        assert!(kept.take("open-1").is_none());
        let texts = kept.take("open-2").unwrap();
        assert_eq!(texts.get("top.sp").map(String::as_str), Some(FIRST));
        assert_eq!(texts.len(), 1);
        assert!(kept.take("open-2").is_none());
    }

    #[test]
    fn remote_build_context_never_reads_local_disk_and_applies_format3_redirects() {
        let dir = std::env::temp_dir().join(format!("rnl-desktop-remote-iso-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let secret = dir.join("secret.inc");
        std::fs::write(&secret, "* secret\nRSECRET s 0 99k\n").unwrap();
        let secret_path = rnl_files::path_str(&secret);

        let top = format!("* remote\n.include \"{secret_path}\"\n.include \"model.inc\"\nR1 a 0 1k\n.end\n");
        let redirected = "* redirected\nR2 a 0 2k\n";
        let ctx: rnl_view::BuildContext = serde_json::from_value(serde_json::json!({
            "files": {
                "/remote/top.sp": top,
                "/remote/alt/model_v2.inc": redirected,
            },
            "include_redirects": {
                "/remote/top.sp": {
                    "model.inc": { "kind": "direct", "to": "/remote/alt/model_v2.inc" }
                }
            }
        }))
        .unwrap();
        let opened = ctx.open(&Default::default());
        let doc = rnl_view::build("/remote/top.sp", &opened, &BuildOptions::default()).unwrap();
        // Redirected remote file is read; local disk secret is NOT readable by remote context.
        assert!(doc.objects.iter().any(|o| o.name == "R2"));
        assert!(!doc.objects.iter().any(|o| o.name == "RSECRET"));
        assert!(doc.missing.iter().any(|m| m.contains("secret.inc")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
