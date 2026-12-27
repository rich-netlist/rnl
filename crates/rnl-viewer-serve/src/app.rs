//! What the program answers: the web viewer's own files to anyone on the loopback address, and everything that reads or
//! writes the user's files, or solves, only to the page that holds the session (security.rs).
//!
//!   GET  /__start?t=TOKEN        the token, once, for the key of the session; goes on to the page, with the key in its fragment
//!   GET  /api/session            what the page needs to start: the files named on the command line, the home folder
//!   GET  /api/settings           the user's settings;  PUT /api/settings  {key, value}
//!   GET  /api/ls?dir=            a folder's entries, for the file chooser
//!   POST /api/open               {path}: a file the user chose or named; its folder is allowed; where it is now
//!   POST /api/allow              {dir}: a folder the user chose to include, allowed
//!   POST /api/save               {entry, files, overwrite, encoding}: the desktop's Save
//!   POST /api/save-as            {source, to, text, encoding, overwrite}: the desktop's Save As; a file that is there is not replaced unless told
//!   POST /api/write?to=&overwrite=  the bytes of the body, as a file the user chose (a project's archive, an image), as Save As writes
//!   POST /api/project-folder     {dir}: the folder the user chose to open a project in, allowed; its files are written there alone
//!   POST /api/project-existing   {paths}: which of those files, by their names in that folder, are there already
//!   POST /api/project-file?path= the bytes of the body, as the project's file of that name in that folder
//!   POST /api/save-solved        {solve_id, to, encoding, overwrite}: the desktop's Save Solved Copy As, of the last solve shown
//!   POST /api/encode-like        {path, text}: the bytes of the text in the encoding of that file, as Save writes it
//!   GET  /api/public-packages    the public packages bundled beside the program, as the desktop's Help › Public Packages
//!                                and the Library list them; their files are read below `/f/` too, and never written
//!   GET  /api/changes?since=N    the files read that changed on disk since version N, and whether to rediscover comment files
//!   POST /api/watch-folders     {page, folder}: watch the page's allowed folder for comment files, or clear it with null
//!   GET  /api/comment-names?dir= the names of the comment files in a folder allowed, and whether names compare without case
//!   POST /api/comment-file       {candidate, source, format}: whether the candidate includes beside it that very netlist
//!   POST /api/create             {path, text}: a new comment file in a folder allowed, never over a file there
//!   GET  /f/ABSOLUTE/PATH        a file, below the folders allowed
//!   GET  /rnl-solver             what the solver service is;  GET /rnl-solver/table  the table of its settings;
//!   POST /rnl-solver/check  a check of settings;  POST /rnl-solver/solve  a solve (service.rs)

use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use rnl_files::codec::OutputEncoding;
use serde::Deserialize;
use serde_json::json;

use crate::assets::Site;
use crate::files::{self, Roots, SavedAs, SavedFile};
use crate::http::{encode_path, Rejected, Request, Response};
use crate::security::{self, Auth};
use crate::settings::Settings;
use rnl_viewer_files::comment_files;
use rnl_viewer_files::watch::Watcher;

/// The most a request that saves or solves may carry: the files of a netlist and its Library.
pub const MAX_BODY: usize = 512 * 1024 * 1024;

/// The most any other request may carry: a path, a setting.
const MAX_SMALL_BODY: usize = crate::control::MAX_BODY;

/// The most that the bodies being read at one moment may add up to, so that a few requests together cannot fill the memory of
/// a machine that is shared.
const MAX_BODIES: usize = 1024 * 1024 * 1024;

pub struct App {
    pub site: Site,
    pub auth: Auth,
    pub roots: Roots,
    pub settings: Settings,
    pub network: crate::network::Network,
    pub watcher: Watcher,
    /// The files named on the command line, as absolute paths, for the page to open.
    pub initial: Vec<PathBuf>,
    /// When the page last asked what changed: it asks every second, so a page that is closed is known by that.
    pub heartbeat: Mutex<Option<Instant>>,
    /// How many files with changes not saved the page said it had, the last time it asked what changed.
    pub unsaved: AtomicUsize,
    pub version: String,
    /// The file the browser was told to open, which holds the one-time address: removed once the address is used.
    pub address_file: Mutex<Option<PathBuf>>,
    pub(crate) session_file: Option<crate::cli::SessionFile>,
    /// The folders of this run (the browser's profile): removed when the run ends.
    pub run_dirs: Mutex<Vec<PathBuf>>,
    /// The bytes of the bodies being read now.
    pub bodies: AtomicUsize,
    /// Recent previews, indexed by solve ID for Save Solved Copy As (service.rs).
    pub last_solve: crate::service::LastSolve,
    /// The folder the user chose to open a project in: the only place a project's files are written.
    pub project_root: Mutex<Option<PathBuf>>,
    /// The folder of the public packages bundled beside the program, as it is on disk: read only.
    pub bundled: Option<PathBuf>,
    /// `--reload-on-change`: the page reads a file that changes on disk again at once, in this run (not kept in the settings).
    pub reload_on_change: bool,
    /// Open the Viewer page in minimal mode for this launch.
    pub minimal: bool,
    /// `--agent-control`: an agent runs the page's commands through the program, with the token it was given (control.rs).
    pub control: Option<crate::control::Control>,
}

impl App {
    pub fn set_address_file(&self, file: Option<PathBuf>) {
        if let Ok(mut held) = self.address_file.lock() {
            *held = file;
        }
    }

    /// Remove the file with the address in it, and the folder it was made in: it is of no use once the address has been, and
    /// must not be left lying about.
    pub fn remove_address_file(&self) {
        if let Some(file) = self.address_file.lock().ok().and_then(|mut f| f.take()) {
            let _ = std::fs::remove_file(&file);
            if let Some(dir) = file.parent() {
                let _ = std::fs::remove_dir(dir);
            }
        }
    }

