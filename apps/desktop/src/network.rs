//! Controlled network fetching and authorization IPC for the desktop viewer.
//!
//! All outbound requests go through `rnl_net::Fetcher` (HTTPS only, SSRF / private-IP blocking,
//! no redirect downgrades, timeouts and byte budgets) without relaxing WebView CSP or exposing
//! a generic HTTP proxy.
//!
//! Persistent `network-access` defaults to `false`. A `"session"` grant lives only in memory for
//! this window process and is never written to `settings.json` or transferred to a new window.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rnl_net::{parse_url, FetchErrorKind, Fetcher, IntegrityCheck, NetworkPolicy};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::settings::Settings;

/// Request payload for `network_fetch` (shared §2.2 contract with Local HTTP).
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetworkFetchRequest {
    pub url: String,
    #[serde(default)]
    pub integrity: Option<IntegrityArgs>,
    #[serde(default)]
    pub accept: Option<String>,
    pub purpose: String,
}

#[derive(Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct IntegrityArgs {
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub size: Option<u64>,
}

/// Request payload for `network_grant` (shared §2.2 contract with Local HTTP).
#[derive(Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct NetworkGrantRequest {
    pub scope: String,
}

/// Response payload for `network_fetch` (`bytes` is standard base64 on success).
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
#[serde(untagged)]
pub enum NetworkFetchResponse {
    Ok {
        ok: bool,
        bytes: String,
        #[serde(rename = "contentType", skip_serializing_if = "Option::is_none")]
        content_type: Option<String>,
        #[serde(rename = "finalUrl")]
        final_url: String,
    },
    Err {
        ok: bool,
        kind: FetchErrorKind,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<u16>,
        message: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        origin: Option<String>,
    },
}

impl NetworkFetchResponse {
    fn err(kind: FetchErrorKind, message: impl Into<String>, origin: Option<String>, status: Option<u16>) -> Self {
        Self::Err { ok: false, kind, status, message: message.into(), origin }
    }
}

/// Response payload for `network_grant`.
#[derive(Serialize, Debug, Clone, PartialEq, Eq)]
pub struct NetworkGrantResponse {
    pub ok: bool,
    pub scope: String,
}

/// Per-window network access state managed by Tauri.
///
/// `session_allowed` is held strictly in memory for this window process and is never serialized
/// into settings or new-window handoff sessions.
#[derive(Clone, Default)]
pub struct NetworkAccess {
    session_allowed: Arc<AtomicBool>,
    fetcher: Arc<Mutex<Option<(bool, Fetcher)>>>,
}

impl NetworkAccess {
    pub fn is_session_allowed(&self) -> bool {
        self.session_allowed.load(Ordering::SeqCst)
    }

    pub fn grant_session(&self) {
        self.session_allowed.store(true, Ordering::SeqCst);
    }

    pub fn clear_session(&self) {
        self.session_allowed.store(false, Ordering::SeqCst);
    }

    fn fetcher(&self, allow_loopback_http: bool) -> Fetcher {
        let mut guard = self.fetcher.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((loopback, fetcher)) = guard.as_ref() {
            if *loopback == allow_loopback_http {
                return fetcher.clone();
            }
        }
        let policy = NetworkPolicy::allowed().with_loopback_http(allow_loopback_http);
        let fetcher = Fetcher::new(policy);
        *guard = Some((allow_loopback_http, fetcher.clone()));
        fetcher
    }

    /// Execute a controlled fetch under the given persistent setting and loopback flag.
    pub fn fetch_with_policy(
        &self,
        persistent_allowed: bool,
        allow_loopback_http: bool,
        req: NetworkFetchRequest,
    ) -> NetworkFetchResponse {
        if !matches!(req.purpose.as_str(), "manifest" | "file" | "package" | "update") {
            return NetworkFetchResponse::err(
                FetchErrorKind::NetworkDenied,
                format!("Unsupported network fetch purpose {:?}.", req.purpose),
                None,
                None,
            );
        }
        let parsed = match parse_url(&req.url) {
            Ok(parsed) => parsed,
            Err(err) => return NetworkFetchResponse::err(err.kind, err.message, None, err.status),
        };
        if parsed.scheme == "http" && !(allow_loopback_http && parsed.is_loopback) {
            return NetworkFetchResponse::err(
                FetchErrorKind::NetworkDenied,
                "Plain http:// URLs are not permitted; only https:// is allowed.",
                None,
                None,
            );
        }
        let origin = format!("{}://{}", parsed.scheme, parsed.host_header);
        if !(persistent_allowed || self.is_session_allowed()) {
            return NetworkFetchResponse::err(
                FetchErrorKind::NetworkDenied,
                "Network access is turned off.",
                Some(origin),
                None,
            );
        }
        let integrity = req.integrity.map(|i| IntegrityCheck { sha256: i.sha256, size: i.size });
        let fetcher = self.fetcher(allow_loopback_http);
        match fetcher.fetch_bytes_with_accept(&req.url, integrity.as_ref(), req.accept.as_deref()) {
            Ok(resp) => NetworkFetchResponse::Ok {
                ok: true,
                bytes: encode_base64(&resp.bytes),
                content_type: resp.content_type,
                final_url: resp.url,
            },
            Err(err) => NetworkFetchResponse::err(err.kind, err.message, None, err.status),
        }
    }
}

