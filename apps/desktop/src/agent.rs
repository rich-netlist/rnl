//! The native window's control listener and the scope of paths an agent may give to its commands.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rnl_files::codec::OutputEncoding;
use rnl_viewer_serve::{listen_window_managed, Control, Roots, SavedAs, WindowListener};
use serde::Serialize;
use serde_json::{json, Value};
use tauri::ipc::{InvokeBody, Request};
use tauri::{AppHandle, Emitter, Manager, State};

pub const FLAG: &str = "--agent-control";

/// Like file_argument, skip the value of --session, which can itself be named anything.
pub fn asked(args: impl IntoIterator<Item = OsString>) -> bool {
    crate::window_arguments(args).any(|arg| arg == FLAG)
}

#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct BridgeStatus {
    pub running: bool,
    pub port: Option<u16>,
    pub url: Option<String>,
    pub token: Option<String>,
}

impl BridgeStatus {
    fn stopped() -> Self {
        Self { running: false, port: None, url: None, token: None }
    }

    fn running(port: u16, token: String) -> Self {
        Self {
            running: true,
            port: Some(port),
            url: Some(format!("http://127.0.0.1:{port}/control")),
            token: Some(token),
        }
    }
}

struct ActiveBridge {
    control: Arc<Control>,
    listener: WindowListener,
    port: u16,
    token: String,
}

#[derive(Default)]
struct BridgeState {
    active: Option<ActiveBridge>,
    epoch: u64,
    closed: bool,
}

#[derive(Default, Clone)]
pub struct WindowControl(Arc<Mutex<BridgeState>>);

impl WindowControl {
    fn lock(&self) -> MutexGuard<'_, BridgeState> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn active_control(&self) -> Option<Arc<Control>> {
        self.lock().active.as_ref().map(|active| active.control.clone())
    }

    pub fn status(&self) -> BridgeStatus {
        match &self.lock().active {
            Some(active) => BridgeStatus::running(active.port, active.token.clone()),
            None => BridgeStatus::stopped(),
        }
    }

    pub fn start_with(&self, notify: impl Fn() + Send + Sync + 'static) -> io::Result<BridgeStatus> {
        let epoch = {
            let state = self.lock();
            if state.closed {
                return Err(io::Error::other("the viewer window is closing"));
            }
            if let Some(active) = &state.active {
                return Ok(BridgeStatus::running(active.port, active.token.clone()));
            }
            state.epoch
        };

        let (control, token) = Control::new();
        let control = Arc::new(control);
        let listener = listen_window_managed(control.clone(), notify)?;
        let port = listener.port();

        let mut state = self.lock();
        if state.closed {
            drop(state);
            listener.stop();
            return Err(io::Error::other("the viewer window is closing"));
        }
        if let Some(existing) = &state.active {
            let status = BridgeStatus::running(existing.port, existing.token.clone());
            drop(state);
            listener.stop();
            return Ok(status);
        }
        if state.epoch != epoch {
            drop(state);
            listener.stop();
            return Ok(BridgeStatus::stopped());
        }
        state.active = Some(ActiveBridge { control, listener, port, token: token.clone() });
        Ok(BridgeStatus::running(port, token))
    }

    pub fn stop(&self) -> BridgeStatus {
        let active = {
            let mut state = self.lock();
            state.epoch += 1;
            state.active.take()
        };
        if let Some(active) = active {
            active.listener.stop();
        }
        BridgeStatus::stopped()
    }

    pub fn shutdown(&self) {
        let active = {
            let mut state = self.lock();
            state.closed = true;
            state.epoch += 1;
            state.active.take()
        };
        if let Some(active) = active {
            active.listener.stop();
        }
    }

    pub fn rotate(&self) -> Result<BridgeStatus, String> {
        let mut state = self.lock();
        let Some(active) = state.active.as_mut() else {
            return Err("agent bridge is not running".into());
        };
        let token = active.control.rotate_token();
        active.token.clone_from(&token);
        Ok(BridgeStatus::running(active.port, token))
    }

    pub fn mark_ready(&self, ready: bool) -> bool {
        let Some(control) = self.active_control() else {
            return false;
        };
        control.window_ready(ready);
        true
    }

    pub fn next_request(&self) -> Option<(u64, Value)> {
        self.active_control()?.window_next()
    }

    pub fn complete_request(&self, id: u64, answer: Value) -> bool {
        self.active_control().is_some_and(|control| control.done(id, answer))
    }
}

fn notifier(app: &AppHandle) -> impl Fn() + Send + Sync + 'static {
    let handle = app.clone();
    move || {
        let _ = handle.emit_to("main", "agent-control-queued", ());
    }
}

pub fn start(app: &AppHandle) -> io::Result<WindowControl> {
    let control = WindowControl::default();
    let status = control.start_with(notifier(app))?;
    let (Some(url), Some(token)) = (status.url, status.token) else {
        return Err(io::Error::other("agent bridge did not report a listening address"));
    };
    #[cfg(windows)]
    crate::serve::console::attach();
    let mut out = io::stdout().lock();
    writeln!(out, "control: {url} token={token}")?;
    out.flush()?;
    Ok(control)
}

