//! The panel serves static assets and exactly two authenticated routes. The main thread owns
//! the job, the deadline and all output. Browsers may preconnect several idle sockets.

use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use rnl_runtime::numbering::{hex, sha256};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{failure, files, print_line, token, Options, Task};
use crate::assets::Site;
use crate::http::{self, Rejected, Request, Response};
use crate::security;

const MAX_RESULT: usize = 64 << 20;
const MAX_CONNECTIONS: usize = 32;

pub(super) fn hmac(key: &[u8], message: &[u8]) -> String {
    let mut block = [0; 64];
    if key.len() > block.len() {
        block[..32].copy_from_slice(&sha256(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let inner = block.map(|b| b ^ 0x36);
    let outer = block.map(|b| b ^ 0x5c);
    let digest = sha256(&[inner.as_slice(), message].concat());
    hex(&sha256(&[outer.as_slice(), &digest].concat()))
}

/// Only the three loopback spellings, optionally followed by a decimal port.
fn port(host: &str) -> Option<u16> {
    let (name, suffix) = if let Some(rest) = host.strip_prefix("[::1]") {
        ("[::1]", rest)
    } else {
        host.split_at(host.find(':').unwrap_or(host.len()))
    };
    if !matches!(name, "127.0.0.1" | "[::1]") && !name.eq_ignore_ascii_case("localhost") {
        return None;
    }
    if suffix.is_empty() {
        return Some(80);
    }
    let p = suffix.strip_prefix(':')?;
    (p.len() <= 5 && p.bytes().all(|c| c.is_ascii_digit())).then(|| p.parse().ok())?
}

fn authorized(request: &Request, host: &str, key: &str) -> Option<String> {
    let unique = |name: &str| {
        let mut values = request.headers.iter().filter(|(n, _)| n == name);
        let (_, value) = values.next()?;
        values.next().is_none().then_some(value.as_str())
    };
    if request.header("origin").is_some() && !unique("origin")?.strip_prefix("http://")?.eq_ignore_ascii_case(host) {
        return None;
    }
    if request.header("sec-fetch-site").is_some() && unique("sec-fetch-site")? != "same-origin" {
        return None;
    }
    let nonce = unique("x-rnl-panel-nonce")?;
    if unique("x-rnl")? != "1" || !token(nonce) {
        return None;
    }
    let expected = hmac(key.as_bytes(), format!("request:{nonce}").as_bytes());
    security::same(&expected, unique("x-rnl-panel-key")?).then(|| hmac(key.as_bytes(), nonce.as_bytes()))
}

fn asset(site: &Site, request: &Request) -> Response {
    let name = request.path.strip_prefix('/').unwrap_or(&request.path);
    let first = name.split('/').next().unwrap_or_default();
    if request.method == "GET" && !matches!(first, "f" | "api" | "control" | "panel" | "rnl-solver") {
        if let Some(file) = site.get(name) {
            let response = Response::new(200, file.content_type, file.bytes.into_owned());
            return if name == "panel-sw.js" {
                response.header("Service-Worker-Allowed", "/").header("Cache-Control", "no-cache")
            } else {
                response
            };
        }
    }
    Response::error(404, "not found")
}

struct Server {
    key: String,
    site: Site,
    result: Mutex<()>,
    tx: mpsc::SyncSender<Call>,
}

struct Call {
    stream: TcpStream,
    proof: String,
    result: Option<ResultBody>,
}

#[derive(Deserialize)]
struct ResultBody {
    id: String,
    ok: bool,
    #[serde(default)]
    result: Value,
    error: Option<String>,
    reason: Option<String>,
}

fn send(stream: &mut TcpStream, response: Response, proof: &str, time: Duration) -> io::Result<()> {
    let response = response.header("X-RNL-Panel", "1").header("X-RNL-Panel-Proof", proof);
    http::write_response_within(stream, &response, false, time, false)
}

impl Server {
    fn handle(&self, mut stream: TcpStream) {
        // On Windows accepted sockets inherit the listener's nonblocking mode.
        if stream.set_nonblocking(false).is_err() {
            return;
        }
        fn reply(stream: &mut TcpStream, response: Response, unread: bool) {
            let _ = http::write_response_within(stream, &response, false, http::HEAD_TIME, false);
            if unread {
                http::close_with_unread_body(stream);
            }
        }
        let head = match http::read_head(&mut stream) {
            Ok(h) => h,
            Err(Rejected(status, why)) => return reply(&mut stream, Response::error(status, why), true),
        };
        let req = &head.request;
        let unread = head.has_unread_body();
        // read_head requires exactly one Host. Match that authority, including any forwarded port.
        let Some(host) = req.header("host").filter(|h| port(h).is_some()) else {
            return reply(&mut stream, Response::error(403, "invalid Host"), unread);
        };
        if req.method == "OPTIONS" {
            return reply(&mut stream, Response::error(403, "no cross-origin requests"), unread);
        }
        if !req.path.starts_with("/panel/") {
            return reply(&mut stream, asset(&self.site, req), unread);
        }
        let Some(proof) = authorized(req, host, &self.key) else {
            return reply(&mut stream, Response::error(403, "panel authorization required"), unread);
        };
        let _guard;
        let result = match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/panel/job") if head.length == 0 => None,
            ("POST", "/panel/result") => {
                if head.length > MAX_RESULT {
                    return reply(&mut stream, Response::error(413, "panel result exceeds 64 MiB"), unread);
                }
                // Bound memory even for multiple authenticated pages posting at once.
                let Ok(guard) = self.result.try_lock() else {
                    return reply(&mut stream, Response::error(409, "result in progress"), unread);
                };
                _guard = guard;
                let body = match http::read_body(&mut stream, head) {
                    Ok(r) => r.body,
                    Err(Rejected(status, why)) => return reply(&mut stream, Response::error(status, why), true),
                };
                match serde_json::from_slice(&body) {
                    Ok(result) => Some(result),
                    Err(_) => return reply(&mut stream, Response::error(400, "invalid panel result"), false),
                }
            }
            _ => return reply(&mut stream, Response::error(404, "not found"), unread),
        };
        let _ = self.tx.send(Call { stream, proof, result });
    }
}

pub(super) fn serve(listener: TcpListener, options: Options, port: u16, job: Value) -> Result<(), Value> {
    let deadline = Instant::now() + options.timeout;
    let id = job["id"].clone();
    let mut job = Some(job);
    let (tx, rx) = mpsc::sync_channel(1);
    let server = Arc::new(Server { key: options.key, site: options.site, result: Mutex::new(()), tx });
    listener.set_nonblocking(true).map_err(|e| failure("listen", e))?;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(failure("timeout", "panel job timed out"));
        }
        let wait = match listener.accept() {
            Ok((stream, _)) => {
                if Arc::strong_count(&server) <= MAX_CONNECTIONS {
                    let server = Arc::clone(&server);
                    std::thread::Builder::new()
                        .spawn(move || server.handle(stream))
                        .map_err(|e| failure("listen", e))?;
                }
                Duration::ZERO
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => left.min(Duration::from_millis(5)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(failure("listen", e)),
        };
        let Ok(Call { mut stream, proof, result }) = rx.recv_timeout(wait) else { continue };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            continue;
        }
        let Some(body) = result else {
            let response = match &job {
                Some(job) => Response::json(200, job),
                None => Response::new(204, "application/json", Vec::new()),
            };
            if send(&mut stream, response, &proof, left).is_ok() {
                job = None;
            }
            continue;
        };
        if job.is_some() || id != body.id {
            let _ = send(&mut stream, Response::error(409, "no matching claimed job"), &proof, left);
            continue;
        }
        let keep = matches!(options.task, Task::Pull { keep: true, .. });
        let mut ack = json!({"ok":true, "ack":!keep});
        let output = if body.ok {
            options.task.finish(port, options.out.as_deref(), body.result, &mut ack).map_err(|message| {
                let code = if message == files::CONFLICT { "conflict" } else { "output" };
                failure(code, message)
            })
        } else {
            let mut error = failure("page", body.error.as_deref().unwrap_or("panel job failed"));
            // Only the session helper opts in. Preserve the existing CLI error envelope.
            if std::env::var_os("RNL_PANEL_REPORT_REASON").is_some() {
                if let Some(reason) = body.reason {
                    error["reason"] = json!(reason);
                }
            }
            Err(error)
        };
        let response = match &output {
            Ok(value) => {
                // Never let the page clear pending edits if the pipe broke before delivery.
                if matches!(options.task, Task::Pull { .. }) {
                    print_line(value).map_err(|e| failure("stdout", e))?;
                }
                Response::json(200, &ack)
            }
            Err(error) => {
                Response::json(if body.ok { 409 } else { 200 }, &json!({"ok":false,"ack":false,"error":error["error"]}))
            }
        };
        let sent = send(&mut stream, response, &proof, left);
        let value = output?;
        if !matches!(options.task, Task::Pull { .. }) {
            sent.map_err(|e| failure("ack", e))?;
            print_line(&value).map_err(|e| failure("stdout", e))?;
        }
        return Ok(());
    }
}