fn allow_loopback_http() -> bool {
    #[cfg(debug_assertions)]
    {
        std::env::var("RNL_VIEWER_ALLOW_LOOPBACK_HTTP").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
    }
    #[cfg(not(debug_assertions))]
    {
        false
    }
}

/// Fetch a controlled resource through `rnl-net`, returning base64 bytes or a structured error.
#[tauri::command]
pub async fn network_fetch(
    settings: State<'_, Settings>,
    network: State<'_, NetworkAccess>,
    request: NetworkFetchRequest,
) -> Result<NetworkFetchResponse, String> {
    let persistent = settings.network_access();
    let network = network.inner().clone();
    let loopback = allow_loopback_http();
    tauri::async_runtime::spawn_blocking(move || network.fetch_with_policy(persistent, loopback, request))
        .await
        .map_err(|e| e.to_string())
}

/// Grant network access for this window session only (`"session"`) or persistently (`"always"`).
#[tauri::command]
pub fn network_grant(
    settings: State<'_, Settings>,
    network: State<'_, NetworkAccess>,
    request: NetworkGrantRequest,
) -> Result<NetworkGrantResponse, String> {
    match request.scope.as_str() {
        "session" => {
            network.grant_session();
            Ok(NetworkGrantResponse { ok: true, scope: "session".into() })
        }
        "always" => {
            settings.set_network_access(true)?;
            network.grant_session();
            Ok(NetworkGrantResponse { ok: true, scope: "always".into() })
        }
        other => Err(format!("network_grant scope must be \"session\" or \"always\", not {other:?}")),
    }
}

