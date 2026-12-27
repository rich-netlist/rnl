//! The core for WebAssembly (decision 0008): [`rnl_view::build`], [`rnl_view::outline`],
//! [`rnl_edit::write`] with a build of what it wrote, [`rnl_edit::replace::replace_records`],
//! [`rnl_edit::comments::edit_comments`] and [`rnl_edit::comments::comment_file`],
//! [`rnl_view::catalog`], and the drawings
//! of the objects a build lists without a position, on request, behind a small C-style interface
//! over linear memory,
//! a JSON request in and a JSON response out. It needs no generated glue: the module imports
//! nothing, and a page or a Worker calls its exports as `js/core.js` does.
//!
//! A call goes like this:
//!
//! 1. `rnl_request(len)` makes room for a request of `len` bytes and returns where to write it.
//! 2. The caller writes the request there: a [`Request`] as UTF-8 JSON.
//! 3. `rnl_build()` answers it and returns the length of the answer, a [`Response`] as UTF-8
//!    JSON; `rnl_response()` returns where it is. It stays there until the next call.
//!
//! A panic traps: the call throws in JavaScript, and the instance must not be used for another
//! request. The panic hook keeps the message first, so the caller can read it with
//! `rnl_panic_len()` and `rnl_panic_message()` before it replaces the instance. Running out of
//! memory traps without a panic; `rnl_alloc_failed()` then says how much could not be allocated.
//!
//! Addresses and lengths are `usize`, an `i32` to WebAssembly. The buffers are statics owned by
//! the module, so the exports need no unsafe code: the caller writes only into the room
//! `rnl_request` made, and reads only what the other exports point to. The only unsafe code passes
//! allocations on to the system allocator, to note one that fails.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, Once, PoisonError};

use rnl_runtime::source::{normalize, MemoryProvider};
use rnl_runtime::Options;
use rnl_view::{
    BuildOptions, Catalog, CatalogOptions, Document, Drawings, FileResult, FileSymbols, Outline, Parts, Snapshot,
    UnplacedDrawing,
};
use serde::{Deserialize, Serialize};

mod manifest;

/// What to build: the workspace and how. Fields the core does not know are ignored, so that a
/// frontend can ask for options an older core does not have yet.
#[derive(Deserialize, Debug)]
pub struct Request {
    /// Return only the entry text ready for an explicit save (16.3).
    #[serde(default)]
    pub prepare_save: bool,
    /// Optional inspection SVG export; geometry is always available in the Document.
    #[serde(default)]
    pub overlays: Option<rnl_view::OverlayOptions>,
    /// Draw selected comments after the inspection overlays.
    pub comments: Option<Box<CommentPicture>>,
    /// The path of the file to open, as the frontend names it (see [`rnl_view::build`]).
    pub entry: String,
    /// The same flat workspace fields are used for builds, edits and solves.
    #[serde(flatten)]
    pub context: Box<rnl_view::BuildContext>,
    /// "spice" or "spectre", instead of guessing from the entry.
    pub dialect: Option<String>,
    /// The format set for files, by path as in `files` ([`rnl_view::BuildOptions::formats`]); the
    /// library index reads its files with them too.
    #[serde(default)]
    pub formats: BTreeMap<String, String>,
    /// Use the standard package at the root (16.3); true when not given.
    #[serde(default = "yes")]
    pub std: bool,
    /// Add the standard package to the main file (16.3); false when omitted.
    #[serde(default)]
    pub include_std: bool,
    /// The version of the standard package at the root, whatever the files' language version, such
    /// as "0.4" ([`rnl_runtime::Options::std_version`]); by the language version when not given.
    #[serde(default)]
    pub std_version: Option<String>,
    /// Write each level's SVG; true when not given.
    #[serde(default = "yes")]
    pub svg: bool,
    /// Give each level's primitives; false when not given.
    #[serde(default)]
    pub primitives: bool,
    /// Draw each level's flylines in its SVG and primitives, those of every net, each a group of
    /// class "flyline" in the SVG with a hit ([`rnl_view::BuildOptions::flylines`]); false when not
    /// given.
    #[serde(default)]
    pub flylines: bool,
    /// Give each level its geometry hints, as `rnl check` prints them
    /// ([`rnl_view::BuildOptions::hints`]); false when not given, and experimental.
    #[serde(default)]
    pub hints: bool,
    /// Give each level its solve status, what a frontend decides from whether to solve it
    /// (decision 0008); false when not given.
    #[serde(default)]
    pub status: bool,
    /// Give each level its constraints after expansion, with no solver; experimental
    /// ([`rnl_view::BuildOptions::constraints`]).
    #[serde(default)]
    pub constraints: bool,
    /// The values to build a subcircuit's parameters with, for showing
    /// ([`rnl_view::BuildOptions::bind`]): only the Document's lists of parameters change.
    #[serde(default)]
    pub bind: Option<rnl_view::Bind>,
    /// The names the instances of the build's own files name, bound to subcircuits of other
    /// files, read for their ports alone: a library read in place, one unit at a time
    /// ([`rnl_runtime::Options::bindings`]). A binding comes before a definition of the same name
    /// in the files read. Empty when not given.
    #[serde(default)]
    pub bindings: Vec<rnl_view::RequestBinding>,
    /// The subcircuit names meant to stay outside a library read in place: an instance of one that
    /// no file defines is drawn as a box, with no hint of a missing include
    /// ([`rnl_runtime::Options::leaves`]). Empty when not given.
    #[serde(default)]
    pub leaves: Vec<String>,
    /// Let a record of the solver whose circuit has changed take effect all the same, with no
    /// hint ([`rnl_runtime::Options::ignore_circuit`], 17); false when not given.
    #[serde(default)]
    pub ignore_circuit: bool,
    /// Leave the drawings of the objects without a position out of the Document and keep them to
    /// give on request ([`DrawingsRequest`]), until the next build that asks for it; false, the
    /// Document carrying them, when not given.
    #[serde(default)]
    pub lazy_unplaced: bool,
    /// The parts of the editor interface's snapshot to give: with them, the answer is a
    /// [`rnl_view::Snapshot`] instead of a Document.
    pub parts: Option<PartsRequest>,
    /// Give the outline of the entry instead of its Document: what reading its files gives before
    /// any RNL is interpreted ([`rnl_view::outline`]). The fields that say how to draw are
    /// ignored; false when not given.
    #[serde(default)]
    pub outline: bool,
    /// Read only this file of the document, as the document names it (`SourceFile::path`), in the
    /// context of the entry, and give its [`FileResult`] instead of the Document
    /// ([`rnl_view::build_file`]); with `lazy_unplaced`, the drawings are kept as for a Document.
    pub file: Option<String>,
    /// Read the outline or the file through the reading cache of the module: the host document the
    /// last such request read is taken when every file it read reads the same, and kept for the
    /// next ([`rnl_view::ReadingCache`]). The answer is the same as without. A request without it
    /// neither takes from the cache nor changes it; false when not given.
    #[serde(default)]
    pub cache: bool,
    /// Drop what the reading cache of the module holds before the request is answered; false when
    /// not given.
    #[serde(default)]
    pub forget: bool,
    /// Give the geometry hints of this file of the document, as the document names it, from the
    /// reading the last file request about it with `cache` and without `hints` kept, instead of a
    /// Document ([`rnl_view::file_hints_cached`]): `{"hints": ...}`, or `{"error": "not kept"}`
    /// when the cache keeps no such reading over the same files. The fields that say how to read
    /// the files are those of that request; those that say how to draw are ignored.
    pub hints_of: Option<String>,
    /// Give the texts of the files in a file request's answer; true when not given. With false,
    /// each `SourceFile.text` is empty but those of the bundled packages
    /// ([`rnl_view::leave_out_texts`]): the frontend puts back those of the files it gave.
    #[serde(default = "yes")]
    pub texts: bool,
    /// Give the spans in a file request's answer; true when not given. With false and `cache`,
    /// when the request keeps its reading (without `hints`), `Document.spans` is empty and the
    /// spans are kept with the reading, for `rest_of` ([`rnl_view::ReadingCache::keep_spans`]);
    /// otherwise the answer has them.
    #[serde(default = "yes")]
    pub spans: bool,
    /// Give what the answer of this file of the document, as the document names it, was left
    /// without, from the reading the last file request about it with `cache` and `"spans": false`
    /// kept ([`rnl_view::file_rest_cached`]): `{"rest": {"spans": ..., "hints": ...}}`, or
    /// `{"error": "not kept"}` when the cache keeps no such reading over the same files. The fields
    /// that say how to read the files are those of that request.
    pub rest_of: Option<String>,
    /// Give the symbols the subcircuits of this file give themselves, as the document names it,
    /// instead of a Document ([`rnl_view::symbols`]). The fields that say how to draw are ignored.
    pub symbols: Option<String>,
    /// Panic with this message, to test that the caller still gets an answer.
    #[cfg(feature = "test-panic")]
    pub panic: Option<String>,
    /// Allocate until there is no memory left, to test that the caller learns why the core stopped.
    #[cfg(feature = "test-panic")]
    #[serde(default)]
    pub out_of_memory: bool,
}

fn yes() -> bool {
    true
}

/// The parts of a snapshot ([`rnl_view::Parts`]): the Document unless `drawing` is false, and
/// each level's host circuit and model when asked for.
#[derive(Deserialize, Debug)]
pub struct PartsRequest {
    #[serde(default = "yes")]
    pub drawing: bool,
    #[serde(default)]
    pub host: bool,
    #[serde(default)]
    pub model: bool,
}

/// What to write: an edit transaction's ops into its netlist ([`rnl_edit::write`]), and the
/// Document of what was written. The fields beside `write` are those of a [`Request`], but
/// `entry` and `dialect`: the netlist is the entry, in the dialect of the write.
#[derive(Deserialize, Debug)]
pub struct WriteRequest {
    #[serde(default)]
    pub overlays: Option<rnl_view::OverlayOptions>,
    pub write: rnl_edit::WriteRequest,
    /// Further files, such as the packages of `package_dirs`.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub package_dirs: Vec<String>,
    /// As in a [`Request`].
    #[serde(default)]
    pub search_paths: Vec<String>,
    #[serde(default = "yes")]
    pub std: bool,
    /// Add the standard package to the main file (16.3); false when omitted.
    #[serde(default)]
    pub include_std: bool,
    #[serde(default)]
    pub std_version: Option<String>,
    #[serde(default = "yes")]
    pub svg: bool,
    #[serde(default)]
    pub primitives: bool,
    #[serde(default)]
    pub flylines: bool,
    #[serde(default)]
    pub hints: bool,
    #[serde(default)]
    pub status: bool,
}

/// What a write answers: the netlist with the ops written into it, and its Document, whose
/// diagnostics say how what was written reads.
#[derive(Serialize, Debug)]
pub struct Written {
    pub text: String,
    pub document: Document,
}

/// What to replace: the records of one level of the netlist at `entry`, in the file that holds the
/// level ([`rnl_edit::replace::replace_records`]). The other fields are those of a [`Request`], but
/// the ones that only a viewer's library needs.
#[derive(Deserialize, Debug)]
pub struct ReplaceRequest {
    pub replace_records: ReplaceQuery,
    /// The path of the main file of the netlist, as the frontend names it.
    pub entry: String,
    /// The same flat workspace fields are used for builds, edits and solves.
    #[serde(flatten)]
    pub context: Box<rnl_view::BuildContext>,
    #[serde(default)]
    pub bindings: Vec<rnl_view::RequestBinding>,
    #[serde(default)]
    pub leaves: Vec<String>,
    pub dialect: Option<String>,
    #[serde(default)]
    pub formats: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub std: bool,
    /// Add the standard package to the main file (16.3); false when omitted.
    #[serde(default)]
    pub include_std: bool,
    #[serde(default)]
    pub std_version: Option<String>,
}

/// The level whose records are replaced, and the records that take their place.
#[derive(Deserialize, Debug)]
pub struct ReplaceQuery {
    /// The title of the level: a subcircuit name, or the name of its file for a file level.
    pub level: String,
    /// The new records, RNL source without comment markers: one or more `@RNL(…) {…}`.
    pub records: String,
}

/// What a replace answers: the file that holds the level, with its new text, and how many records
/// were taken out and put in. The caller writes the file; no other file changes.
#[derive(Serialize, Debug)]
pub struct Replaced {
    /// The path of the file, as the workspace names it, normalized.
    pub path: String,
    pub text: String,
    pub removed: usize,
    pub added: usize,
}

/// What to change: the comment records (2.10) of the file at `entry`, one change at the user's
/// request ([`rnl_edit::comments::edit_comments`]). The other fields are those of a
/// [`ReplaceRequest`].
#[derive(Deserialize, Debug)]
pub struct CommentRequest {
    /// The change, such as `{"op": "add-comment", "anchor": "#M1", "text": "Why 1k?"}`.
    pub edit_comments: rnl_edit::comments::CommentOp,
    /// The caller's time and randomness, which a module has neither of.
    pub stamp: StampQuery,
    /// The path of the file whose comments change, as the frontend names it.
    pub entry: String,
    /// The same flat workspace fields are used for builds, edits and solves.
    #[serde(flatten)]
    pub context: Box<rnl_view::BuildContext>,
    #[serde(default)]
    pub bindings: Vec<rnl_view::RequestBinding>,
    #[serde(default)]
    pub leaves: Vec<String>,
    pub dialect: Option<String>,
    #[serde(default)]
    pub formats: BTreeMap<String, String>,
    #[serde(default = "yes")]
    pub std: bool,
    #[serde(default)]
    pub include_std: bool,
    #[serde(default)]
    pub std_version: Option<String>,
}

