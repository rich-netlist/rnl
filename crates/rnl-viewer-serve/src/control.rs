//! Agent control, `--agent-control`: an agent that has only a shell runs the page's commands through the program, by the
//! commands of the page's agent API (apps/viewer-ui/agent-api.js), with a token of its own that the program prints on its
//! standard output or saves in a private session file. Off unless asked for.
//!
//! - The agent asks `POST /control` (`X-RNL-Control: <token>` or `Authorization: Bearer <token>`) with `{ "command", "args" }`, `{ "state": true }` or
//!   `{ "list": true }`. The request waits in a queue for the page, and the agent for its answer, up to `WAIT`: the page's
//!   answer as it gave it, or 202 with the request's id, to ask for again at `GET /control/result?id=`.
//! - An authenticated GET or HEAD to `/control/health` checks readiness without queuing work.
//! - The page asks for the next request, `GET /api/control/next` (with the session's key), and waits up to `POLL` for one;
//!   it runs it, and gives its answer at `POST /api/control/done`. A page asks again as soon as it is answered, which a
//!   browser does at once for a tab it does not show, whose timers it slows to one a minute.
//! - One page owns the queue. If another tab takes over, the agent must read its state before running a command there.
//!   One request runs at a time, in order. At most `QUEUE` wait or run, and at most `PER_SECOND` are taken a second;
//!   an answer is kept `KEPT` after it came. With no page to run it, a request is refused at once.
//!
//! The token lets the agent ask the page's commands, and their answers, and nothing else: it reads and writes no file, and a
//! command the page runs for it keeps the page's own rules (the folders allowed: a path is the program's to check).

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::http::{self, Rejected, Request, Response};

pub(crate) const MAX_BODY: usize = 1024 * 1024;

/// How long an agent's request waits for its answer before the agent is told to ask for it again.
pub const WAIT: Duration = Duration::from_secs(60);

/// How long the page's request for the next one waits, with none.
pub const POLL: Duration = Duration::from_secs(25);

/// How many requests may wait or run at once.
pub const QUEUE: usize = 16;

/// How many requests are taken in a second.
pub const PER_SECOND: usize = 10;

/// How long an answer is kept for the agent to ask for, after it came.
pub const KEPT: Duration = Duration::from_secs(60);

/// A page that has not asked for a request for this long, and runs none, is gone: an agent's request is refused, not queued.
/// (a page asks again as soon as it is answered: at least every `POLL`)
const NO_PAGE_AFTER: Duration = Duration::from_secs(35);

/// A running browser page sends a heartbeat. Give background tabs time for their throttled timers.
const PAGE_GONE: u64 = 180;

/// The control of one run of the program: its token, and the requests.
pub struct Control {
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    token: String,
    next_id: u64,
    /// The requests not yet given to the page, in the order they came.
    waiting: VecDeque<(u64, Value)>,
    /// The request the page runs.
    running: Option<Running>,
    /// The answers, with when they came.
    answers: HashMap<u64, (Instant, Value)>,
    /// When the requests of the last second came.
    taken: VecDeque<Instant>,
    browser: Option<BrowserPage>,
    window_ready: bool,
}

struct BrowserPage {
    id: String,
    seen: Instant,
    poll: u64,
    active: bool,
    needs_state: bool,
}

struct Running {
    id: u64,
    browser_state: bool,
}

/// What an agent is told of its request.
#[derive(Debug, PartialEq)]
pub enum Answer {
    /// The page's answer.
    Done(Value),
    /// Not yet: the request's id, to ask for again.
    Pending(u64),
}

/// Why an agent's request is not taken.
#[derive(Debug, PartialEq)]
pub enum Refused {
    /// No page is open to run it.
    NoPage,
    /// Another browser tab took over and the agent has yet to read its state.
    PageChanged,
    /// `QUEUE` requests wait already.
    Full,
    /// `PER_SECOND` came in the last second.
    TooFast,
}

impl Refused {
    /// The status to answer with, the reason as a word, and why, in words.
    pub fn said(&self) -> (u16, &'static str, &'static str) {
        match self {
            Refused::NoPage => (409, "no-page", "no viewer page is ready to run the command"),
            Refused::PageChanged => (409, "no-page", "the viewer tab changed: ask for state before running a command"),
            Refused::Full => (429, "full", "16 requests wait already: ask again when one is answered"),
            Refused::TooFast => (429, "too-fast", "10 requests came in the last second: ask again in a moment"),
        }
    }
}

/// A failed answer, as the page's agent API gives one.
fn failure(reason: &str, message: &str) -> Value {
    json!({ "ok": false, "reason": reason, "message": message })
}

impl Control {
    /// A control with a new token, and the token, for the program to print.
    pub fn new() -> (Control, String) {
        let token = crate::security::random_hex();
        let state = State { token: token.clone(), ..State::default() };
        (Control { state: Mutex::new(state), changed: Condvar::new() }, token)
    }

    /// Whether `given` is the token.
    pub fn token_ok(&self, given: &str) -> bool {
        crate::security::same(given, &self.lock().token)
    }

    /// Replace the credential and discard cached results under the same lock.
    pub fn rotate_token(&self) -> String {
        let token = crate::security::random_hex();
        let mut state = self.lock();
        state.token.clone_from(&token);
        state.answers.clear();
        self.changed.notify_all();
        token
    }

    /// Whether a window or a live browser page can receive commands.
    pub fn is_ready(&self, quiet: Option<u64>) -> bool {
        self.ready_locked(self.lock(), quiet)
    }