    /// Everything of this run that is to go with it: the address file, and the browser's profile.
    pub fn clean_up(&self) {
        self.remove_address_file();
        if let Some(session) = &self.session_file {
            session.remove();
        }
        for dir in self.run_dirs.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default() {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// Whether the page, the last time it asked, had changes that are not saved: they are in the page, and nowhere else.
    pub fn has_unsaved(&self) -> usize {
        self.unsaved.load(Ordering::Relaxed)
    }

    /// The seconds since a page last asked what changed; None before the first time.
    pub fn quiet_for(&self) -> Option<u64> {
        self.heartbeat.lock().ok().and_then(|h| *h).map(|t| t.elapsed().as_secs())
    }
}

/// Whether the request is let in, and how large a body it may have: the program asks this of a request's head, before its body
/// is read, so that what is not let in costs nothing. The page's own files are for anyone who can reach the port with a Host
/// the program knows (they hold nothing of the user's); everything that reads or writes the user's files, or solves, is for
/// the one that holds the key, and only that request has a body (a path, a setting: little; files to save, to solve: much).
pub fn admit(app: &App, request: &Request) -> Result<usize, Response> {
    if !security::host_ok(request.header("host").unwrap_or("")) {
        return Err(Response::error(403, "this address is not the program's own: it is for 127.0.0.1 and localhost"));
    }
    let method = request.method.as_str();
    if !matches!(method, "GET" | "HEAD" | "POST" | "PUT") {
        return Err(Response::error(405, "GET, HEAD, POST and PUT only"));
    }
    // (an agent's request: with the token of the control, and not the session's key, which the page alone has)
    if crate::control::is_route(&request.path) {
        return crate::control::admit(app.control.as_ref(), request);
    }
    if request.path == "/__start" || !is_protected(&request.path) {
        return Ok(0);
    }
    if !app.auth.signed_in(request) {
        return Err(Response::error(403, "not signed in: open the address the program printed, which works once"));
    }
    if matches!(method, "POST" | "PUT") && !security::from_the_page(request) {
        return Err(Response::error(403, "only the page of this program may change anything"));
    }
    Ok(
        if matches!(
            request.path.as_str(),
            "/rnl-solver/solve"
                | "/api/save"
                | "/api/save-as"
                | "/api/write"
                | "/api/project-file"
                | "/api/encode-like"
        ) {
            MAX_BODY
        } else {
            MAX_SMALL_BODY
        },
    )
}

/// Whether a path is of what reads or writes the user's files, or solves.
fn is_protected(path: &str) -> bool {
    path.starts_with("/api/") || path.starts_with("/f/") || path.starts_with("/rnl-solver")
}

/// A request answered: the response, whether only its head is to be sent (`HEAD`), and whether the connection may then take
/// another request: the request was read whole, so that nothing of it is left on the connection, its client keeps the
/// connection, and the response has a length.
pub struct Answered {
    pub response: Response,
    pub head_only: bool,
    pub keep_alive: bool,
    pub unread_body: bool,
}

/// Read one request from the connection and answer it: the head first (and `head_read`, which is told whether it is of the
/// session, and says whether there is a place for it), then, if the request is let in and the bodies being
/// read at this moment do not already add up to too much, the body. A request that is not read whole is answered, and its
/// connection is not kept: what is left of it would be taken for the next request.
pub fn respond(app: &App, stream: &mut TcpStream, head_read: impl FnOnce(bool) -> bool) -> Answered {
    let head = match crate::http::read_head(stream) {
        Ok(head) => head,
        Err(Rejected(status, why)) => {
            return Answered {
                response: Response::error(status, why),
                head_only: false,
                keep_alive: false,
                unread_body: false,
            }
        }
    };
    let head_only = head.request.method == "HEAD";
    let unread_body = head.has_unread_body();
    let closing = |response| Answered { response, head_only, keep_alive: false, unread_body };
    // (the caller counts the request now: it is of the session, or it is not, which has fewer places)
    // (the way in, `/__start`, has the session's places too: it is the user's own address, a request of a few bytes, and what
    // fills the others must not be able to close it)
    if !head_read(app.auth.signed_in(&head.request) || head.request.path == "/__start") {
        return closing(Response::error(503, "the program is busy with other requests: try again"));
    }
    let limit = match admit(app, &head.request) {
        Ok(limit) => limit,
        Err(response) => return closing(response),
    };
    if head.length > limit {
        return closing(Response::error(413, "the body is too large"));
    }
    let reserved = head.length;
    if reserved > 0 && app.bodies.fetch_add(reserved, Ordering::SeqCst) + reserved > MAX_BODIES {
        app.bodies.fetch_sub(reserved, Ordering::SeqCst);
        return closing(Response::error(503, "the program is busy with other requests: try again"));
    }
    // (what is reserved is held while the body is in memory: until the answer is made)
    let read = crate::http::read_body(stream, head);
    let answer = match read {
        Ok(request) => {
            // (a solve runs for as long as it takes: nothing is read from the connection but to see that the page is still there)
            let _ = stream.set_read_timeout(None);
            let response = handle(app, &request, stream);
            let keep_alive = crate::http::keeps(request.keep_alive, &response);
            Answered { response, head_only, keep_alive, unread_body: false }
        }
        Err(Rejected(status, why)) => closing(Response::error(status, why)),
    };
    if reserved > 0 {
        app.bodies.fetch_sub(reserved, Ordering::SeqCst);
    }
    answer
}

/// Answer a request whose head and body have been read. `stream` is the connection it came on, which a long answer watches
/// for the page going away.
pub fn handle(app: &App, request: &Request, stream: &TcpStream) -> Response {
    if let Err(refused) = admit(app, request) {
        return refused;
    }
    if request.path == "/__start" {
        return start(app, request);
    }
    if let (true, Some(control)) = (crate::control::is_route(&request.path), &app.control) {
        return crate::control::respond(control, request, app.quiet_for(), || {});
    }
    if !is_protected(&request.path) {
        return page(app, request);
    }
    match route(app, request, stream) {
        Ok(response) => response,
        Err(Failure(status, message)) => Response::error(status, &message),
    }
}

/// A failed request: the status and why, in words the page shows.
struct Failure(u16, String);

fn bad(message: impl Into<String>) -> Failure {
    Failure(400, message.into())
}

fn forbidden(message: impl Into<String>) -> Failure {
    Failure(403, message.into())
}

/// The page's own files, and the way in: the token for the cookie.
fn start(app: &App, request: &Request) -> Response {
    let Some(token) = request.param("t") else {
        return Response::text(403, "this address is for the program's own page: open the address it printed");
    };
    match app.auth.exchange(&token) {
        Some(key) => {
            app.remove_address_file();
            // (the key is in the fragment: no server is sent it, and the page moves it into its own storage and takes it from the address)
            let minimal = if app.minimal { "&minimal=1" } else { "" };
            Response::redirect(&format!("/?shell=local{minimal}#k={key}"))
        }
        // (a browser panel that goes back to the address it was given lands here: the page's own address is the way)
        None => Response::text(
            403,
            "this address works once, and has been used or is wrong. The page it opened reads again in the same tab with F5, \
             or with its own address, /?shell=local on this port; in a new tab, start the program again",
        ),
    }
}

fn page(app: &App, request: &Request) -> Response {
    if !matches!(request.method.as_str(), "GET" | "HEAD") {
        return Response::error(405, "GET only");
    }
    if app.site.is_empty() {
        return Response::text(
            404,
            "this program was built without the web viewer: build it with `node apps/web/build.mjs` and rebuild, or start it with --site DIR",
        );
    }
    let path = request.path.trim_start_matches('/');
    // the page without its shell is the web viewer; this program's page is the local one, and takes nothing else in its
    // address: not `?url=` or `?manifest=`, with which another site could make it open what that site chose, nor `?embed=`
    // or `?api=`, with which the web viewer talks to the page that opened or framed it
    if (path.is_empty() || path == "index.html") && !page_query_ok(&request.query) {
        return Response::redirect("/?shell=local");
    }
    match app.site.get(path) {
        Some(asset) => Response::new(200, asset.content_type, asset.bytes.into_owned()),
        None => Response::text(404, "no such file"),
    }
}

/// Whether a page's id is one the page makes: letters and digits, at most 64.
fn page_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Whether the query of the page's address is what the local shell has: `shell=local`, and, for the window that New Window
/// opens, `viewer-session` with the token of that handoff (which only the window that opened it can answer).
fn page_query_ok(query: &str) -> bool {
    let mut shell = false;
    for pair in query.split('&') {
        match pair.split_once('=') {
            Some(("shell", "local")) => shell = true,
            Some(("viewer-session", token))
                if !token.is_empty()
                    && token.len() <= 64
                    && token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') => {}
            _ => return false,
        }
    }
    shell
}

fn json_body<T: for<'de> Deserialize<'de>>(request: &Request) -> Result<T, Failure> {
    if !request.header("content-type").is_some_and(|c| c.to_ascii_lowercase().starts_with("application/json")) {
        return Err(Failure(415, "the body is JSON".into()));
    }
    serde_json::from_slice(&request.body).map_err(|e| bad(format!("the body is not what is asked: {e}")))
}

// Require object envelopes. Deserializing a struct directly also accepts positional arrays.
fn network_body<T: serde::de::DeserializeOwned>(request: &Request) -> Option<T> {
    let body: serde_json::Value = json_body(request).ok()?;
    if !body.is_object() {
        return None;
    }
    serde_json::from_value(body).ok()
}

fn encoding(name: &Option<String>) -> Result<OutputEncoding, Failure> {
    name.as_deref().unwrap_or("preserve").parse().map_err(bad)
}

fn allowed_dirs(app: &App) -> Vec<String> {
    app.roots.list().iter().map(|p| files::page_path(p)).collect()
}

fn route(app: &App, request: &Request, stream: &TcpStream) -> Result<Response, Failure> {
    let method = request.method.as_str();
    let get = matches!(method, "GET" | "HEAD");
    match request.path.as_str() {
        "/rnl-solver" if get => Ok(Response::json(200, &crate::service::info())),
        "/rnl-solver/table" if get => Ok(Response::json(200, &crate::service::table())),
        "/rnl-solver/check" if method == "POST" => {
            let check: crate::service::Check = json_body(request)?;
            Ok(Response::json(200, &crate::service::check(&check).map_err(bad)?))
        }
        "/rnl-solver/solve" if method == "POST" => {
            let solve: crate::service::Request = json_body(request)?;
            if solve.stream {
                // (a request that is wrong is answered as such, before a head that says it is not: what fails later is a line)
                let prepared = crate::service::prepare(&solve).map_err(bad)?;
                let last = app.last_solve.clone();
                return Ok(Response::streamed("application/x-ndjson; charset=utf-8", move |out| {
                    crate::service::stream(prepared, out, &last)
                }));
            }
            let answer = crate::service::solve(&solve, stream, &app.last_solve).map_err(bad)?;
            Ok(Response::new(200, "application/json; charset=utf-8", answer.into_bytes()))
        }
        "/api/session" if get => Ok(Response::json(
            200,
            &json!({
                "version": app.version,
                "capabilities": {"network": true},
                "initial": app.initial.iter().map(|p| files::page_path(p)).collect::<Vec<_>>(),
                "home": files::home().map(|h| files::page_path(&h)),
                "allowed": allowed_dirs(app),
                "settings": app.settings.path().to_string_lossy(),
                "reloadOnChange": app.reload_on_change,
                "control": app.control.is_some(),
            }),
        )),
        // the page asks for the next request of the agent that controls it, and gives its answer (control.rs)
        "/api/control/next" if get => {
            let control = app.control.as_ref().ok_or_else(|| Failure(404, "agent control is not on".into()))?;
            let page =
                request.param("page").filter(|p| page_id_ok(p)).ok_or_else(|| bad("page is the id of the page"))?;
            Ok(match control.next(&page, crate::control::POLL, app.quiet_for()) {
                Some((id, asked)) => Response::json(200, &json!({ "id": id, "request": asked })),
                None => Response::json(200, &serde_json::Value::Null),
            })
        }
        "/api/control/done" if method == "POST" => {
            #[derive(Deserialize)]
            struct Done {
                id: u64,
                answer: serde_json::Value,
            }
            let control = app.control.as_ref().ok_or_else(|| Failure(404, "agent control is not on".into()))?;
            let done: Done = json_body(request)?;
            if !control.done(done.id, done.answer) {
                return Err(Failure(409, format!("the page does not run request {}", done.id)));
            }
            Ok(Response::json(200, &json!({})))
        }
        "/api/network/fetch" if method == "POST" => {
            let answer = match network_body(request) {
                Some(fetch) => app.network.fetch(&app.settings, request.header("x-rnl-window"), fetch),
                None => crate::network::denied("Invalid network fetch request"),
            };
            Ok(Response::json(200, &answer))
        }
        "/api/network/grant" if method == "POST" => {
            let answer = match network_body(request) {
                Some(grant) => app
                    .network
                    .grant(&app.settings, request.header("x-rnl-window"), grant)
                    .unwrap_or_else(|message| json!({"ok":false,"kind":"fetch-failed","message":message})),
                None => crate::network::denied("Invalid network grant request"),
            };
            Ok(Response::json(200, &answer))
        }
        "/api/settings" if get => Ok(Response::json(
            200,
            &json!({ "path": app.settings.path().to_string_lossy(), "values": app.settings.values() }),
        )),
        "/api/settings" if matches!(method, "PUT" | "POST") => {
            #[derive(Deserialize)]
            struct Set {
                key: String,
                value: serde_json::Value,
            }
            let set: Set = json_body(request)?;
            if set.key == "network-access" && set.value == false {
                app.network.revoke();
            }
            app.settings.set(set.key, set.value).map_err(|e| Failure(500, e))?;
            Ok(Response::json(200, &json!({})))
        }
        "/api/ls" if get => {
            let dir = request
                .param("dir")
                .filter(|d| !d.is_empty())
                .map(|d| files::machine_path(&d))
                .or_else(files::home)
                .ok_or_else(|| bad("which folder?"))?;
            let (real, entries, truncated) = files::list_dir(&dir).map_err(bad)?;
            Ok(Response::json(
                200,
                &json!({ "dir": files::page_path(&real), "parent": real.parent().map(files::page_path), "entries": entries, "truncated": truncated }),
            ))
        }
        "/api/open" if method == "POST" => {
            #[derive(Deserialize)]
            struct Open {
                path: String,
            }
            let open: Open = json_body(request)?;
            let path = files::machine_path(&open.path);
            if !path.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            let real = app.roots.open_file(&path).map_err(forbidden)?;
            app.watcher.watch(&real);
            Ok(Response::json(200, &json!({ "path": files::page_path(&real), "allowed": allowed_dirs(app) })))
        }
        "/api/agent-path" if method == "POST" => {
            // a path an agent gave a command in place of the chooser (the page's agent API): it must be below a folder
            // allowed already, and nothing is allowed by it, as a path the user chooses in the chooser is. `kind` is
            // "file" (to read), "folder" or "write" (a file to write, or a folder to write into, whose folder exists)
            #[derive(Deserialize)]
            struct AgentPath {
                path: String,
                kind: String,
            }
            let asked: AgentPath = json_body(request)?;
            let path = files::machine_path(&asked.path);
            let real = app.roots.check(&path, asked.kind != "write").map_err(forbidden)?;
            match asked.kind.as_str() {
                "file" => {
                    files::chosen_file(&real).map_err(forbidden)?;
                    app.watcher.watch(&real);
                }
                "folder" if !real.is_dir() => return Err(forbidden(format!("{} is not a folder", real.display()))),
                "folder" | "write" => {}
                _ => return Err(bad("the kind of path is file, folder or write")),
            }
            Ok(Response::json(200, &json!({ "path": files::page_path(&real) })))
        }
        "/api/library" | "/api/manifest" if method == "POST" => {
            // a file the page opens that may be a library's manifest (library.rs): `/api/manifest` gives its text alone,
            // for File > Open Library Folder to choose among; `/api/library` opens it, allowing what it names
            #[derive(Deserialize)]
            struct Library {
                path: String,
            }
            let library: Library = json_body(request)?;
            let path = files::machine_path(&library.path);
            if !path.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            if request.path == "/api/manifest" {
                let text = crate::library::manifest(&path).map_err(forbidden)?;
                return Ok(Response::json(200, &json!({ "text": text })));
            }
            let opened = crate::library::open(&app.roots, &path).map_err(forbidden)?;
            Ok(Response::json(200, &json!({ "library": opened, "allowed": allowed_dirs(app) })))
        }
        "/api/library-folder" if method == "POST" => {
            #[derive(Deserialize)]
            struct Folder {
                dir: String,
            }
            let folder: Folder = json_body(request)?;
            let dir = files::machine_path(&folder.dir);
            if !dir.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            Ok(Response::json(200, &crate::library::folder(&dir).map_err(forbidden)?))
        }
        "/api/allow" if method == "POST" => {
            #[derive(Deserialize)]
            struct Allow {
                dir: String,
            }
            let allow: Allow = json_body(request)?;
            let dir = files::machine_path(&allow.dir);
            if !dir.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            app.roots.allow_chosen(&dir).map_err(forbidden)?;
            Ok(Response::json(200, &json!({ "dir": allow.dir, "allowed": allowed_dirs(app) })))
        }
        "/api/path" if get => {
            // a PATH folder of the settings, and no other: the chooser (`/api/ls`) gives names; this gives what the Library
            // reads, and allows it to be read
            let dir = request.param("dir").filter(|d| !d.is_empty()).ok_or_else(|| bad("which folder?"))?;
            let subfolders = request.param("subfolders").is_some_and(|s| s == "1");
            let values = app.settings.values();
            let listed = |key: &str| {
                values.get(key).and_then(|v| v.as_array()).is_some_and(|a| a.iter().any(|p| p.as_str() == Some(&dir)))
            };
            if !listed("search-paths") {
                return Err(forbidden("only a folder the settings have as PATH is listed"));
            }
            if subfolders && !listed("search-paths-subfolders") {
                return Err(forbidden("the sub-folders of a PATH folder are listed only when it was added with them"));
            }
            let path = files::machine_path(&dir);
            if !path.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            app.roots.allow_chosen(&path).map_err(forbidden)?;
            // as the desktop lists it (rnl_files::walk): its files, and the folders lookup searches for it, in order
            let listing = rnl_files::walk::path_listing(&path, subfolders).map_err(bad)?;
            let names = |paths: &[std::path::PathBuf]| paths.iter().map(|p| files::page_path(p)).collect::<Vec<_>>();
            Ok(Response::json(
                200,
                &json!({
                    "files": names(&listing.files), "dirs": names(&listing.dirs), "truncated": listing.truncated,
                    "allowed": allowed_dirs(app),
                }),
            ))
        }
        "/api/folder" if method == "POST" => {
            // a folder the user chose to include in the Library: allowed as /api/allow allows it, and its files listed as
            // the desktop's Include Folder lists them (rnl_files::walk::INCLUDE_FOLDER)
            #[derive(Deserialize)]
            struct Folder {
                dir: String,
            }
            let folder: Folder = json_body(request)?;
            let dir = files::machine_path(&folder.dir);
            if !dir.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            app.roots.allow_chosen(&dir).map_err(forbidden)?;
            // (as every viewer gives a folder's listing, rnl_view::folder::Listing: the folder by its name when it had more)
            let listed = rnl_files::walk::folder_files(&dir, rnl_files::walk::INCLUDE_FOLDER).map_err(bad)?;
            let found = listed.files.iter().map(|p| files::page_path(p)).collect::<Vec<_>>();
            Ok(Response::json(
                200,
                &json!({
                    "files": found, "truncated": listed.truncated, "limit": listed.limit,
                    "allowed": allowed_dirs(app),
                }),
            ))
        }
        "/api/save" if method == "POST" => {
            #[derive(Deserialize)]
            struct Save {
                entry: String,
                files: Vec<SavedFile>,
                #[serde(default)]
                overwrite: bool,
                #[serde(default)]
                encoding: Option<String>,
            }
            let save: Save = json_body(request)?;
            let saved =
                files::save_all(&app.roots, &save.entry, &save.files, save.overwrite, encoding(&save.encoding)?)
                    .map_err(|e| Failure(500, e))?;
            if !saved.written.is_empty() {
                for f in &save.files {
                    if let Ok(at) = app.roots.check(&files::located(&save.entry, &f.path), true) {
                        app.watcher.wrote(&at);
                    }
                }
            }
            Ok(Response::json(200, &json!(saved)))
        }
        "/api/save-as" if method == "POST" => {
            #[derive(Deserialize)]
            struct SaveAs {
                source: Option<String>,
                to: String,
                text: String,
                #[serde(default)]
                encoding: Option<String>,
                #[serde(default)]
                overwrite: bool,
            }
            let save: SaveAs = json_body(request)?;
            let source = save.source.as_deref().map(files::machine_path);
            let to = files::machine_path(&save.to);
            match files::save_as(
                &app.roots,
                source.as_deref(),
                &to,
                &save.text,
                encoding(&save.encoding)?,
                save.overwrite,
            )
            .map_err(|e| Failure(500, e))?
            {
                SavedAs::Written(to) => {
                    app.watcher.watch(&to);
                    app.watcher.wrote(&to);
                    Ok(Response::json(200, &json!({ "path": files::page_path(&to) })))
                }
                // a file of that name is there: the page asks the user, and asks again with `overwrite`
                SavedAs::Exists(to) => Ok(Response::json(200, &json!({ "exists": files::page_path(&to) }))),
            }
        }
        "/api/write" if method == "POST" => {
            let to = files::machine_path(&request.param("to").ok_or_else(|| bad("where to?"))?);
            let overwrite = request.param("overwrite").is_some_and(|o| o == "1");
            match files::write_chosen(&app.roots, &to, &request.body, overwrite).map_err(|e| Failure(500, e))? {
                SavedAs::Written(to) => Ok(Response::json(200, &json!({ "path": files::page_path(&to) }))),
                // a file of that name is there: the page asks the user, and asks again with `overwrite`
                SavedAs::Exists(to) => Ok(Response::json(200, &json!({ "exists": files::page_path(&to) }))),
            }
        }
        "/api/project-folder" if method == "POST" => {
            #[derive(Deserialize)]
            struct Folder {
                dir: String,
            }
            let folder: Folder = json_body(request)?;
            let dir = files::machine_path(&folder.dir);
            if !dir.is_absolute() {
                return Err(bad("the path is not absolute"));
            }
            // (allowed as a folder included is: the page reads the project's files from it once they are written)
            app.roots.allow_chosen(&dir).map_err(forbidden)?;
            let real = files::canonical(&dir).ok_or_else(|| bad("the folder is not there"))?;
            *app.project_root.lock().unwrap_or_else(|e| e.into_inner()) = Some(real.clone());
            Ok(Response::json(200, &json!({ "dir": files::page_path(&real), "allowed": allowed_dirs(app) })))
        }
        "/api/project-existing" if method == "POST" => {
            #[derive(Deserialize)]
            struct Existing {
                paths: Vec<String>,
            }
            let asked: Existing = json_body(request)?;
            let root = app.project_root.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let there = match root {
                Some(root) => rnl_viewer_files::project::existing(&root, asked.paths),
                None => asked.paths,
            };
            Ok(Response::json(200, &json!({ "existing": there })))
        }
        "/api/project-file" if method == "POST" => {
            let relative = request.param("path").ok_or_else(|| bad("which file?"))?;
            let root = app.project_root.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let root = root.ok_or_else(|| bad("no folder was chosen to open the project in"))?;
            let at =
                rnl_viewer_files::project::write_file(&root, &relative, &request.body).map_err(|e| Failure(500, e))?;
            Ok(Response::json(200, &json!({ "path": files::page_path(&at) })))
        }
        "/api/public-packages" if get => {
            let info = app.bundled.as_deref().map(|root| rnl_viewer_files::bundled::info(root, files::page_path));
            Ok(Response::json(200, &json!(info.unwrap_or_default())))
        }
        "/api/encode-like" if method == "POST" => {
            // an edited file that Save Project holds, in the encoding Save would write it in (apps/viewer-ui/project.js)
            #[derive(Deserialize)]
            struct EncodeLike {
                path: String,
                text: String,
            }
            let asked: EncodeLike = json_body(request)?;
            let path = app.roots.check(&files::machine_path(&asked.path), true).map_err(forbidden)?;
            let bytes = rnl_files::codec::encode_file(Some(&path), &asked.text, OutputEncoding::Preserve)
                .map_err(|e| Failure(500, format!("{}: {e}", path.display())))?;
            Ok(Response::new(200, "application/octet-stream", bytes))
        }
        "/api/save-solved" if method == "POST" => {
            #[derive(Deserialize)]
            struct SaveSolved {
                solve_id: String,
                to: String,
                #[serde(default)]
                encoding: Option<String>,
                #[serde(default)]
                overwrite: bool,
            }
            let save: SaveSolved = json_body(request)?;
            let copy = app
                .last_solve
                .get(&save.solve_id)
                .ok_or_else(|| bad("this preview has expired; solve the netlist again before saving"))?;
            let to = files::machine_path(&save.to);
            match files::save_snapshot(&app.roots, &copy, &to, encoding(&save.encoding)?, save.overwrite)
                .map_err(|e| Failure(500, e))?
            {
                files::SavedSolve::Saved { to, written, copied } => Ok(Response::json(
                    200,
                    &json!({ "to": files::page_path(&to), "written": written, "copied": copied }),
                )),
                files::SavedSolve::Exists(to) => Ok(Response::json(200, &json!({ "exists": files::page_path(&to) }))),
            }
        }
        "/api/changes" if get => {
            if let Ok(mut heartbeat) = app.heartbeat.lock() {
                *heartbeat = Some(Instant::now());
            }
            if let Some(unsaved) = request.param("unsaved").and_then(|n| n.parse().ok()) {
                app.unsaved.store(unsaved, Ordering::Relaxed);
            }
            let since = request.param("since").and_then(|s| s.parse().ok()).unwrap_or(0);
            let page = request.param("page").unwrap_or_default();
            let (version, changed, folder) = app.watcher.since(since, &page);
            let changed: Vec<String> = changed.iter().map(|p| files::page_path(p)).collect();
            Ok(Response::json(
                200,
                &json!({ "version": version, "changed": changed, "commentFilesChanged": folder.unwrap_or(false),
                    "watchingCommentFolder": folder.is_some() }),
            ))
        }
        path if path.starts_with("/f/") && get => file(app, &path[2..]),
        path if path.starts_with("/f/") && method == "PUT" => {
            Err(Failure(405, "files are written by /api/save".into()))
        }
        "/api/watch-folders" if method == "POST" => {
            #[derive(Deserialize)]
            struct Watch {
                #[serde(default)]
                page: String,
                folder: Option<String>,
            }
            let asked: Watch = json_body(request)?;
            if asked.page.len() > 64 {
                return Err(bad("the page name is too long"));
            }
            let folder = asked
                .folder
                .map(|path| app.roots.check(&files::machine_path(&path), true))
                .transpose()
                .map_err(forbidden)?;
            if folder.as_ref().is_some_and(|path| !path.is_dir()) {
                return Err(bad("the path is not a folder"));
            }
            app.watcher.watch_comment_folder(&asked.page, folder);
            Ok(Response::json(200, &json!({})))
        }
        "/api/comment-names" if get => {
            // the names of the comment files beside a netlist, in an allowed folder only (apps/viewer-ui/comment-files.js):
            // those that end in .comment.rnl, each a file the page may read
            let asked = files::machine_path(&request.param("dir").ok_or_else(|| bad("which folder?"))?);
            let dir = app.roots.check(&asked, true).map_err(forbidden)?;
            let names: Vec<String> = comment_files::names(&dir)
                .into_iter()
                .filter(|name| app.roots.check(&dir.join(name), true).is_ok())
                .collect();
            Ok(Response::json(200, &json!({ "names": names, "caseless": comment_files::CASELESS })))
        }
        "/api/comment-file" if method == "POST" => {
            // whether a candidate comment file includes beside it the netlist at `source`, that very file, as the core
            // reads the candidate alone in `format`; both must be files the page may read
            #[derive(Deserialize)]
            struct Confirm {
                candidate: String,
                source: String,
                format: Option<String>,
            }
            let asked: Confirm = json_body(request)?;
            let candidate = app.roots.check(&files::machine_path(&asked.candidate), true).map_err(forbidden)?;
            let source = app.roots.check(&files::machine_path(&asked.source), true).map_err(forbidden)?;
            let confirmed = comment_files::confirms(&candidate, &source, asked.format.as_deref());
            Ok(Response::json(200, &json!({ "confirmed": confirmed })))
        }
        "/api/create" if method == "POST" => {
            // a new comment file beside a netlist, in a folder allowed, never over a file there
            #[derive(Deserialize)]
            struct Create {
                path: String,
                text: String,
            }
            let asked: Create = json_body(request)?;
            let path = app.roots.check(&files::machine_path(&asked.path), false).map_err(forbidden)?;
            comment_files::create(&path, &asked.text).map_err(|e| Failure(if path.exists() { 409 } else { 400 }, e))?;
            Ok(Response::json(200, &json!({ "path": files::page_path(&path) })))
        }
        _ => Err(Failure(404, "no such address".into())),
    }
}

/// A file below the folders allowed, by its absolute path.
fn file(app: &App, path: &str) -> Result<Response, Failure> {
    let asked = files::machine_path(path);
    // a file of the public packages bundled beside the program is read as one of an allowed folder is; it is never written
    let bundled =
        app.bundled.as_deref().and_then(|root| files::canonical(&asked).filter(|real| real.starts_with(root)));
    let real = match bundled {
        Some(real) => real,
        None => app.roots.check(&asked, true).map_err(forbidden)?,
    };
    let meta = std::fs::metadata(&real).map_err(|e| Failure(404, format!("{}: {e}", real.display())))?;
    if !meta.is_file() {
        return Err(Failure(404, format!("{} is not a file", real.display())));
    }
    if meta.len() > files::MAX_FILE {
        return Err(Failure(413, format!("{} is too large", real.display())));
    }
    app.watcher.watch(&real);
    let bytes = std::fs::read(&real).map_err(|e| Failure(404, format!("{}: {e}", real.display())))?;
    app.last_solve.note_read(path, &real, &bytes);
    Ok(Response::new(200, "application/octet-stream", bytes)
        .header("X-RNL-Path", &encode_path(&files::page_path(&real))))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::Path;

    // The server can move to another thread. Keep its directory until the app itself has dropped.
    pub(crate) struct TestApp {
        app: App,
        _dir: tempfile::TempDir,
    }

    impl std::ops::Deref for TestApp {
        type Target = App;

        fn deref(&self) -> &App {
            &self.app
        }
    }

    impl std::ops::DerefMut for TestApp {
        fn deref_mut(&mut self) -> &mut App {
            &mut self.app
        }
    }

    /// An app on a temporary folder, with a netlist in it, and a session.
    pub(crate) fn app(site: Site) -> (TestApp, String, PathBuf) {
        // (a folder in a folder: the folder above the file's is then the app's own, not the temporary folder of the machine)
        let (guard, root) = crate::test_dir("app");
        let dir = root.join("work");
        std::fs::create_dir(&dir).unwrap();
        let top = dir.join("top.sp");
        std::fs::write(&top, "R1 a b 1k\n.end\n").unwrap();
        let (auth, token) = Auth::new();
        let app = App {
            site,
            auth,
            roots: Roots::default(),
            network: Default::default(),
            settings: Settings::open(dir.join("settings.json")).unwrap(),
            watcher: Watcher::default(),
            initial: vec![top.clone()],
            heartbeat: Mutex::new(None),
            unsaved: AtomicUsize::new(0),
            version: "test".into(),
            address_file: Mutex::new(None),
            session_file: None,
            run_dirs: Mutex::new(Vec::new()),
            bodies: AtomicUsize::new(0),
            last_solve: Default::default(),
            project_root: Mutex::new(None),
            bundled: None,
            reload_on_change: false,
            minimal: false,
            control: None,
        };
        app.roots.allow_file(&top).unwrap();
        (TestApp { app, _dir: guard }, token, dir)
    }

    /// Send raw request text through the real reading and answering, and give the response's status, headers and body.
    fn ask(app: &App, raw: &str, body: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut client = std::net::TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut message = raw.replace('\n', "\r\n").into_bytes();
        message.extend_from_slice(b"\r\n");
        message.extend_from_slice(body);
        client.write_all(&message).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let answered = respond(app, &mut server, |_| true);
        crate::http::write_response(&mut server, &answered.response, answered.head_only, false).unwrap();
        drop(server);
        let mut text = Vec::new();
        client.read_to_end(&mut text).unwrap();
        let split = text.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&text[..split]).into_owned();
        let mut lines = head.split("\r\n");
        let status = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let headers =
            lines.filter_map(|l| l.split_once(": ")).map(|(n, v)| (n.to_ascii_lowercase(), v.to_string())).collect();
        (status, headers, text[split + 4..].to_vec())
    }

    /// The address of a file: `/f`, and its absolute path (a development build on Windows has the drive first).
    fn furl(path: &Path) -> String {
        format!("/f{}", encode_path(&files::page_path(path)))
    }

    fn get(path: &str, key: Option<&str>) -> String {
        let key = key.map(|k| format!("X-RNL-Key: {k}\n")).unwrap_or_default();
        format!("GET {path} HTTP/1.1\nHost: 127.0.0.1:1\n{key}")
    }

    fn post(path: &str, cookie: &str, json: &serde_json::Value) -> (String, Vec<u8>) {
        let body = json.to_string().into_bytes();
        let head = format!(
            "POST {path} HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Key: {cookie}\nX-RNL: 1\nContent-Type: application/json\nContent-Length: {}\n",
            body.len()
        );
        (head, body)
    }

    pub(crate) fn sign_in(app: &App, token: &str) -> String {
        let (status, headers, _) = ask(app, &get(&format!("/__start?t={token}"), None), b"");
        assert_eq!(status, 302);
        // no cookie, which a browser sends to every port of the address: the key is in the fragment of the page's address
        assert!(!headers.iter().any(|(n, _)| n == "set-cookie"));
        let location = headers.iter().find(|(n, _)| n == "location").unwrap().1.clone();
        location.strip_prefix("/?shell=local#k=").expect(&location).to_string()
    }

    #[test]
    fn control_health_requires_matching_credentials_and_head_has_no_body() {
        let (mut app, _, _) = app(Site::Embedded);
        let (control, token) = crate::control::Control::new();
        app.control = Some(control);
        let health = |method: &str, headers: &str| {
            ask(&app, &format!("{method} /control/health HTTP/1.1\nHost: 127.0.0.1:1\n{headers}"), b"")
        };
        let legacy = format!("X-RNL-Control: {token}\n");
        let bearer = format!("Authorization: Bearer {token}\n");
        for headers in [
            legacy.clone(),
            bearer.clone(),
            format!("Authorization: bearer {token}\n"),
            format!("{legacy}{bearer}"),
            format!("{bearer}{bearer}"),
            format!("{legacy}{legacy}"),
        ] {
            let (status, fields, body) = health("GET", &headers);
            assert_eq!(status, 200);
            assert!(fields.iter().any(|(k, v)| k == "content-type" && v.starts_with("application/json")));
            assert_eq!(serde_json::from_slice::<serde_json::Value>(&body).unwrap(), json!({"ok":true,"ready":false}));
        }
        let (status, _, body) = health("HEAD", &bearer);
        assert_eq!(status, 200);
        assert!(body.is_empty());
        assert_eq!(health("HEAD", "").0, 403);
        for headers in [
            String::new(),
            format!("{bearer}Authorization: Bearer wrong\n"),
            format!("{legacy}X-RNL-Control: wrong\n"),
            format!("{legacy}Authorization: Bearer wrong\n"),
            format!("{bearer}X-RNL-Control: wrong\n"),
            format!("Authorization: Basic {token}\n"),
            format!("Authorization: Bearer  {token}\n"),
            format!("Authorization: Bearer {token} \n"),
            format!("Authorization: Bearer\t{token}\n"),
        ] {
            assert_eq!(health("GET", &headers).0, 403);
        }
    }

    #[test]
    fn network_access_requires_the_page_and_a_window_or_persistent_grant() {
        let (mut app, token, _) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let (control, agent_key) = crate::control::Control::new();
        app.control = Some(control);
        let parse = |body: &[u8]| serde_json::from_slice::<serde_json::Value>(body).unwrap();
        assert_eq!(parse(&ask(&app, &get("/api/session", Some(&key)), b"").2)["capabilities"]["network"], true);
        let grant = "/api/network/grant";
        let fetch = "/api/network/fetch";
        let session = json!({"scope":"session"});
        let (head, body) =
            agent(&agent_key, &json!({"command":"set-setting","args":{"key":"network-access","value":true}}));
        assert_eq!(ask(&app, &head, &body).0, 400);
        let (head, body) = post(grant, &agent_key, &session);
        assert_eq!(ask(&app, &head, &body).0, 403);
        let call = |path, window: &str, data| {
            let (mut head, body) = post(path, &key, &data);
            if !window.is_empty() {
                head.push_str(&format!("X-RNL-Window: {window}\n"));
            }
            let (status, _, answer) = ask(&app, &head, &body);
            assert_eq!(status, 200);
            parse(&answer)
        };
        let a = "12345678-1111-4444-8888-000000000000";
        let b = "12345678-1111-4444-8888-000000000001";
        // The literal loopback address is rejected even after consent. No Internet access.
        let probe = |id| call(fetch, id, json!({"url":"https://127.0.0.1/file","purpose":"file"}));
        assert_eq!(call(grant, a, json!(["always"]))["kind"], "network-denied");
        for invalid in [
            json!({"always":null}),
            json!({"file":null}),
            json!(false),
            json!(null),
            json!(1),
            json!(["session"]),
            json!("unknown"),
        ] {
            for answer in [
                call(grant, a, json!({"scope":invalid})),
                call(fetch, a, json!({"url":"https://example.org/", "purpose":invalid})),
            ] {
                assert_eq!(answer["ok"], false);
                assert_eq!(answer["kind"], "network-denied");
                assert!(answer["message"].is_string());
                assert!(answer.get("origin").is_none());
            }
        }
        assert_eq!(probe(a)["origin"], "https://127.0.0.1");
        assert_eq!(call(grant, "", session.clone())["ok"], false);
        assert_eq!(call(grant, a, session)["ok"], true);
        assert!(app.settings.values().get("network-access").is_none());
        assert_eq!(probe(a)["kind"], "network-denied");
        assert!(probe(a).get("origin").is_none());
        assert!(probe(b).get("origin").is_some());
        assert!(probe("").get("origin").is_some());
        assert_eq!(call(grant, "", json!({"scope":"always"}))["ok"], true);
        assert!(probe(b).get("origin").is_none());
        assert_eq!(Settings::open(app.settings.path().to_owned()).unwrap().values()["network-access"], true);
        call("/api/settings", "", json!({"key":"network-access","value":false}));
        assert!(probe(a).get("origin").is_some());
    }

    #[test]
    fn a_failed_persistent_grant_returns_a_network_error() {
        let (app, token, _) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        std::fs::create_dir(app.settings.path()).unwrap();
        let (head, body) = post("/api/network/grant", &key, &json!({"scope":"always"}));
        let (status, _, bytes) = ask(&app, &head, &body);
        let result: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(status, 200);
        assert_eq!(result["ok"], false);
        assert_eq!(result["kind"], "fetch-failed");
        assert!(result["message"].is_string());
        assert!(app.settings.values().get("network-access").is_none());
    }

    #[test]
    fn minimal_launch_adds_the_mode_before_the_session_fragment() {
        let (mut app, token, _dir) = app(Site::Embedded);
        app.minimal = true;
        let (status, headers, _) = ask(&app, &get(&format!("/__start?t={token}"), None), b"");
        assert_eq!(status, 302);
        let location = &headers.iter().find(|(name, _)| name == "location").unwrap().1;
        let key = location.strip_prefix("/?shell=local&minimal=1#k=").expect(location);
        assert_eq!(key.len(), 64);
        assert_eq!(ask(&app, &get("/api/session", Some(key)), b"").0, 200);
    }

    /// An agent's request of the control: `POST /control`, with the token `token`, and `body`.
    fn agent(token: &str, body: &serde_json::Value) -> (String, Vec<u8>) {
        let body = body.to_string().into_bytes();
        let head = format!(
            "POST /control HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Control: {token}\nContent-Type: application/json\nContent-Length: {}\n",
            body.len()
        );
        (head, body)
    }

    #[test]
    fn an_agent_asks_the_page_with_the_controls_token_and_the_page_answers_with_the_sessions_key() {
        let (mut app, token, _dir) = app(Site::Embedded);
        let cookie = sign_in(&app, &token);
        let json = |body: &[u8]| serde_json::from_slice::<serde_json::Value>(body).unwrap();
        // off unless the program was started with --agent-control
        let (head, body) = agent("anything", &json!({ "list": true }));
        let (status, _, answer) = ask(&app, &head, &body);
        assert_eq!(status, 403);
        assert!(json(&answer)["error"].as_str().unwrap().contains("--agent-control"));
        assert_eq!(json(&ask(&app, &get("/api/session", Some(&cookie)), b"").2)["control"], false);
        let (control, control_token) = crate::control::Control::new();
        app.control = Some(control);
        assert_eq!(json(&ask(&app, &get("/api/session", Some(&cookie)), b"").2)["control"], true);
        // the session's key is not the token, nor is a wrong one; and the page's routes are not the agent's
        for wrong in [cookie.as_str(), "0"] {
            let (head, body) = agent(wrong, &json!({ "list": true }));
            assert_eq!(ask(&app, &head, &body).0, 403);
        }
        assert_eq!(
            ask(
                &app,
                &format!("GET /api/control/next?page=p HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Control: {control_token}\n"),
                b""
            )
            .0,
            403
        );
        // with no page to run it, a request is refused at once
        let (head, body) = agent(&control_token, &json!({ "command": "fit" }));
        let (status, _, answer) = ask(&app, &head, &body);
        assert_eq!((status, json(&answer)["reason"].as_str()), (409, Some("no-page")));
        // a page that has asked: the request is given to it, and its answer to the agent
        app.control.as_ref().unwrap().next("p", std::time::Duration::ZERO, None);
        std::thread::scope(|s| {
            let asked = s.spawn(|| ask(&app, &head, &body));
            let (status, _, next) = ask(&app, &get("/api/control/next?page=p", Some(&cookie)), b"");
            assert_eq!(status, 200);
            let next = json(&next);
            assert_eq!(next["request"], json!({ "command": "fit", "args": {} }));
            let (done, done_body) = post(
                "/api/control/done",
                &cookie,
                &json!({ "id": next["id"], "answer": { "ok": true, "result": null } }),
            );
            assert_eq!(ask(&app, &done, &done_body).0, 200);
            // once: the page runs it no longer
            assert_eq!(ask(&app, &done, &done_body).0, 409);
            let (status, _, answer) = asked.join().unwrap();
            assert_eq!((status, json(&answer)), (200, json!({ "ok": true, "result": null })));
        });
        // what is asked is one thing
        let (head, body) = agent(&control_token, &json!({ "command": "fit", "list": true }));
        assert_eq!(ask(&app, &head, &body).0, 400);
    }

    #[test]
    fn nothing_of_the_users_is_served_without_the_session_and_a_foreign_host_is_refused() {
        let (app, token, dir) = app(Site::Embedded);
        let file = furl(&dir.join("top.sp"));
        for path in [file.as_str(), "/api/session", "/api/ls?dir=/", "/api/settings", "/rnl-solver", "/api/changes"] {
            assert_eq!(ask(&app, &get(path, None), b"").0, 403, "{path}");
            assert_eq!(ask(&app, &get(path, Some("wrong")), b"").0, 403, "{path} with a wrong key");
        }
        let cookie = sign_in(&app, &token);
        assert_eq!(ask(&app, &get(&file, Some(&cookie)), b"").0, 200);
        assert_eq!(ask(&app, &get("/api/session", Some(&cookie)), b"").0, 200);
        let foreign = format!("GET /api/session HTTP/1.1\nHost: example.com\nX-RNL-Key: {cookie}\n");
        assert_eq!(ask(&app, &foreign, b"").0, 403);
        // the token worked once, and the answer says the way back to the page: its own address
        let (status, _, body) = ask(&app, &get(&format!("/__start?t={token}"), None), b"");
        assert_eq!(status, 403);
        assert!(String::from_utf8_lossy(&body).contains("/?shell=local"));
    }

    #[test]
    fn a_file_is_served_only_below_the_folders_allowed_and_a_change_needs_the_page() {
        let (app, token, dir) = app(Site::Embedded);
        let (_outside, other) = crate::test_dir("outside");
        let outside = other.join("outside.txt");
        std::fs::write(&outside, "x").unwrap();
        let cookie = sign_in(&app, &token);
        let inside = furl(&dir.join("top.sp"));
        let (status, headers, body) = ask(&app, &get(&inside, Some(&cookie)), b"");
        assert_eq!((status, body.as_slice()), (200, b"R1 a b 1k\n.end\n".as_slice()));
        assert!(headers.iter().any(|(n, _)| n == "x-rnl-path"));
        assert_eq!(ask(&app, &get(&furl(&outside), Some(&cookie)), b"").0, 403);
        assert_eq!(ask(&app, &get(&furl(&dir.join("../x")), Some(&cookie)), b"").0, 403);
        // a post without the header of the page is refused, though the cookie is right
        let body = json!({ "path": files::page_path(&outside) }).to_string();
        let raw = format!(
            "POST /api/open HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Key: {cookie}\nContent-Type: application/json\nContent-Length: {}\n",
            body.len()
        );
        assert_eq!(ask(&app, &raw, body.as_bytes()).0, 403);
    }

    #[test]
    fn a_manifest_reports_directory_grants_separately_from_individual_files() {
        let (mut app, token, dir) = app(Site::Embedded);
        app.roots = Roots::default();
        let key = sign_in(&app, &token);
        let path = dir.join("design.rnl.json");
        let open = |file| {
            let manifest = json!({"format": 3, "entries": ["top.sp"], "files": {"top.sp": file}});
            std::fs::write(&path, manifest.to_string()).unwrap();
            let (head, body) = post("/api/library", &key, &json!({"path": files::page_path(&path)}));
            let (status, _, body) = ask(&app, &head, &body);
            assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
            let response: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert!(response["library"].is_object());
            response
        };
        assert_eq!(open(json!({}))["allowed"], json!([]));
        app.roots.check(&dir.join("top.sp"), true).unwrap();
        let parent = files::page_path(&dir);
        let names = get(&format!("/api/comment-names?dir={}", encode_path(&parent)), Some(&key));
        assert_eq!(ask(&app, &names, b"").0, 403);
        let (head, body) = post("/api/watch-folders", &key, &json!({"folder": parent}));
        assert_eq!(ask(&app, &head, &body).0, 403);

        let models = dir.join("models");
        std::fs::create_dir(&models).unwrap();
        assert_eq!(open(json!({"baseDir": "models"}))["allowed"], json!([files::page_path(&models)]));
    }

    #[test]
    fn open_and_allow_report_the_updated_directory_list() {
        let (mut app, token, dir) = app(Site::Embedded);
        app.roots = Roots::default();
        let key = sign_in(&app, &token);
        let send = |route, data| {
            let (head, body) = post(route, &key, &data);
            let (status, _, body) = ask(&app, &head, &body);
            assert_eq!(status, 200);
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        };
        let parent = files::page_path(dir.parent().unwrap());
        let opened = send("/api/open", json!({"path": files::page_path(&dir.join("top.sp"))}));
        assert_eq!(opened["allowed"], json!([parent]));
        let (_guard, extra) = crate::test_dir("allow");
        let other = files::page_path(&extra);
        let allowed = send("/api/allow", json!({"dir": other}));
        assert_eq!(allowed["allowed"], json!([parent, other]));
    }

    #[test]
    fn only_an_allowed_folder_can_be_watched_for_comment_files() {
        let (app, token, dir) = app(Site::Embedded);
        let cookie = sign_in(&app, &token);
        let watch = |page: &str, folder: Option<&Path>| {
            let (head, body) =
                post("/api/watch-folders", &cookie, &json!({ "page": page, "folder": folder.map(files::page_path) }));
            ask(&app, &head, &body).0
        };
        let changes = |page, since| {
            let (status, _, body) =
                ask(&app, &get(&format!("/api/changes?page={page}&since={since}"), Some(&cookie)), b"");
            assert_eq!(status, 200);
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        };
        assert_eq!(watch("left", dir.ancestors().nth(2)), 403);
        assert_eq!(watch("left", Some(&dir.join("top.sp"))), 400);
        assert_eq!(watch("left", Some(&dir)), 200);
        assert_eq!(watch("right", dir.parent()), 200);
        std::fs::write(dir.join("top.sp.comment.rnl"), "* comments\n.include top.sp\n").unwrap();
        app.watcher.poll();
        let current = changes("left", 0);
        assert_eq!(current["commentFilesChanged"], true);
        assert_eq!(current["changed"], json!([]));
        assert_eq!(changes("right", 0)["commentFilesChanged"], false);
        assert_eq!(changes("left", current["version"].as_u64().unwrap())["commentFilesChanged"], false);
        assert_eq!(watch("left", None), 200);
        assert_eq!(changes("left", 0)["watchingCommentFolder"], false);
        assert_eq!(changes("right", 0)["watchingCommentFolder"], true);
    }

    #[test]
    fn comment_files_are_listed_and_confirmed_only_in_the_folders_allowed() {
        let (app, token, dir) = app(Site::Embedded);
        let cookie = sign_in(&app, &token);
        let mine = dir.join("top.sp.comment.rnl");
        std::fs::write(&mine, "* comments\n.include top.sp\n").unwrap();
        std::fs::write(dir.join("top.sp.x.comment.rnl"), "* comments\n.include other.sp\n").unwrap();
        std::fs::write(dir.join(".top.sp.comment.rnl"), "* hidden\n").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let names = |dir: &Path| {
            let (status, _, body) = ask(
                &app,
                &get(&format!("/api/comment-names?dir={}", encode_path(&files::page_path(dir))), Some(&cookie)),
                b"",
            );
            (status, serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default())
        };
        let (status, listed) = names(&dir);
        assert_eq!(status, 200);
        assert_eq!(listed["names"], json!(["top.sp.comment.rnl", "top.sp.x.comment.rnl"]));
        assert_eq!(listed["caseless"], json!(comment_files::CASELESS));
        let confirm = |candidate: &Path, source: &Path| {
            let (head, body) = post(
                "/api/comment-file",
                &cookie,
                &json!({ "candidate": files::page_path(candidate), "source": files::page_path(source), "format": "spice" }),
            );
            let (status, _, body) = ask(&app, &head, &body);
            (status, serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default()["confirmed"].clone())
        };
        assert_eq!(confirm(&mine, &dir.join("top.sp")), (200, json!(true)));
        assert_eq!(confirm(&dir.join("top.sp.x.comment.rnl"), &dir.join("top.sp")), (200, json!(false)));
        // a folder the program was not told to allow is neither listed nor read, though a comment file is there
        let (_comments, outside) = crate::test_dir("comments");
        std::fs::write(outside.join("a.sp"), "R1 a b 1k\n").unwrap();
        std::fs::write(outside.join("a.sp.comment.rnl"), "* comments\n.include a.sp\n").unwrap();
        assert_eq!(names(&outside).0, 403);
        assert_eq!(confirm(&outside.join("a.sp.comment.rnl"), &outside.join("a.sp")).0, 403);
        assert_eq!(confirm(&mine, &outside.join("a.sp")).0, 403);
        // a new comment file is made in a folder allowed only, never over a file there, and only a comment file
        let create = |path: &Path, text: &str| {
            let (head, body) = post("/api/create", &cookie, &json!({ "path": files::page_path(path), "text": text }));
            ask(&app, &head, &body).0
        };
        let made = dir.join("other.sp.comment.rnl");
        assert_eq!(create(&made, "* comments for other.sp\n"), 200);
        assert_eq!(std::fs::read_to_string(&made).unwrap(), "* comments for other.sp\n");
        assert_eq!(create(&made, "again"), 409);
        assert_eq!(std::fs::read_to_string(&made).unwrap(), "* comments for other.sp\n");
        assert_eq!(create(&dir.join("new.sp"), "x"), 400);
        assert_eq!(create(&outside.join("b.sp.comment.rnl"), "x"), 403);
        assert!(!outside.join("b.sp.comment.rnl").exists());
    }

    #[test]
    fn open_allows_the_folder_of_the_file_and_save_writes_it_with_the_desktops_checks() {
        let (app, token, dir) = app(Site::Embedded);
        let cookie = sign_in(&app, &token);
        let other = dir.join("lib");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("m.inc"), "* m\n").unwrap();
        let (head, body) = post("/api/open", &cookie, &json!({ "path": files::page_path(&other.join("m.inc")) }));
        let (status, _, answer) = ask(&app, &head, &body);
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&answer));
        // a save with a file that is not what was read asks; with overwrite it writes
        let top = dir.join("top.sp");
        let save = |overwrite: bool| {
            json!({ "entry": files::page_path(&top), "overwrite": overwrite,
                "files": [{ "path": "top.sp", "name": "top.sp", "text": "R1 a b 2k\n.end\n", "read": "R1 a b 9k\n.end\n" }] })
        };
        let (head, body) = post("/api/save", &cookie, &save(false));
        let (status, _, answer) = ask(&app, &head, &body);
        let said: serde_json::Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!((status, said["changed"].clone()), (200, json!(["top.sp"])));
        assert_eq!(std::fs::read_to_string(&top).unwrap(), "R1 a b 1k\n.end\n");
        let (head, body) = post("/api/save", &cookie, &save(true));
        let (status, _, answer) = ask(&app, &head, &body);
        let said: serde_json::Value = serde_json::from_slice(&answer).unwrap();
        assert_eq!((status, said["written"].clone()), (200, json!(["top.sp"])));
        assert_eq!(std::fs::read_to_string(&top).unwrap(), "R1 a b 2k\n.end\n");
        // the program's own write is not a change of the file under the page
        app.watcher.poll();
        assert_eq!(app.watcher.since(0, "").1, Vec::<PathBuf>::new());
    }

    #[test]
    fn the_page_is_served_with_its_types_and_the_way_in_is_the_local_shell() {
        let (_site, dir) = crate::test_dir("site");
        std::fs::create_dir_all(dir.join("core")).unwrap();
        std::fs::write(dir.join("index.html"), "<html></html>").unwrap();
        std::fs::write(dir.join("core/a.wasm"), [0, 97, 115, 109]).unwrap();
        let (app, _token, _dir) = app(Site::Directory(dir));
        let (status, headers, _) = ask(&app, &get("/core/a.wasm", None), b"");
        assert_eq!(status, 200);
        assert!(headers.iter().any(|(n, v)| n == "content-type" && v == "application/wasm"));
        // the page of the web viewer, with no shell named, is the local one
        let (status, headers, _) = ask(&app, &get("/", None), b"");
        assert_eq!(status, 302);
        assert!(headers.iter().any(|(n, v)| n == "location" && v == "/?shell=local"));
        assert_eq!(ask(&app, &get("/?shell=local", None), b"").0, 200);
        // the page takes nothing else in its address: what another site may put there does not reach it
        for query in [
            "shell=local&url=https://evil.example/x.sp",
            "shell=local&manifest=https://evil.example/m.json",
            "embed=1&shell=local",
            "shell=local&api=1&origin=*",
            "url=x",
        ] {
            let (status, headers, _) = ask(&app, &get(&format!("/?{query}"), None), b"");
            assert_eq!(status, 302, "{query}");
            assert!(headers.iter().any(|(n, v)| n == "location" && v == "/?shell=local"), "{query}");
        }
        // (New Window opens the page with the token of its handoff)
        assert_eq!(ask(&app, &get("/?shell=local&viewer-session=0a1b-2c3d", None), b"").0, 200);
        assert_eq!(ask(&app, &get("/index.html?shell=local&url=https://evil.example/x.sp", None), b"").0, 302);
        // and no page of another site frames it
        let (_, headers, _) = ask(&app, &get("/?shell=local", None), b"");
        assert!(headers.iter().any(|(n, v)| n == "content-security-policy" && v.contains("frame-ancestors 'none'")));
        assert!(headers.iter().any(|(n, v)| n == "x-frame-options" && v == "DENY"));
        assert_eq!(ask(&app, &get("/no-such-file", None), b"").0, 404);
        assert_eq!(ask(&app, &get("/../etc/passwd", None), b"").0, 404);
    }

    #[test]
    fn a_request_that_is_not_plain_http_is_rejected_whole() {
        let (app, _t, _d) = app(Site::Embedded);
        // two Hosts, a chunked body, a folded header, a method that is not taken
        assert_eq!(ask(&app, "GET / HTTP/1.1\nHost: 127.0.0.1:1\nHost: 127.0.0.1:1\n", b"").0, 400);
        assert_eq!(ask(&app, "POST /api/open HTTP/1.1\nHost: 127.0.0.1:1\nTransfer-Encoding: chunked\n", b"").0, 501);
        assert_eq!(ask(&app, "GET / HTTP/1.1\nHost: 127.0.0.1:1\nX-A: b\n c\n", b"").0, 400);
        assert_eq!(ask(&app, "DELETE /api/session HTTP/1.1\nHost: 127.0.0.1:1\n", b"").0, 405);
        assert_eq!(ask(&app, "GET / HTTP/1.1\nHost: 127.0.0.1:1\nContent-Length: 99999999999\n", b"").0, 413);
    }

    #[test]
    fn a_cookie_is_no_key_and_a_wrong_token_does_not_spend_the_right_one() {
        let (app, token, _dir) = app(Site::Embedded);
        // a page of another port of the address has any cookie the browser sends it: that opens nothing
        let key = app.auth.exchange("not-it");
        assert!(key.is_none());
        let with_cookie = "GET /api/session HTTP/1.1\nHost: 127.0.0.1:1\nCookie: rnl_session=anything\n";
        assert_eq!(ask(&app, with_cookie, b"").0, 403);
        // a wrong token is refused, and the user's own address still works
        assert_eq!(ask(&app, &get("/__start?t=wrong", None), b"").0, 403);
        assert_eq!(ask(&app, &get("/__start", None), b"").0, 403);
        let key = sign_in(&app, &token);
        assert_eq!(key.len(), 64);
        assert_eq!(ask(&app, &get("/api/session", Some(&key)), b"").0, 200);
    }

    #[test]
    fn a_body_is_not_read_for_a_request_that_is_not_let_in_and_is_small_where_it_is_small() {
        let (app, token, _dir) = app(Site::Embedded);
        // 400 MB that are never sent: with no key the answer comes from the head, and the body is not waited for
        let big = "POST /api/save HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL: 1\nContent-Type: application/json\nContent-Length: 400000000\n";
        assert_eq!(ask(&app, big, b"").0, 403);
        assert_eq!(ask(&app, "POST /api/open HTTP/1.1\nHost: 127.0.0.1:1\nContent-Length: 5\n", b"").0, 403);
        // a page's own file takes no body at all
        assert_eq!(ask(&app, "GET /index.html HTTP/1.1\nHost: 127.0.0.1:1\nContent-Length: 5\n", b"").0, 413);
        // with the key, a request that is of a path or a setting takes 1 MiB, not the 512 MiB of a save
        let key = sign_in(&app, &token);
        let head = |path: &str, length: usize| {
            format!("POST {path} HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Key: {key}\nX-RNL: 1\nContent-Type: application/json\nContent-Length: {length}\n")
        };
        assert_eq!(ask(&app, &head("/api/open", 2 * 1024 * 1024), b"").0, 413);
        assert_eq!(ask(&app, &head("/api/save", MAX_BODY + 1), b"").0, 413);
        assert_eq!(app.bodies.load(Ordering::SeqCst), 0, "nothing stays reserved");
    }

    #[test]
    fn an_agents_path_is_below_a_folder_allowed_and_allows_nothing() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub/a.inc"), "* a\n").unwrap();
        std::fs::create_dir_all(dir.join(".hidden")).unwrap();
        std::fs::write(dir.join(".hidden/b.inc"), "* b\n").unwrap();
        // (the folder of top.sp and the one above it are allowed; the one above that is not)
        let (_outside, outside) = crate::test_dir("agent-outside");
        std::fs::write(outside.join("c.inc"), "* c\n").unwrap();
        let call = |path: &Path, kind: &str| {
            let (head, body) = post("/api/agent-path", &key, &json!({ "path": files::page_path(path), "kind": kind }));
            let (status, _, body) = ask(&app, &head, &body);
            (status, String::from_utf8_lossy(&body).into_owned())
        };
        let (status, body) = call(&dir.join("sub/a.inc"), "file");
        assert_eq!(status, 200, "{body}");
        assert!(body.contains("a.inc"));
        assert_eq!(call(&dir.join("sub"), "folder").0, 200);
        assert_eq!(call(&dir.join("sub/new.sp"), "write").0, 200);
        // a folder is not a file, a file is not a folder, a kind is one of three
        assert_eq!(call(&dir.join("sub"), "file").0, 403);
        assert_eq!(call(&dir.join("sub/a.inc"), "folder").0, 403);
        assert_eq!(call(&dir.join("sub/a.inc"), "read").0, 400);
        // what is hidden, or outside the folders allowed, or not there, is refused
        assert_eq!(call(&dir.join(".hidden/b.inc"), "file").0, 403);
        assert_eq!(call(&dir.join(".hidden/new.sp"), "write").0, 403);
        assert_eq!(call(&outside.join("c.inc"), "file").0, 403);
        assert_eq!(call(&outside.join("new.sp"), "write").0, 403);
        assert_eq!(call(&outside, "folder").0, 403);
        assert_eq!(call(&dir.join("sub/none.inc"), "file").0, 403);
        // and asking allows nothing: the file outside is still not served
        assert_eq!(ask(&app, &get(&furl(&outside.join("c.inc")), Some(&key)), b"").0, 403);
    }

    #[test]
    fn the_page_cannot_open_or_include_what_is_hidden_or_too_broad_or_list_hidden_names() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        std::fs::create_dir_all(dir.join(".ssh")).unwrap();
        std::fs::write(dir.join(".ssh/id_rsa"), "secret").unwrap();
        std::fs::write(dir.join(".hidden.sp"), "x").unwrap();
        let call = |path: &str, body: serde_json::Value| {
            let (head, body) = post(path, &key, &body);
            ask(&app, &head, &body).0
        };
        assert_eq!(call("/api/open", json!({ "path": files::page_path(&dir.join(".ssh/id_rsa")) })), 403);
        assert_eq!(call("/api/open", json!({ "path": files::page_path(&dir.join(".hidden.sp")) })), 403);
        assert_eq!(call("/api/allow", json!({ "dir": files::page_path(&dir.join(".ssh")) })), 403);
        // the folder is not allowed by that either: the file is not served
        assert_eq!(ask(&app, &get(&furl(&dir.join(".ssh/id_rsa")), Some(&key)), b"").0, 403);
        // the user's home folder, and the root, are too much to give
        let home = files::home().expect("a home folder");
        assert_eq!(call("/api/allow", json!({ "dir": files::page_path(&home) })), 403);
        let root = dir.ancestors().last().unwrap().to_path_buf();
        assert_eq!(call("/api/allow", json!({ "dir": files::page_path(&root) })), 403);
        // a folder of a project is not
        let project = dir.join("project");
        std::fs::create_dir_all(&project).unwrap();
        assert_eq!(call("/api/allow", json!({ "dir": files::page_path(&project) })), 200);
        // the chooser lists names, never hidden ones, whatever it is asked
        std::fs::write(dir.join("shown.sp"), "x").unwrap();
        let (status, _, body) =
            ask(&app, &get(&format!("/api/ls?dir={}&hidden=1", encode_path(&files::page_path(&dir))), Some(&key)), b"");
        assert_eq!(status, 200);
        let listing = String::from_utf8_lossy(&body).into_owned();
        assert!(
            listing.contains("shown.sp") && !listing.contains(".ssh") && !listing.contains(".hidden.sp"),
            "{listing}"
        );
        assert!(
            listing.contains("\"truncated\":false"),
            "a listing says whether it is the whole of the folder: {listing}"
        );
        // the page says each time it asks what changed how many files it has with changes not saved: the program does not stop while it has
        assert_eq!(app.has_unsaved(), 0);
        assert_eq!(ask(&app, &get("/api/changes?since=0&unsaved=3", Some(&key)), b"").0, 200);
        assert_eq!(app.has_unsaved(), 3);
        assert_eq!(ask(&app, &get("/api/changes?since=0&unsaved=0", Some(&key)), b"").0, 200);
        assert_eq!(app.has_unsaved(), 0);
    }

    #[test]
    fn only_a_path_folder_of_the_settings_is_listed_and_nothing_outside_it() {
        let (app, token, _) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let (_path, base) = crate::test_dir("path");
        let (lib, outside) = (base.join("lib"), base.join("outside"));
        for dir in ["lib/0.4", "lib/sub/deeper", "lib/.hid", "outside"] {
            std::fs::create_dir_all(base.join(dir)).unwrap();
        }
        for file in [
            "lib/a.rnl",
            "lib/n.sp",
            "lib/notes.txt",
            "lib/0.4/v.rnl",
            "lib/sub/s.rnl",
            "lib/sub/deeper/d.inc",
            "lib/.hid/h.rnl",
            "lib/.h.rnl",
            "outside/secret.sp",
        ] {
            std::fs::write(base.join(file), "* x\n").unwrap();
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.join("secret.sp"), lib.join("out.sp")).unwrap();
            std::os::unix::fs::symlink(&outside, lib.join("linked")).unwrap();
            std::os::unix::fs::symlink(&outside, lib.join("1.0")).unwrap();
            std::os::unix::fs::symlink(lib.join("a.rnl"), lib.join("same.rnl")).unwrap();
        }
        let page = |p: &Path| files::page_path(p);
        let list = |dir: &str, subfolders: bool| {
            let query = format!("dir={}{}", encode_path(dir), if subfolders { "&subfolders=1" } else { "" });
            let (status, _, body) = ask(&app, &get(&format!("/api/path?{query}"), Some(&key)), b"");
            (status, serde_json::from_slice::<serde_json::Value>(&body).unwrap_or_default())
        };
        let set = |name: &str, value: serde_json::Value| {
            let (head, body) = post("/api/settings", &key, &json!({ "key": name, "value": value }));
            assert_eq!(ask(&app, &head, &body).0, 200);
        };
        let names = |listing: &serde_json::Value| -> Vec<String> {
            let prefix = format!("{}/", page(&lib));
            let files = listing["files"].as_array().unwrap();
            files
                .iter()
                .map(|f| f.as_str().unwrap().strip_prefix(&prefix).expect("below the PATH folder").to_string())
                .collect()
        };
        // without the session, nothing
        assert_eq!(ask(&app, &get(&format!("/api/path?dir={}", encode_path(&page(&lib))), None), b"").0, 403);
        // a folder the settings do not have as PATH is not listed, and its files are not served
        assert_eq!(list(&page(&lib), false).0, 403);
        assert_eq!(ask(&app, &get(&furl(&lib.join("a.rnl")), Some(&key)), b"").0, 403);
        set("search-paths", json!([page(&lib)]));
        let (status, listing) = list(&page(&lib), false);
        assert_eq!(status, 200, "{listing}");
        let mut expected = vec!["0.4/v.rnl", "a.rnl", "n.sp"];
        if cfg!(unix) {
            expected.push("same.rnl"); // a link that stays in the folder is a file of it
        }
        expected.sort();
        assert_eq!(names(&listing), expected);
        assert_eq!(listing["truncated"], json!(false));
        // now its files are served, and still nothing hidden in it, nor what a link of it leads to outside it
        assert_eq!(ask(&app, &get(&furl(&lib.join("a.rnl")), Some(&key)), b"").0, 200);
        assert_eq!(ask(&app, &get(&furl(&lib.join(".h.rnl")), Some(&key)), b"").0, 403);
        assert_eq!(ask(&app, &get(&furl(&lib.join("out.sp")), Some(&key)), b"").0, 403);
        assert_eq!(ask(&app, &get(&furl(&outside.join("secret.sp")), Some(&key)), b"").0, 403);
        // its sub-folders only when it was added with them, and then not through a link
        assert_eq!(list(&page(&lib), true).0, 403);
        set("search-paths-subfolders", json!([page(&lib)]));
        let (status, listing) = list(&page(&lib), true);
        assert_eq!(status, 200, "{listing}");
        let mut expected = vec!["0.4/v.rnl", "a.rnl", "n.sp", "sub/deeper/d.inc", "sub/s.rnl"];
        if cfg!(unix) {
            expected.push("same.rnl");
        }
        expected.sort();
        assert_eq!(names(&listing), expected);
        // no other folder by way of one that is: above it, beside it, or the same written otherwise
        assert_eq!(list(&page(&outside), false).0, 403);
        assert_eq!(list(&page(&base), false).0, 403);
        assert_eq!(list(&format!("{}/../outside", page(&lib)), false).0, 403);
        assert_eq!(list(&format!("{}/", page(&lib)), false).0, 403);
        assert_eq!(list(&page(&lib.join("sub")), false).0, 403);
        // and a PATH folder of the settings that is too broad to give, or hidden, is refused as Include Folder's is
        let home = files::home().expect("a home folder");
        let root = base.ancestors().last().unwrap().to_path_buf();
        set("search-paths", json!([page(&home), page(&root), page(&lib.join(".hid"))]));
        assert_eq!(list(&page(&home), false).0, 403);
        assert_eq!(list(&page(&root), false).0, 403);
        assert_eq!(list(&page(&lib.join(".hid")), false).0, 403);
    }

    #[test]
    fn save_as_asks_before_replacing_a_file_and_never_writes_through_a_link() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let call = |overwrite: bool, to: &Path| {
            let (head, body) = post(
                "/api/save-as",
                &key,
                &json!({ "source": files::page_path(&dir.join("top.sp")), "to": files::page_path(to), "text": "R1 a b 7k\n", "encoding": "utf8", "overwrite": overwrite }),
            );
            let (status, _, answer) = ask(&app, &head, &body);
            (status, serde_json::from_slice::<serde_json::Value>(&answer).unwrap())
        };
        let new = dir.join("copy.sp");
        let (status, said) = call(false, &new);
        assert_eq!((status, said["path"].is_string()), (200, true));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "R1 a b 7k\n");
        // the name is taken: nothing is written until the user says
        std::fs::write(&new, "mine\n").unwrap();
        let (status, said) = call(false, &new);
        assert_eq!((status, said["exists"].is_string()), (200, true));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "mine\n");
        let (status, said) = call(true, &new);
        assert_eq!((status, said["path"].is_string()), (200, true));
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "R1 a b 7k\n");
        // a link at the name is not followed to what it points to, with or without the user's word
        #[cfg(unix)]
        {
            let target = dir.join("target.sp");
            std::fs::write(&target, "precious\n").unwrap();
            std::os::unix::fs::symlink(&target, dir.join("link.sp")).unwrap();
            for overwrite in [false, true] {
                let (status, _) = call(overwrite, &dir.join("link.sp"));
                assert_eq!(status, 500);
                assert_eq!(std::fs::read_to_string(&target).unwrap(), "precious\n");
            }
        }
    }

    /// A POST of raw bytes, as the page sends an archive, an image or a project's file.
    fn post_bytes(path: &str, cookie: &str, body: &[u8]) -> String {
        format!(
            "POST {path} HTTP/1.1\nHost: 127.0.0.1:1\nX-RNL-Key: {cookie}\nX-RNL: 1\nContent-Type: application/octet-stream\nContent-Length: {}\n",
            body.len()
        )
    }

    #[test]
    fn bytes_the_page_made_are_written_as_the_file_the_user_chose_and_not_over_one_there_unless_told() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let write = |to: &Path, overwrite: bool, bytes: &[u8]| {
            let query =
                format!("to={}{}", encode_path(&files::page_path(to)), if overwrite { "&overwrite=1" } else { "" });
            let (status, _, answer) = ask(&app, &post_bytes(&format!("/api/write?{query}"), &key, bytes), bytes);
            (status, serde_json::from_slice::<serde_json::Value>(&answer).unwrap_or_default())
        };
        let zip = dir.join("project.zip");
        assert_eq!(write(&zip, false, b"PK first").1["path"].as_str(), Some(files::page_path(&zip).as_str()));
        assert_eq!(std::fs::read(&zip).unwrap(), b"PK first");
        let (status, said) = write(&zip, false, b"PK second");
        assert_eq!((status, said["exists"].is_string()), (200, true));
        assert_eq!(std::fs::read(&zip).unwrap(), b"PK first");
        assert_eq!(write(&zip, true, b"PK second").0, 200);
        assert_eq!(std::fs::read(&zip).unwrap(), b"PK second");
        // a folder the program was not told of is not written to
        let (_outside, other) = crate::test_dir("elsewhere");
        let elsewhere = other.join("outside.png");
        assert_eq!(write(&elsewhere, true, b"png").0, 500);
        assert!(!elsewhere.exists());
    }

    #[test]
    fn a_project_is_opened_into_the_folder_the_user_chose_and_its_files_are_written_there_alone() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let root = dir.join("opened");
        std::fs::create_dir_all(root.join("lib")).unwrap();
        std::fs::write(root.join("lib/a.inc"), "* a\n").unwrap();
        // no folder chosen yet: nothing is written
        let file = |relative: &str, bytes: &[u8]| {
            let path = format!("/api/project-file?path={}", encode_path(relative));
            ask(&app, &post_bytes(&path, &key, bytes), bytes).0
        };
        assert_eq!(file("top.sp", b"* top\n"), 400);
        let (head, body) = post("/api/project-folder", &key, &json!({ "dir": files::page_path(&root) }));
        assert_eq!(ask(&app, &head, &body).0, 200);
        let (head, body) =
            post("/api/project-existing", &key, &json!({ "paths": ["lib/a.inc", "top.sp", "../out.sp"] }));
        let (status, _, answer) = ask(&app, &head, &body);
        assert_eq!(status, 200);
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&answer).unwrap()["existing"],
            json!(["lib/a.inc", "../out.sp"])
        );
        assert_eq!(file("cells/top.sp", b"* top\n"), 200);
        assert_eq!(std::fs::read_to_string(root.join("cells/top.sp")).unwrap(), "* top\n");
        assert_eq!(file("../out.sp", b"x"), 500);
        assert!(!dir.join("out.sp").exists());
    }

    #[test]
    fn a_text_is_given_in_the_encoding_of_its_file_as_save_writes_it() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let marked = dir.join("marked.sp");
        std::fs::write(&marked, b"\xEF\xBB\xBFR1 a b 1k\n").unwrap();
        let (head, body) =
            post("/api/encode-like", &key, &json!({ "path": files::page_path(&marked), "text": "R1 a b 2k\n" }));
        let (status, _, bytes) = ask(&app, &head, &body);
        assert_eq!(status, 200);
        assert_eq!(bytes, b"\xEF\xBB\xBFR1 a b 2k\n");
        // a file the page may not read is not looked at
        let (_outside, other) = crate::test_dir("encode");
        let elsewhere = other.join("outside.sp");
        std::fs::write(&elsewhere, "x").unwrap();
        let (head, body) =
            post("/api/encode-like", &key, &json!({ "path": files::page_path(&elsewhere), "text": "y" }));
        assert_eq!(ask(&app, &head, &body).0, 403);
    }

    #[test]
    fn the_public_packages_bundled_beside_the_program_are_listed_and_read_and_never_written() {
        let (mut app, token, _dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let listed = |app: &App| {
            let (status, _, body) = ask(app, &get("/api/public-packages", Some(&key)), b"");
            assert_eq!(status, 200);
            serde_json::from_slice::<serde_json::Value>(&body).unwrap()
        };
        // the program alone bundles none
        assert_eq!(listed(&app)["bundled"], json!(false));
        // (beside no folder the page was given: what makes it readable is that it is the program's)
        let (_bundled, parent) = crate::test_dir("bundled");
        let root = parent.join("public-packages");
        let package = root.join("eda-style/0.1/eda-style.rnl");
        std::fs::create_dir_all(package.parent().unwrap()).unwrap();
        std::fs::write(&package, "* @RNL(type=\"package\")\n").unwrap();
        std::fs::write(
            root.join("public-packages.json"),
            r#"{"packages":[{"name":"eda-style","version":"0.1","kind":"extension"}]}"#,
        )
        .unwrap();
        app.bundled = files::canonical(&root);
        let info = listed(&app);
        assert_eq!(info["bundled"], json!(true));
        let path = files::page_path(&files::canonical(&package).unwrap());
        assert_eq!(info["packages"][0]["path"].as_str(), Some(path.as_str()));
        assert_eq!(info["dirs"].as_array().map(Vec::len), Some(1));
        // read as a file of an allowed folder is, though it is in none
        let (status, _, body) = ask(&app, &get(&furl(&package), Some(&key)), b"");
        assert_eq!((status, body), (200, b"* @RNL(type=\"package\")\n".to_vec()));
        // and never written
        let query = format!("/api/write?to={}&overwrite=1", encode_path(&files::page_path(&package)));
        assert_eq!(ask(&app, &post_bytes(&query, &key, b"x"), b"x").0, 500);
        assert_eq!(std::fs::read_to_string(&package).unwrap(), "* @RNL(type=\"package\")\n");
    }

    #[test]
    fn a_virtual_solve_saves_unmodified_includes_from_the_request_not_the_host() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let entry = files::page_path(&dir.join("remote.sp"));
        let dep = dir.join("parts/model.inc");
        let include = files::page_path(&dep);
        std::fs::create_dir(dir.join("parts")).unwrap();
        std::fs::write(&dep, "unrelated host file").unwrap();
        let body = json!({
            "entry": entry, "files": {
                (entry.clone()): "* board\n.include parts/model.inc\nR1 a b 1k\nR2 b 0 2k\n.end\n",
                (include.clone()): "* snapshot\r\n"
            }
        });
        let (head, data) = post("/rnl-solver/solve", &key, &body);
        let (status, _, response) = ask(&app, &head, &data);
        let preview: serde_json::Value = serde_json::from_slice(&response).unwrap();
        assert_eq!(status, 200, "{preview}");
        assert!(preview["files"].get(&include).is_none());
        let out = dir.join("output");
        std::fs::create_dir(&out).unwrap();
        let save = |overwrite| {
            let (head, data) = post(
                "/api/save-solved",
                &key,
                &json!({
                    "solve_id": preview["solve_id"], "to":files::page_path(&out), "overwrite":overwrite
                }),
            );
            let (status, _, response) = ask(&app, &head, &data);
            let value: serde_json::Value = serde_json::from_slice(&response).unwrap();
            assert_eq!(status, 200, "{value}");
            value
        };
        let saved = save(false);
        assert_eq!(saved["written"], 1);
        assert_eq!(saved["copied"], 1);
        assert_eq!(std::fs::read_to_string(out.join("parts/model.inc")).unwrap(), "* snapshot\r\n");
        assert_eq!(std::fs::read_to_string(&dep).unwrap(), "unrelated host file");
        std::fs::remove_file(&dep).unwrap();
        assert!(save(false)["exists"].is_string());
        assert_eq!(save(true)["copied"], 1);
        assert_eq!(std::fs::read_to_string(out.join("parts/model.inc")).unwrap(), "* snapshot\r\n");
    }

    #[test]
    fn a_local_copy_keeps_the_served_encoding_after_the_source_is_removed() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let top = dir.join("top.sp");
        std::fs::write(&top, b"\xef\xbb\xbf* board\nR1 a 0 1k\n.end\n").unwrap();
        assert_eq!(ask(&app, &get(&furl(&top), Some(&key)), b"").0, 200);
        let path = files::page_path(&top);
        let body = json!({"entry":path, "files":{(path.clone()):"* board\nR1 a 0 1k\n.end\n"}});
        let (head, data) = post("/rnl-solver/solve", &key, &body);
        let preview: serde_json::Value = serde_json::from_slice(&ask(&app, &head, &data).2).unwrap();
        std::fs::remove_file(&top).unwrap();
        let out = dir.join("copy.sp");
        let (head, data) = post(
            "/api/save-solved",
            &key,
            &json!({
                "solve_id":preview["solve_id"],"to":files::page_path(&out)
            }),
        );
        assert_eq!(ask(&app, &head, &data).0, 200);
        assert!(std::fs::read(out).unwrap().starts_with(b"\xef\xbb\xbf"));
    }

    #[test]
    fn save_solved_copy_uses_the_requested_preview_and_refuses_expired_results() {
        let (app, token, dir) = app(Site::Embedded);
        let key = sign_in(&app, &token);
        let call = |to: &Path, overwrite: bool| {
            let (head, body) = post(
                "/api/save-solved",
                &key,
                &json!({ "solve_id": "first", "to": files::page_path(to), "overwrite": overwrite }),
            );
            let (status, _, answer) = ask(&app, &head, &body);
            (status, serde_json::from_slice::<serde_json::Value>(&answer).unwrap())
        };
        let copy = dir.join("top-solved.sp");
        // no solve yet: nothing to save
        assert_eq!(call(&copy, false).0, 400);
        let entry = files::page_path(&dir.join("top.sp"));
        app.last_solve.keep(
            "first".into(),
            rnl_solve::preview::Copy {
                entry: entry.clone(),
                files: vec![rnl_solve::solve::SolvedFile {
                    path: entry.clone(),
                    text: "R1 a b 1k\n* solved\n.end\n".into(),
                }],
                read: vec![entry],
            },
        );
        // A later solve in another window must never be saved in place of the first.
        app.last_solve
            .keep("second".into(), rnl_solve::preview::Copy { entry: "/other.sp".into(), files: vec![], read: vec![] });
        let (status, said) = call(&copy, false);
        assert_eq!(status, 200);
        assert_eq!((said["written"].as_u64(), said["copied"].as_u64()), (Some(1), Some(0)));
        assert_eq!(said["to"].as_str(), Some(files::page_path(&copy).as_str()));
        assert!(std::fs::read_to_string(&copy).unwrap().contains("* solved"));
        // the name is taken: the user is asked; and never over the file solved
        assert_eq!(call(&copy, false).1["exists"].as_str(), Some(files::page_path(&copy).as_str()));
        assert_eq!(call(&dir.join("top.sp"), true).0, 500);
        for i in 0..8 {
            app.last_solve.keep(
                i.to_string(),
                rnl_solve::preview::Copy { entry: "/other.sp".into(), files: vec![], read: vec![] },
            );
        }
        assert_eq!(call(&copy, true).0, 400);
        assert_eq!(std::fs::read_to_string(dir.join("top.sp")).unwrap(), "R1 a b 1k\n.end\n");
    }
}
