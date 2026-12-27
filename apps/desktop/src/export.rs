//! File > Export Image (apps/viewer-ui/export-image.js): the core draws a level of the document shown
//! with the overlays the page shows ([`rnl_view::overlays::svg`]), and the app saves the image the
//! page makes of it where the user says. Nothing is written anywhere else.

use tauri::ipc::{InvokeBody, Request};
use tauri::{Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use rnl_runtime::source::{Layered, Provider};

use crate::{files, formats, library, menu, settings, solve};

/// Comment overlay options passed from the viewer to [`export_svg`].
#[derive(Debug, Default, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentExportOptions {
    #[serde(flatten)]
    pub filter: rnl_view::review::Filter,
    #[serde(default)]
    pub crop: Option<String>,
    #[serde(default)]
    pub dark: bool,
    #[serde(default)]
    pub paper: Option<String>,
    #[serde(default)]
    pub recolor_base: Option<bool>,
}

impl CommentExportOptions {
    fn draw_options(&self) -> Result<rnl_view::review::ReviewDrawOptions, String> {
        let crop = match self.crop.as_deref() {
            None => false,
            Some("context") if self.filter.id.is_some() => true,
            Some("context") => return Err("crop \"context\" requires a comment id".into()),
            Some(other) => return Err(format!("unknown comment crop: {other:?}")),
        };
        let options = rnl_view::review::ReviewDrawOptions {
            crop,
            dark: self.dark,
            paper: self.paper.clone(),
            recolor_base: self.recolor_base.unwrap_or(self.dark),
        };
        options.validate()?;
        Ok(options)
    }
}

/// Render `shown` with `overlays` and optional core comment overlays constrained to `shown`.
pub(crate) fn render_level_svg(
    doc: &rnl_view::Document,
    shown: &rnl_view::Level,
    overlays: &rnl_view::OverlayOptions,
    comments: Option<CommentExportOptions>,
) -> Result<String, String> {
    let base = rnl_view::overlays::svg(shown, overlays)?;
    let Some(mut comments) = comments else {
        return Ok(base);
    };
    let draw_opts = comments.draw_options()?;
    comments.filter.level = Some(shown.title.clone());
    comments.filter.host = Some(shown.host);
    let selected = rnl_view::review::select(doc, &comments.filter)?;
    let Some(item) = selected.into_iter().find(|s| std::ptr::eq(s.level, shown)) else {
        if let Some(id) = &comments.filter.id {
            return Err(format!("no comment matches {id}"));
        }
        return Ok(base);
    };
    rnl_view::review::svg_with(doc, &item, base, &draw_opts)
}

/// Fill in the text of other files in `doc.files` when `build_file` left them empty so `with_context`
/// computes the same document/source SHA-256 and object source snippets as a full-document build.
fn hydrate_file_texts(entry: &str, doc: &mut rnl_view::Document, provider: &dyn rnl_runtime::source::Provider) {
    let mut bundled: Option<rnl_runtime::source::MemoryProvider> = None;
    for f in &mut doc.files {
        if !f.text.is_empty() {
            continue;
        }
        let text = if f.path.starts_with('<') {
            bundled.get_or_insert_with(rnl_view::bundled).read(&f.path)
        } else {
            provider.read(&files::located(entry, &f.path)).or_else(|| provider.read(&f.path))
        };
        if let Some(text) = text {
            f.text = text;
        }
    }
}

fn build_document(
    entry: &str,
    provider: &dyn rnl_runtime::source::Provider,
    options: &rnl_view::BuildOptions,
    file: Option<&str>,
    solved: Option<&rnl_runtime::source::MemoryProvider>,
    preview_files: Option<&files::Edits>,
    hydrate_texts: bool,
) -> Result<rnl_view::Document, String> {
    match solved {
        Some(written) => {
            let overlay = preview_files.map(|pf| files::held(entry, pf));
            let mut layers: Vec<&dyn rnl_runtime::source::Provider> = Vec::with_capacity(3);
            if let Some(overlay) = overlay.as_ref() {
                layers.push(overlay);
            }
            layers.push(written);
            layers.push(provider);
            let layered = Layered { layers };
            match file {
                Some(file) => {
                    let mut doc = rnl_view::build_file(entry, file, &layered, options)?.document;
                    if hydrate_texts {
                        hydrate_file_texts(entry, &mut doc, &layered);
                    }
                    Ok(doc)
                }
                None => rnl_view::build(entry, &layered, options),
            }
        }
        None => {
            let file = match file {
                Some(file) => file.to_string(),
                None => rnl_view::outline(entry, provider, options)?
                    .files
                    .into_iter()
                    .next()
                    .map(|f| f.path)
                    .ok_or_else(|| format!("{entry} has no file to read"))?,
            };
            let mut doc = rnl_view::build_file(entry, &file, provider, options)?.document;
            if hydrate_texts {
                hydrate_file_texts(entry, &mut doc, provider);
            }
            Ok(doc)
        }
    }
}