    fn authorized(&self, request: &Request) -> Result<MutexGuard<'_, State>, Response> {
        let given = credential(request)?;
        let state = self.lock();
        if !crate::security::same(given, &state.token) {
            return Err(denied());
        }
        Ok(state)
    }

    fn ready_locked(&self, mut state: MutexGuard<'_, State>, quiet: Option<u64>) -> bool {
        self.tidy(&mut state, Instant::now(), quiet);
        state.window_ready || state.browser.as_ref().is_some_and(|page| page.active)
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// An agent's request (`request`, as the page takes it): queued for the page, and its answer waited for up to `wait`.
    /// `quiet` is the seconds since the page last said it was open (`App::quiet_for`).
    #[cfg(test)]
    fn ask(&self, request: Value, wait: Duration, quiet: Option<u64>) -> Result<Answer, Refused> {
        self.ask_notifying(self.lock(), request, wait, quiet, || {})
    }

    fn ask_notifying(
        &self,
        mut state: MutexGuard<'_, State>,
        request: Value,
        wait: Duration,
        quiet: Option<u64>,
        notify: impl FnOnce(),
    ) -> Result<Answer, Refused> {
        let now = Instant::now();
        self.tidy(&mut state, now, quiet);
        let browser = state.browser.as_ref().filter(|page| page.active);
        if !state.window_ready && browser.is_none() {
            return Err(Refused::NoPage);
        }
        if browser.is_some_and(|page| page.needs_state) && request.get("command").is_some() {
            return Err(Refused::PageChanged);
        }
        while state.taken.front().is_some_and(|t| now.duration_since(*t) >= Duration::from_secs(1)) {
            state.taken.pop_front();
        }
        if state.taken.len() >= PER_SECOND {
            return Err(Refused::TooFast);
        }
        if state.waiting.len() + usize::from(state.running.is_some()) >= QUEUE {
            return Err(Refused::Full);
        }
        state.next_id += 1;
        let id = state.next_id;
        state.waiting.push_back((id, request));
        state.taken.push_back(now);
        self.changed.notify_all();
        drop(state);
        notify();
        Ok(self.wait_for(self.lock(), id, wait))
    }

    /// A native page is available after installing its event listener. A navigation or close drops its requests.
    pub fn window_ready(&self, ready: bool) {
        let mut state = self.lock();
        state.window_ready = ready;
        if !ready {
            fail_requests(&mut state, Instant::now(), "the viewer window closed or reloaded");
            self.changed.notify_all();
        }
    }

    /// Take the next command after a native event. Redundant notifications leave the running command alone.
    pub fn window_next(&self) -> Option<(u64, Value)> {
        let mut state = self.lock();
        if !state.window_ready {
            return None;
        }
        take_next(&mut state, false)
    }

    /// The answer of the request `id`, waited for up to `wait`; None for a request the program does not have (never asked,
    /// or its answer was given more than `KEPT` ago).
    pub fn answer(&self, id: u64, wait: Duration, quiet: Option<u64>) -> Option<Answer> {
        self.answer_locked(self.lock(), id, wait, quiet)
    }

    fn answer_locked(
        &self,
        mut state: MutexGuard<'_, State>,
        id: u64,
        wait: Duration,
        quiet: Option<u64>,
    ) -> Option<Answer> {
        self.tidy(&mut state, Instant::now(), quiet);
        let known = state.answers.contains_key(&id)
            || state.running.as_ref().is_some_and(|r| r.id == id)
            || state.waiting.iter().any(|(i, _)| *i == id);
        known.then(|| self.wait_for(state, id, wait))
    }

    fn wait_for(&self, mut state: MutexGuard<'_, State>, id: u64, wait: Duration) -> Answer {
        let deadline = Instant::now() + wait;
        loop {
            if let Some((_, answer)) = state.answers.get(&id) {
                return Answer::Done(answer.clone());
            }
            // A rotation can clear a completed answer before this waiter reacquires the lock.
            if state.running.as_ref().is_none_or(|r| r.id != id) && !state.waiting.iter().any(|(i, _)| *i == id) {
                return Answer::Done(failure("failed", "the result is no longer available"));
            }
            let now = Instant::now();
            if now >= deadline {
                return Answer::Pending(id);
            }
            state =
                self.changed.wait_timeout(state, deadline - now).map(|(s, _)| s).unwrap_or_else(|e| e.into_inner().0);
        }
    }

    /// The first tab to poll owns the queue. Only a fresh poll can take over after the owner times out.
    /// A running page can poll with the `live` prefix to renew its lease without asking for another command.
    pub fn next(&self, page: &str, wait: Duration, quiet: Option<u64>) -> Option<(u64, Value)> {
        let now = Instant::now();
        let deadline = now + wait;
        let mut state = self.lock();
        self.tidy(&mut state, now, quiet);
        if let Some(id) = page.strip_prefix("live") {
            if let Some(owner) = state.browser.as_mut().filter(|owner| owner.active && owner.id == id) {
                owner.seen = now;
            }
            return None;
        }
        if state.browser.as_ref().is_some_and(|owner| owner.active && owner.id != page) {
            let _waited = self.changed.wait_timeout_while(state, wait, |state| {
                state.browser.as_ref().is_some_and(|owner| owner.active && owner.id != page)
            });
            return None;
        }
        // A new poll from the owner while a command runs means the tab reloaded before it could answer.
        if let Some(lost) = state.running.take() {
            state.answers.insert(lost.id, (now, failure("failed", "the page was read again before it answered")));
            self.changed.notify_all();
        }
        let previous = state.browser.take();
        let poll = previous.as_ref().map_or(1, |owner| owner.poll + 1);
        let needs_state = previous.is_some_and(|owner| owner.id != page || owner.needs_state);
        state.browser = Some(BrowserPage { id: page.to_string(), seen: now, poll, active: true, needs_state });
        self.changed.notify_all(); // A pre-reload poll from this tab must stop waiting.
        loop {
            let now = Instant::now();
            let ready = !state.waiting.is_empty() || now >= deadline;
            let owner = state.browser.as_mut().filter(|owner| owner.active && owner.poll == poll)?;
            if ready {
                owner.seen = now;
                return take_next(&mut state, true);
            }
            state =
                self.changed.wait_timeout(state, deadline - now).map(|(s, _)| s).unwrap_or_else(|e| e.into_inner().0);
        }
    }

    /// The page gives the answer of the request `id`, which it ran: false for one it was not given, or no longer runs.
    pub fn done(&self, id: u64, answer: Value) -> bool {
        let mut state = self.lock();
        let Some(running) = state.running.as_ref().filter(|r| r.id == id) else {
            return false;
        };
        let browser_state = running.browser_state;
        let now = Instant::now();
        if let Some(owner) = state.browser.as_mut().filter(|owner| owner.active) {
            owner.seen = now;
            if browser_state && answer.get("ok") == Some(&Value::Bool(true)) {
                owner.needs_state = false;
            }
        }
        state.running = None;
        state.answers.insert(id, (now, answer));
        self.changed.notify_all();
        true
    }

    fn tidy(&self, state: &mut State, now: Instant, quiet: Option<u64>) {
        state.answers.retain(|_, (at, _)| now.duration_since(*at) < KEPT);
        let Some(owner) = state.browser.as_mut().filter(|owner| owner.active) else { return };
        let lease = if state.running.is_some() { Duration::from_secs(PAGE_GONE) } else { NO_PAGE_AFTER };
        if now.duration_since(owner.seen) > lease || quiet.is_some_and(|q| q > PAGE_GONE) {
            owner.active = false;
            fail_requests(state, now, "the page was closed before it answered");
            self.changed.notify_all();
        }
    }
}