pub fn page_left(state: &WindowControl) {
    let _ = state.mark_ready(false);
}

pub fn shutdown(state: &WindowControl) {
    state.shutdown();
}

#[tauri::command]
pub fn agent_bridge_status(state: State<'_, WindowControl>) -> BridgeStatus {
    state.status()
}

#[tauri::command]
pub async fn agent_bridge_start(app: AppHandle, state: State<'_, WindowControl>) -> Result<BridgeStatus, String> {
    let control = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || control.start_with(notifier(&app)).map_err(|e| e.to_string()))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn agent_bridge_stop(state: State<'_, WindowControl>) -> Result<BridgeStatus, String> {
    let control = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || control.stop()).await.map_err(|e| e.to_string())
}

#[tauri::command]
pub fn agent_bridge_rotate(state: State<'_, WindowControl>) -> Result<BridgeStatus, String> {
    state.rotate()
}

#[tauri::command]
pub fn control_start(state: State<'_, WindowControl>) -> bool {
    state.mark_ready(true)
}

#[tauri::command]
pub fn control_next(state: State<'_, WindowControl>) -> Option<Value> {
    let (id, request) = state.next_request()?;
    Some(json!({ "id": id, "request": request }))
}

#[tauri::command]
pub fn control_done(state: State<'_, WindowControl>, id: u64, answer: Value) -> Result<(), String> {
    if state.complete_request(id, answer) {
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

    fn http_get(port: u16, path: &str, headers: &[(&str, &str)]) -> (u16, String) {
        use std::io::Read;
        use std::net::TcpStream;
        use std::time::Duration;

        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n");
        for (name, value) in headers {
            req.push_str(&format!("{name}: {value}\r\n"));
        }
        req.push_str("\r\n");
        stream.write_all(req.as_bytes()).unwrap();
        let mut raw = String::new();
        stream.read_to_string(&mut raw).unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse::<u16>().ok())
            .unwrap();
        (status, body.to_string())
    }

    #[test]
    fn bridge_lifecycle_start_rotate_stop_and_restart() {
        let control = WindowControl::default();
        assert_eq!(control.status(), BridgeStatus::stopped());
        assert!(control.rotate().is_err());
        assert!(!control.mark_ready(true));

        let started = control.start_with(|| {}).unwrap();
        assert!(started.running);
        let port = started.port.unwrap();
        let token = started.token.clone().unwrap();
        assert_eq!(token.len(), 64);
        assert_eq!(started.url.as_deref(), Some(format!("http://127.0.0.1:{port}/control").as_str()));
        assert_eq!(control.status(), started);

        // Idempotent start keeps the same listener and token.
        assert_eq!(control.start_with(|| {}).unwrap(), started);

        let (code, body) = http_get(port, "/control/health", &[("Authorization", &format!("Bearer {token}"))]);
        assert_eq!(code, 200);
        let health: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(health, json!({ "ok": true, "ready": false }));

        assert!(control.mark_ready(true));
        let (code, body) = http_get(port, "/control/health", &[("X-RNL-Control", &token)]);
        assert_eq!(code, 200);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({ "ok": true, "ready": true }));

        let rotated = control.rotate().unwrap();
        assert!(rotated.running);
        assert_eq!(rotated.port, Some(port));
        let next_token = rotated.token.clone().unwrap();
        assert_eq!(next_token.len(), 64);
        assert_ne!(next_token, token);
        assert_eq!(control.status(), rotated);

        let (old_code, _) = http_get(port, "/control/health", &[("X-RNL-Control", &token)]);
        assert_eq!(old_code, 403);
        let (new_code, new_body) =
            http_get(port, "/control/health", &[("Authorization", &format!("Bearer {next_token}"))]);
        assert_eq!(new_code, 200);
        assert_eq!(serde_json::from_str::<Value>(&new_body).unwrap(), json!({ "ok": true, "ready": true }));

        assert_eq!(control.stop(), BridgeStatus::stopped());
        assert_eq!(control.status(), BridgeStatus::stopped());
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
        assert_eq!(control.stop(), BridgeStatus::stopped());
        assert!(control.rotate().is_err());

        let restarted = control.start_with(|| {}).unwrap();
        assert!(restarted.running);
        let new_port = restarted.port.unwrap();
        let restart_token = restarted.token.clone().unwrap();
        assert_ne!(restart_token, next_token);
        let (code, body) = http_get(new_port, "/control/health", &[("X-RNL-Control", &restart_token)]);
        assert_eq!(code, 200);
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap(), json!({ "ok": true, "ready": false }));

        assert_eq!(control.stop(), BridgeStatus::stopped());
        assert!(std::net::TcpStream::connect(("127.0.0.1", new_port)).is_err());
    }

    #[test]
    fn bridge_shutdown_releases_port_and_refuses_restart() {
        let control = WindowControl::default();
        let started = control.start_with(|| {}).unwrap();
        let port = started.port.unwrap();
        control.shutdown();
        assert_eq!(control.status(), BridgeStatus::stopped());
        assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());
        assert!(control.start_with(|| {}).is_err());
    }
}