/// Build the export `Document` for `entry` with the exact scope shown:
/// - In preview (`solved` is `Some`), layer optional `preview_files` (solved layout + preview comments)
///   above `solves.written()` above `provider`, and read a single file (`build_file`) when `file` is
///   `Some` or the whole document (`build`) when `file` is `None`.
/// - Outside preview, read the single file `file` (or the entry's first outline file) via `build_file`.
pub(crate) fn build_export_document(
    entry: &str,
    provider: &dyn rnl_runtime::source::Provider,
    options: &rnl_view::BuildOptions,
    file: Option<&str>,
    solved: Option<&rnl_runtime::source::MemoryProvider>,
    preview_files: Option<&files::Edits>,
) -> Result<rnl_view::Document, String> {
    build_document(entry, provider, options, file, solved, preview_files, false)
}

/// Shared resolved inputs for building a document natively in desktop IPC commands (`export_svg`, `comment_summary`).
struct PreparedDocument {
    resolved: crate::reading::ResolvedSource,
    options: rnl_view::BuildOptions,
    paths: Vec<std::path::PathBuf>,
    library: Option<rnl_view::LibraryIndex>,
    solved: Option<rnl_runtime::source::MemoryProvider>,
    file: Option<String>,
    preview_files: Option<files::Edits>,
}

#[allow(clippy::too_many_arguments)]
fn prepare_document(
    settings: &settings::Settings,
    library: &library::Library,
    solves: &solve::Solves,
    auto_include: Option<bool>,
    include_std: Option<bool>,
    pool: Option<Vec<String>>,
    path: Option<String>,
    name: Option<String>,
    text: Option<String>,
    file: Option<String>,
    edits: Option<files::Edits>,
    formats: Option<formats::Formats>,
    preview: Option<bool>,
    preview_files: Option<files::Edits>,
    unit: Option<crate::units::Unit>,
    bindings: Option<Vec<rnl_view::RequestBinding>>,
    leaves: Option<Vec<String>>,
    ignore_circuit: Option<bool>,
    context: Option<serde_json::Value>,
    remote: Option<bool>,
    base_options: rnl_view::BuildOptions,
    missing_preview_msg: &str,
) -> Result<PreparedDocument, String> {
    let is_remote = remote.unwrap_or(false);
    let (paths, library) = if is_remote { (Vec::new(), None) } else { (settings.paths()?, Some(library.snapshot()?)) };
    let solved = if preview == Some(true) {
        Some(solves.written()?.ok_or_else(|| missing_preview_msg.to_string())?)
    } else {
        None
    };
    let mut options = rnl_view::BuildOptions { formats: formats.unwrap_or_default(), ..base_options };
    // Solve > Use Outdated Layouts, as the document shown was read (reading.rs)
    options.runtime.include_std = include_std.unwrap_or(false);
    options.runtime.ignore_circuit = ignore_circuit.unwrap_or(false);
    let (resolved_bindings, resolved_leaves) =
        crate::reading::resolve_bindings_and_leaves(is_remote, unit.as_ref(), bindings.as_deref(), leaves.as_deref());
    options.runtime.bindings = resolved_bindings;
    options.runtime.leaves = resolved_leaves;
    let resolved = crate::reading::ResolvedSource {
        path,
        name,
        text,
        edits,
        pool: pool.unwrap_or_default(),
        auto_include,
        unit,
        context,
        remote: is_remote,
    };
    Ok(PreparedDocument { resolved, options, paths, library, solved, file, preview_files })
}

/// Build the document from resolved inputs and summarize matching comments with optional marks and context.
#[allow(clippy::too_many_arguments)]
pub(crate) fn summarize_resolved(
    resolved: crate::reading::ResolvedSource,
    options: &rnl_view::BuildOptions,
    paths: &[std::path::PathBuf],
    library: Option<&rnl_view::LibraryIndex>,
    file: Option<&str>,
    solved: Option<&rnl_runtime::source::MemoryProvider>,
    preview_files: Option<&files::Edits>,
    filter: &rnl_view::review::Filter,
    summary_options: rnl_view::review::SummaryOptions,
) -> Result<Vec<serde_json::Value>, String> {
    crate::reading::with_resolved_provider(
        resolved,
        &options.formats,
        paths,
        library,
        "a remote source needs a logical path",
        |entry, provider| {
            let doc =
                build_document(entry, provider, options, file, solved, preview_files, summary_options.with_context)?;
            let selected = rnl_view::review::select(&doc, filter)?;
            Ok(rnl_view::review::summary_with(&doc, &selected, summary_options))
        },
    )
}