/// The time of a change, in whole seconds since 1970-01-01 UTC, which is written to the minute; and
/// the seed a new `id` is drawn from ([`rnl_edit::comments::Stamp`]).
#[derive(Deserialize, Debug)]
pub struct StampQuery {
    pub seconds: i64,
    pub seed: u64,
}

/// What a comment change answers: the file with its new text, the `id` of the comment written or
/// changed, and the replies deleted with it. The caller writes the file; no other file changes.
#[derive(Serialize, Debug)]
pub struct Commented {
    /// The path of the file, as the workspace names it, normalized.
    pub path: String,
    pub text: String,
    pub id: String,
    /// The replies taken out with a comment deleted, its whole thread; 0 for every other change.
    pub replies: usize,
}

/// What a new comment file is for: the netlist it includes, by the path the include writes, and
/// its dialect ([`rnl_edit::comments::comment_file`]).
#[derive(Deserialize, Debug)]
pub struct CommentFileRequest {
    pub comment_file: CommentFileQuery,
}

#[derive(Deserialize, Debug)]
pub struct CommentFileQuery {
    /// The path of the netlist from the comment file, such as `amp.sp`.
    pub source: String,
    /// "spice" or "spectre".
    pub dialect: String,
}

/// What to list: the catalog of the packages the core has ([`rnl_view::catalog`]), those of
/// `package_dirs` among `files` and the bundled ones under them, as a build finds packages by name.
#[derive(Deserialize, Debug)]
pub struct CatalogRequest {
    pub catalog: CatalogQuery,
    /// The frontend's files, among them those of its package directories, as in a [`Request`].
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    #[serde(default)]
    pub package_dirs: Vec<String>,
    /// Read each package with the standard package of its language version (16.3); true when not
    /// given.
    #[serde(default = "yes")]
    pub std: bool,
    /// Add the standard package to the main file (16.3); false when omitted.
    #[serde(default)]
    pub include_std: bool,
    /// The version of the standard package each package is read with, as in a [`Request`].
    #[serde(default)]
    pub std_version: Option<String>,
}

/// Which packages a catalog lists ([`rnl_view::CatalogOptions`]).
#[derive(Deserialize, Debug)]
pub struct CatalogQuery {
    /// Only the packages of these names; every package when not given.
    pub packages: Option<Vec<String>>,
    /// Every version of each package, not only the newest; false when not given.
    #[serde(default)]
    pub all_versions: bool,
}

/// What to draw: the objects at `items` of `levels[level].unplaced` of the Document that the last
/// build with `lazy_unplaced` gave, whose drawings the core kept.
#[derive(Deserialize, Debug)]
pub struct DrawingsRequest {
    pub drawings: DrawingsQuery,
}

#[derive(Deserialize, Debug)]
pub struct DrawingsQuery {
    pub level: usize,
    pub items: Vec<usize>,
    /// The names of the objects as the caller has them, which must be those of the build, so that
    /// a request about a Document that was built again is refused, not answered with other objects.
    #[serde(default)]
    pub names: Vec<String>,
}

/// What to list: the formats a file can be read with, and the format each of `detect`, by path
/// and text, has when none is set for it ([`rnl_view::detect_format`]).
#[derive(Deserialize, Debug)]
pub struct FormatsRequest {
    pub formats: FormatsQuery,
}

#[derive(Deserialize, Debug, Default)]
pub struct FormatsQuery {
    #[serde(default)]
    pub detect: BTreeMap<String, String>,
}

/// What a [`FormatsRequest`] answers.
#[derive(Serialize, Debug)]
pub struct FormatList {
    pub list: Vec<rnl_view::FormatInfo>,
    /// The format of each file of `detect`, by its path.
    pub detected: BTreeMap<String, String>,
}

/// A folders request: `{"folders": {"paths": [...]}}`, the paths of the files of folders as a browser gives a
/// folder chosen or dropped, each whose first part is the folder included, or a file given alone
/// ([`rnl_view::folder::folders_listing`]).
#[derive(Deserialize)]
pub struct FoldersRequest {
    pub folders: FolderPaths,
}

/// The paths of a [`FoldersRequest`].
#[derive(Deserialize)]
pub struct FolderPaths {
    pub paths: Vec<String>,
}

/// A PATH-listing request: `{"path_listing": {"dir": "...", "paths": [...], "subfolders": true}}`, the paths of what is
/// below a PATH folder as a host gives them ([`rnl_view::path_folder::path_listing`]).
#[derive(Deserialize)]
pub struct PathListingRequest {
    pub path_listing: PathFolder,
}

/// The PATH folder of a [`PathListingRequest`].
#[derive(Deserialize)]
pub struct PathFolder {
    /// The folder, as the answer names it and its files.
    pub dir: String,
    /// What is below it: `/`-separated, relative to it, a folder's ending in `/`.
    pub paths: Vec<String>,
    /// Whether it is added with its sub-folders.
    #[serde(default)]
    pub subfolders: bool,
}

/// The answer to a request: `{"document": ...}`, `{"outline": ...}`, `{"file": ...}`, `{"hints": ...}`,
/// `{"rest": ...}`, `{"symbols": ...}`, `{"snapshot": ...}`, `{"written": ...}`,
/// `{"replaced": ...}`, `{"commented": ...}`, `{"comment_file": ...}`, `{"catalog": ...}`,
/// `{"drawings": ...}`, `{"formats": ...}`, `{"bundled": ...}`, `{"folders": ...}`,
/// `{"path_listing": ...}` or `{"error": "..."}`.
#[derive(Serialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Response {
    Manifest(Box<rnl_manifest::Manifest>),
    #[serde(rename = "manifest_error")]
    ManifestError(rnl_manifest::ManifestError),
    #[serde(rename = "comment_summary")]
    CommentSummary(Vec<serde_json::Value>),
    #[serde(rename = "comment_svg")]
    CommentSvg(Vec<serde_json::Value>),
    Library(Vec<String>),
    /// The Document of the entry.
    Document(Box<Document>),
    /// The outline of the entry, when the request asks for `outline`.
    Outline(Box<Outline>),
    /// The reading of one file of the entry, when the request names a `file`.
    File(Box<FileResult>),
    /// The geometry hints of one file of the entry, when the request names a file for `hints_of`.
    Hints(Box<rnl_view::FileHints>),
    /// What a file's answer was left without, when the request names a file for `rest_of`.
    Rest(Box<rnl_view::FileRest>),
    /// The symbols of the subcircuits of a file, when the request names a file for `symbols`.
    Symbols(Box<FileSymbols>),
    /// The snapshot of the entry, when the request asks for `parts`.
    Snapshot(Box<Snapshot>),
    /// The netlist a [`WriteRequest`] wrote, and its Document.
    Written(Box<Written>),
    /// The entry text ready to save, including any standard package selected by the setting.
    Prepared(String),
    /// The file a [`ReplaceRequest`] replaced the records of a level in.
    Replaced(Box<Replaced>),
    /// The file a [`CommentRequest`] changed the comments of.
    Commented(Box<Commented>),
    /// The text of the comment file a [`CommentFileRequest`] asks for.
    #[serde(rename = "comment_file")]
    CommentFile(String),
    /// The catalog a [`CatalogRequest`] asks for.
    Catalog(Box<Catalog>),
    /// The drawings a [`DrawingsRequest`] asks for, one for each object it names, in order.
    Drawings(Vec<UnplacedDrawing>),
    /// The formats a [`FormatsRequest`] asks for.
    Formats(Box<FormatList>),
    /// The bundled packages a frontend lists among its built-in ones, by path with their texts, when the
    /// request has a `bundled` field ([`rnl_view::bundled_listed`]): all but those of a draft series.
    Bundled(BTreeMap<String, String>),
    /// The files of the folders a [`FoldersRequest`] gives, as every viewer lists a folder included
    /// ([`rnl_view::folder::folders_listing`]).
    Folders(rnl_view::folder::Listing),
    /// What the PATH folder a [`PathListingRequest`] gives lists, as every viewer lists one
    /// ([`rnl_view::path_folder::path_listing`]).
    #[serde(rename = "path_listing")]
    PathListing(rnl_view::path_folder::PathListing),
    /// Why there is none: the request is not a [`Request`], a [`WriteRequest`], a
    /// [`ReplaceRequest`], a [`CatalogRequest`] or a [`DrawingsRequest`], the entry cannot be read,
    /// the records cannot be replaced (the message begins with the kind of
    /// the refusal, such as `RNL8405 writeback-replace-region-encrypted`), or no build kept the
    /// drawings asked for.
    Error(String),
    /// The refusals of a write, whatever language version it names, and those of a comment change
    /// or a comment file: the error string, with the kind's number and name and the host
    /// diagnostics (none for a comment) added as machine-readable fields.
    #[serde(untagged)]
    EditError {
        error: String,
        code: String,
        name: &'static str,
        diagnostics: Vec<rnl_view::Diagnostic>,
    },
}

thread_local! {
    static LIBRARY: RefCell<rnl_view::LibraryIndex> = RefCell::new(rnl_view::LibraryIndex::default());
    /// The drawings of the last build with `lazy_unplaced`, for the requests for drawings that
    /// follow it. A module is one thread, so they are kept with everything else it keeps.
    static DRAWN: RefCell<Option<Drawings>> = const { RefCell::new(None) };
    /// The reading cache of the requests with `cache` ([`Request::cache`]).
    static CACHE: RefCell<rnl_view::ReadingCache> = RefCell::new(rnl_view::ReadingCache::new());
}

fn invalid_request(e: serde_json::Error) -> Response {
    Response::Error(format!("the request is not valid: {e}"))
}

/// Answer a request given as JSON: a write when it has a `write` field, a replace when it has a
/// `replace_records` field, a comment change when it has an `edit_comments` field, a comment file
/// when it has a `comment_file` field, a catalog for `catalog` without an entry, drawings when it has a
/// `drawings` field, the formats when it has a `formats` field and no `entry`, else a build.
pub fn respond(request: &[u8]) -> Response {
    let value: serde_json::Value = match serde_json::from_slice(request) {
        Ok(v) => v,
        Err(e) => return invalid_request(e),
    };
    if value.get("library").is_some() {
        return respond_library(value);
    }
    if value.get("write").is_some() {
        return respond_write(value);
    }
    if value.get("replace_records").is_some() {
        return respond_replace(value);
    }
    if value.get("comment_summary").is_some() || value.get("comment_svg").is_some() {
        return respond_review(value);
    }
    if value.get("edit_comments").is_some() {
        return respond_comments(value);
    }
    if value.get("comment_file").is_some() {
        return respond_comment_file(value);
    }
    if value.get("manifest").is_some() && value.get("entry").is_none() {
        return manifest::respond(value);
    }
    if value.get("catalog").is_some() && value.get("entry").is_none() {
        return respond_catalog(value);
    }
    if value.get("drawings").is_some() {
        return respond_drawings(value);
    }
    if value.get("bundled").is_some() && value.get("entry").is_none() {
        return Response::Bundled(rnl_view::bundled_listed());
    }
    if value.get("folders").is_some() && value.get("entry").is_none() {
        return respond_folders(value);
    }
    if value.get("path_listing").is_some() && value.get("entry").is_none() {
        return respond_path_listing(value);
    }
    // a build sets formats too: a request for the list has no entry
    if value.get("formats").is_some() && value.get("entry").is_none() {
        return respond_formats(value);
    }
    respond_request(value)
}

/// Flat for compatibility with comment_svg. Keep the optional filter off the normal build stack.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CommentPicture {
    #[serde(flatten)]
    filter: rnl_view::review::Filter,
    crop: Option<String>,
    #[serde(default)]
    dark: bool,
    paper: Option<String>,
    recolor_base: Option<bool>,
}

impl CommentPicture {
    fn options(&self) -> rnl_view::review::ReviewDrawOptions {
        rnl_view::review::ReviewDrawOptions {
            crop: self.crop.is_some(),
            dark: self.dark,
            paper: self.paper.clone(),
            recolor_base: self.recolor_base.unwrap_or(self.dark),
        }
    }

    #[inline(never)]
    fn validate(&self) -> Result<(), String> {
        if self.crop.is_some() && (self.crop.as_deref() != Some("context") || self.filter.id.is_none()) {
            return Err("crop needs context and a comment id".into());
        }
        self.options().validate()
    }

    #[inline(never)]
    fn render(&self, doc: &Document) -> Result<Vec<(usize, String)>, String> {
        use rnl_view::review::{select, svg_with};
        let opts = self.options();
        let mut images = Vec::new();
        for item in select(doc, &self.filter)? {
            let base = item.level.svg.as_ref().ok_or("comment export needs an SVG")?;
            images.push((item.level.host, svg_with(doc, &item, base.clone(), &opts)?));
        }
        Ok(images)
    }
}