/// Standard RFC 4648 base64 encoder (zero extra dependencies).
pub fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    let (chunks, remainder) = input.as_chunks::<3>();
    for chunk in chunks {
        let n = ((chunk[0] as u32) << 16) | ((chunk[1] as u32) << 8) | (chunk[2] as u32);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    match remainder {
        [a] => {
            let n = (*a as u32) << 16;
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push('=');
            out.push('=');
        }
        [a, b] => {
            let n = ((*a as u32) << 16) | ((*b as u32) << 8);
            out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnl_runtime::numbering::{hex, sha256};
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn serve_once(status: &str, content_type: &str, body: &'static [u8]) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let status = status.to_string();
        let content_type = content_type.to_string();
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.write_all(body).unwrap();
            let _ = stream.flush();
        });
        (format!("http://127.0.0.1:{port}/test.sp"), handle)
    }

    #[test]
    fn base64_encodes_rfc4648_vectors() {
        assert_eq!(encode_base64(b""), "");
        assert_eq!(encode_base64(b"f"), "Zg==");
        assert_eq!(encode_base64(b"fo"), "Zm8=");
        assert_eq!(encode_base64(b"foo"), "Zm9v");
        assert_eq!(encode_base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode_base64(&[0x00, 0xff, 0x80]), "AP+A");
    }

    #[test]
    fn network_is_denied_by_default_with_target_origin() {
        let net = NetworkAccess::default();
        let resp = net.fetch_with_policy(
            false,
            false,
            NetworkFetchRequest {
                url: "https://example.org:8443/netlists/top.sp".into(),
                integrity: None,
                accept: None,
                purpose: "file".into(),
            },
        );
        assert_eq!(
            resp,
            NetworkFetchResponse::Err {
                ok: false,
                kind: FetchErrorKind::NetworkDenied,
                status: None,
                message: "Network access is turned off.".into(),
                origin: Some("https://example.org:8443".into()),
            }
        );
        let serialized = serde_json::to_value(&resp).unwrap();
        assert!(serialized.get("status").is_none());
    }

    #[test]
    fn plain_http_and_invalid_purpose_are_denied_without_consent_origin() {
        let net = NetworkAccess::default();
        let plain = net.fetch_with_policy(
            false,
            false,
            NetworkFetchRequest {
                url: "http://example.org/top.sp".into(),
                integrity: None,
                accept: None,
                purpose: "file".into(),
            },
        );
        assert!(matches!(
            plain,
            NetworkFetchResponse::Err { ok: false, kind: FetchErrorKind::NetworkDenied, origin: None, .. }
        ));

        let bad_purpose = net.fetch_with_policy(
            true,
            false,
            NetworkFetchRequest {
                url: "https://example.org/top.sp".into(),
                integrity: None,
                accept: None,
                purpose: "arbitrary-proxy".into(),
            },
        );
        assert!(matches!(
            bad_purpose,
            NetworkFetchResponse::Err { ok: false, kind: FetchErrorKind::NetworkDenied, origin: None, .. }
        ));
    }

    #[test]
    fn session_grant_allows_only_current_instance_and_verifies_integrity_and_404() {
        let body: &'static [u8] = b"* test\nR1 a 0 1k\n.end\n";
        let digest = hex(&sha256(body));
        let net = NetworkAccess::default();
        net.grant_session();

        // A fresh window's NetworkAccess never inherits session_allowed.
        assert!(!NetworkAccess::default().is_session_allowed());

        // 200 OK with matching integrity succeeds and returns base64 bytes.
        let (url, server) = serve_once("200 OK", "text/plain; charset=utf-8", body);
        let ok = net.fetch_with_policy(
            false,
            true,
            NetworkFetchRequest {
                url: url.clone(),
                integrity: Some(IntegrityArgs { sha256: Some(digest), size: Some(body.len() as u64) }),
                accept: Some("text/plain".into()),
                purpose: "file".into(),
            },
        );
        server.join().unwrap();
        assert_eq!(
            ok,
            NetworkFetchResponse::Ok {
                ok: true,
                bytes: encode_base64(body),
                content_type: Some("text/plain; charset=utf-8".into()),
                final_url: url,
            }
        );

        // Integrity mismatch maps strictly to integrity-mismatch.
        let (url, server) = serve_once("200 OK", "text/plain", body);
        let mismatch = net.fetch_with_policy(
            false,
            true,
            NetworkFetchRequest {
                url,
                integrity: Some(IntegrityArgs { sha256: Some("0".repeat(64)), size: None }),
                accept: None,
                purpose: "package".into(),
            },
        );
        server.join().unwrap();
        assert!(matches!(
            mismatch,
            NetworkFetchResponse::Err { ok: false, kind: FetchErrorKind::IntegrityMismatch, .. }
        ));

        // 404 maps strictly to not-found and forwards HTTP status.
        let (url, server) = serve_once("404 Not Found", "text/plain", b"missing");
        let missing = net.fetch_with_policy(
            false,
            true,
            NetworkFetchRequest { url, integrity: None, accept: None, purpose: "manifest".into() },
        );
        server.join().unwrap();
        assert!(matches!(
            missing,
            NetworkFetchResponse::Err { ok: false, kind: FetchErrorKind::NotFound, status: Some(404), .. }
        ));

        // 502 maps to fetch-failed and preserves status in serialized IPC JSON.
        let (url, server) = serve_once("502 Bad Gateway", "text/plain", b"bad gateway");
        let gateway = net.fetch_with_policy(
            false,
            true,
            NetworkFetchRequest { url, integrity: None, accept: None, purpose: "file".into() },
        );
        server.join().unwrap();
        assert!(matches!(
            gateway,
            NetworkFetchResponse::Err { ok: false, kind: FetchErrorKind::FetchFailed, status: Some(502), .. }
        ));
        let gateway_json = serde_json::to_value(&gateway).unwrap();
        assert_eq!(gateway_json.get("status").and_then(|v| v.as_u64()), Some(502));

        // Clearing the session grant immediately denies again.
        net.clear_session();
        let denied = net.fetch_with_policy(
            false,
            true,
            NetworkFetchRequest {
                url: "http://127.0.0.1:9/top.sp".into(),
                integrity: None,
                accept: None,
                purpose: "update".into(),
            },
        );
        assert!(matches!(
            denied,
            NetworkFetchResponse::Err {
                ok: false,
                kind: FetchErrorKind::NetworkDenied,
                origin: Some(ref o),
                ..
            } if o == "http://127.0.0.1:9"
        ));
    }
}
