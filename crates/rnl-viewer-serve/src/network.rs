//! Network permission belongs to a document, independently of the shared HTTP session key.
use std::collections::HashSet;
use std::sync::Mutex;

use base64::{engine::general_purpose::STANDARD, Engine};
use rnl_net::{FetchError, FetchResponse, Fetcher, IntegrityCheck, NetworkPolicy};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::settings::Settings;

const ACCESS: &str = "network-access";
const MAX_WINDOWS: usize = 128;

pub struct Network {
    windows: Mutex<HashSet<String>>,
    fetcher: Fetcher,
}

impl Default for Network {
    fn default() -> Self {
        Self { windows: Mutex::default(), fetcher: Fetcher::new(NetworkPolicy::allowed()) }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Integrity {
    sha256: Option<String>,
    size: Option<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fetch {
    url: String,
    integrity: Option<Integrity>,
    accept: Option<String>,
    purpose: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    scope: String,
}

pub fn denied(message: &str) -> Value {
    json!({"ok":false,"kind":"network-denied","message":message})
}

fn window_id(header: Option<&str>) -> Option<&str> {
    header.filter(|s| {
        s.len() == 36
            && s.bytes().enumerate().all(
                |(i, b)| {
                    if matches!(i, 8 | 13 | 18 | 23) {
                        b == b'-'
                    } else {
                        b.is_ascii_hexdigit()
                    }
                },
            )
    })
}

fn reply(result: Result<FetchResponse, FetchError>) -> Value {
    match result {
        Ok(r) => {
            let mut result = json!({"ok": true, "bytes": STANDARD.encode(r.bytes), "finalUrl": r.url});
            if let Some(content_type) = r.content_type {
                result["contentType"] = Value::String(content_type);
            }
            result
        }
        Err(e) => json!({"ok":false,"kind":e.kind.to_string(),"message":e.message}),
    }
}

impl Network {
    pub fn grant(&self, settings: &Settings, header: Option<&str>, grant: Grant) -> Result<Value, String> {
        match grant.scope.as_str() {
            "always" => settings.set(ACCESS.into(), Value::Bool(true))?,
            "session" => {
                let Some(id) = window_id(header) else {
                    return Ok(json!({"ok":false,"kind":"network-denied","message":"Missing window ID"}));
                };
                let mut windows = self.windows.lock().map_err(|e| e.to_string())?;
                if windows.len() >= MAX_WINDOWS && !windows.contains(id) {
                    return Ok(json!({"ok":false,"kind":"network-denied","message":"Too many window grants"}));
                }
                windows.insert(id.into());
            }
            _ => return Ok(denied("Unknown grant scope")),
        }
        Ok(json!({"ok":true}))
    }

    pub fn revoke(&self) {
        self.windows.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn fetch(&self, settings: &Settings, header: Option<&str>, request: Fetch) -> Value {
        if !matches!(request.purpose.as_str(), "file" | "package" | "manifest" | "update") {
            return denied("Unknown network request purpose");
        }
        let url = &request.url;
        let parsed = match self.fetcher.verify_policy_and_url(url) {
            Ok(parsed) => parsed,
            Err(e) => return reply(Err(e)),
        };
        if settings.values().get(ACCESS) != Some(&Value::Bool(true))
            && !window_id(header).is_some_and(|id| self.windows.lock().is_ok_and(|w| w.contains(id)))
        {
            return json!({"ok":false,"kind":"network-denied","message":"Network access is disabled",
                "origin":format!("{}://{}", parsed.scheme, parsed.host_header)});
        }
        let check = request.integrity.map(|i| IntegrityCheck { sha256: i.sha256, size: i.size });
        reply(self.fetcher.fetch_bytes_with_accept(url, check.as_ref(), request.accept.as_deref()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn absent_content_type_is_omitted() {
        let result = reply(Ok(FetchResponse {
            url: "https://example.org".into(),
            bytes: vec![],
            content_type: None,
            status: 200,
        }));
        assert_eq!(result["ok"], true);
        assert!(result.get("contentType").is_none());
    }

    #[test]
    fn controlled_fetch_preserves_bytes_and_distinguishes_failures() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::open(dir.path().join("settings.json")).unwrap();
        let mut network = Network::default();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let request = |size| {
            serde_json::from_value(json!({
                "url": url, "purpose":"package", "integrity":{"size":size}, "accept":"application/octet-stream"
            }))
            .unwrap()
        };
        settings.set(ACCESS.into(), Value::Bool(true)).unwrap();
        assert_eq!(network.fetch(&settings, None, request(2))["kind"], "network-denied");
        network.fetcher = Fetcher::new(NetworkPolicy::offline());
        assert_eq!(network.fetch(&settings, None, request(2))["kind"], "offline");

        // Only the test fetcher accepts this local HTTP fixture.
        network.fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true));
        let server = std::thread::spawn(move || {
            for status in ["200 OK", "200 OK", "404 Not Found", "500 Internal Server Error"] {
                let (mut socket, _) = listener.accept().unwrap();
                let mut input = BufReader::new(&socket);
                let mut head = String::new();
                while !head.ends_with("\r\n\r\n") {
                    assert_ne!(input.read_line(&mut head).unwrap(), 0);
                }
                assert!(head.to_ascii_lowercase().contains("accept: application/octet-stream"));
                write!(socket,"HTTP/1.1 {status}\r\nContent-Type: application/octet-stream\r\nContent-Length: 2\r\nConnection: close\r\n\r\n").unwrap();
                socket.write_all(&[0, 255]).unwrap();
            }
        });
        assert_eq!(
            network.fetch(&settings, None, request(2)),
            json!({
                "ok":true,"bytes":"AP8=","contentType":"application/octet-stream","finalUrl":url
            })
        );
        for kind in ["integrity-mismatch", "not-found", "fetch-failed"] {
            assert_eq!(network.fetch(&settings, None, request(3))["kind"], kind);
        }
        server.join().unwrap();
    }
}