/// The SVG of `levels[level]` of the reading of `file` of the document at `path`, or of `text` held as the file
/// `name`, or of the entry's own file when `file` is None, read as the page reads it (reading.rs), with
/// `overlays`. `title` must name that level, as the page's document does: a document that is not the one shown is
/// refused. With `preview`, the document is the last solve's, drawn as `solve_preview` builds it (single-file when
/// `file` is Some, whole document when `file` is None): optional `preview_files` (comments committed during preview)
/// over the files the solve wrote over the files as they are. A unit of a library read in place is read with its
/// bindings, leaves and library folders (units.rs).
#[tauri::command]
// Tauri injects the managed state alongside the separate IPC arguments.
#[allow(clippy::too_many_arguments)]
pub async fn export_svg(
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    solves: State<'_, solve::Solves>,
    auto_include: Option<bool>,
    include_std: Option<bool>,
    pool: Option<Vec<String>>,
    path: Option<String>,
    name: Option<String>,
    text: Option<String>,
    file: Option<String>,
    edits: Option<files::Edits>,
    formats: Option<formats::Formats>,
    level: usize,
    title: String,
    overlays: rnl_view::OverlayOptions,
    comments: Option<CommentExportOptions>,
    preview: Option<bool>,
    preview_files: Option<files::Edits>,
    unit: Option<crate::units::Unit>,
    bindings: Option<Vec<rnl_view::RequestBinding>>,
    leaves: Option<Vec<String>>,
    ignore_circuit: Option<bool>,
    context: Option<serde_json::Value>,
    remote: Option<bool>,
) -> Result<String, String> {
    if let Some(comments) = &comments {
        comments.draw_options()?;
    }
    // flylines are asked for, so that the export can leave them out as the page shows (export-image.js)
    let prepared = prepare_document(
        &settings,
        &library,
        &solves,
        auto_include,
        include_std,
        pool,
        path,
        name,
        text,
        file,
        edits,
        formats,
        preview,
        preview_files,
        unit,
        bindings,
        leaves,
        ignore_circuit,
        context,
        remote,
        rnl_view::BuildOptions { flylines: true, ..Default::default() },
        "there is no solve shown to export: solve the netlist again",
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        crate::reading::with_resolved_provider(
            prepared.resolved,
            &prepared.options.formats,
            &prepared.paths,
            prepared.library.as_ref(),
            "a remote source needs a logical path",
            |entry, provider| {
                let doc = build_export_document(
                    entry,
                    provider,
                    &prepared.options,
                    prepared.file.as_deref(),
                    prepared.solved.as_ref(),
                    prepared.preview_files.as_ref(),
                )?;
                let shown = doc.levels.get(level).filter(|l| l.title == title).ok_or_else(|| {
                    format!(
                        "level {title} has changed since the document was loaded: reload or reopen the file and export again"
                    )
                })?;
                render_level_svg(&doc, shown, &overlays, comments)
            },
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Native comment summary for the displayed document scope, matching the WebAssembly `commentSummary` contract
/// with optional mark statements (`with_marks`) and file/object review context (`with_context`).
#[tauri::command]
// Tauri injects the managed state alongside the separate IPC arguments.
#[allow(clippy::too_many_arguments)]
pub async fn comment_summary(
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    solves: State<'_, solve::Solves>,
    auto_include: Option<bool>,
    include_std: Option<bool>,
    pool: Option<Vec<String>>,
    path: Option<String>,
    name: Option<String>,
    text: Option<String>,
    file: Option<String>,
    edits: Option<files::Edits>,
    formats: Option<formats::Formats>,
    filter: rnl_view::review::Filter,
    options: Option<rnl_view::review::SummaryOptions>,
    preview: Option<bool>,
    preview_files: Option<files::Edits>,
    unit: Option<crate::units::Unit>,
    bindings: Option<Vec<rnl_view::RequestBinding>>,
    leaves: Option<Vec<String>>,
    ignore_circuit: Option<bool>,
    context: Option<serde_json::Value>,
    remote: Option<bool>,
) -> Result<Vec<serde_json::Value>, String> {
    let summary_options = options.unwrap_or_default();
    let prepared = prepare_document(
        &settings,
        &library,
        &solves,
        auto_include,
        include_std,
        pool,
        path,
        name,
        text,
        file,
        edits,
        formats,
        preview,
        preview_files,
        unit,
        bindings,
        leaves,
        ignore_circuit,
        context,
        remote,
        rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() },
        "there is no solve preview shown: solve the netlist again",
    )?;
    tauri::async_runtime::spawn_blocking(move || {
        summarize_resolved(
            prepared.resolved,
            &prepared.options,
            &prepared.paths,
            prepared.library.as_ref(),
            prepared.file.as_deref(),
            prepared.solved.as_ref(),
            prepared.preview_files.as_ref(),
            &filter,
            summary_options,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Ask where to save the image in the request's body, named after its `name` header (URI-encoded),
/// an SVG or a PNG as its `kind` header says, and write it there; its path, or None when the dialog
/// is cancelled.
#[tauri::command]
pub async fn save_image(window: WebviewWindow, request: Request<'_>) -> Result<Option<String>, String> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err("save_image takes the image's bytes".into()) };
    let header = |key: &str| request.headers().get(key).and_then(|v| v.to_str().ok()).map(decode);
    let name = header("name").unwrap_or_else(|| "drawing".into());
    let png = header("kind").as_deref() == Some("png");
    let bytes = bytes.clone();
    let (filter, extension) = if png { ("PNG", "png") } else { ("SVG", "svg") };
    let dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(menu::text(window.app_handle(), "Export Image"))
        .set_file_name(name)
        .add_filter(filter, &[extension]);
    let chosen =
        tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file()).await.map_err(|e| e.to_string())?;
    let Some(chosen) = chosen else { return Ok(None) };
    let to = chosen.into_path().map_err(|e| e.to_string())?;
    // (as Save As writes a file: an image that cannot be written whole leaves the old one as it was, and a link is not
    // written through; the dialog has asked before a file is replaced)
    tauri::async_runtime::spawn_blocking(move || rnl_viewer_files::save::write_chosen(&to, &bytes, true).map(|_| to))
        .await
        .map_err(|e| e.to_string())?
        .map(|to| Some(rnl_files::path_str(&to)))
        .map_err(|e| e.to_string())
}

/// Percent-decoding of `encodeURIComponent`, as UTF-8.
fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut k = 0;
    while k < bytes.len() {
        if bytes[k] == b'%' && k + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[k + 1..k + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(byte) = hex {
                out.push(byte);
                k += 3;
                continue;
            }
        }
        out.push(bytes[k]);
        k += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::{build_export_document, decode, render_level_svg, summarize_resolved, CommentExportOptions};
    use rnl_runtime::source::MemoryProvider;
    use std::collections::HashMap;
    use std::path::PathBuf;

    const SAMPLE: &str = "\
* desktop-export-comments
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(20, 0);
* }
* @RNL(type=\"comment\", id=\"open-red\", anchor=\"#R1\", layer=\"red\", text=\"Check R1\") {
*   @LINE(cap=\"round\", join=\"round\") {(-1, 2) (2, 2)};
* }
* @RNL(type=\"comment\", id=\"open-blue\", anchor=\"#R2\", layer=\"blue\", text=\"Check R2\") {
*   @LINE(cap=\"round\", join=\"round\") {(-1, -2) (2, -2)};
* }
* @RNL(type=\"comment\", id=\"done-purple\", anchor=\"#R1\", status=\"resolved\", text=\"Done\") {
*   @RECTANGLE {(-2, -1) (2, 1)};
* }
.subckt child x y
R3 x y 10k
* @RNL {
*   #R3 @PLACE(0, 0);
* }
* @RNL(type=\"comment\", id=\"child-note\", anchor=\"#R3\", text=\"Child\") {
*   @LINE {(0, 1) (2, 1)};
* }
.ends
X1 a 0 child
.end
";

    fn build_sample() -> rnl_view::Document {
        let files = MemoryProvider::new().with("top.sp", SAMPLE);
        let options = rnl_view::BuildOptions { flylines: true, ..Default::default() };
        rnl_view::build("top.sp", &files, &options).expect("build sample")
    }

    fn view_box(svg: &str) -> [f64; 4] {
        let raw = svg.split_once("viewBox=\"").unwrap().1.split('"').next().unwrap();
        let nums: Vec<f64> = raw.split_whitespace().map(|n| n.parse().unwrap()).collect();
        [nums[0], nums[1], nums[2], nums[3]]
    }

    #[test]
    fn names_are_decoded_as_encode_uri_component_wrote_them() {
        assert_eq!(decode("top%20%E7%94%B5%E8%B7%AF-amp.svg"), "top 电路-amp.svg");
        assert_eq!(decode("a%2"), "a%2");
    }

    #[test]
    fn render_level_svg_without_comments_omits_comment_marks() {
        let doc = build_sample();
        let shown = &doc.levels[0];
        let svg = render_level_svg(&doc, shown, &rnl_view::OverlayOptions::default(), None).unwrap();
        assert!(!svg.contains("comment-marks"));
        assert!(!svg.contains("data-comment="));
    }

    #[test]
    fn render_level_svg_applies_status_hidden_layers_and_dark_paper() {
        let doc = build_sample();
        let shown = &doc.levels[0];
        let overlays = rnl_view::OverlayOptions::default();

        let open_only: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "status": "open",
            "hidden_layers": ["blue"],
            "dark": true,
            "paper": "#18181c",
            "recolor_base": false
        }))
        .unwrap();
        let svg = render_level_svg(&doc, shown, &overlays, Some(open_only)).unwrap();
        assert!(svg.contains("class=\"comment-marks\""));
        assert!(svg.contains("class=\"comment-badge\""));
        assert!(svg.contains("data-comment=\"open-red\""));
        assert!(!svg.contains("data-comment=\"open-blue\""));
        assert!(!svg.contains("data-comment=\"done-purple\""));
        assert!(svg.contains("#ff6b7f"));
        assert!(svg.contains("#18181c"));

        let all_statuses: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "status": "all",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let svg_all = render_level_svg(&doc, shown, &overlays, Some(all_statuses)).unwrap();
        assert!(svg_all.contains("data-comment=\"open-red\""));
        assert!(svg_all.contains("data-comment=\"open-blue\""));
        assert!(svg_all.contains("data-comment=\"done-purple\""));
        assert!(svg_all.contains("opacity=\"0.35\""));
        assert!(!svg_all.contains("data-comment=\"child-note\""));
    }

    #[test]
    fn render_level_svg_crops_context_and_rejects_invalid_or_cross_level_requests() {
        let doc = build_sample();
        let shown = &doc.levels[0];
        let overlays = rnl_view::OverlayOptions::default();

        let full = render_level_svg(&doc, shown, &overlays, None).unwrap();
        let crop_opts: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "id": "open-red",
            "status": "all",
            "crop": "context",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let cropped = render_level_svg(&doc, shown, &overlays, Some(crop_opts)).unwrap();
        assert!(cropped.contains("data-comment=\"open-red\""));
        assert!(!cropped.contains("data-comment=\"open-blue\""));
        assert!(view_box(&cropped)[2] < view_box(&full)[2]);

        // Caller cannot select a comment on a different level by overriding filter.level/host.
        let cross_level: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "id": "child-note",
            "level": "child",
            "host": doc.levels[1].host
        }))
        .unwrap();
        let err = render_level_svg(&doc, shown, &overlays, Some(cross_level)).unwrap_err();
        assert!(err.contains("no comment matches child-note"), "unexpected error: {err}");

        let crop_without_id: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "crop": "context"
        }))
        .unwrap();
        assert!(render_level_svg(&doc, shown, &overlays, Some(crop_without_id)).is_err());

        let bad_crop: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "id": "open-red",
            "crop": "tight"
        }))
        .unwrap();
        assert!(render_level_svg(&doc, shown, &overlays, Some(bad_crop)).is_err());

        let bad_paper: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "paper": "white"
        }))
        .unwrap();
        assert!(render_level_svg(&doc, shown, &overlays, Some(bad_paper)).is_err());
    }

    #[test]
    fn build_export_document_overlays_preview_comments_above_solve_without_clobbering_solve() {
        let unsolved = "\
* solve-preview-comments
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(4, 0);
* }
.end
";
        let solved_only = "\
* solve-preview-comments
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(36, 0);
* }
.end
";
        let solved_with_comment = "\
* solve-preview-comments
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(36, 0);
* }
* @RNL(type=\"comment\", id=\"preview-new\", anchor=\"#R2\", layer=\"red\", text=\"Added during preview\") {
*   @LINE(cap=\"round\", join=\"round\") {(-1, 2) (2, 2)};
* }
.end
";
        let provider = MemoryProvider::new().with("/work/top.sp", unsolved);
        let written = MemoryProvider::new().with("/work/top.sp", solved_only);
        let options = rnl_view::BuildOptions { flylines: true, ..Default::default() };
        let overlays = rnl_view::OverlayOptions::default();

        // Without preview_files, unsolved provider edits do not overwrite solves.written().
        let unsolved_doc = build_export_document("/work/top.sp", &provider, &options, None, None, None).unwrap();
        let solved_doc =
            build_export_document("/work/top.sp", &provider, &options, None, Some(&written), None).unwrap();
        let unsolved_svg = render_level_svg(&unsolved_doc, &unsolved_doc.levels[0], &overlays, None).unwrap();
        let solved_svg = render_level_svg(&solved_doc, &solved_doc.levels[0], &overlays, None).unwrap();
        assert!(view_box(&solved_svg)[2] > view_box(&unsolved_svg)[2] + 100.0);

        // With preview_files, comments written during preview layer above solves.written() while keeping the solved layout.
        let mut preview_files = HashMap::new();
        preview_files.insert("top.sp".to_string(), solved_with_comment.to_string());
        let updated_doc =
            build_export_document("/work/top.sp", &provider, &options, None, Some(&written), Some(&preview_files))
                .unwrap();
        let all_opts: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "status": "open",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let updated_svg = render_level_svg(&updated_doc, &updated_doc.levels[0], &overlays, Some(all_opts)).unwrap();
        assert!(updated_svg.contains("data-comment=\"preview-new\""));
        assert!(view_box(&updated_svg)[2] >= view_box(&solved_svg)[2] - 1.0);

        let crop_opts: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "id": "preview-new",
            "status": "all",
            "crop": "context",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let cropped = render_level_svg(&updated_doc, &updated_doc.levels[0], &overlays, Some(crop_opts)).unwrap();
        assert!(cropped.contains("data-comment=\"preview-new\""));
        assert!(view_box(&cropped)[2] < view_box(&updated_svg)[2] * 0.7);
    }

    #[test]
    fn build_export_document_matches_single_file_and_solve_all_preview_scopes() {
        let top = "\
* multi-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
.include sub.inc
X1 a 0 sub
* @RNL {
*   #X1 @PLACE(0, 0);
* }
.end
";
        let sub_unsolved = "\
.subckt sub x y
R1 x y 1k
* @RNL {
*   #R1 @PLACE(0, 0);
* }
.ends sub
";
        let sub_solved = "\
.subckt sub x y
R1 x y 1k
* @RNL {
*   #R1 @PLACE(12, 4);
* }
* @RNL(type=\"comment\", id=\"sub-c1\", anchor=\"#R1\", layer=\"blue\", text=\"Sub comment\") {
*   @LINE {(0, 2) (3, 2)};
* }
.ends sub
";
        let provider = MemoryProvider::new().with("/work/top.sp", top).with("/work/sub.inc", sub_unsolved);
        let written = MemoryProvider::new().with("/work/sub.inc", sub_solved);
        let options = rnl_view::BuildOptions { flylines: true, ..Default::default() };

        // Single-file solve preview (file = Some("sub.inc")) returns only sub.inc's level at index 0.
        let single_doc =
            build_export_document("/work/top.sp", &provider, &options, Some("sub.inc"), Some(&written), None).unwrap();
        assert_eq!(single_doc.levels.len(), 1);
        assert_eq!(single_doc.levels[0].title, "sub");
        let opts: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "status": "open",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let single_svg =
            render_level_svg(&single_doc, &single_doc.levels[0], &rnl_view::OverlayOptions::default(), Some(opts))
                .unwrap();
        assert!(single_svg.contains("data-comment=\"sub-c1\""));

        // Solve All preview (file = None) returns every level of the whole document.
        let whole_doc = build_export_document("/work/top.sp", &provider, &options, None, Some(&written), None).unwrap();
        let titles: Vec<&str> = whole_doc.levels.iter().map(|l| l.title.as_str()).collect();
        assert!(titles.contains(&"top.sp"), "expected top.sp in {titles:?}");
        assert!(titles.contains(&"sub"), "expected sub in {titles:?}");
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "rnl-desktop-export-{label}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn resolved_text(name: &str, text: &str, remote: bool) -> crate::reading::ResolvedSource {
        crate::reading::ResolvedSource {
            path: None,
            name: Some(name.to_string()),
            text: Some(text.to_string()),
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: None,
            remote,
        }
    }

    #[test]
    fn comment_summary_default_and_extended_options_match_core_review_bundle() {
        let build_opts =
            rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() };
        let filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "top.sp", "host": 0 })).unwrap();

        // Default options omit marks, context and revision, matching rnl_view::review::summary byte-for-byte.
        let default_groups = summarize_resolved(
            resolved_text("top.sp", SAMPLE, false),
            &build_opts,
            &[],
            None,
            None,
            None,
            None,
            &filter,
            rnl_view::review::SummaryOptions::default(),
        )
        .unwrap();
        assert_eq!(default_groups.len(), 1);
        let group = &default_groups[0];
        assert_eq!(group["level"], "top.sp");
        assert_eq!(group["host"], 0);
        assert!(group.get("revision").is_none());
        let rows = group["comments"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for row in rows {
            assert!(row.get("marks").is_none());
            assert!(row.get("context").is_none());
        }

        // Compare against direct rnl_view::review::summary_with with both flags enabled.
        let ext_opts = rnl_view::review::SummaryOptions { with_marks: true, with_context: true };
        let ext_groups = summarize_resolved(
            resolved_text("top.sp", SAMPLE, false),
            &build_opts,
            &[],
            None,
            None,
            None,
            None,
            &filter,
            ext_opts,
        )
        .unwrap();
        let ext = &ext_groups[0];
        assert!(ext["revision"]["document_sha256"].as_str().is_some_and(|s| s.len() == 64));
        assert_eq!(ext["revision"]["sources"].as_array().unwrap().len(), 1);
        assert_eq!(ext["revision"]["comment_files"], serde_json::json!(["top.sp"]));
        let red = ext["comments"].as_array().unwrap().iter().find(|c| c["id"] == "open-red").unwrap();
        let marks = red["marks"].as_array().unwrap();
        assert_eq!(marks.len(), 1);
        assert_eq!(marks[0]["kind"], "LINE");
        assert!(marks[0]["scene_points"].as_array().is_some());
        assert!(marks[0]["statement"].as_str().is_some_and(|s| s.contains("@LINE")));
        let objects = red["context"]["objects"].as_array().unwrap();
        let r1 = objects.iter().find(|o| o["ref"] == "#R1").unwrap();
        assert_eq!(r1["kind"], "instance");
        assert!(r1["bounds"].as_array().is_some());
        assert!(r1["source"]["text"].as_str().is_some_and(|s| s.contains("R1 a b 1k")));

        // Unknown fields on Filter or SummaryOptions are rejected by serde.
        assert!(serde_json::from_value::<rnl_view::review::Filter>(serde_json::json!({ "with_marks": true })).is_err());
        assert!(
            serde_json::from_value::<rnl_view::review::SummaryOptions>(serde_json::json!({ "unknown": true })).is_err()
        );
    }

    #[test]
    fn comment_summary_uses_unsaved_edits_and_isolates_remote_sources() {
        let dir = temp_dir("edits-and-remote");
        let top_path = dir.join("top.sp");
        let disk_text = "\
* disk-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a 0 1k
* @RNL { #R1 @PLACE(0, 0); }
* @RNL(type=\"comment\", id=\"disk-only\", anchor=\"#R1\", text=\"From disk\") { @LINE {(0,1) (1,1)}; }
.end
";
        let edited_text = "\
* edited-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a 0 2k
* @RNL { #R1 @PLACE(0, 0); }
* @RNL(type=\"comment\", id=\"unsaved-edit\", anchor=\"#R1\", layer=\"blue\", text=\"Edited in memory\") { @LINE {(0,2) (2,2)}; }
.end
";
        std::fs::write(&top_path, disk_text).unwrap();
        let path_str = rnl_files::path_str(&top_path);
        let build_opts =
            rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() };
        let filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "top.sp", "host": 0 })).unwrap();
        let ext_opts = rnl_view::review::SummaryOptions { with_marks: true, with_context: true };

        // Unsaved edits override disk text for both comments and context source snippets.
        let mut edits = HashMap::new();
        edits.insert("top.sp".to_string(), edited_text.to_string());
        let edited_resolved = crate::reading::ResolvedSource {
            path: Some(path_str.clone()),
            name: None,
            text: None,
            edits: Some(edits),
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: None,
            remote: false,
        };
        let edited_groups =
            summarize_resolved(edited_resolved, &build_opts, &[], None, None, None, None, &filter, ext_opts).unwrap();
        let rows = edited_groups[0]["comments"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "unsaved-edit");
        assert!(rows[0]["context"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["ref"] == "#R1" && o["source"]["text"].as_str().is_some_and(|s| s.contains("2k"))));

        // Remote isolation: even when pointing at a path that exists on local disk and with paths populated,
        // remote=true never reads local disk files and reads only from in-memory context.
        let remote_text = "\
* remote-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R9 x 0 9k
* @RNL { #R9 @PLACE(0, 0); }
* @RNL(type=\"comment\", id=\"remote-only\", anchor=\"#R9\", text=\"Remote\") { @LINE {(0,1) (3,1)}; }
.end
";
        let remote_resolved = crate::reading::ResolvedSource {
            path: Some(path_str.clone()),
            name: None,
            text: None,
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: Some(serde_json::json!({ "files": { path_str.clone(): remote_text } })),
            remote: true,
        };
        let remote_groups = summarize_resolved(
            remote_resolved,
            &build_opts,
            std::slice::from_ref(&dir),
            None,
            None,
            None,
            None,
            &filter,
            ext_opts,
        )
        .unwrap();
        let remote_rows = remote_groups[0]["comments"].as_array().unwrap();
        assert_eq!(remote_rows.len(), 1);
        assert_eq!(remote_rows[0]["id"], "remote-only");
        assert!(remote_rows[0]["context"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o["ref"] == "#R9" && o["source"]["text"].as_str().is_some_and(|s| s.contains("9k"))));

        // A remote source missing from context fails rather than falling back to the local disk file.
        let missing_remote = crate::reading::ResolvedSource {
            path: Some(path_str),
            name: None,
            text: None,
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: Some(serde_json::json!({ "files": {} })),
            remote: true,
        };
        assert!(summarize_resolved(
            missing_remote,
            &build_opts,
            std::slice::from_ref(&dir),
            None,
            None,
            None,
            None,
            &filter,
            ext_opts,
        )
        .is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comment_summary_overlays_preview_comments_above_solve_without_clobbering_solve() {
        let unsolved = "\
* solve-summary
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(4, 0); }
.end
";
        let solved_only = "\
* solve-summary
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(36, 0); }
.end
";
        let solved_with_comment = "\
* solve-summary
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
R1 a b 1k
R2 b 0 2k
* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(36, 0); }
* @RNL(type=\"comment\", id=\"preview-c1\", anchor=\"#R2\", layer=\"red\", text=\"Preview note\") {
*   @LINE {(-1, 2) (2, 2)};
* }
.end
";
        let dir = temp_dir("preview-summary");
        let top_path = dir.join("top.sp");
        std::fs::write(&top_path, unsolved).unwrap();
        let path_str = rnl_files::path_str(&top_path);
        let written = MemoryProvider::new().with(&path_str, solved_only);
        let mut preview_files = HashMap::new();
        preview_files.insert("top.sp".to_string(), solved_with_comment.to_string());
        let build_opts =
            rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() };
        let filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "top.sp", "host": 0 })).unwrap();
        let ext_opts = rnl_view::review::SummaryOptions { with_marks: true, with_context: true };

        let resolved = crate::reading::ResolvedSource {
            path: Some(path_str),
            name: None,
            text: None,
            edits: None,
            pool: Vec::new(),
            auto_include: Some(false),
            unit: None,
            context: None,
            remote: false,
        };
        let groups = summarize_resolved(
            resolved,
            &build_opts,
            &[],
            None,
            None,
            Some(&written),
            Some(&preview_files),
            &filter,
            ext_opts,
        )
        .unwrap();
        let rows = groups[0]["comments"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["id"], "preview-c1");
        let r2 = rows[0]["context"]["objects"].as_array().unwrap().iter().find(|o| o["ref"] == "#R2").unwrap();
        // R2 stays at solved x=36, not unsolved x=4.
        assert!(r2["at"][0].as_f64().unwrap() > 30.0, "expected solved R2 x>30, got {r2}");
        assert!(rows[0]["marks"][0]["scene_points"][0][0].as_f64().unwrap() > 30.0);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comment_summary_matches_full_build_for_included_subcircuit_and_sidecar_files() {
        let dir = temp_dir("multi-and-sidecar");
        let top_text = "\
* multi-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
.include sub.inc
R0 a 0 1k
X1 a 0 sub
* @RNL { #R0 @PLACE(0, 0); #X1 @PLACE(12, 0); }
.end
";
        let sub_text = "\
.subckt sub x y
R1 x y 5k
* @RNL { #R1 @PLACE(6, 4); }
* @RNL(type=\"comment\", id=\"sub-note\", anchor=\"#R1\", layer=\"green\", text=\"Check sub R1\") {
*   @LINE {(0, 1) (2, 1)};
* }
.ends sub
";
        let sidecar_text = "\
* review sidecar
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
.include top.sp
* @RNL(type=\"comment\", id=\"side-top\", anchor=\"#R0\", layer=\"blue\", text=\"Sidecar on R0\") {
*   @LINE {(0, 2) (3, 2)};
* }
";
        let top_path = dir.join("top.sp");
        let sub_path = dir.join("sub.inc");
        let sidecar_path = dir.join("top.sp.comment.rnl");
        std::fs::write(&top_path, top_text).unwrap();
        std::fs::write(&sub_path, sub_text).unwrap();
        std::fs::write(&sidecar_path, sidecar_text).unwrap();

        let build_opts =
            rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() };
        let ext_opts = rnl_view::review::SummaryOptions { with_marks: true, with_context: true };

        // 1. Viewing included subcircuit file `sub.inc` under entry `top.sp`.
        let top_str = rnl_files::path_str(&top_path);
        let full_provider = rnl_files::FsProvider::new(&[]);
        let full_doc = rnl_view::build(&top_str, &full_provider, &build_opts).unwrap();
        let sub_host = full_doc.levels.iter().find(|l| l.title == "sub").unwrap().host;
        let sub_filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "sub", "host": sub_host })).unwrap();
        let expected_sub = rnl_view::review::summary_with(
            &full_doc,
            &rnl_view::review::select(&full_doc, &sub_filter).unwrap(),
            ext_opts,
        );
        let desktop_sub = summarize_resolved(
            crate::reading::ResolvedSource {
                path: Some(top_str),
                name: None,
                text: None,
                edits: None,
                pool: Vec::new(),
                auto_include: Some(false),
                unit: None,
                context: None,
                remote: false,
            },
            &build_opts,
            &[],
            None,
            Some("sub.inc"),
            None,
            None,
            &sub_filter,
            ext_opts,
        )
        .unwrap();
        assert_eq!(desktop_sub, expected_sub);

        // 2. Viewing sidecar `top.sp.comment.rnl` whose comment anchors `#R0` defined in included `top.sp`:
        // hydrated file texts ensure `revision` hashes and `#R0`'s source snippet match full-document build identically.
        let sidecar_str = rnl_files::path_str(&sidecar_path);
        let full_sidecar = rnl_view::build(&sidecar_str, &full_provider, &build_opts).unwrap();
        let side_filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "top.sp.comment.rnl", "host": 0 })).unwrap();
        let expected_side = rnl_view::review::summary_with(
            &full_sidecar,
            &rnl_view::review::select(&full_sidecar, &side_filter).unwrap(),
            ext_opts,
        );
        let desktop_side = summarize_resolved(
            crate::reading::ResolvedSource {
                path: Some(sidecar_str),
                name: None,
                text: None,
                edits: None,
                pool: Vec::new(),
                auto_include: Some(false),
                unit: None,
                context: None,
                remote: false,
            },
            &build_opts,
            &[],
            None,
            Some("top.sp.comment.rnl"),
            None,
            None,
            &side_filter,
            ext_opts,
        )
        .unwrap();
        assert_eq!(desktop_side, expected_side);
        let r0 = desktop_side[0]["comments"][0]["context"]["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["ref"] == "#R0")
            .unwrap();
        assert!(r0["source"]["text"].as_str().is_some_and(|s| s.contains("R0 a 0 1k")));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn comment_summary_pinned_shown_files_ignore_external_disk_drift() {
        let dir = temp_dir("pinned-drift");
        let top_v1 = "\
* pinned-top
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
.include sub.inc
R1 a 0 1k
X1 a 0 sub
* @RNL { #R1 @PLACE(0, 0); #X1 @PLACE(12, 0); }
* @RNL(type=\"comment\", id=\"orig-c1\", anchor=\"#R1\", layer=\"red\", text=\"Original R1 note\") {
*   @LINE {(0, 1) (2, 1)};
* }
.end
";
        let sub_v1 = "\
.subckt sub x y
R2 x y 2k
* @RNL { #R2 @PLACE(0, 0); }
.ends sub
";
        let top_disk_v2 = "\
* external-rewrite
* @RNL(type=\"header\") { @VERSION(\"0.4\") }
.include sub.inc
R1 a 0 99k
X1 a 0 sub
* @RNL { #R1 @PLACE(40, 20); #X1 @PLACE(50, 20); }
* @RNL(type=\"comment\", id=\"orig-c1\", anchor=\"#R1\", layer=\"red\", text=\"Modified on disk\") {
*   @LINE {(0, 1) (2, 1)};
*   @LINE {(2, 1) (4, 2)};
* }
.end
";
        let top_path = dir.join("top.sp");
        let sub_path = dir.join("sub.inc");
        std::fs::write(&top_path, top_v1).unwrap();
        std::fs::write(&sub_path, sub_v1).unwrap();
        let top_str = rnl_files::path_str(&top_path);

        let build_opts =
            rnl_view::BuildOptions { svg: false, primitives: false, flylines: false, ..Default::default() };
        let filter: rnl_view::review::Filter =
            serde_json::from_value(serde_json::json!({ "level": "top.sp", "host": 0 })).unwrap();
        let ext_opts = rnl_view::review::SummaryOptions { with_marks: true, with_context: true };

        let baseline = summarize_resolved(
            crate::reading::ResolvedSource {
                path: Some(top_str.clone()),
                name: None,
                text: None,
                edits: None,
                pool: Vec::new(),
                auto_include: Some(false),
                unit: None,
                context: None,
                remote: false,
            },
            &build_opts,
            &[],
            None,
            Some("top.sp"),
            None,
            None,
            &filter,
            ext_opts,
        )
        .unwrap();

        // Simulate external disk edit after the document was loaded in the viewer.
        std::fs::write(&top_path, top_disk_v2).unwrap();

        // Pinning the displayed files into `edits` keeps summary, marks, context and revision 100% aligned with v1.
        let mut pinned = HashMap::new();
        pinned.insert("top.sp".to_string(), top_v1.to_string());
        pinned.insert("sub.inc".to_string(), sub_v1.to_string());
        let after_drift = summarize_resolved(
            crate::reading::ResolvedSource {
                path: Some(top_str),
                name: None,
                text: None,
                edits: Some(pinned),
                pool: Vec::new(),
                auto_include: Some(false),
                unit: None,
                context: None,
                remote: false,
            },
            &build_opts,
            &[],
            None,
            Some("top.sp"),
            None,
            None,
            &filter,
            ext_opts,
        )
        .unwrap();
        assert_eq!(after_drift, baseline);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
