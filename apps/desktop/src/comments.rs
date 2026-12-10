//! Comment records (2.10) changed at the user's request, one change at a time (apps/viewer-ui/comment-files.js
//! `writeComment`): the core writes the change into the text of one file of the document, read as its readings read
//! it, with the edits over it (`rnl_edit::comments`), and gives the text back; the page writes it, as File › Save does.
//! The text of a new comment file, which the page chooses the place and the name of, comes from the core too.

use crate::core_thread::Core;
use crate::reading::{with_files, Source};
use crate::{files, library, settings};
use rnl_edit::comments::{CommentOp, Stamp};
use rnl_edit::replace::{Failure, Reading};
use serde_json::{json, Value};
use std::path::Path;
use tauri::State;

/// The time of a change, in whole seconds since 1970-01-01 UTC, and the seed a new `id` is drawn from: the page's, as
/// the WebAssembly binding takes them, so that every shell writes a change the same way.
#[derive(serde::Deserialize)]
pub struct StampArgs {
    seconds: i64,
    seed: u64,
}

/// A refusal as the page's other shells give it (bindings/runtime-wasm `EditError`): its message, and the number and
/// name of its kind; a file that cannot be read has the message alone.
fn refusal(failure: Failure) -> Value {
    match failure {
        Failure::Refused(refused) => {
            json!({ "error": refused.to_string(), "code": refused.code.number(), "name": refused.code.name() })
        }
        Failure::Unreadable(why) => json!({ "error": why }),
    }
}

/// Make the change `op` to the comment records of `file`, a file of the document of `source` as the document names it,
/// with the edits of `source` over the files: `{ path, text, id, replies }`, the file's path as the core names it, its
/// new text, the `id` of the comment written or changed and the replies deleted with it. Nothing is written.
#[tauri::command]
pub async fn edit_comments(
    core: State<'_, Core>,
    settings: State<'_, settings::Settings>,
    library: State<'_, library::Library>,
    source: Source,
    file: String,
    op: CommentOp,
    stamp: StampArgs,
) -> Result<Value, Value> {
    let stamp = Stamp { time: rnl_edit::comments::utc_minute(stamp.seconds), seed: stamp.seed };
    let done = with_files(&core, &settings, &library, source, (false, None), move |_, entry, provider, base| {
        let target = files::located(entry, &file);
        let reading = Reading {
            entry: &target,
            dialect: base.dialect.as_deref(),
            formats: &base.formats,
            options: &base.runtime,
        };
        Ok(rnl_edit::comments::edit_comments(&reading, provider, &op, &stamp).map_err(refusal))
    })
    .await
    .map_err(|e| json!({ "error": e }))??;
    Ok(json!({ "path": done.path, "text": done.text, "id": done.id, "replies": done.replies }))
}

/// The text of a new comment file for the netlist `source`, a path from the comment file, in `dialect`, "spice" or
/// "spectre" (`rnl_edit::comments::comment_file`).
#[tauri::command]
pub fn comment_file(source: String, dialect: String) -> Result<String, Value> {
    rnl_edit::comments::comment_file(&source, &dialect).map_err(refusal)
}

/// Make the new comment file at `path` with `text` (apps/viewer-ui/comment-files.js), never over a file there.
#[tauri::command]
pub fn create_comment_file(path: String, text: String) -> Result<(), String> {
    rnl_viewer_files::comment_files::create(Path::new(&path), &text)
}

/// The names of the comment files of the folder `dir`, those that end in `.comment.rnl` in any case, and whether the
/// file system compares names without case (`rnl_viewer_files::comment_files`): the page tells the candidates of a
/// netlist among them.
#[tauri::command]
pub async fn comment_names(dir: String) -> Value {
    let names = tauri::async_runtime::spawn_blocking(move || rnl_viewer_files::comment_files::names(Path::new(&dir)))
        .await
        .unwrap_or_default();
    json!({ "names": names, "caseless": rnl_viewer_files::comment_files::CASELESS })
}

/// Whether the file at `candidate`, read alone in `format`, includes beside it the netlist at `source`, that very file.
#[tauri::command]
pub async fn confirm_comment_file(candidate: String, source: String, format: Option<String>) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        rnl_viewer_files::comment_files::confirms(Path::new(&candidate), Path::new(&source), format.as_deref())
    })
    .await
    .unwrap_or(false)
}