/// Apply to the response only. Never store decorated SVGs in the reading cache.
#[inline(never)]
fn with_comments(mut response: Response, picture: &CommentPicture, standalone: bool) -> Response {
    let doc = match &mut response {
        Response::Document(d) => d.as_mut(),
        Response::File(f) => &mut f.document,
        Response::Snapshot(s) if s.drawing.is_some() => s.drawing.as_mut().unwrap(),
        _ => return response,
    };
    let images = match picture.render(doc) {
        Ok(images) => images,
        Err(e) => return Response::Error(e),
    };
    let mut images = images.into_iter().peekable();
    let mut result = Vec::new();
    for level in &mut doc.levels {
        // select preserves document order, including non-contiguous hosts in a single file.
        if let Some((host, svg)) = images.next_if(|(host, _)| *host == level.host) {
            if standalone {
                result.push(serde_json::json!({"level":level.title,"host":host,"svg":svg}));
            } else {
                level.svg = Some(svg);
            }
        }
    }
    if standalone {
        Response::CommentSvg(result)
    } else {
        response
    }
}

#[inline(never)]
fn respond_review(mut value: serde_json::Value) -> Response {
    if value.get("comment_svg").is_some() {
        if value.get("comment_summary").is_some() {
            return Response::Error("choose comment_summary or comment_svg".into());
        }
        value["comments"] = value["comment_svg"].take();
        let mut request = match prepare_request(value) {
            Ok(r) => r,
            Err(e) => return e,
        };
        let Some(picture) = request.comments.as_deref() else {
            return Response::Error("expected comment options".into());
        };
        request.options.svg = true;
        request.options.primitives = false;
        // Exporting a different file must not replace deferred drawings or pending source spans.
        let response = match &request.file {
            Some(file) => respond_file(
                &request.entry,
                file,
                &request.files,
                &request.options,
                false,
                false,
                true,
                request.texts,
                request.overlays.as_ref(),
            ),
            None => respond_build(&request.entry, &request.files, &request.options, request.overlays.as_ref()),
        };
        return with_comments(response, picture, true);
    }
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SummaryRequest {
        #[serde(flatten)]
        filter: rnl_view::review::Filter,
        #[serde(default)]
        with_marks: bool,
        #[serde(default)]
        with_context: bool,
    }
    let request_options = match serde_json::from_value::<Box<SummaryRequest>>(value["comment_summary"].take()) {
        Ok(v) => v,
        Err(e) => return invalid_request(e),
    };
    let mut request = match prepare_request(value) {
        Ok(r) => r,
        Err(e) => return e,
    };
    request.options.svg = false;
    request.options.primitives = false;
    let doc = match rnl_view::build(&request.entry, &request.files, &request.options) {
        Ok(d) => d,
        Err(e) => return Response::Error(e),
    };
    let options = rnl_view::review::SummaryOptions {
        with_marks: request_options.with_marks,
        with_context: request_options.with_context,
    };
    match rnl_view::review::select(&doc, &request_options.filter) {
        Ok(selected) => Response::CommentSummary(rnl_view::review::summary_with(&doc, &selected, options)),
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_library(value: serde_json::Value) -> Response {
    #[derive(Deserialize)]
    struct Update {
        library: Query,
        #[serde(default)]
        pool: Vec<String>,
        #[serde(default)]
        files: BTreeMap<String, String>,
        /// The formats set for files by path, as a build's ([`Request::formats`]).
        #[serde(default)]
        formats: BTreeMap<String, String>,
    }
    #[derive(Deserialize)]
    struct Query {
        #[serde(default)]
        reload: bool,
        #[serde(default)]
        refresh: Vec<String>,
    }
    match serde_json::from_value::<Update>(value) {
        Ok(update) => {
            let files = MemoryProvider {
                files: update.files.into_iter().map(|(p, t)| (normalize(&p), t)).collect(),
                ..MemoryProvider::default()
            };
            let pool: Vec<_> = update.pool.iter().map(|p| normalize(p)).collect();
            let files = rnl_runtime::source::FilePool { files: &files, paths: &pool };
            Response::Library(LIBRARY.with(|index| {
                let mut index = index.borrow_mut();
                index.set_formats(update.formats);
                index.invalidate(&update.library.refresh);
                index.update(&pool, &files, update.library.reload)
            }))
        }
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_write(value: serde_json::Value) -> Response {
    match serde_json::from_value(value) {
        Ok(w) => write(w),
        Err(e) => Response::EditError {
            error: format!("the request is not valid: {e}"),
            code: rnl_runtime::diag::codes::EDIT_FIELD_INVALID.number(),
            name: rnl_runtime::diag::codes::EDIT_FIELD_INVALID.name(),
            diagnostics: Vec::new(),
        },
    }
}

#[inline(never)]
fn respond_replace(value: serde_json::Value) -> Response {
    match serde_json::from_value(value) {
        Ok(r) => replace_records(r),
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_comments(value: serde_json::Value) -> Response {
    match serde_json::from_value(value) {
        Ok(c) => edit_comments(c),
        Err(e) => edit_invalid(e),
    }
}

#[inline(never)]
fn respond_comment_file(value: serde_json::Value) -> Response {
    match serde_json::from_value::<CommentFileRequest>(value) {
        Ok(c) => match rnl_edit::comments::comment_file(&c.comment_file.source, &c.comment_file.dialect) {
            Ok(text) => Response::CommentFile(text),
            Err(e) => failed(e),
        },
        Err(e) => edit_invalid(e),
    }
}

#[inline(never)]
fn respond_catalog(value: serde_json::Value) -> Response {
    match serde_json::from_value(value) {
        Ok(c) => catalog(c),
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_drawings(value: serde_json::Value) -> Response {
    match serde_json::from_value::<DrawingsRequest>(value) {
        Ok(d) => drawings(d.drawings),
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_folders(value: serde_json::Value) -> Response {
    match serde_json::from_value::<FoldersRequest>(value) {
        Ok(f) => {
            Response::Folders(rnl_view::folder::folders_listing(&f.folders.paths, rnl_view::folder::INCLUDE_FOLDER))
        }
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_path_listing(value: serde_json::Value) -> Response {
    match serde_json::from_value::<PathListingRequest>(value) {
        Ok(p) => {
            let p = p.path_listing;
            Response::PathListing(rnl_view::path_folder::path_listing(&p.dir, &p.paths, p.subfolders))
        }
        Err(e) => invalid_request(e),
    }
}

#[inline(never)]
fn respond_formats(value: serde_json::Value) -> Response {
    match serde_json::from_value::<FormatsRequest>(value) {
        Ok(f) => {
            let detected =
                f.formats.detect.iter().map(|(p, t)| (p.clone(), rnl_view::detect_format(p, t).to_string())).collect();
            Response::Formats(Box::new(FormatList { list: rnl_view::formats(), detected }))
        }
        Err(e) => invalid_request(e),
    }
}

struct PreparedRequest {
    entry: String,
    files: rnl_view::Opened,
    options: Box<BuildOptions>,
    prepare_save: bool,
    forget: bool,
    hints_of: Option<String>,
    rest_of: Option<String>,
    outline: bool,
    symbols: Option<String>,
    file: Option<String>,
    parts: Option<PartsRequest>,
    cache: bool,
    lazy_unplaced: bool,
    spans: bool,
    texts: bool,
    overlays: Option<rnl_view::OverlayOptions>,
    comments: Option<Box<CommentPicture>>,
}

#[inline(never)]
fn parse_request(value: serde_json::Value) -> Result<Box<Request>, serde_json::Error> {
    serde_json::from_value(value).map(Box::new)
}

#[inline(never)]
fn open_workspace(workspace: rnl_view::BuildContext, formats: &BTreeMap<String, String>) -> rnl_view::Opened {
    LIBRARY.with(|index| workspace.open_kept(formats, &mut index.borrow_mut()))
}

#[inline(never)]
fn prepare_request(value: serde_json::Value) -> Result<Box<PreparedRequest>, Response> {
    let request = match parse_request(value) {
        Ok(r) => r,
        Err(e) => return Err(invalid_request(e)),
    };
    #[cfg(feature = "test-panic")]
    if let Some(message) = &request.panic {
        panic!("{message}");
    }
    #[cfg(feature = "test-panic")]
    if request.out_of_memory {
        // room that is never written, so that it costs address space rather than pages
        let mut kept: Vec<Vec<u8>> = Vec::new();
        loop {
            kept.push(Vec::with_capacity(1 << 30));
        }
    }
    if let Some(picture) = &request.comments {
        picture.validate().map_err(Response::Error)?;
    }
    let request = *request;
    // the files as every build and solve of a frontend reads them, with the index of the Library kept between builds
    let files = open_workspace(*request.context, &request.formats);
    let options = Box::new(BuildOptions {
        dialect: request.dialect,
        formats: request.formats,
        runtime: Options {
            std: request.std,
            include_std: request.include_std,
            std_version: request.std_version,
            bindings: request.bindings.into_iter().map(Into::into).collect(),
            leaves: request.leaves,
            ignore_circuit: request.ignore_circuit,
            ..Options::default()
        },
        svg: request.svg,
        primitives: request.primitives,
        flylines: request.flylines,
        hints: request.hints,
        status: request.status,
        constraints: request.constraints,
        bind: request.bind,
    });
    Ok(Box::new(PreparedRequest {
        entry: request.entry,
        files,
        options,
        prepare_save: request.prepare_save,
        forget: request.forget,
        hints_of: request.hints_of,
        rest_of: request.rest_of,
        outline: request.outline,
        symbols: request.symbols,
        file: request.file,
        parts: request.parts,
        cache: request.cache,
        lazy_unplaced: request.lazy_unplaced,
        spans: request.spans,
        texts: request.texts,
        overlays: request.overlays,
        comments: request.comments,
    }))
}

#[inline(never)]
fn respond_request(value: serde_json::Value) -> Response {
    let mut request = match prepare_request(value) {
        Ok(r) => r,
        Err(resp) => return resp,
    };
    if let Some(picture) = request.comments.as_deref() {
        request.options.svg = true;
        return with_comments(respond_prepared(&request), picture, false);
    }
    respond_prepared(&request)
}

#[inline(never)]
fn respond_prepared(request: &PreparedRequest) -> Response {
    if request.prepare_save {
        return respond_prepare_save(&request.entry, &request.files, &request.options);
    }
    if request.forget {
        CACHE.with(|cache| cache.borrow_mut().clear());
    }
    if let Some(file) = &request.hints_of {
        return respond_hints(&request.entry, file, &request.files, &request.options);
    }
    if let Some(file) = &request.rest_of {
        return respond_rest(&request.entry, file, &request.files, &request.options);
    }
    if request.outline {
        return respond_outline(&request.entry, request.cache, &request.files, &request.options);
    }
    if let Some(file) = &request.symbols {
        return respond_symbols(&request.entry, file, &request.files, &request.options);
    }
    if let Some(file) = &request.file {
        return respond_file(
            &request.entry,
            file,
            &request.files,
            &request.options,
            request.cache,
            request.lazy_unplaced,
            request.spans,
            request.texts,
            request.overlays.as_ref(),
        );
    }
    if let Some(p) = &request.parts {
        return respond_snapshot(&request.entry, &request.files, &request.options, p, request.overlays.as_ref());
    }
    if request.lazy_unplaced {
        return respond_build_drawn(&request.entry, &request.files, &request.options, request.overlays.as_ref());
    }
    respond_build(&request.entry, &request.files, &request.options, request.overlays.as_ref())
}

#[inline(never)]
fn respond_prepare_save(entry: &str, files: &dyn rnl_runtime::source::Provider, options: &BuildOptions) -> Response {
    let reading = rnl_edit::replace::Reading {
        entry,
        dialect: options.dialect.as_deref(),
        formats: &options.formats,
        options: &options.runtime,
    };
    match rnl_edit::replace::prepare_save(&reading, files) {
        Ok(text) => Response::Prepared(text),
        Err(e) => failed(e),
    }
}

#[inline(never)]
fn respond_hints(
    entry: &str,
    file: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
) -> Response {
    let hints = CACHE.with(|cache| rnl_view::file_hints_cached(entry, file, files, options, &mut cache.borrow_mut()));
    match hints {
        Ok(h) => Response::Hints(Box::new(h)),
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_rest(
    entry: &str,
    file: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
) -> Response {
    let rest = CACHE.with(|cache| rnl_view::file_rest_cached(entry, file, files, options, &mut cache.borrow_mut()));
    match rest {
        Ok(r) => Response::Rest(Box::new(r)),
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_outline(
    entry: &str,
    cache: bool,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
) -> Response {
    let outline = if cache {
        CACHE.with(|cache| rnl_view::outline_cached(entry, files, options, &mut cache.borrow_mut()))
    } else {
        rnl_view::outline(entry, files, options)
    };
    match outline {
        Ok(o) => Response::Outline(Box::new(o)),
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_symbols(
    entry: &str,
    file: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
) -> Response {
    match rnl_view::symbols(entry, file, files, options) {
        Ok(s) => Response::Symbols(Box::new(s)),
        Err(e) => Response::Error(e),
    }
}

#[allow(clippy::too_many_arguments)]
fn respond_file(
    entry: &str,
    file: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
    cache: bool,
    lazy_unplaced: bool,
    spans: bool,
    texts: bool,
    overlays: Option<&rnl_view::OverlayOptions>,
) -> Response {
    let built = match (cache, lazy_unplaced) {
        (true, true) => CACHE.with(|cache| {
            rnl_view::build_file_drawn_cached(entry, file, files, options, &mut cache.borrow_mut())
                .map(|(f, d)| (f, Some(d)))
        }),
        (true, false) => CACHE.with(|cache| {
            rnl_view::build_file_cached(entry, file, files, options, &mut cache.borrow_mut()).map(|f| (f, None))
        }),
        (false, true) => rnl_view::build_file_drawn(entry, file, files, options).map(|(f, d)| (f, Some(d))),
        (false, false) => rnl_view::build_file(entry, file, files, options).map(|f| (f, None)),
    };
    match built {
        Ok((mut f, drawn)) => {
            if let Some(o) = overlays {
                if let Err(e) = rnl_view::overlays::apply(&mut f.document, o) {
                    return Response::Error(e);
                }
            }
            if let Some(drawn) = drawn {
                DRAWN.with(|slot| *slot.borrow_mut() = Some(drawn));
            }
            // a smaller answer, when asked for: the spans kept for rest_of, the texts left to the frontend
            if !spans && cache {
                CACHE.with(|cache| cache.borrow_mut().keep_spans(&mut f));
            }
            if !texts {
                rnl_view::leave_out_texts(&mut f);
            }
            Response::File(Box::new(f))
        }
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_snapshot(
    entry: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
    p: &PartsRequest,
    overlays: Option<&rnl_view::OverlayOptions>,
) -> Response {
    let parts = Parts { drawing: p.drawing, host: p.host, model: p.model };
    match rnl_view::snapshot(entry, files, options, parts) {
        Ok(mut s) => {
            if let (Some(d), Some(o)) = (&mut s.drawing, overlays) {
                if let Err(e) = rnl_view::overlays::apply(d, o) {
                    return Response::Error(e);
                }
            }
            Response::Snapshot(Box::new(s))
        }
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_build_drawn(
    entry: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
    overlays: Option<&rnl_view::OverlayOptions>,
) -> Response {
    match rnl_view::build_drawn(entry, files, options) {
        Ok((mut d, drawn)) => {
            if let Some(o) = overlays {
                if let Err(e) = rnl_view::overlays::apply(&mut d, o) {
                    return Response::Error(e);
                }
            }
            DRAWN.with(|slot| *slot.borrow_mut() = Some(drawn));
            Response::Document(Box::new(d))
        }
        Err(e) => Response::Error(e),
    }
}

#[inline(never)]
fn respond_build(
    entry: &str,
    files: &dyn rnl_runtime::source::Provider,
    options: &BuildOptions,
    overlays: Option<&rnl_view::OverlayOptions>,
) -> Response {
    match rnl_view::build(entry, files, options) {
        Ok(mut d) => {
            if let Some(o) = overlays {
                if let Err(e) = rnl_view::overlays::apply(&mut d, o) {
                    return Response::Error(e);
                }
            }
            Response::Document(Box::new(d))
        }
        Err(e) => Response::Error(e),
    }
}

/// The drawings of the objects a request names, from the last build that kept them.
#[inline(never)]
fn drawings(query: DrawingsQuery) -> Response {
    DRAWN.with(|slot| match slot.borrow().as_ref() {
        None => Response::Error("no build has kept drawings: build with lazy_unplaced first".to_string()),
        Some(d) => match d.unplaced(query.level, &query.items, &query.names) {
            Ok(drawn) => Response::Drawings(drawn),
            Err(e) => Response::Error(e),
        },
    })
}

/// Write, then build what was written as the entry, among the request's files.
#[inline(never)]
fn write(request: WriteRequest) -> Response {
    let files = request.files.into_iter().map(|(path, text)| (normalize(&path), text)).collect();
    let mut files = MemoryProvider { files, package_dirs: request.package_dirs, search_paths: request.search_paths };
    let runtime = Options {
        std: request.std,
        include_std: request.include_std,
        std_version: request.std_version.clone(),
        ..Options::default()
    };
    // a write that names a version this writer does not write is refused with its kind too
    let text = match rnl_edit::write_with_options_diagnosed(&request.write, &files, &runtime) {
        Ok(written) => written.text,
        Err(e) => {
            return Response::EditError {
                error: e.message,
                code: e.code.number(),
                name: e.code.name(),
                diagnostics: e.diagnostics,
            }
        }
    };
    // the netlist built under the name it was written under, so that it reads the same
    let entry = rnl_edit::entry_of(&request.write);
    files.insert(&normalize(&entry), &text);
    let options = BuildOptions {
        dialect: Some(request.write.dialect),
        formats: BTreeMap::new(),
        runtime: Options {
            std: request.std,
            include_std: request.include_std,
            std_version: request.std_version.clone(),
            ..Options::default()
        },
        svg: request.svg,
        primitives: request.primitives,
        flylines: request.flylines,
        hints: request.hints,
        status: request.status,
        constraints: false,
        bind: None,
    };
    match rnl_view::build(&entry, &files, &options) {
        Ok(mut document) => {
            if let Some(o) = &request.overlays {
                if let Err(e) = rnl_view::overlays::apply(&mut document, o) {
                    return Response::Error(e);
                }
            }
            Response::Written(Box::new(Written { text, document }))
        }
        Err(e) => Response::Error(e),
    }
}

/// Replace the records of a level in the file that holds it, with the records the request gives.
#[inline(never)]
fn replace_records(request: ReplaceRequest) -> Response {
    let files = request.context.open(&request.formats);
    let options = Options {
        bindings: request.bindings.into_iter().map(Into::into).collect(),
        leaves: request.leaves,
        std: request.std,
        include_std: request.include_std,
        std_version: request.std_version,
        ..Options::default()
    };
    let reading = rnl_edit::replace::Reading {
        entry: &request.entry,
        dialect: request.dialect.as_deref(),
        formats: &request.formats,
        options: &options,
    };
    let query = &request.replace_records;
    match rnl_edit::replace::replace_records(&reading, &files, &query.level, &query.records) {
        Ok(done) => Response::Replaced(Box::new(Replaced {
            path: done.path,
            text: done.text,
            removed: done.removed,
            added: done.added,
        })),
        Err(e) => Response::Error(e.to_string()),
    }
}

/// Make one change to the comments of the request's entry, with the caller's time and seed.
#[inline(never)]
fn edit_comments(request: CommentRequest) -> Response {
    let files = request.context.open(&request.formats);
    let options = Options {
        bindings: request.bindings.into_iter().map(Into::into).collect(),
        leaves: request.leaves,
        std: request.std,
        include_std: request.include_std,
        std_version: request.std_version,
        ..Options::default()
    };
    let reading = rnl_edit::replace::Reading {
        entry: &request.entry,
        dialect: request.dialect.as_deref(),
        formats: &request.formats,
        options: &options,
    };
    let stamp = rnl_edit::comments::Stamp {
        time: rnl_edit::comments::utc_minute(request.stamp.seconds),
        seed: request.stamp.seed,
    };
    match rnl_edit::comments::edit_comments(&reading, &files, &request.edit_comments, &stamp) {
        Ok(done) => Response::Commented(Box::new(Commented {
            path: done.path,
            text: done.text,
            id: done.id,
            replies: done.replies,
        })),
        Err(e) => failed(e),
    }
}

/// A comment change or comment file refused, with the kind of the refusal; or the file unread.
fn failed(failure: rnl_edit::replace::Failure) -> Response {
    match failure {
        rnl_edit::replace::Failure::Refused(refused) => Response::EditError {
            error: refused.to_string(),
            code: refused.code.number(),
            name: refused.code.name(),
            diagnostics: Vec::new(),
        },
        rnl_edit::replace::Failure::Unreadable(why) => Response::Error(why),
    }
}

/// A comment request that is not one, refused as a write's is.
fn edit_invalid(e: serde_json::Error) -> Response {
    let code = rnl_runtime::diag::codes::EDIT_FIELD_INVALID;
    Response::EditError {
        error: format!("the request is not valid: {e}"),
        code: code.number(),
        name: code.name(),
        diagnostics: Vec::new(),
    }
}

/// List the packages a catalog request asks for.
#[inline(never)]
fn catalog(request: CatalogRequest) -> Response {
    let files = request.files.into_iter().map(|(path, text)| (normalize(&path), text)).collect();
    let files = MemoryProvider { files, package_dirs: request.package_dirs, ..MemoryProvider::default() };
    let options = CatalogOptions {
        packages: request.catalog.packages,
        all_versions: request.catalog.all_versions,
        runtime: Options {
            std: request.std,
            include_std: request.include_std,
            std_version: request.std_version,
            ..Options::default()
        },
    };
    Response::Catalog(Box::new(rnl_view::catalog(&files, &options)))
}

/// [`respond`], with the answer as JSON.
pub fn respond_json(request: &[u8]) -> String {
    serde_json::to_string(&respond(request)).expect("a response has only string keys")
}

/// The request, written by the caller where [`rnl_request`] said.
static REQUEST: Mutex<Vec<u8>> = Mutex::new(Vec::new());
/// The answer to the last request.
static RESPONSE: Mutex<String> = Mutex::new(String::new());
/// The message of the last panic, kept by the panic hook for the caller to read after the trap.
static PANIC: Mutex<String> = Mutex::new(String::new());
/// The size of an allocation that failed in the last call; 0 when none did.
static FAILED_ALLOCATION: AtomicUsize = AtomicUsize::new(0);

/// The system allocator, noting the size of an allocation that fails. Running out of memory
/// aborts without calling the panic hook, so this is how the caller learns of it.
struct NotingAllocator;

#[global_allocator]
static ALLOCATOR: NotingAllocator = NotingAllocator;

// SAFETY: every call goes to `System` as it came, with the caller's guarantees; a failure is noted
// in an atomic, which does not allocate.
unsafe impl GlobalAlloc for NotingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        noted(System.alloc(layout), layout.size())
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        noted(System.alloc_zeroed(layout), layout.size())
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        noted(System.realloc(ptr, layout, new_size), new_size)
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        System.dealloc(ptr, layout)
    }
}

/// An allocation's result, after noting its size when it failed.
fn noted(ptr: *mut u8, size: usize) -> *mut u8 {
    if ptr.is_null() {
        FAILED_ALLOCATION.store(size, Ordering::Relaxed);
    }
    ptr
}

/// Make room for a request of `len` bytes and return where to write it.
#[no_mangle]
pub extern "C" fn rnl_request(len: usize) -> *mut u8 {
    begin();
    let mut request = lock(&REQUEST);
    request.clear();
    request.resize(len, 0);
    request.as_mut_ptr()
}

/// Answer the request written where [`rnl_request`] said, and return the length of the answer.
#[no_mangle]
pub extern "C" fn rnl_build() -> usize {
    begin();
    let request = std::mem::take(&mut *lock(&REQUEST));
    let answer = respond_json(&request);
    let mut response = lock(&RESPONSE);
    *response = answer;
    response.len()
}

/// Where the answer to the last request is.
#[no_mangle]
pub extern "C" fn rnl_response() -> *const u8 {
    lock(&RESPONSE).as_ptr()
}

/// The length of the message of the panic that stopped the last call; 0 when none did.
#[no_mangle]
pub extern "C" fn rnl_panic_len() -> usize {
    lock(&PANIC).len()
}

/// Where the message of the panic that stopped the last call is.
#[no_mangle]
pub extern "C" fn rnl_panic_message() -> *const u8 {
    lock(&PANIC).as_ptr()
}

/// The size in bytes of the allocation that failed in the last call; 0 when none did.
#[no_mangle]
pub extern "C" fn rnl_alloc_failed() -> usize {
    FAILED_ALLOCATION.load(Ordering::Relaxed)
}

/// Start a call: keep the messages of panics, and forget what stopped the call before.
fn begin() {
    keep_panic_messages();
    lock(&PANIC).clear();
    FAILED_ALLOCATION.store(0, Ordering::Relaxed);
}

/// A buffer behind its lock. A panic that held the lock leaves nothing half done that matters:
/// on WebAssembly it ends the instance anyway.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keep the message of a panic for the caller, before the hook that was there. On
/// `wasm32-unknown-unknown` a panic aborts, which traps, and the default hook has nowhere to print.
fn keep_panic_messages() {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            {
                let mut message = lock(&PANIC);
                message.clear();
                let _ = write!(message, "{info}");
            }
            previous(info);
        }));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const NETLIST: &str = "* untitled
R1 a 0 1k
C1 a 0 1p
* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }
* @RNL {
*   #R1 @PLACE(0, 0);
*   #C1 @PLACE(4, 0)
* }
.end
";

    fn answer(request: Value) -> Value {
        serde_json::from_str(&respond_json(request.to_string().as_bytes())).unwrap()
    }

    // Compare both sides after the same JSON transport. Parsing a JSON float without
    // float_roundtrip may round its final bit differently from an in-memory to_value.
    fn wire(value: impl Serialize) -> Value {
        serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap()
    }

    #[test]
    fn file_pool_is_separate_from_open_files_and_resolves_packages_and_includes() {
        let top = "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\") }\n.include \"part.inc\"\n.end\n";
        let files = json!({
            "/work/top.sp": top,
            "/pool/custom.rnl": "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\") }\n@RNL {}\n",
            "/pool/part.inc": "R1 a 0 1k\n"
        });
        let without = answer(json!({ "entry": "/work/top.sp", "files": files }));
        assert!(without["document"]["diagnostics"].as_array().unwrap().iter().any(|d| d["severity"] == "error"));
        let with =
            answer(json!({ "entry": "/work/top.sp", "files": files, "pool": ["/pool/custom.rnl", "/pool/part.inc"] }));
        assert!(
            !with["document"]["diagnostics"].as_array().unwrap().iter().any(|d| d["severity"] == "error"),
            "{with}"
        );
        assert_eq!(with["document"]["files"].as_array().unwrap().len(), 2);
        assert!(with["document"]["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["message"].as_str().unwrap().contains("/pool/part.inc")));
    }

    #[test]
    fn path_folders_are_searched_as_the_desktop_searches_them() {
        // PATH folders /A and /B, given as folders and not as pool files: a bare include is DIR/NAME in each in order,
        // not a file of that name in a version folder; the pool is searched before them
        let top = "* top\n.include \"part.inc\"\n.end\n";
        let files = json!({
            "/work/top.sp": top,
            "/A/1.0/part.inc": "R1 a 0 1k\n",
            "/B/part.inc": "R2 a 0 1k\n",
            "/pool/part.inc": "R3 a 0 1k\n"
        });
        let named = |v: &serde_json::Value, path: &str| {
            v["document"]["diagnostics"]
                .as_array()
                .unwrap()
                .iter()
                .any(|d| d["message"].as_str().unwrap().contains(path))
        };
        let path = json!({ "entry": "/work/top.sp", "files": files, "package_dirs": ["/A", "/B"], "search_paths": ["/A", "/B"] });
        let v = answer(path.clone());
        assert!(named(&v, "/B/part.inc") && !named(&v, "/A/1.0/part.inc"), "{v}");
        let mut pooled = path;
        pooled["pool"] = json!(["/pool/part.inc"]);
        assert!(named(&answer(pooled), "/pool/part.inc"));
    }

    #[test]
    fn a_file_of_0_2_or_0_3_is_not_read() {
        for version in ["0.2", "0.3"] {
            let text = format!(
                "* t\nR1 a b 1k\n* @RNL(type=\"header\") {{ @VERSION(\"{version}\") }}\n* @RNL {{ #R1 @PLACE(3x, 4) }}\n.end\n"
            );
            let v = answer(json!({ "entry": "t.sp", "files": { "t.sp": text } }));
            let d = v["document"]["diagnostics"].as_array().unwrap();
            // one error, at the declaration; the record after it is not read
            assert_eq!(d.iter().filter(|d| d["severity"] == "error").count(), 1, "{v}");
            let error = d.iter().find(|d| d["severity"] == "error").unwrap();
            assert_eq!(error["line"], 3, "{v}");
            assert!(error["message"].as_str().unwrap().contains("`rnl upgrade`"), "{v}");
        }
    }

    #[test]
    fn prepare_save_pins_only_the_missing_main_reference() {
        let text = "* example\r\nR1 a 0 1k\n.end";
        let mut request = json!({"prepare_save":true, "entry":"a.sp", "files":{"a.sp":text}});
        assert_eq!(answer(request.clone())["prepared"], text);
        request["include_std"] = json!(true);
        let prepared = answer(request.clone())["prepared"].as_str().unwrap().to_owned();
        assert!(prepared.contains(r#"@USE-PACKAGE(name="rnl-std-all", version="0.4")"#), "{prepared}");
        assert!(prepared.starts_with("* example\r\n") && prepared.ends_with("R1 a 0 1k\n.end"));
        request["files"]["a.sp"] = json!(prepared);
        assert_eq!(answer(request.clone())["prepared"], prepared);
        for reference in [r#"@USE-PACKAGE(name="rnl-std-all") {}"#, r#"@USE-PACKAGE(name="rnl-std-all",version="0.4")"#]
        {
            let header = format!("* title\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); {reference} }}\n");
            request["files"]["a.sp"] = json!(header);
            assert_eq!(answer(request.clone())["prepared"], header);
            let parent = "* title\n.include child.inc\n.end\n";
            request["files"] = json!({"a.sp":parent,"child.inc":header});
            assert_eq!(answer(request.clone())["prepared"], parent);
        }
        request["files"] = json!({"a.sp":text});
        request["std"] = json!(false);
        assert_eq!(answer(request)["prepared"], text);
    }

    #[test]
    fn a_request_can_ask_for_a_version_of_the_standard_package() {
        // a file that names $RESISTOR of the standard series, added at its root by include_std
        let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\nR1 a 0 1k\n* @RNL { #R1 @SET-SYMBOL $RESISTOR }\n.end\n";
        let errors = |request: Value| {
            let v = answer(request);
            let d = v["document"]["diagnostics"].as_array().unwrap().clone();
            d.into_iter().filter(|d| d["severity"] == "error").map(|d| d["message"].clone()).collect::<Vec<_>>()
        };
        let request = json!({ "entry": "t.sp", "files": { "t.sp": text }, "include_std": true });
        assert_eq!(errors(request.clone()), Vec::<Value>::new());
        let mut asked = request.clone();
        asked["std_version"] = json!("0.4");
        assert_eq!(errors(asked), Vec::<Value>::new());
        // a version that is not bundled is said, and the file is read without a standard package
        let mut missing = request;
        missing["std_version"] = json!("0.9");
        let said = errors(missing);
        assert!(
            said.iter().any(|m| m
                .as_str()
                .unwrap()
                .starts_with("the standard package rnl-std-all 0.9 that the reading asks for cannot be found")),
            "{said:?}"
        );
        assert!(said.iter().any(|m| m.as_str().unwrap().contains("$RESISTOR")), "{said:?}");
    }

    #[test]
    fn draft_standard_setting_is_explicit_and_persists_when_writing() {
        let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nR1 a b 1k\n* @RNL { #R1 @AS $CUSTOM }\n.end\n";
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n@RNL { $CUSTOM = @DEFINE(roles=[\"i\"]) {} }";
        let mut request = json!({ "entry": "/t.sp", "files": { "/t.sp": text, "/pkg/rnl-std-all.rnl": package }, "package_dirs": ["/pkg"] });
        let errors = |v: &Value| {
            v["document"]["diagnostics"].as_array().unwrap().iter().filter(|d| d["severity"] == "error").count()
        };
        assert_eq!(errors(&answer(request.clone())), 1);
        request["include_std"] = json!(true);
        assert_eq!(errors(&answer(request.clone())), 0);
        request["replace_records"] = json!({ "level": "t.sp", "records": "@RNL { #R1 @AS $CUSTOM }" });
        let replaced = answer(request);
        let saved = replaced["replaced"]["text"].as_str().unwrap_or_else(|| panic!("{replaced}"));
        assert!(saved.contains("@USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\")"));
        let reopened = answer(
            json!({ "entry": "/t.sp", "files": { "/t.sp": saved, "/pkg/rnl-std-all.rnl": package }, "package_dirs": ["/pkg"], "std": false }),
        );
        assert_eq!(errors(&reopened), 0);

        let write = json!({ "language_version": "0.4", "dialect": "spice", "netlist": "* new\nR1 a b 1k\n.end\n", "author": "test", "file": "t.sp", "ops": [] });
        let result = answer(
            json!({ "write": write, "files": { "/pkg/rnl-std-all.rnl": package }, "package_dirs": ["/pkg"], "include_std": true }),
        );
        let saved = result["written"]["text"].as_str().unwrap_or_else(|| panic!("{result}"));
        assert!(saved.contains("@USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\")"));
    }

    #[test]
    fn an_untitled_text_is_an_entry_in_memory() {
        let v = answer(json!({ "entry": "untitled-1", "files": { "untitled-1": NETLIST } }));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["document"]);
        let d = &v["document"];
        assert_eq!((&d["path"], &d["dialect"]), (&json!("untitled-1"), &json!("spice")));
        assert_eq!(d["files"][0]["text"], NETLIST);
        assert_eq!(d["missing"], json!([]));
        assert_eq!(d["levels"][0]["empty"], false);
    }

    #[test]
    fn an_outline_request_answers_the_outline_rnl_view_gives() {
        let top = "* top\n.include \"lib/parts.inc\"\nX1 a b part\n.end\n";
        let parts = ".subckt part p q\nR1 p q 1k\n.ends\n";
        let files = MemoryProvider::new().with("/w/top.sp", top).with("/w/lib/parts.inc", parts);
        let native = rnl_view::outline("/w/top.sp", &files, &BuildOptions::default()).unwrap();
        let request = json!({ "outline": true, "entry": "/w/top.sp", "svg": false,
            "files": { "/w/top.sp": top, "/w/lib/parts.inc": parts } });
        let v = answer(request);
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["outline"]);
        assert_eq!(v["outline"], wire(native));
        assert_eq!(v["outline"]["levels"][0]["calls"][0]["level"], 2, "{v}");
        // a missing include is listed, as a build lists it
        let v = answer(json!({ "outline": true, "entry": "/w/top.sp", "files": { "/w/top.sp": top } }));
        assert_eq!(v["outline"]["missing"], json!(["/w/lib/parts.inc"]));
        let v = answer(json!({ "outline": true, "entry": "/w/none.sp", "files": {} }));
        assert_eq!(v["error"], "cannot read /w/none.sp");
    }

    #[test]
    fn requests_with_the_cache_answer_as_those_without_and_one_without_leaves_it() {
        let top = "* top
.include \"lib/parts.inc\"
X1 a b part
.end
";
        let parts = ".subckt part p q
R1 p q 1k
.ends
";
        let sent = json!({ "/w/top.sp": top, "/w/lib/parts.inc": parts });
        let ask = |extra: Value| {
            let mut request = json!({ "entry": "/w/top.sp", "files": sent, "svg": false });
            request.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            answer(request)
        };
        let outline = ask(json!({ "outline": true }));
        assert_eq!(ask(json!({ "outline": true, "cache": true })), outline);
        // a request about another entry, without the cache, between two with it
        let other = answer(json!({ "outline": true, "entry": "/w/o.sp", "files": { "/w/o.sp": "* o
R1 a 0 1k
.end
" } }));
        assert!(other.get("outline").is_some(), "{other}");
        for file in ["top.sp", "lib/parts.inc"] {
            let plain = ask(json!({ "file": file }));
            assert_eq!(ask(json!({ "file": file, "cache": true })), plain, "{file}");
            assert_eq!(
                ask(json!({ "file": file, "cache": true, "lazy_unplaced": true })),
                ask(json!({ "file": file, "lazy_unplaced": true }))
            );
        }
        // a file changed is read again; forget drops what the cache holds
        let changed = json!({ "/w/top.sp": top, "/w/lib/parts.inc": parts.replace("1k", "2k") });
        let read = answer(json!({ "file": "lib/parts.inc", "entry": "/w/top.sp", "files": changed, "svg": false }));
        let cached = answer(
            json!({ "file": "lib/parts.inc", "entry": "/w/top.sp", "files": changed, "svg": false, "cache": true }),
        );
        assert_eq!(cached, read);
        assert_eq!(ask(json!({ "outline": true, "cache": true, "forget": true })), outline);
    }

    #[test]
    fn the_hints_of_a_file_are_given_from_the_reading_a_request_with_the_cache_kept() {
        // R2 drawn over R1
        let top = "* top\n\
            * @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
            R1 a b 1k\n\
            R2 b 0 1k\n\
            * @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(0, 0) }\n\
            .end\n";
        let ask = |extra: Value| {
            let mut request = json!({ "entry": "/w/top.sp", "files": { "/w/top.sp": top }, "svg": false });
            request.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            answer(request)
        };
        let with = ask(json!({ "file": "top.sp", "hints": true }));
        let want: serde_json::Map<String, Value> = with["file"]["levels"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (l["host"].to_string(), l.get("hints").cloned().unwrap_or(json!([]))))
            .collect();
        assert!(want.values().any(|h| !h.as_array().unwrap().is_empty()), "{with}");
        assert_eq!(ask(json!({ "file": "top.sp", "cache": true })), ask(json!({ "file": "top.sp" })));
        assert_eq!(ask(json!({ "hints_of": "top.sp" })), json!({ "hints": { "levels": want } }));
        // given once
        assert_eq!(ask(json!({ "hints_of": "top.sp" })), json!({ "error": "not kept" }));
        // none after a request with the hints, or after forget
        ask(json!({ "file": "top.sp", "cache": true, "hints": true }));
        assert_eq!(ask(json!({ "hints_of": "top.sp" })), json!({ "error": "not kept" }));
        ask(json!({ "file": "top.sp", "cache": true }));
        assert_eq!(ask(json!({ "hints_of": "top.sp", "forget": true })), json!({ "error": "not kept" }));
        // a smaller first answer, and the rest after it
        let mut full = ask(json!({ "file": "top.sp" }));
        let small = ask(json!({ "file": "top.sp", "cache": true, "texts": false, "spans": false }));
        let spans = full["file"]["spans"].take();
        assert!(!spans.as_array().unwrap().is_empty(), "{full}");
        full["file"]["spans"] = json!([]);
        let mut put_back = small.clone();
        for f in put_back["file"]["files"].as_array_mut().unwrap() {
            if f["path"].as_str().unwrap().starts_with("<bundled>") {
                continue;
            }
            assert_eq!(f["text"], "", "{small}");
            if f["path"] == "top.sp" {
                f["text"] = json!(top);
            }
        }
        assert_eq!(put_back, full);
        assert_eq!(
            ask(json!({ "rest_of": "top.sp" })),
            json!({ "rest": { "spans": spans, "hints": { "levels": want } } })
        );
        assert_eq!(ask(json!({ "rest_of": "top.sp" })), json!({ "error": "not kept" }));
        // without the cache, or with the hints, the spans stay in the answer
        assert_eq!(ask(json!({ "file": "top.sp", "spans": false }))["file"]["spans"], spans);
        assert_eq!(
            ask(json!({ "file": "top.sp", "cache": true, "hints": true, "spans": false }))["file"]["spans"],
            spans
        );
        assert_eq!(ask(json!({ "rest_of": "top.sp" })), json!({ "error": "not kept" }));
    }

    #[test]
    fn a_file_request_and_a_symbols_request_answer_what_rnl_view_gives() {
        let top = "* top\n.include \"lib/parts.inc\"\nX1 a b part\n.end\n";
        let parts = ".subckt part p q\nR1 p q 1k\n.ends\n";
        let files = MemoryProvider::new().with("/w/top.sp", top).with("/w/lib/parts.inc", parts);
        let native = rnl_view::build_file("/w/top.sp", "lib/parts.inc", &files, &BuildOptions::default()).unwrap();
        let sent = json!({ "/w/top.sp": top, "/w/lib/parts.inc": parts });
        let v = answer(json!({ "file": "lib/parts.inc", "entry": "/w/top.sp", "files": sent }));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["file"]);
        assert_eq!(v["file"], wire(native));
        assert_eq!(v["file"]["levels"][0]["title"], "part", "{v}");
        assert_eq!(v["file"]["inputs"]["files"][0]["role"], "body");
        let native = rnl_view::symbols("/w/top.sp", "lib/parts.inc", &files, &BuildOptions::default()).unwrap();
        let v = answer(json!({ "symbols": "lib/parts.inc", "entry": "/w/top.sp", "files": sent }));
        assert_eq!(v, json!({ "symbols": wire(native) }));
        assert_eq!(v["symbols"]["subckts"][0]["ports"], json!(["p", "q"]));
        // a file the document does not have
        let v = answer(json!({ "file": "none.inc", "entry": "/w/top.sp", "files": sent }));
        assert_eq!(v["error"], "none.inc is not a file of /w/top.sp");
        // one it may have once the files it misses are read
        let v = answer(json!({ "file": "lib/parts.inc", "entry": "/w/top.sp", "files": { "/w/top.sp": top } }));
        assert_eq!((&v["file"]["missing"], &v["file"]["levels"]), (&json!(["/w/lib/parts.inc"]), &json!([])));
    }

    #[test]
    fn the_document_is_the_one_rnl_view_builds() {
        let files = MemoryProvider::new().with("/w/top.sp", NETLIST);
        let native = rnl_view::build("/w/top.sp", &files, &BuildOptions::default()).unwrap();
        let v = answer(json!({ "entry": "/w/top.sp", "files": { "/w/top.sp": NETLIST } }));
        assert_eq!(v["document"], wire(native));
    }

    #[test]
    fn a_missing_include_is_listed() {
        let top = "* top\n.include \"lib/parts.inc\"\nX1 a b part\n.end\n";
        let v = answer(json!({ "entry": "/w/top.sp", "files": { "/w/top.sp": top } }));
        assert_eq!(v["document"]["missing"], json!(["/w/lib/parts.inc"]));
        // the paths of the workspace are read as the runtime reads them
        let files = json!({ "/w/./top.sp": top, "\\w\\lib\\parts.inc": ".subckt part p q\nR1 p q 1k\n.ends\n" });
        let v = answer(json!({ "entry": "/w/top.sp", "files": files }));
        assert_eq!(v["document"]["missing"], json!([]));
        assert_eq!(v["document"]["files"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn library_updates_auto_include_namespaces_and_reload_replaces_definitions() {
        let cell = ".subckt cell p n\nR1 p n 1k\n.ends\n";
        let updated =
            answer(json!({ "library": {"reload": true}, "pool": ["/cell.inc"], "files": {"/cell.inc": cell} }));
        assert_eq!(updated["library"], json!([]));
        let build = |name: &str, text: &str, enabled: bool| {
            answer(json!({
                "entry": "/top.sp", "pool": ["/<pool>/cell.inc"], "library_prefix": "/<pool>", "auto_include": enabled,
                "files": {"/top.sp": format!("* top\nX1 a 0 {name}\n.end\n"), "/<pool>/cell.inc": text}
            }))
        };
        let off = build("cell", cell, false);
        assert_eq!(off["document"]["files"].as_array().unwrap().len(), 1);
        let on = build("cell", cell, true);
        assert_eq!(on["document"]["files"].as_array().unwrap().len(), 2);
        assert!(
            on["document"]["diagnostics"].as_array().unwrap().iter().any(|d| d["severity"] == "hint"
                && d["message"] == "subcircuit cell was added from /cell.inc by Auto Include"),
            "{on}"
        );
        let replacement = cell.replace("cell", "replacement");
        answer(json!({ "library": {"reload": true}, "pool": ["/cell.inc"], "files": {"/cell.inc": replacement} }));
        let reloaded = build("replacement", &replacement, true);
        assert_eq!(reloaded["document"]["files"].as_array().unwrap().len(), 2);
        let removed = build("cell", &replacement, true);
        assert_eq!(removed["document"]["files"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn formats_are_set_by_path_listed_and_detected() {
        // a SPICE netlist whose include is written in Spectre's language
        let files = json!({
            "/w/top.sp": "* top\n.include \"cells.scs\"\nX1 a 0 amp\n.end\n",
            "/w/cells.scs": "simulator lang=spectre\nsubckt amp (p n)\nR1 (p n) resistor r=1k\nends amp\n",
        });
        let v = answer(json!({ "entry": "/w/top.sp", "files": files, "formats": { "/w/cells.scs": "spice" } }));
        let d = &v["document"];
        assert_eq!((&d["files"][1]["format"], &d["files"][1]["default_format"]), (&json!("spice"), &json!("spectre")));
        assert!(!d["levels"].as_array().unwrap().iter().any(|l| l["title"] == "amp"));
        assert_eq!(d["formats"], serde_json::to_value(rnl_view::formats()).unwrap());
        // without it, by its own suffix; an unknown name is the request's error
        let v = answer(json!({ "entry": "/w/top.sp", "files": files }));
        assert_eq!(v["document"]["files"][1]["format"], "spectre");
        assert!(v["document"]["levels"].as_array().unwrap().iter().any(|l| l["title"] == "amp"));
        let v = answer(json!({ "entry": "/w/top.sp", "files": files, "formats": { "/w/cells.scs": "cdl" } }));
        assert_eq!(v["error"], "unknown format \"cdl\" for /w/cells.scs; the formats are spice, spectre, rnl, text");
        // the list, and the format of files by path and text
        let v =
            answer(json!({ "formats": { "detect": { "/w/a.inc": "* a\n", "/w/b.lib": "simulator lang=spectre\n" } } }));
        assert_eq!(v["formats"]["list"], serde_json::to_value(rnl_view::formats()).unwrap());
        assert_eq!(v["formats"]["detected"], json!({ "/w/a.inc": "spice", "/w/b.lib": "spectre" }));
        assert_eq!(answer(json!({ "formats": {} }))["formats"]["detected"], json!({}));
        // the suffixes a frontend lists come with the list
        assert_eq!(v["formats"]["list"][0]["entries"][0], "sp");
        // the bundled packages a frontend lists
        assert_eq!(
            answer(json!({ "bundled": true }))["bundled"],
            serde_json::to_value(rnl_view::bundled_listed()).unwrap()
        );
        // the library index reads with them: a `.scs` file written in SPICE defines its subcircuit,
        // its lines telling SPICE, and nothing when it is set to text
        let lib = json!({ "/lib/cells.scs": ".subckt cell p n\nR1 p n 1k\n.ends\n" });
        let update = |formats: Value| {
            answer(
                json!({ "library": { "reload": true }, "pool": ["/lib/cells.scs"], "files": lib, "formats": formats }),
            )
        };
        let top = json!({ "/top.sp": "* top\nX1 a 0 cell\n.end\n", "/lib/cells.scs": lib["/lib/cells.scs"] });
        let build = |formats: Value| {
            let request = json!({ "entry": "/top.sp", "files": top, "pool": ["/lib/cells.scs"], "auto_include": true, "formats": formats });
            answer(request)["document"]["levels"].as_array().unwrap().iter().any(|l| l["title"] == "cell")
        };
        assert_eq!(update(json!({})), json!({ "library": [] }));
        assert!(build(json!({})));
        update(json!({ "/lib/cells.scs": "text" }));
        assert!(!build(json!({ "/lib/cells.scs": "text" })));
        update(json!({ "/lib/cells.scs": "spice" }));
        assert!(build(json!({ "/lib/cells.scs": "spice" })));
    }

    #[test]
    fn a_verilog_a_file_is_text_and_not_read() {
        // the build gives the core's verdict: the format "text", and one hint instead of SPICE's warnings
        let files = json!({ "/w/res.va": "module res(p, n);\n  electrical p, n;\n  analog V(p, n) <+ 1k * I(p, n);\nendmodule\n" });
        let v = answer(json!({ "entry": "/w/res.va", "files": files }));
        let d = &v["document"];
        assert_eq!(
            (&d["dialect"], &d["files"][0]["format"], &d["files"][0]["default_format"]),
            (&json!("text"), &json!("text"), &json!("text"))
        );
        let said: Vec<(&Value, &Value)> =
            d["diagnostics"].as_array().unwrap().iter().map(|x| (&x["severity"], &x["message"])).collect();
        assert_eq!(said, [(&json!("hint"), &json!("`res.va` is not a netlist (Verilog-A); it is not read"))]);
        let v = answer(json!({ "formats": { "detect": { "/w/res.va": "", "/w/top.sp": "" } } }));
        assert_eq!(v["formats"]["detected"], json!({ "/w/res.va": "text", "/w/top.sp": "spice" }));
    }

    #[test]
    fn a_package_file_of_any_suffix_is_checked_on_its_own() {
        // the build gives the format "rnl" for it, by its first record; set to rnl, a file is found by
        // name as a package, whatever its suffix
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\")}\n@RNL {}\n";
        let v = answer(json!({ "entry": "/w/acme.pkg", "files": { "/w/acme.pkg": package } }));
        let d = &v["document"];
        assert_eq!(
            (&d["dialect"], &d["files"][0]["format"], &d["files"][0]["default_format"]),
            (&json!("rnl"), &json!("rnl"), &json!("rnl"))
        );
        assert_eq!(d["diagnostics"], json!([]));
        let top = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\")}\nR1 a 0 1k\n.end\n";
        let files = json!({ "/w/top.sp": top, "/lib/acme.pkg": package });
        let errors = |v: &Value| {
            let all = v["document"]["diagnostics"].as_array().unwrap().clone();
            all.into_iter().filter(|x| x["severity"] == "error").count()
        };
        assert_eq!(errors(&answer(json!({ "entry": "/w/top.sp", "files": files }))), 1);
        let set = json!({ "entry": "/w/top.sp", "files": files, "formats": { "/lib/acme.pkg": "rnl" } });
        assert_eq!(errors(&answer(set)), 0);
    }

    #[test]
    fn the_options_are_passed_on() {
        let files = json!({ "chain.sp": "// t\nr1 (a 0) resistor r=1k\n" });
        let v = answer(json!({ "entry": "chain.sp", "files": files, "dialect": "spectre" }));
        assert_eq!(v["document"]["dialect"], "spectre");
        // a file that names no standard package: include_std adds it at the root, and std false
        // turns that off
        let bare = json!({ "a.sp": NETLIST.replace("; @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\")", "") });
        let with = answer(json!({ "entry": "a.sp", "files": bare, "include_std": true }));
        let without = answer(json!({ "entry": "a.sp", "files": bare, "include_std": true, "std": false }));
        let count = |v: &Value| v["document"]["diagnostics"].as_array().unwrap().len();
        assert_ne!(count(&with), count(&without));
        assert_eq!(without, answer(json!({ "entry": "a.sp", "files": bare })));
        let files = json!({ "a.sp": NETLIST });
        // the solve status only when asked for
        assert!(with["document"]["levels"][0].get("solve").is_none());
        let status = answer(json!({ "entry": "a.sp", "files": files, "status": true }));
        assert_eq!(status["document"]["levels"][0]["solve"], "unsolved");
        let native = BuildOptions { status: true, ..BuildOptions::default() };
        let native = rnl_view::build("a.sp", &MemoryProvider::new().with("a.sp", NETLIST), &native).unwrap();
        assert_eq!(status["document"], wire(native));
        // the constraints only when asked for
        assert!(answer(json!({ "entry": "a.sp", "files": files }))["document"]["levels"][0]
            .get("constraints")
            .is_none());
        let constraints = answer(json!({ "entry": "a.sp", "files": files, "constraints": true }));
        assert!(constraints["document"]["levels"][0]["constraints"]["facts"].is_array());
        let native = BuildOptions { constraints: true, ..BuildOptions::default() };
        let native = rnl_view::build("a.sp", &MemoryProvider::new().with("a.sp", NETLIST), &native).unwrap();
        assert_eq!(constraints["document"], wire(native));
        // a file of 0.4 is read without any switch; `draft`, which the core once accepted with no
        // effect, is ignored as every field it does not know
        let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
        let files = json!({ "t.sp": text });
        let plain = answer(json!({ "entry": "t.sp", "files": files }));
        assert_eq!(answer(json!({ "entry": "t.sp", "files": files, "draft": true })), plain);
        let diagnostics = plain["document"]["diagnostics"].as_array().unwrap();
        assert!(diagnostics.iter().all(|d| d["severity"] != "error"), "{diagnostics:?}");
    }

    #[test]
    fn packages_are_found_by_name_in_the_package_directories() {
        let top = "* top
R1 a 0 1k
* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\")}
.end
";
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\")}\n@RNL {}\n";
        let files = json!({ "/w/top.sp": top, "/w/packages/acme.rnl": package });
        let errors = |v: &Value| {
            let diagnostics = v["document"]["diagnostics"].as_array().unwrap();
            diagnostics.iter().filter(|d| d["severity"] == "error").count()
        };
        assert!(errors(&answer(json!({ "entry": "/w/top.sp", "files": files }))) > 0);
        let request = json!({ "entry": "/w/top.sp", "files": files, "package_dirs": ["/w/packages"] });
        assert_eq!(errors(&answer(request)), 0);
    }

    #[test]
    fn a_request_gives_the_same_answer_every_time() {
        // each build hashes with new keys, so an order taken from a hash map would show
        let text = include_str!("../../../tests/conformance/cases-0.4/from-0.2/16-ties.sp");
        let request = json!({ "entry": "/w/16-ties.sp", "files": { "/w/16-ties.sp": text } });
        let first = answer(request.clone());
        for _ in 0..8 {
            assert_eq!(answer(request.clone()), first);
        }
        let d = &first["document"];
        let diagnostics: Vec<_> = d["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| json!([d["severity"], d["file"], d["line"], d["col"], d["message"]]))
            .collect();
        assert_eq!(
            diagnostics,
            [json!(["error", "16-ties.sp", 32, 21, "$ABCZ cannot be found, did you mean $ABCV? (6.6)"])]
        );
        let lines: Vec<&Value> = d["files"][0]["failed"].as_array().unwrap().iter().map(|f| &f[0]).collect();
        // the statement that failed, then the overridden ones in the order they are written
        assert_eq!(lines, [32, 25, 26, 27, 28, 29, 30]);
    }

    #[test]
    fn unknown_fields_are_ignored() {
        let v = answer(json!({ "entry": "a.sp", "files": { "a.sp": NETLIST }, "unknown": { "of": [1, 2] } }));
        assert!(v["document"].is_object(), "{v}");
    }

    #[test]
    fn what_cannot_be_built_is_an_error() {
        let v = answer(json!({ "entry": "b.sp", "files": { "a.sp": NETLIST } }));
        assert_eq!(v, json!({ "error": "cannot read b.sp" }));
        let v = answer(json!({ "files": {} }));
        assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: missing field `entry`"), "{v}");
        let invalid: [&[u8]; 3] = [b"null", b"{ \"entry\": ", b"{ \"entry\": \"a.sp\", \"std\": \"yes\" }"];
        for request in invalid {
            let v: Value = serde_json::from_str(&respond_json(request)).unwrap();
            assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: "), "{v}");
        }
    }

    #[test]
    fn edit_refusals_have_codes_with_or_without_a_language_version() {
        // a write that names no language version is written in the default one (16.1)
        let mut write = json!({"dialect":"spice", "netlist":"title\nR1 a 0 1k\n", "author":"test",
            "ops":[{"op":"set","level":"file","object":"#R1"}]});
        let unnamed = answer(json!({"write":write}));
        assert_eq!(unnamed["error"], "op 0 (set): nothing to set: no `symbol`, `style`, `at` or `orient`");
        assert_eq!(unnamed["code"], "RNL8619");
        write["language_version"] = json!("0.4");
        let new = answer(json!({"write":write}));
        assert_eq!(new, unnamed);
        assert_eq!(new["name"], "edit-set-nothing");
        assert_eq!(new["diagnostics"], json!([]));
        write["ops"] = json!(false);
        let invalid = answer(json!({"write":write}));
        assert_eq!(invalid["code"], "RNL8603");
        assert!(invalid["error"].as_str().unwrap().starts_with("the request is not valid:"));
        write["ops"] = json!([]);
        write["netlist"] = json!("title\n.subckt broken a b\nR1 a b 1k\n");
        let host = answer(json!({"write":write}));
        assert!(host.get("written").is_none(), "{host}");
        assert_eq!(host["name"], "host-subckt-no-ends");
        assert!(host["diagnostics"].as_array().unwrap().iter().any(|d| d["code"] == host["code"] && d["line"] != 0));
    }

    #[test]
    fn a_write_answers_the_text_and_its_document() {
        let netlist = "\n.subckt rc VSS\nR1 in VSS 1k\n.ends rc\n";
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\")}\n@RNL {}\n";
        let ops = json!([
            {"level": "subckt:rc", "op": "use-package", "name": "acme", "version": "1.0"},
            {"level": "subckt:rc", "op": "set", "object": "#R1", "at": [2, 0]}
        ]);
        let write = json!({ "dialect": "spice", "netlist": netlist, "author": "test", "ops": ops });
        let v = answer(
            json!({ "write": write, "files": { "/p/acme.rnl": package }, "package_dirs": ["/p"], "svg": false }),
        );
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["written"]);
        let text = v["written"]["text"].as_str().unwrap();
        assert_eq!(
            text,
            "\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\")}\n.subckt rc VSS\nR1 in VSS 1k\n* @RNL(author=\"test\") {\n*   #R1 @PLACE(2, 0)\n* }\n.ends rc\n"
        );
        let d = &v["written"]["document"];
        assert_eq!(
            (&d["path"], &d["dialect"], &d["files"][0]["text"]),
            (&json!("/rnl-edit/netlist.sp"), &json!("spice"), &json!(text))
        );
        let errors =
            |d: &Value| d["diagnostics"].as_array().unwrap().iter().filter(|d| d["severity"] == "error").count();
        assert_eq!(errors(d), 0, "{d}");
        assert_eq!(d["levels"][1]["svg"], Value::Null, "{d}");
        // without the package directory, the header's package cannot be found
        let v = answer(json!({ "write": write, "svg": false }));
        assert!(errors(&v["written"]["document"]) > 0);
        // Spectre: its extension and carrier
        let scs = json!({ "dialect": "spectre", "netlist": "simulator lang=spectre\nr1 (a 0) resistor r=1k\n", "author": "test",
                          "ops": [{"level": "file:x", "op": "set", "object": "#r1", "at": [0, 0]}] });
        let v = answer(json!({ "write": scs }));
        assert_eq!(v["written"]["document"]["path"], "/rnl-edit/netlist.scs");
        assert!(
            v["written"]["text"]
                .as_str()
                .unwrap()
                .contains("// @RNL(author=\"test\") {\n//   #r1 @PLACE(0, 0)\n// }\n"),
            "{v}"
        );
        // saved under a name that is not a .scs file: read so, in the SPICE mode up to its switch,
        // with the header after it, and built under that name; a request without it is as above
        let named = json!({ "dialect": "spectre", "netlist": "* t\nsimulator lang=spectre\nr1 (a 0) resistor r=1k\n",
                            "author": "test", "file": "top.net", "ops": [] });
        let v = answer(json!({ "write": named, "svg": false }));
        assert_eq!(v["written"]["document"]["path"], "/rnl-edit/top.net");
        assert_eq!(
            v["written"]["text"],
            "* t\nsimulator lang=spectre\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\nr1 (a 0) resistor r=1k\n"
        );
        assert_eq!(errors(&v["written"]["document"]), 0, "{v}");
    }

    const TOP: &str = "* top\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n.include \"amp.inc\"\nX1 a b amp\n.end\n";
    const AMP: &str = ".subckt amp in out\r\nR1 in out 1k\r\n* @RNL { #R1 @PLACE(0, 0) }\r\n.ends amp\r\n";

    #[test]
    fn a_replace_answers_the_file_of_the_level_with_its_new_text() {
        let request = |level: &str, records: &str| {
            json!({ "replace_records": { "level": level, "records": records }, "entry": "/w/top.sp",
                    "files": { "/w/top.sp": TOP, "/w/amp.inc": AMP } })
        };
        let v = answer(request("amp", "@RNL(author=\"ac\") { #R1 @PLACE(2, 2) }\n"));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["replaced"]);
        assert_eq!(
            v["replaced"],
            json!({ "path": "/w/amp.inc", "removed": 1, "added": 1,
                    "text": ".subckt amp in out\r\nR1 in out 1k\r\n* @RNL(author=\"ac\") { #R1 @PLACE(2, 2) }\r\n.ends amp\r\n" })
        );
        // the file level of the main file is a level too; the same request gives the same answer
        let main = answer(request("top.sp", "@RNL { #X1 @PLACE(0, 0) }"));
        assert_eq!(main["replaced"]["path"], "/w/top.sp");
        assert_eq!(main["replaced"]["text"], TOP.replace(".end\n", "* @RNL { #X1 @PLACE(0, 0) }\n.end\n"));
        assert_eq!(answer(request("amp", "@RNL(author=\"ac\") { #R1 @PLACE(2, 2) }\n")), v);
        // a refusal is an error that begins with its kind, and the files are not touched
        assert_eq!(
            answer(request("none", "@RNL {}")),
            json!({ "error": "RNL8403 writeback-replace-level-not-found: no level is titled none; the levels are top.sp, amp.inc, amp" })
        );
        let v = answer(request("amp", "@RNL { #R9 @PLACE(0, 0) }"));
        assert!(
            v["error"]
                .as_str()
                .unwrap()
                .starts_with("RNL8410 writeback-replace-records-unread: the records given do not read"),
            "{v}"
        );
        // an entry that is not there, and a request that is not one
        let gone = json!({ "replace_records": { "level": "amp", "records": "" }, "entry": "/w/none.sp", "files": {} });
        assert_eq!(answer(gone), json!({ "error": "cannot read /w/none.sp" }));
        let v = answer(json!({ "replace_records": { "level": "amp" }, "entry": "/w/top.sp" }));
        assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: missing field `records`"), "{v}");
    }

    #[test]
    fn a_comment_change_answers_the_file_with_its_new_text_and_the_id() {
        let amp = "* amp\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nM1 d g 0 0 nmos\n* @RNL { #M1 @PLACE(0, 0) }\n.end\n";
        let start = answer(json!({ "comment_file": { "source": "amp.sp", "dialect": "spice" } }));
        let review = start["comment_file"].as_str().unwrap().to_string();
        assert_eq!(
            review,
            "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n"
        );
        // 2026-12-09T10:31:25Z, written to the minute
        let request = |review: &str, op: Value, seed: u64| {
            json!({ "edit_comments": op, "stamp": { "seconds": 1_796_812_285_i64, "seed": seed },
                    "entry": "/w/review.sp", "files": { "/w/amp.sp": amp, "/w/review.sp": review } })
        };
        let add = json!({ "op": "add-comment", "anchor": "#M1", "text": "Why 4u?", "by": "reviewer",
                          "marks": ["@RECTANGLE {(-2, -3) (10, 6)}"] });
        let v = answer(request(&review, add.clone(), 1));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["commented"]);
        let id = v["commented"]["id"].as_str().unwrap().to_string();
        assert_eq!(id.len(), 6);
        assert_eq!(v["commented"]["path"], "/w/review.sp");
        let text = v["commented"]["text"].as_str().unwrap().to_string();
        assert_eq!(
            text,
            format!(
                "{review}* @RNL(type=\"comment\", anchor=\"#M1\", id=\"{id}\", by=\"reviewer\", \
                 time=\"2026-12-09T10:31Z\", text=\"Why 4u?\") {{\n*   @RECTANGLE {{(-2, -3) (10, 6)}}\n* }}\n"
            )
        );
        // the same request, the same answer: the time and the seed are the caller's
        assert_eq!(answer(request(&review, add, 1)), v);

        // a reply and a resolve, by the names of the ops of rnl-edit
        let reply = answer(request(&text, json!({ "op": "reply", "to": id, "text": "It sets the gain" }), 2));
        let text = reply["commented"]["text"].as_str().unwrap().to_string();
        let reply_id = reply["commented"]["id"].as_str().unwrap().to_string();
        let resolve = json!({ "op": "set-status", "id": id, "status": "resolved" });
        let resolved = answer(request(&text, resolve, 3));
        assert_eq!(resolved["commented"]["id"], json!(id));
        let text = resolved["commented"]["text"].as_str().unwrap();
        assert_eq!(resolved["commented"]["replies"], 0);

        // a build of what was written reads the thread back
        let built = answer(json!({ "entry": "/w/review.sp", "files": { "/w/amp.sp": amp, "/w/review.sp": text } }));
        let comments: Vec<&Value> = built["document"]["levels"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|l| l["comments"].as_array().unwrap())
            .collect();
        // in the order of time, then of text: the reply of the same minute comes first
        assert_eq!(comments.len(), 2, "{built}");
        assert_eq!((&comments[0]["id"], &comments[0]["reply"]), (&json!(reply_id), &json!(id)));
        assert_eq!((&comments[1]["id"], &comments[1]["resolved"]), (&json!(id), &json!(true)));

        // a refusal has its kind as fields, as a write's has; the file is not answered
        let gone = answer(request(text, json!({ "op": "delete-comment", "id": "zzzzzz" }), 4));
        let not_found = rnl_runtime::diag::codes::WRITEBACK_COMMENT_NOT_FOUND;
        assert_eq!((&gone["code"], &gone["name"]), (&json!(not_found.number()), &json!(not_found.name())));
        assert!(gone["error"].as_str().unwrap().starts_with(&format!("{not_found}: no comment record")), "{gone}");
        assert_eq!(gone["diagnostics"], json!([]));
        let spectre = answer(json!({ "comment_file": { "source": "amp.scs", "dialect": "verilog" } }));
        assert_eq!(spectre["code"], rnl_runtime::diag::codes::EDIT_DIALECT_UNKNOWN.number());
        // a request that is not one, and an entry that is not there
        let unstamped =
            answer(json!({ "edit_comments": { "op": "delete-comment", "id": id }, "entry": "/w/review.sp" }));
        assert_eq!(unstamped["code"], "RNL8603");
        assert!(unstamped["error"].as_str().unwrap().starts_with("the request is not valid: missing field `stamp`"));
        let unknown = answer(request(text, json!({ "op": "move-comment", "id": id }), 5));
        assert_eq!(unknown["code"], "RNL8603");
        // a comment deleted takes its thread with it
        let deleted = answer(request(text, json!({ "op": "delete-comment", "id": id }), 7));
        assert_eq!((&deleted["commented"]["id"], &deleted["commented"]["replies"]), (&json!(id), &json!(1)));
        assert_eq!(deleted["commented"]["text"], json!(review));
        let mut none = request(text, json!({ "op": "delete-comment", "id": id }), 6);
        none["entry"] = json!("/w/none.sp");
        assert_eq!(answer(none), json!({ "error": "cannot read /w/none.sp" }));
    }

    #[test]
    fn parts_ask_for_a_snapshot() {
        let files = json!({ "/w/a.sp": NETLIST });
        let v = answer(
            json!({ "entry": "/w/a.sp", "files": files, "parts": { "drawing": false, "host": true, "model": true } }),
        );
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["snapshot"]);
        let s = &v["snapshot"];
        assert_eq!(s["schema"], "rnl-snapshot/1");
        assert!(s.get("drawing").is_none());
        let level = &s["levels"][0];
        assert_eq!(level["host"]["instances"][0]["id"], "#R1");
        assert_eq!(level["model"]["objects"][1]["at"]["value"], json!([4.0, 0.0]));
        // the snapshot is the one rnl-view gives, and its drawing the Document of a build
        let provider = MemoryProvider::new().with("/w/a.sp", NETLIST);
        let parts = Parts { drawing: true, host: false, model: true };
        let native = rnl_view::snapshot("/w/a.sp", &provider, &BuildOptions::default(), parts).unwrap();
        let v = answer(json!({ "entry": "/w/a.sp", "files": files, "parts": { "model": true } }));
        assert_eq!(v["snapshot"], wire(native));
        let built = answer(json!({ "entry": "/w/a.sp", "files": files }));
        assert_eq!(v["snapshot"]["drawing"], built["document"]);
    }

    #[test]
    fn the_snapshot_gives_each_object_the_usages_it_is_in() {
        let text = "* t\nR1 a b 1k\nR2 b c 1k\n* @RNL {\n*   $PAIR = @DEFINE(roles=[\"left\", \"right\"]) {};\n\
                    *   %p = #R1(left) #R2(right) @AS $PAIR\n* }\n.end\n";
        let v = answer(json!({ "entry": "/w/a.sp", "files": { "/w/a.sp": text }, "parts": { "model": true } }));
        let objects = v["snapshot"]["levels"][0]["model"]["objects"].as_array().unwrap().clone();
        let r2 = objects.iter().find(|o| o["id"] == "#R2").unwrap();
        assert_eq!(
            r2["usages"],
            json!([{
                "kind": "usage", "id": "%p", "definition": "$PAIR", "file": 0, "line": 6, "source": "written", "state": "in-effect",
                "roles": [{ "role": "right", "set": false, "member": "#R2", "terminal": null }]
            }])
        );
    }

    #[test]
    fn a_catalog_request_answers_the_catalog() {
        let v = answer(json!({ "catalog": {} }));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["catalog"]);
        let symbols = v["catalog"]["symbols"].as_array().unwrap();
        let resistor = symbols.iter().find(|s| s["symbol"] == "$RESISTOR").unwrap();
        assert_eq!((&resistor["package"], &resistor["version"]), (&json!("rnl-std-basic"), &json!("0.4")));
        assert_eq!(resistor["pins"][0], json!({"terminal": "p", "at": [0.0, 2.0], "direction": "up"}));
        // the catalog rnl-view lists
        let native = rnl_view::catalog(&MemoryProvider::new(), &CatalogOptions::default());
        assert_eq!(v["catalog"], wire(native));
        // the frontend's own packages with the bundled ones, by name, every version
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\")}";
        let request = json!({ "catalog": { "packages": ["acme", "rnl-std-all"], "all_versions": true },
                              "files": { "/p/acme.rnl": package }, "package_dirs": ["/p"] });
        let v = answer(request);
        let listed: Vec<(&str, &str)> = v["catalog"]["packages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["name"].as_str().unwrap(), p["version"].as_str().unwrap()))
            .collect();
        // and the collection package of each series bundled, a directory of its own
        let bundled = rnl_view::bundled();
        let series: Vec<&str> = bundled.package_dirs.iter().map(|d| d.rsplit('/').next().unwrap()).collect();
        let mut want = vec![("acme", "1.0")];
        assert_eq!(series, ["0.4"]);
        want.extend(series.iter().map(|v| ("rnl-std-all", *v)));
        want.sort();
        assert_eq!(listed, want);
        // a catalog request of another shape is not valid
        let v = answer(json!({ "catalog": { "all_versions": "yes" } }));
        assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: "), "{v}");
    }

    #[test]
    fn the_drawings_of_the_unplaced_are_kept_for_a_request() {
        let text =
            "* some left\n.model nmos nmos\nR1 a b 1k\nC1 b 0 1p\nM1 d g s 0 nmos\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
        let files = json!({ "a.sp": text });
        let carried = answer(json!({ "entry": "a.sp", "files": files, "primitives": true }));
        // nothing was kept by a build that did not ask for it
        let ask =
            |items: Value, names: Value| answer(json!({ "drawings": { "level": 0, "items": items, "names": names } }));
        assert!(ask(json!([0]), json!([]))["error"].as_str().unwrap().contains("lazy_unplaced"));
        let lazy = answer(json!({ "entry": "a.sp", "files": files, "primitives": true, "lazy_unplaced": true }));
        let listed = carried["document"]["levels"][0]["unplaced"].as_array().unwrap().clone();
        assert!(listed.len() >= 2);
        // the Document without the objects' drawings, and the drawings as the Document carries them
        let mut without = carried.clone();
        for u in without["document"]["levels"][0]["unplaced"].as_array_mut().unwrap() {
            let u = u.as_object_mut().unwrap();
            assert!(u.remove("svg").is_some() && u.remove("primitives").is_some());
        }
        assert_eq!(lazy, without);
        let names: Vec<Value> = listed.iter().map(|u| u["name"].clone()).collect();
        let all: Vec<usize> = (0..listed.len()).collect();
        let v = ask(json!(all), json!(names));
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["drawings"]);
        for (u, d) in listed.iter().zip(v["drawings"].as_array().unwrap()) {
            assert_eq!((&u["svg"], &u["primitives"]), (&d["svg"], &d["primitives"]), "{u}");
        }
        // some, in the order asked
        let v = ask(json!([1, 0]), json!([names[1], names[0]]));
        assert_eq!(v["drawings"][0]["svg"], listed[1]["svg"]);
        assert_eq!(v["drawings"][1]["svg"], listed[0]["svg"]);
        // an object that is not there, and names of another build, are refused
        assert!(ask(json!([99]), json!([]))["error"].as_str().unwrap().contains("99"));
        assert!(ask(json!([0]), json!(["R9"]))["error"].as_str().unwrap().contains("built again"));
        assert!(answer(json!({ "drawings": { "level": 5, "items": [0] } }))["error"].is_string());
        assert!(answer(json!({ "drawings": { "level": 0 } }))["error"]
            .as_str()
            .unwrap()
            .starts_with("the request is not valid: "));
        // a build that does not ask for it leaves what was kept, and one that does replaces it
        answer(json!({ "entry": "a.sp", "files": files }));
        assert!(ask(json!([0]), json!([]))["drawings"].is_array());
        let other = json!({ "a.sp": "* one\n.model npn npn\nQ1 c b e npn\n.end\n" });
        answer(json!({ "entry": "a.sp", "files": other, "lazy_unplaced": true }));
        assert!(ask(json!([0]), json!([names[0]]))["error"].as_str().unwrap().contains("built again"));
    }

    #[test]
    fn what_cannot_be_written_is_an_error() {
        let write = json!({ "dialect": "spice", "netlist": "\nR1 a 0 1k\n", "author": "test",
                            "ops": [{"level": "subckt:none", "op": "set", "object": "#R1", "at": [0, 0]}] });
        let v = answer(json!({ "write": write }));
        assert_eq!(
            (&v["error"], &v["code"]),
            (&json!("op 0 (set): the netlist has no subcircuit none"), &json!("RNL8606"))
        );
        let v = answer(json!({ "write": { "dialect": "spice", "netlist": "" } }));
        assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: missing field `author`"), "{v}");
    }

    #[test]
    fn a_write_in_a_version_not_written_is_refused_with_its_kind() {
        let mut write = json!({ "dialect": "spice", "netlist": "\nR1 a 0 1k\n", "author": "test",
                                "ops": [{"level": "file", "op": "set", "object": "#R1", "at": [0, 0]}] });
        write["language_version"] = json!("0.3");
        let v = answer(json!({ "write": write }));
        assert_eq!(
            v["error"],
            "unsupported output language version `0.3`: this writer writes only 0.4; core 0.5.7 writes 0.3"
        );
        assert_eq!(
            (&v["code"], &v["name"], &v["diagnostics"]),
            (&json!("RNL8603"), &json!("edit-field-invalid"), &json!([]))
        );
        // a request that cannot be read is refused with the same kind, whatever version it names
        let v = answer(json!({ "write": { "dialect": "spice", "netlist": "", "language_version": "0.3" } }));
        assert!(v["error"].as_str().unwrap().starts_with("the request is not valid: missing field `author`"), "{v}");
        assert_eq!(v["code"], "RNL8603");
    }

    #[test]
    fn the_exports_answer_a_request_written_into_the_module() {
        let request = json!({ "entry": "untitled-1", "files": { "untitled-1": NETLIST } }).to_string();
        let at = rnl_request(request.len());
        // SAFETY: `rnl_request` made room for `request.len()` bytes at `at`, as the caller of the
        // module writes them there.
        unsafe { std::ptr::copy_nonoverlapping(request.as_ptr(), at, request.len()) };
        let len = rnl_build();
        // SAFETY: `rnl_build` left `len` bytes of answer at `rnl_response()`, until the next call.
        let answer = unsafe { std::slice::from_raw_parts(rnl_response(), len) };
        assert_eq!(answer, respond_json(request.as_bytes()).as_bytes());
        assert_eq!((rnl_panic_len(), rnl_alloc_failed()), (0, 0));
        // an allocation that fails is noted for the caller, until the next call
        let huge = Layout::from_size_align(usize::MAX / 4, 1).unwrap();
        // SAFETY: the layout's size is not zero; the null pointer that comes back is not used.
        assert!(unsafe { ALLOCATOR.alloc(huge) }.is_null());
        assert_eq!(rnl_alloc_failed(), usize::MAX / 4);
        rnl_request(0);
        assert_eq!(rnl_alloc_failed(), 0);
    }
}