fn take_next(state: &mut State, browser: bool) -> Option<(u64, Value)> {
    if state.running.is_some() {
        return None;
    }
    let (id, request) = state.waiting.pop_front()?;
    state.running = Some(Running { id, browser_state: browser && request.get("state") == Some(&Value::Bool(true)) });
    Some((id, request))
}

pub(crate) fn is_route(path: &str) -> bool {
    matches!(path, "/control" | "/control/result" | "/control/health")
}

pub(crate) fn admit(control: Option<&Control>, request: &Request) -> Result<usize, Response> {
    let Some(control) = control else {
        return Err(Response::error(403, "agent control is not on: start the program with --agent-control"));
    };
    drop(control.authorized(request)?);
    Ok(MAX_BODY)
}

fn denied() -> Response {
    Response::error(403, "the control token is not this program's")
}

fn credential(request: &Request) -> Result<&str, Response> {
    let mut credential: Option<&str> = None;
    for (name, value) in &request.headers {
        let given = match name.as_str() {
            "x-rnl-control" => value.as_str(),
            "authorization" => value
                .split_once(' ')
                .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("Bearer"))
                .map(|(_, token)| token)
                .ok_or_else(denied)?,
            _ => continue,
        };
        if credential.is_some_and(|first| !crate::security::same(first, given)) {
            return Err(denied());
        }
        credential = Some(given);
    }
    credential.ok_or_else(denied)
}

/// The HTTP control protocol shared by the browser and the desktop window.
pub(crate) fn respond(control: &Control, request: &Request, quiet: Option<u64>, notify: impl FnOnce()) -> Response {
    // Admission happened before reading the body. Keep the second check and the state
    // operation under one lock so a token rotation cannot slip between them.
    let state = match control.authorized(request) {
        Ok(state) => state,
        Err(response) => return response,
    };
    let answered = |answer| match answer {
        Answer::Done(value) => Response::json(200, &value),
        Answer::Pending(id) => Response::json(202, &json!({ "id": id, "pending": true })),
    };
    match (request.path.as_str(), request.method.as_str()) {
        ("/control", "POST") => {
            if !request.header("content-type").is_some_and(|c| c.to_ascii_lowercase().starts_with("application/json")) {
                return Response::error(415, "the body is JSON");
            }
            let body = match serde_json::from_slice(&request.body) {
                Ok(body) => body,
                Err(e) => return Response::error(400, &format!("the body is not what is asked: {e}")),
            };
            let asked = match self::request(&body) {
                Ok(asked) => asked,
                Err(e) => return Response::error(400, &e),
            };
            match control.ask_notifying(state, asked, WAIT, quiet, notify) {
                Ok(answer) => answered(answer),
                Err(refused) => {
                    let (status, reason, message) = refused.said();
                    Response::json(status, &json!({ "error": message, "reason": reason }))
                }
            }
        }
        ("/control/health", "GET" | "HEAD") => {
            Response::json(200, &json!({ "ok": true, "ready": control.ready_locked(state, quiet) }))
        }
        ("/control/result", "GET" | "HEAD") => {
            let Some(id) = request.param("id").and_then(|i| i.parse().ok()) else {
                return Response::error(400, "id is the number of a request");
            };
            match control.answer_locked(state, id, WAIT, quiet) {
                Some(answer) => answered(answer),
                None => Response::error(
                    404,
                    &format!("no request {id}: it was never asked, or its answer was kept {} s", KEPT.as_secs()),
                ),
            }
        }
        _ => Response::error(405, "POST /control, GET /control/result?id=, or GET /control/health"),
    }
}

