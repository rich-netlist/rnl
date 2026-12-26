//! File > Export Image (apps/viewer-ui/export-image.js): the core draws a level of the document shown
//! with the overlays the page shows ([`rnl_view::overlays::svg`]), and the app saves the image the
//! page makes of it where the user says. Nothing is written anywhere else.

use tauri::ipc::{InvokeBody, Request};
use tauri::{Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

use rnl_runtime::source::Layered;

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
                Some(file) => Ok(rnl_view::build_file(entry, file, &layered, options)?.document),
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
            Ok(rnl_view::build_file(entry, &file, provider, options)?.document)
        }
    }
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
    let is_remote = remote.unwrap_or(false);
    let (paths, library) = if is_remote { (Vec::new(), None) } else { (settings.paths()?, Some(library.snapshot()?)) };
    let solved = if preview == Some(true) {
        Some(solves.written()?.ok_or("there is no solve shown to export: solve the netlist again")?)
    } else {
        None
    };
    let pool = pool.unwrap_or_default();
    // flylines are asked for, so that the export can leave them out as the page shows (export-image.js)
    let mut options =
        rnl_view::BuildOptions { formats: formats.unwrap_or_default(), flylines: true, ..Default::default() };
    // Solve > Use Outdated Layouts, as the document shown was read (reading.rs)
    options.runtime.include_std = include_std.unwrap_or(false);
    options.runtime.ignore_circuit = ignore_circuit.unwrap_or(false);
    let (resolved_bindings, resolved_leaves) =
        crate::reading::resolve_bindings_and_leaves(is_remote, unit.as_ref(), bindings.as_deref(), leaves.as_deref());
    options.runtime.bindings = resolved_bindings;
    options.runtime.leaves = resolved_leaves;
    tauri::async_runtime::spawn_blocking(move || {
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
            "a remote source needs a logical path",
            |entry, provider| {
                let doc = build_export_document(
                    entry,
                    provider,
                    &options,
                    file.as_deref(),
                    solved.as_ref(),
                    preview_files.as_ref(),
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
    use super::{build_export_document, decode, render_level_svg, CommentExportOptions};
    use rnl_runtime::source::MemoryProvider;
    use std::collections::HashMap;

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
        let updated_doc = build_export_document(
            "/work/top.sp",
            &provider,
            &options,
            None,
            Some(&written),
            Some(&preview_files),
        )
        .unwrap();
        let all_opts: CommentExportOptions = serde_json::from_value(serde_json::json!({
            "status": "open",
            "dark": false,
            "paper": "#ffffff",
            "recolor_base": false
        }))
        .unwrap();
        let updated_svg =
            render_level_svg(&updated_doc, &updated_doc.levels[0], &overlays, Some(all_opts)).unwrap();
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
        let cropped =
            render_level_svg(&updated_doc, &updated_doc.levels[0], &overlays, Some(crop_opts)).unwrap();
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
        let single_doc = build_export_document(
            "/work/top.sp",
            &provider,
            &options,
            Some("sub.inc"),
            Some(&written),
            None,
        )
        .unwrap();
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
        let whole_doc =
            build_export_document("/work/top.sp", &provider, &options, None, Some(&written), None).unwrap();
        let titles: Vec<&str> = whole_doc.levels.iter().map(|l| l.title.as_str()).collect();
        assert!(titles.contains(&"top.sp"), "expected top.sp in {titles:?}");
        assert!(titles.contains(&"sub"), "expected sub in {titles:?}");
    }
}
