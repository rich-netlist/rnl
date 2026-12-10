//! The native window's control listener and the scope of paths an agent may give to its commands.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rnl_files::codec::OutputEncoding;
use rnl_viewer_serve::{listen_window, Control, Roots, SavedAs};
use serde_json::{json, Value};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Manager, State};

pub const FLAG: &str = "--agent-control";

/// Like file_argument, skip the value of --session, which can itself be named anything.
pub fn asked(args: impl IntoIterator<Item = OsString>) -> bool {
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        if arg == "--session" {
            args.next();
        } else if arg == FLAG {
            return true;
        }
    }
    false
}

#[derive(Default)]
pub struct WindowControl(Option<Arc<Control>>);

pub fn start(app: &AppHandle) -> io::Result<WindowControl> {
    let (control, token) = Control::new();
    let control = Arc::new(control);
    let handle = app.clone();
    let port = listen_window(control.clone(), move || {
        let _ = handle.emit_to("main", "agent-control-queued", ());
    })?;
    #[cfg(windows)]
    crate::serve::console::attach();
    // The page receives only the event above. The URL and token are never sent over IPC.
    let mut out = io::stdout().lock();
    writeln!(out, "control: http://127.0.0.1:{port}/control token={token}")?;
    out.flush()?;
    Ok(WindowControl(Some(control)))
}

pub fn page_left(state: &WindowControl) {
    if let Some(control) = &state.0 {
        control.window_ready(false);
    }
}

#[tauri::command]
pub fn control_start(state: State<'_, WindowControl>) -> bool {
    if let Some(control) = &state.0 {
        control.window_ready(true);
        return true;
    }
    false
}

#[tauri::command]
pub fn control_next(state: State<'_, WindowControl>) -> Option<Value> {
    let (id, request) = state.0.as_ref()?.window_next()?;
    Some(json!({ "id": id, "request": request }))
}

#[tauri::command]
pub fn control_done(state: State<'_, WindowControl>, id: u64, answer: Value) -> Result<(), String> {
    if state.0.as_ref().is_some_and(|control| control.done(id, answer)) {
        return Ok(());
    }
    Err("the window no longer runs that request".into())
}

#[derive(Default)]
pub struct Scope(pub Arc<Roots>);

/// Record a person's choice. Paths broader than a project are refused as roots, and a file in
/// such a folder may stand on its own. This does not change whether the person can open a path.
pub fn allow_file(app: &AppHandle, path: &Path) {
    let _ = app.state::<Scope>().0.open_file(path);
}

pub fn allow_folder(app: &AppHandle, path: &Path) {
    let _ = app.state::<Scope>().0.allow_chosen(path);
}

#[tauri::command]
pub async fn agent_path(scope: State<'_, Scope>, path: String, kind: String) -> Result<String, String> {
    let scope = scope.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        checked(&scope, Path::new(&path), &kind).map(|p| rnl_files::path_str(&p))
    })
    .await
    .map_err(|e| e.to_string())?
}

fn checked(roots: &Roots, path: &Path, kind: &str) -> Result<PathBuf, String> {
    let real = roots.check(path, kind != "write").map_err(|_| {
        format!(
            "{} is unavailable to the agent. Open a file or choose a folder in the viewer to give access.",
            path.display()
        )
    })?;
    match kind {
        "file" if real.is_file() => Ok(real),
        "folder" if real.is_dir() => Ok(real),
        "write" => Ok(real),
        "file" | "folder" => Err(format!("{} is not a {kind}", real.display())),
        _ => Err("the kind of path is file, folder or write".into()),
    }
}

#[tauri::command]
pub async fn agent_include(
    scope: State<'_, Scope>,
    path: String,
    kind: String,
) -> Result<rnl_files::walk::Listing, String> {
    let roots = scope.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let path = checked(&roots, Path::new(&path), &kind)?;
        if kind == "folder" {
            return crate::pool::folder_files(&path);
        }
        Ok(rnl_files::walk::Listing {
            files: vec![rnl_files::path_str(&path)],
            truncated: Vec::new(),
            limit: rnl_files::walk::INCLUDE_FOLDER.limit,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn agent_save_as(
    app: AppHandle,
    source: Option<String>,
    to: String,
    text: String,
    encoding: OutputEncoding,
    overwrite: bool,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let scope = app.state::<Scope>();
        let saved = rnl_viewer_serve::save_as(
            &scope.0,
            source.as_deref().map(Path::new),
            Path::new(&to),
            &text,
            encoding,
            overwrite,
        )?;
        if let SavedAs::Written(path) = &saved {
            app.state::<rnl_viewer_files::watch::Watcher>().wrote(path);
        }
        Ok(saved_path(saved))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn agent_write(scope: State<'_, Scope>, request: Request<'_>) -> Result<Value, String> {
    let InvokeBody::Raw(bytes) = request.body() else { return Err("agent_write takes the file's bytes".into()) };
    let to = request.headers().get("path").and_then(|p| p.to_str().ok()).ok_or("no path to write")?;
    let to = PathBuf::from(crate::project::decode(to));
    let overwrite = request.headers().get("overwrite").is_some_and(|v| v == "1");
    let (roots, bytes) = (scope.0.clone(), bytes.clone());
    tauri::async_runtime::spawn_blocking(move || {
        rnl_viewer_serve::write_chosen(&roots, &to, &bytes, overwrite).map(saved_path)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn saved_path(saved: SavedAs) -> Value {
    match saved {
        SavedAs::Written(path) => json!({ "path": rnl_files::path_str(&path) }),
        SavedAs::Exists(path) => json!({ "exists": rnl_files::path_str(&path) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_control_requires_the_window_switch() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(!asked(args(&["top.sp"])));
        assert!(!asked(args(&["--session", FLAG, "top.sp"])));
        assert!(asked(args(&["--session", "session.json", FLAG, "top.sp"])));
        assert!(asked(args(&["top.sp", FLAG])));
        assert_eq!(crate::file_argument(args(&[FLAG, "top.sp"])), Some("top.sp".into()));
    }

    #[test]
    fn only_a_persons_choice_opens_a_scope_for_agent_paths() {
        let dir = std::env::temp_dir().join(format!("rnl-desktop-agent-{}", std::process::id()));
        let project = dir.join("project");
        let entry = project.join("circuits/top.sp");
        let include = project.join("models.inc");
        let outside = dir.join("outside.sp");
        std::fs::create_dir_all(entry.parent().unwrap()).unwrap();
        for file in [&entry, &include, &outside] {
            std::fs::write(file, "* test\n.end\n").unwrap();
        }
        let roots = Roots::default();
        assert!(checked(&roots, &entry, "file").is_err());
        roots.open_file(&entry).unwrap();
        assert!(checked(&roots, &include, "file").is_ok());
        assert!(checked(&roots, entry.parent().unwrap(), "folder").is_ok());
        assert!(checked(&roots, &project.join("copy.sp"), "write").is_ok());
        assert!(checked(&roots, &project.join(".hidden.sp"), "write").is_err());
        assert!(checked(&roots, &outside, "file").is_err());
        assert!(checked(&roots, &dir, "folder").is_err());
        assert!(checked(&roots, &dir.join("copy.sp"), "write").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