/// A loopback listener owned by a native window. Dropping it stops the bridge.
pub struct WindowListener {
    port: u16,
    control: Arc<Control>,
    stopped: Arc<(Mutex<bool>, Condvar)>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl WindowListener {
    /// The port assigned to this bridge on 127.0.0.1.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Fail outstanding work and wait for the listening socket to close.
    pub fn stop(&self) {
        let mut thread = self.thread.lock().unwrap_or_else(|e| e.into_inner());
        let Some(handle) = thread.take() else { return };
        let (stopped, wake) = &*self.stopped;
        *stopped.lock().unwrap_or_else(|e| e.into_inner()) = true;
        wake.notify_all();
        self.control.window_ready(false);
        let _ = handle.join();
    }
}

impl Drop for WindowListener {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Start a listener that runs for the life of the program.
pub fn listen_window(control: Arc<Control>, notify: impl Fn() + Send + Sync + 'static) -> io::Result<u16> {
    let mut listener = listen_window_managed(control, notify)?;
    // Detach the accept thread, leaving no handle for Drop to stop.
    listener.thread.get_mut().unwrap_or_else(|e| e.into_inner()).take();
    Ok(listener.port())
}

/// Start a stoppable native window bridge. The webview receives a notification for each queued request.
pub fn listen_window_managed(
    control: Arc<Control>,
    notify: impl Fn() + Send + Sync + 'static,
) -> io::Result<WindowListener> {
    let (listener, port) = crate::cli::viewer_listener(0, |port| {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok((listener, port))
    })
    .map_err(io::Error::other)?;
    listener.set_nonblocking(true)?;
    let stopped = Arc::new((Mutex::new(false), Condvar::new()));
    let stop = stopped.clone();
    let owner = control.clone();
    let notify = Arc::new(notify);
    let active = Arc::new(AtomicUsize::new(0));
    let thread = std::thread::Builder::new().spawn(move || {
        let (stopped, wake) = &*stop;
        let stopped = || stopped.lock().unwrap_or_else(|e| e.into_inner());
        while !*stopped() {
            let stream = match listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                // WouldBlock is normal. Back off on other errors too, without delaying shutdown.
                Err(_) => {
                    let _wait = wake.wait_timeout_while(stopped(), Duration::from_millis(20), |done| !*done);
                    continue;
                }
            };
            if *stopped() {
                break;
            }
            // Some platforms inherit the listening socket's nonblocking mode.
            if stream.set_nonblocking(false).is_err() {
                continue;
            }
            // Leave space for clients retrieving a result even when the command queue is full.
            if active.fetch_add(1, Ordering::Relaxed) >= 2 * QUEUE {
                active.fetch_sub(1, Ordering::Relaxed);
                continue;
            }
            let (control, notify, running) = (control.clone(), notify.clone(), active.clone());
            if std::thread::Builder::new()
                .spawn(move || {
                    window_request(stream, &control, || notify());
                    running.fetch_sub(1, Ordering::Relaxed);
                })
                .is_err()
            {
                active.fetch_sub(1, Ordering::Relaxed);
            }
        }
    })?;
    Ok(WindowListener { port, control: owner, stopped, thread: Mutex::new(Some(thread)) })
}

fn window_request(mut stream: TcpStream, control: &Control, notify: impl FnOnce()) {
    let mut head_only = false;
    let mut unread_body = false;
    let response = (|| {
        let head = http::read_head(&mut stream).map_err(rejected)?;
        head_only = head.request.method == "HEAD";
        unread_body = head.has_unread_body();
        if !crate::security::host_ok(head.request.header("host").unwrap_or("")) {
            return Err(Response::error(
                403,
                "this address is not the program's own: it is for 127.0.0.1 and localhost",
            ));
        }
        if !is_route(&head.request.path) {
            return Err(Response::error(404, "this listener serves agent control only"));
        }
        if !matches!(head.request.method.as_str(), "GET" | "HEAD" | "POST") {
            return Err(Response::error(405, "POST /control, GET /control/result?id=, or GET /control/health"));
        }
        if head.length > admit(Some(control), &head.request)? {
            return Err(Response::error(413, "the body is too large"));
        }
        let request = http::read_body(&mut stream, head).map_err(rejected)?;
        unread_body = false;
        Ok(respond(control, &request, None, notify))
    })()
    .unwrap_or_else(|response| response);
    let written = http::write_response_within(&mut stream, &response, head_only, Duration::from_secs(5), false);
    if written.is_ok() && unread_body {
        http::close_with_unread_body(&mut stream);
    }
}

fn rejected(Rejected(status, why): Rejected) -> Response {
    Response::error(status, why)
}

/// Finish the running request and drain the queue before another page can receive work.
fn fail_requests(state: &mut State, now: Instant, message: &str) {
    let running = state.running.take().map(|r| r.id);
    for id in running.into_iter().chain(state.waiting.drain(..).map(|(id, _)| id)) {
        state.answers.insert(id, (now, failure("failed", message)));
    }
}

/// What an agent asks, from the body of its request: `{ "command": id, "args"?: {…} }`, `{ "state": true }` or
/// `{ "list": true }`, as the page takes it.
pub fn request(body: &Value) -> Result<Value, String> {
    let object = body.as_object().ok_or("the body is a JSON object")?;
    let command = object.get("command");
    let state = object.get("state").is_some_and(|v| v == &Value::Bool(true));
    let list = object.get("list").is_some_and(|v| v == &Value::Bool(true));
    match (command, state, list) {
        (Some(Value::String(id)), false, false) if !id.is_empty() => {
            let args = object.get("args").cloned().unwrap_or_else(|| json!({}));
            if !args.is_object() {
                return Err("args is an object of the command's arguments".into());
            }
            if id == "set-setting" && args["key"] == "network-access" {
                return Err("only the user can grant network access".into());
            }
            Ok(json!({ "command": id, "args": args }))
        }
        (None, true, false) => Ok(json!({ "state": true })),
        (None, false, true) => Ok(json!({ "list": true })),
        _ => Err(
            "the body asks one thing: { \"command\": id, \"args\": {…} }, { \"state\": true } or { \"list\": true }"
                .into(),
        ),
    }
}

/// Why the client asked nothing, or had no answer.
#[derive(Debug, PartialEq)]
pub enum ClientError {
    /// The command line is wrong: why.
    Usage(String),
    /// The program could not be asked: why.
    Unreachable(String),
}

/// A command argument shared by the control client and one-shot panel commands.
pub(crate) fn argument(flag: &str, pair: &str) -> Result<(String, Value), String> {
    let (key, text) = pair.split_once('=').ok_or_else(|| format!("{flag} takes KEY=VALUE"))?;
    let given = if flag == "--json" {
        serde_json::from_str(text).map_err(|e| format!("--json {key}: {e}"))?
    } else {
        match text {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => Value::String(text.to_string()),
        }
    };
    Ok((key.to_string(), given))
}

/// The client of the control (`cli::control_client`): `args` are `URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...`,
/// `URL --list` or `URL --state`, with `--token TOKEN`, else `env_token` ($RNL_VIEWER_CONTROL). The answer, as JSON text,
/// and whether the page did what it was asked: an answer `ok`, or a list or a state.
pub fn client(args: Vec<String>, env_token: Option<String>) -> Result<(String, bool), ClientError> {
    let usage = |message: &str| ClientError::Usage(message.to_string());
    let mut args = args.into_iter();
    let url =
        args.next().ok_or_else(|| usage("--control takes the address the program printed: --control URL COMMAND"))?;
    let address =
        loopback(&url).ok_or_else(|| usage("the address is the program's own, http://127.0.0.1:PORT/control"))?;
    let (mut command, mut list, mut state, mut token) = (None, false, false, env_token.filter(|t| !t.is_empty()));
    let mut arguments = serde_json::Map::new();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| usage(&format!("{name} needs a value")));
        match arg.as_str() {
            "--list" => list = true,
            "--state" => state = true,
            "--token" => token = Some(value("--token")?),
            "--arg" | "--json" => {
                let (key, given) = argument(&arg, &value(&arg)?).map_err(ClientError::Usage)?;
                arguments.insert(key, given);
            }
            flag if flag.starts_with("--") => return Err(usage(&format!("{flag} is not an option of --control"))),
            id if command.is_none() => command = Some(id.to_string()),
            extra => return Err(usage(&format!("one command at a time: {extra} is a second"))),
        }
    }
    let body = match (command, list, state) {
        (Some(id), false, false) => json!({ "command": id, "args": arguments }),
        (None, true, false) if arguments.is_empty() => json!({ "list": true }),
        (None, false, true) if arguments.is_empty() => json!({ "state": true }),
        _ => return Err(usage("ask one thing: a COMMAND with its arguments, --list or --state")),
    };
    let token = token
        .ok_or_else(|| usage("no token: set RNL_VIEWER_CONTROL to the token the program printed, or give --token"))?;
    let (mut status, mut answer) = send(&address, "POST", "/control", &token, Some(&body))?;
    while status == 202 {
        let id = answer["id"].as_u64().ok_or_else(|| ClientError::Unreachable("the program gave no id".into()))?;
        (status, answer) = send(&address, "GET", &format!("/control/result?id={id}"), &token, None)?;
    }
    let done = status == 200 && answer.get("ok") != Some(&Value::Bool(false));
    Ok((answer.to_string(), done))
}

/// The host and port of an address of this machine's loopback: `http://127.0.0.1:PORT`, `localhost` or `[::1]`, with any
/// path.
fn loopback(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let authority = rest.split('/').next()?;
    let (host, port) = authority.rsplit_once(':')?;
    port.parse::<u16>().ok()?;
    matches!(host, "127.0.0.1" | "localhost" | "[::1]").then(|| authority.to_string())
}

/// One request to the program, and its answer: the status and the body, as JSON.
fn send(
    address: &str,
    method: &str,
    path: &str,
    token: &str,
    body: Option<&Value>,
) -> Result<(u16, Value), ClientError> {
    use std::io::{Read, Write};
    let unreachable = |e: std::io::Error| ClientError::Unreachable(format!("{address}: {e}"));
    let mut stream = std::net::TcpStream::connect(address).map_err(unreachable)?;
    stream.set_read_timeout(Some(WAIT + Duration::from_secs(30))).map_err(unreachable)?;
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let request = format!(
        "{method} {path} HTTP/1.1\r\nHost: {address}\r\nX-RNL-Control: {token}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).map_err(unreachable)?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer).map_err(unreachable)?;
    let split = answer.windows(4).position(|w| w == b"\r\n\r\n");
    let status = String::from_utf8_lossy(&answer[..split.unwrap_or(0)])
        .split(' ')
        .nth(1)
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| ClientError::Unreachable(format!("{address} did not answer as the program does")))?;
    let text = split.map(|at| &answer[at + 4..]).unwrap_or_default();
    let value = serde_json::from_slice(text).unwrap_or_else(|_| json!({ "error": String::from_utf8_lossy(text) }));
    Ok((status, value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    const NOW: Duration = Duration::ZERO;

    /// A control with a page that asked for a request a moment ago.
    fn with_page() -> Arc<Control> {
        let control = Arc::new(Control::new().0);
        assert_eq!(control.next("p", NOW, Some(0)), None);
        control
    }

    #[test]
    fn a_window_reload_completes_its_running_and_waiting_requests_as_failed() {
        let control = Control::new().0;
        control.window_ready(true);
        assert_eq!(control.ask(json!({ "state": true }), NOW, None), Ok(Answer::Pending(1)));
        assert_eq!(control.ask(json!({ "list": true }), NOW, None), Ok(Answer::Pending(2)));
        assert_eq!(control.window_next(), Some((1, json!({ "state": true }))));
        assert_eq!(control.window_next(), None);
        control.window_ready(false);
        for id in [1, 2] {
            let Some(Answer::Done(answer)) = control.answer(id, NOW, None) else { panic!("request {id} was lost") };
            assert_eq!(answer["ok"], false);
        }
        assert_eq!(control.ask(json!({ "state": true }), NOW, None), Err(Refused::NoPage));
        assert!(!control.done(1, json!({ "ok": true })));
        control.window_ready(true);
        assert_eq!(control.window_next(), None);
    }

    #[test]
    fn stopping_a_window_releases_the_port_and_wakes_running_and_queued_clients() {
        let (control, token) = Control::new();
        let control = Arc::new(control);
        control.window_ready(true);
        let (tx, rx) = std::sync::mpsc::channel();
        let listener = listen_window_managed(control.clone(), move || tx.send(()).unwrap()).unwrap();
        let address = format!("127.0.0.1:{}", listener.port());
        let timeout = Duration::from_secs(5);
        let (finished, replies) = std::sync::mpsc::channel();
        for i in 0..2 {
            let (address, token, finished) = (address.clone(), token.clone(), finished.clone());
            std::thread::spawn(move || {
                let result = send(&address, "POST", "/control", &token, Some(&json!({"state":true}))).unwrap();
                finished.send(result).unwrap();
            });
            rx.recv_timeout(timeout).unwrap();
            if i == 0 {
                assert!(control.window_next().is_some());
            }
        }
        listener.stop();
        listener.stop();
        assert!(!control.is_ready(None));
        for _ in 0..2 {
            let (status, reply) = replies.recv_timeout(timeout).unwrap();
            assert_eq!(status, 200);
            assert_eq!(reply["reason"], "failed");
        }
        assert!(TcpStream::connect(&address).is_err());
        let restarted = listen_window_managed(control, || {}).unwrap();
        let port = restarted.port();
        drop(restarted);
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
    }

    #[test]
    fn window_health_and_token_rotation_cover_all_control_routes() {
        let (control, old) = Control::new();
        let control = Arc::new(control);
        let page = control.clone();
        let listener = listen_window_managed(control.clone(), move || {
            let (id, _) = page.window_next().unwrap();
            assert!(page.done(id, json!({"ok":true})));
        })
        .unwrap();
        let address = format!("127.0.0.1:{}", listener.port());
        let health = "/control/health";
        let call = |method, path, key: &str| {
            let body = json!({"state":true});
            send(&address, method, path, key, (method == "POST").then_some(&body)).unwrap()
        };
        assert_eq!(call("GET", health, &old), (200, json!({"ok":true,"ready":false})));
        control.window_ready(true);
        assert_eq!(call("POST", health, &old).0, 405);
        assert_eq!(call("POST", "/control", &old).0, 200);
        let new = control.rotate_token();
        assert_eq!(new.len(), 64);
        assert!(new.bytes().all(|b| b.is_ascii_hexdigit()));
        for (method, path) in [("POST", "/control"), ("GET", "/control/result?id=1"), ("GET", health)] {
            assert_eq!(call(method, path, &old).0, 403);
        }
        assert_eq!(call("GET", "/control/result?id=1", &new).0, 404);
        assert_eq!(call("GET", health, &new), (200, json!({"ok":true,"ready":true})));
        assert_eq!(call("POST", "/control", &new).0, 200);
        assert_eq!(call("GET", "/control/result?id=2", &new).0, 200);
        control.window_ready(false);
        assert_eq!(call("GET", health, &new), (200, json!({"ok":true,"ready":false})));
    }

    #[test]
    fn health_expires_a_quiet_browser_without_consuming_command_quota() {
        let control = with_page();
        for _ in 0..=PER_SECOND {
            assert!(control.is_ready(Some(0)));
        }
        assert!(control.lock().taken.is_empty());
        assert!(!control.is_ready(Some(PAGE_GONE + 1)));
    }

    #[test]
    fn native_listener_uses_the_control_protocol_and_exposes_no_browser_routes() {
        let (control, token) = Control::new();
        let control = Arc::new(control);
        let page = control.clone();
        let port = listen_window(control.clone(), move || {
            let (id, request) = page.window_next().unwrap();
            assert!(page.done(id, json!({ "ok": true, "result": request })));
        })
        .unwrap();
        let address = format!("127.0.0.1:{port}");
        let (status, response) = send(&address, "POST", "/control", &token, Some(&json!({ "list": true }))).unwrap();
        assert_eq!(status, 409);
        assert_eq!(response["reason"], "no-page");
        control.window_ready(true);
        assert_eq!(send(&address, "POST", "/control", "wrong", Some(&json!({ "list": true }))).unwrap().0, 403);
        assert_eq!(send(&address, "OPTIONS", "/control", &token, None).unwrap().0, 405);
        assert_eq!(send(&address, "GET", "/api/session", &token, None).unwrap().0, 404);
        let (status, response) = send(&address, "POST", "/control", &token, Some(&json!({ "list": true }))).unwrap();
        assert_eq!(status, 200);
        let answer = json!({ "ok": true, "result": { "list": true } });
        assert_eq!(response, answer);
        let (status, response) = send(&address, "GET", "/control/result?id=1", &token, None).unwrap();
        assert_eq!(status, 200);
        assert_eq!(response, answer);
    }

    #[test]
    fn rotating_after_header_admission_rejects_the_unfinished_command() {
        use std::io::{Read, Write};

        let (control, old) = Control::new();
        control.window_ready(true);
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let mut client = TcpStream::connect(address).unwrap();
        let (mut server, _) = listener.accept().unwrap();
        let body = br#"{"state":true}"#;
        let head = format!(
            "POST /control HTTP/1.1\r\nHost: {address}\r\nAuthorization: Bearer {old}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        client.write_all(head.as_bytes()).unwrap();
        // Drive the two HTTP stages separately so rotation happens exactly between them.
        let head = http::read_head(&mut server).unwrap();
        assert!(head.has_unread_body());
        admit(Some(&control), &head.request).unwrap();
        control.rotate_token();
        client.write_all(body).unwrap();
        let request = http::read_body(&mut server, head).unwrap();
        let response = respond(&control, &request, None, || panic!("queued a revoked request"));
        http::write_response(&mut server, &response, false, false).unwrap();
        drop(server);
        let mut reply = String::new();
        client.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert_eq!(control.window_next(), None);
    }

    #[test]
    fn the_window_rejects_a_bad_token_while_the_request_body_is_still_on_its_way() {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::Shutdown;

        let control = Arc::new(Control::new().0);
        control.window_ready(true);
        let port = listen_window(control.clone(), || unreachable!("an unauthenticated request was queued")).unwrap();
        let address = format!("127.0.0.1:{port}");
        let mut client = BufReader::new(TcpStream::connect(&address).unwrap());
        client.get_ref().set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let body = br#"{"list":true}"#;
        let head = format!(
            "POST /control HTTP/1.1\r\nHost: {address}\r\nX-RNL-Control: wrong\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        client.get_mut().write_all(head.as_bytes()).unwrap();
        let mut status = String::new();
        client.read_line(&mut status).unwrap();
        assert_eq!(status, "HTTP/1.1 403 Forbidden\r\n");
        client.get_mut().write_all(body).unwrap();
        client.get_ref().shutdown(Shutdown::Write).unwrap();
        let mut response = String::new();
        client.read_to_string(&mut response).unwrap();
        assert!(response.ends_with(r#"{"error":"the control token is not this program's"}"#), "{response}");
        assert_eq!(control.window_next(), None);
    }

    #[test]
    fn the_token_is_long_and_only_it_is_taken() {
        let (control, token) = Control::new();
        assert_eq!(token.len(), 64);
        assert!(control.token_ok(&token));
        assert!(!control.token_ok(""));
        assert!(!control.token_ok(&token[..63]));
    }

    #[test]
    fn with_no_page_a_request_is_refused_at_once() {
        let control = Control::new().0;
        assert_eq!(control.ask(json!({ "list": true }), WAIT, None), Err(Refused::NoPage));
        // a page that has been closed is none either
        assert_eq!(with_page().ask(json!({ "list": true }), WAIT, Some(PAGE_GONE + 1)), Err(Refused::NoPage));
    }

    #[test]
    fn the_page_runs_a_request_and_the_agent_has_its_answer() {
        let control = with_page();
        let page = {
            let control = control.clone();
            std::thread::spawn(move || {
                let (id, request) = control.next("p", Duration::from_secs(5), Some(0)).unwrap();
                assert_eq!(request, json!({ "command": "fit", "args": {} }));
                assert!(control.done(id, json!({ "ok": true, "result": null })));
                // an answer is taken once, from the page that runs it
                assert!(!control.done(id, json!({ "ok": false })));
            })
        };
        let asked = control.ask(json!({ "command": "fit", "args": {} }), Duration::from_secs(5), Some(0)).unwrap();
        page.join().unwrap();
        assert_eq!(asked, Answer::Done(json!({ "ok": true, "result": null })));
        // and it is kept, to be asked for again by its id
        assert_eq!(control.answer(1, NOW, Some(0)), Some(Answer::Done(json!({ "ok": true, "result": null }))));
        assert_eq!(control.answer(99, NOW, Some(0)), None);
    }

    #[test]
    fn an_answer_that_takes_long_is_asked_for_again_by_its_id() {
        let control = with_page();
        assert_eq!(control.ask(json!({ "state": true }), NOW, Some(0)), Ok(Answer::Pending(1)));
        assert_eq!(control.answer(1, NOW, Some(0)), Some(Answer::Pending(1)));
        let (id, _) = control.next("p", NOW, Some(0)).unwrap();
        assert!(control.done(id, json!({ "ok": true, "result": {} })));
        assert_eq!(control.answer(1, NOW, Some(0)), Some(Answer::Done(json!({ "ok": true, "result": {} }))));
    }

    #[test]
    fn one_request_runs_at_a_time_in_the_order_they_came() {
        let control = with_page();
        for _ in 0..3 {
            assert!(matches!(control.ask(json!({ "list": true }), NOW, Some(0)), Ok(Answer::Pending(_))));
        }
        let (first, _) = control.next("p", NOW, Some(0)).unwrap();
        assert_eq!(first, 1);
        // The second tab cannot take a request, even between commands.
        assert_eq!(control.next("q", NOW, Some(0)), None);
        assert!(control.done(first, json!({ "ok": true })));
        assert_eq!(control.next("q", NOW, Some(0)), None);
        assert_eq!(control.next("p", NOW, Some(0)).map(|(id, _)| id), Some(2));
    }

    #[test]
    fn a_waiting_secondary_tab_cannot_take_a_command_from_the_primary() {
        let control = with_page();
        std::thread::scope(|scope| {
            let other = scope.spawn(|| control.next("q", Duration::from_millis(100), None));
            assert_eq!(control.ask(json!({ "state": true }), NOW, None), Ok(Answer::Pending(1)));
            assert_eq!(control.next("p", NOW, None), Some((1, json!({ "state": true }))));
            assert!(control.done(1, json!({ "ok": true })));
            assert_eq!(control.ask(json!({ "command": "fit" }), NOW, None), Ok(Answer::Pending(2)));
            assert_eq!(other.join().unwrap(), None);
            assert_eq!(control.next("p", NOW, None), Some((2, json!({ "command": "fit" }))));
        });
    }

    #[test]
    fn takeover_drops_old_work_and_requires_a_successful_state_before_commands() {
        let control = with_page();
        let command = json!({ "command": "fit" });
        assert_eq!(control.ask(json!({ "state": true }), NOW, None), Ok(Answer::Pending(1)));
        assert_eq!(control.next("p", NOW, None).map(|(id, _)| id), Some(1));
        assert_eq!(control.ask(command.clone(), NOW, None), Ok(Answer::Pending(2)));
        // Other tabs may still be asking, so the application-wide heartbeat can look fresh.
        control.lock().browser.as_mut().unwrap().seen -= Duration::from_secs(PAGE_GONE + 1);
        assert_eq!(control.next("q", NOW, Some(0)), None);
        for id in [1, 2] {
            assert!(
                matches!(control.answer(id, NOW, None), Some(Answer::Done(answer)) if answer["reason"] == "failed")
            );
        }
        assert!(!control.done(1, json!({ "ok": true })));
        assert_eq!(control.ask(command.clone(), NOW, None), Err(Refused::PageChanged));
        for (id, ok) in [(3, false), (4, true)] {
            assert_eq!(control.ask(json!({ "state": true }), NOW, None), Ok(Answer::Pending(id)));
            assert_eq!(control.next("q", NOW, None).map(|(id, _)| id), Some(id));
            assert_eq!(control.ask(command.clone(), NOW, None), Err(Refused::PageChanged));
            assert!(control.done(id, json!({ "ok": ok })));
        }
        assert_eq!(control.ask(command, NOW, None), Ok(Answer::Pending(5)));
        assert_eq!(control.next("p", NOW, None), None);
        assert_eq!(control.next("q", NOW, None).map(|(id, _)| id), Some(5));
    }

    #[test]
    fn the_running_tabs_heartbeat_renews_only_its_own_lease() {
        let control = with_page();
        control.ask(json!({ "command": "fit" }), NOW, None).unwrap();
        assert_eq!(control.next("p", NOW, None).map(|(id, _)| id), Some(1));
        let before = Instant::now() - Duration::from_secs(60);
        control.lock().browser.as_mut().unwrap().seen = before;
        assert_eq!(control.next("liveq", NOW, None), None);
        assert_eq!(control.lock().browser.as_ref().unwrap().seen, before);
        assert_eq!(control.next("livep", NOW, None), None);
        assert!(control.lock().browser.as_ref().unwrap().seen > before);
        assert_eq!(control.next("q", NOW, None), None);
        assert_eq!(control.answer(1, NOW, None), Some(Answer::Pending(1)));
        assert!(control.done(1, json!({ "ok": true })));
    }

    #[test]
    fn a_reloaded_tab_replaces_its_own_waiting_poll() {
        let control = with_page();
        std::thread::scope(|scope| {
            let old = scope.spawn(|| control.next("p", Duration::from_secs(5), None));
            let (state, _) = control
                .changed
                .wait_timeout_while(control.lock(), Duration::from_secs(2), |state| {
                    state.browser.as_ref().unwrap().poll < 2
                })
                .unwrap();
            assert_eq!(state.browser.as_ref().unwrap().poll, 2);
            drop(state);
            assert_eq!(control.next("p", NOW, None), None);
            assert_eq!(old.join().unwrap(), None);
            assert_eq!(control.ask(json!({ "command": "fit" }), NOW, None), Ok(Answer::Pending(1)));
            assert_eq!(control.next("p", NOW, None).map(|(id, _)| id), Some(1));
        });
    }

    #[test]
    fn a_page_read_again_while_it_runs_a_request_answers_it_as_failed() {
        let control = with_page();
        control.ask(json!({ "list": true }), NOW, Some(0)).unwrap();
        control.next("p", NOW, Some(0)).unwrap();
        // the same page asks again (its tab was read again): the request it ran is lost, and said so
        assert_eq!(control.next("p", NOW, Some(0)), None);
        let Some(Answer::Done(answer)) = control.answer(1, NOW, Some(0)) else { panic!("an answer") };
        assert_eq!(answer["reason"], "failed");
        // a page closed while it ran one: the same
        control.ask(json!({ "list": true }), NOW, Some(0)).unwrap();
        control.next("p", NOW, Some(0)).unwrap();
        let Some(Answer::Done(answer)) = control.answer(2, NOW, Some(PAGE_GONE + 1)) else { panic!("an answer") };
        assert_eq!(answer["message"], "the page was closed before it answered");
    }

    #[test]
    fn at_most_ten_a_second_and_sixteen_waiting() {
        let control = with_page();
        for _ in 0..PER_SECOND {
            control.ask(json!({ "list": true }), NOW, Some(0)).unwrap();
        }
        assert_eq!(control.ask(json!({ "list": true }), NOW, Some(0)), Err(Refused::TooFast));
        std::thread::sleep(Duration::from_millis(1050));
        for _ in PER_SECOND..QUEUE {
            control.ask(json!({ "list": true }), NOW, Some(0)).unwrap();
        }
        std::thread::sleep(Duration::from_millis(1050));
        assert_eq!(control.ask(json!({ "list": true }), NOW, Some(0)), Err(Refused::Full));
    }

    #[test]
    fn a_request_asks_one_thing() {
        assert_eq!(request(&json!({ "command": "fit" })), Ok(json!({ "command": "fit", "args": {} })));
        assert_eq!(
            request(&json!({ "command": "find", "args": { "text": "R1" } })),
            Ok(json!({ "command": "find", "args": { "text": "R1" } }))
        );
        assert_eq!(request(&json!({ "state": true })), Ok(json!({ "state": true })));
        assert_eq!(request(&json!({ "list": true })), Ok(json!({ "list": true })));
        for wrong in [
            json!([]),
            json!({}),
            json!({ "command": "" }),
            json!({ "command": 3 }),
            json!({ "command": "fit", "state": true }),
            json!({ "command": "fit", "args": [] }),
            json!({ "state": false }),
        ] {
            assert!(request(&wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn the_client_asks_one_thing_of_the_programs_own_address() {
        let usage = |args: &[&str], token: Option<&str>| match client(
            args.iter().map(|s| s.to_string()).collect(),
            token.map(String::from),
        ) {
            Err(ClientError::Usage(message)) => message,
            other => panic!("{other:?}"),
        };
        assert!(usage(&[], Some("t")).contains("--control URL"));
        assert!(usage(&["http://example.com:80/control", "fit"], Some("t")).contains("the program's own"));
        assert!(usage(&["http://127.0.0.1:1/control", "fit", "zoom-in"], Some("t")).contains("one command at a time"));
        assert!(usage(&["http://127.0.0.1:1/control", "fit", "--list"], Some("t")).contains("ask one thing"));
        assert!(usage(&["http://127.0.0.1:1/control", "--state", "--arg", "a=b"], Some("t")).contains("ask one thing"));
        assert!(usage(&["http://127.0.0.1:1/control", "fit", "--arg", "novalue"], Some("t")).contains("KEY=VALUE"));
        assert!(usage(&["http://127.0.0.1:1/control", "fit", "--json", "a={"], Some("t")).contains("--json a"));
        assert!(usage(&["http://127.0.0.1:1/control", "fit"], None).contains("RNL_VIEWER_CONTROL"));
        assert_eq!(loopback("http://localhost:8080/control").as_deref(), Some("localhost:8080"));
        assert_eq!(loopback("http://[::1]:9/").as_deref(), Some("[::1]:9"));
        assert_eq!(loopback("https://127.0.0.1:9/"), None);
        assert_eq!(loopback("http://127.0.0.1/"), None);
    }
}
