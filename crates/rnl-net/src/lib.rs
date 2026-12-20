//! Controlled HTTPS resource fetching for native RNL tools (`rnl-cli`, `rnl-viewer-serve`,
//! and the desktop viewer).
//!
//! Security invariants enforced on every request:
//! - Default-off (`NetworkMode::Disabled`); explicit opt-in required (`NetworkMode::Allowed`),
//!   with explicit `NetworkMode::Offline` taking precedence as a distinct error kind.
//! - HTTPS only by default; plain HTTP on loopback (`localhost`, `127.0.0.1`, `[::1]`,
//!   `*.localhost`) requires explicit `allow_loopback_http = true`.
//! - DNS is resolved once per hop and **every** resolved IP is checked against an SSRF blocklist
//!   (RFC 1918 private, loopback, link-local, cloud metadata `169.254.169.254` / `fd00:ec2::254`,
//!   CGNAT, NAT64, ULA, IPv4-mapped IPv6, multicast, unspecified) before connecting directly to
//!   the verified socket address (closing DNS-rebinding windows).
//! - Automatic HTTP redirects are disabled by default (`allow_redirects = false`); when enabled,
//!   every redirect hop re-validates scheme and address policy. Hosts authorize requests before calling this API.
//! - No cookies, credentials or `Referer` headers are ever sent.
//! - Hard per-file, decompressed gzip, session-total, timeout and concurrency limits.
//! - Five distinct structured error kinds: `not-found`, `network-denied`, `offline`,
//!   `integrity-mismatch`, and `fetch-failed`.

mod http;

use std::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use rnl_manifest::{is_loopback_host, normalize_sha256};
use rnl_runtime::numbering::{hex, sha256};
use rnl_runtime::source::MOST_FILE_BYTES;
use rustls::pki_types::CertificateDer;
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};

/// Default per-file download cap (32 MiB).
pub const DEFAULT_MAX_FILE_BYTES: usize = 32 * 1024 * 1024;
/// Default total bytes fetched across one [`Fetcher`] session (128 MiB).
pub const DEFAULT_MAX_TOTAL_BYTES: usize = 128 * 1024 * 1024;
/// Default maximum concurrent in-flight network requests.
pub const DEFAULT_MAX_CONCURRENCY: usize = 6;
/// Hard ceiling on redirect hops even when redirects are explicitly enabled.
pub const HARD_MAX_REDIRECTS: usize = 5;

/// Five structured error kinds distinguished across CLI, Local server and Desktop IPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FetchErrorKind {
    /// Server reported the resource does not exist (HTTP 404 or 410).
    NotFound,
    /// Local security policy denied the request (network disabled, SSRF blocked, disallowed scheme
    /// or redirect).
    NetworkDenied,
    /// Caller is running in explicit offline mode (`--offline` or offline archive).
    Offline,
    /// Downloaded bytes failed the manifest's expected `sha256` or `size` check.
    IntegrityMismatch,
    /// Transport, DNS, TLS, timeout, size/budget limit, HTTP 5xx/4xx, or response format error.
    FetchFailed,
}

impl fmt::Display for FetchErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = match self {
            Self::NotFound => "not-found",
            Self::NetworkDenied => "network-denied",
            Self::Offline => "offline",
            Self::IntegrityMismatch => "integrity-mismatch",
            Self::FetchFailed => "fetch-failed",
        };
        f.write_str(label)
    }
}

/// Structured error returned by [`Fetcher`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FetchError {
    pub kind: FetchErrorKind,
    pub url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    pub message: String,
}

impl FetchError {
    pub fn new(kind: FetchErrorKind, url: impl Into<String>, message: impl Into<String>) -> Self {
        Self { kind, url: url.into(), status: None, message: message.into() }
    }

    pub fn with_status(mut self, status: u16) -> Self {
        self.status = Some(status);
        self
    }
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} ({}): {}", self.kind, self.url, self.message)
    }
}

impl std::error::Error for FetchError {}

/// Coarse network access state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NetworkMode {
    /// Network access is turned off by default (returns [`FetchErrorKind::NetworkDenied`]).
    #[default]
    Disabled,
    /// Network access is explicitly enabled for this policy.
    Allowed,
    /// Explicit offline mode (returns [`FetchErrorKind::Offline`]).
    Offline,
}

/// Policy controlling every fetch performed by a [`Fetcher`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkPolicy {
    pub mode: NetworkMode,
    /// Explicitly allow `http://` and loopback IPs for local development / testing.
    pub allow_loopback_http: bool,
    /// Whether HTTP 3xx redirects may be followed (off by default).
    pub allow_redirects: bool,
    /// Maximum redirect hops when `allow_redirects` is true (clamped to [`HARD_MAX_REDIRECTS`]).
    pub max_redirects: usize,
    pub connect_timeout: Duration,
    pub read_timeout: Duration,
    pub total_timeout: Duration,
    /// Maximum uncompressed bytes accepted for a single resource (clamped to [`MOST_FILE_BYTES`]).
    pub max_file_bytes: usize,
    /// Aggregate body bytes being received or decoded. Compressed input
    /// and expanded output both count while retained. Released on return.
    pub max_in_flight_bytes: usize,
    /// Maximum cumulative bytes accepted across the lifetime of a [`Fetcher`].
    pub max_total_bytes: usize,
    /// Maximum simultaneous in-flight network requests.
    pub max_concurrency: usize,
    pub user_agent: String,
}

impl Default for NetworkPolicy {
    fn default() -> Self {
        Self {
            mode: NetworkMode::Disabled,
            allow_loopback_http: false,
            allow_redirects: false,
            max_redirects: 0,
            connect_timeout: Duration::from_secs(10),
            read_timeout: Duration::from_secs(20),
            total_timeout: Duration::from_secs(30),
            max_file_bytes: DEFAULT_MAX_FILE_BYTES,
            max_in_flight_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
            max_concurrency: DEFAULT_MAX_CONCURRENCY,
            user_agent: format!("rnl/{}", env!("CARGO_PKG_VERSION")),
        }
    }
}

impl NetworkPolicy {
    pub fn disabled() -> Self {
        Self::default()
    }

    pub fn offline() -> Self {
        Self { mode: NetworkMode::Offline, ..Self::default() }
    }

    pub fn allowed() -> Self {
        Self { mode: NetworkMode::Allowed, ..Self::default() }
    }

    pub fn with_loopback_http(mut self, allow: bool) -> Self {
        self.allow_loopback_http = allow;
        self
    }

    pub fn with_redirects(mut self, max_hops: usize) -> Self {
        self.allow_redirects = max_hops > 0;
        self.max_redirects = max_hops.min(HARD_MAX_REDIRECTS);
        self
    }

    pub fn with_max_file_bytes(mut self, bytes: usize) -> Self {
        self.max_file_bytes = bytes.min(MOST_FILE_BYTES);
        self
    }

    pub fn with_max_in_flight_bytes(mut self, bytes: usize) -> Self {
        self.max_in_flight_bytes = bytes;
        self
    }

    pub fn with_max_total_bytes(mut self, bytes: usize) -> Self {
        self.max_total_bytes = bytes;
        self
    }

    pub fn with_max_concurrency(mut self, max: usize) -> Self {
        self.max_concurrency = max.max(1);
        self
    }

    /// All three durations must be positive. Requests reject a zero timeout before DNS.
    pub fn with_timeouts(mut self, connect: Duration, read: Duration, total: Duration) -> Self {
        self.connect_timeout = connect;
        self.read_timeout = read;
        self.total_timeout = total;
        self
    }
}

/// Optional integrity constraints verified against fetched bytes before returning them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct IntegrityCheck {
    pub sha256: Option<String>,
    pub size: Option<u64>,
}

impl IntegrityCheck {
    pub fn is_empty(&self) -> bool {
        self.sha256.is_none() && self.size.is_none()
    }

    /// Verify `bytes` against declared `size` and/or `sha256`.
    pub fn verify(&self, url: &str, bytes: &[u8]) -> Result<(), FetchError> {
        if let Some(expected_size) = self.size {
            if bytes.len() as u64 != expected_size {
                return Err(FetchError::new(
                    FetchErrorKind::IntegrityMismatch,
                    url,
                    format!("expected {expected_size} bytes, got {}", bytes.len()),
                ));
            }
        }
        if let Some(expected_hash) = &self.sha256 {
            let expected = normalize_sha256(expected_hash, None).map_err(|_| {
                FetchError::new(
                    FetchErrorKind::IntegrityMismatch,
                    url,
                    format!("invalid expected SHA-256 digest {expected_hash:?}"),
                )
            })?;
            let actual = hex(&sha256(bytes));
            if actual != expected {
                return Err(FetchError::new(
                    FetchErrorKind::IntegrityMismatch,
                    url,
                    format!("SHA-256 mismatch: expected {expected}, got {actual}"),
                ));
            }
        }
        Ok(())
    }
}

/// Result of a successful fetch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FetchResponse {
    pub url: String,
    pub status: u16,
    pub content_type: Option<String>,
    pub bytes: Vec<u8>,
}

/// Parsed and validated HTTP/HTTPS URL components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    /// Request target (`path` + optional `?query`, always starting with `/`).
    pub target: String,
    /// Value for the HTTP `Host` header (omits default port 443/80).
    pub host_header: String,
    pub is_loopback: bool,
}

/// Parse an `http://` or `https://` URL strictly without external URL crates.
pub fn parse_url(raw: &str) -> Result<ParsedUrl, FetchError> {
    if raw.is_empty() || raw.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "URL contains control characters or spaces"));
    }
    let Some((scheme_raw, rest)) = raw.split_once("://") else {
        return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "URL must include an https:// scheme"));
    };
    let scheme = scheme_raw.to_ascii_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(FetchError::new(
            FetchErrorKind::NetworkDenied,
            raw,
            format!("unsupported URL scheme {scheme_raw:?}; only https:// is permitted"),
        ));
    }
    let without_fragment = rest.split('#').next().unwrap_or(rest);
    let authority_end = without_fragment.find(['/', '?']).unwrap_or(without_fragment.len());
    let authority = &without_fragment[..authority_end];
    let tail = &without_fragment[authority_end..];
    if authority.is_empty() {
        return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "URL is missing a host"));
    }
    if authority.contains('@') {
        return Err(FetchError::new(
            FetchErrorKind::NetworkDenied,
            raw,
            "URLs containing embedded user credentials are not permitted",
        ));
    }

    let (host, port_opt) = if let Some(after_bracket) = authority.strip_prefix('[') {
        let Some((ipv6, remainder)) = after_bracket.split_once(']') else {
            return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "malformed IPv6 host in URL"));
        };
        if ipv6.is_empty() || ipv6.parse::<Ipv6Addr>().is_err() {
            return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "invalid IPv6 address in URL"));
        }
        let port = if remainder.is_empty() {
            None
        } else if let Some(p) = remainder.strip_prefix(':') {
            let parsed = p
                .parse::<u16>()
                .ok()
                .filter(|&n| n > 0)
                .ok_or_else(|| FetchError::new(FetchErrorKind::NetworkDenied, raw, "invalid port in URL"))?;
            Some(parsed)
        } else {
            return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "malformed authority in URL"));
        };
        (format!("[{}]", ipv6.to_ascii_lowercase()), port)
    } else {
        let (h, port) = match authority.rsplit_once(':') {
            Some((h, p)) => {
                let parsed = p
                    .parse::<u16>()
                    .ok()
                    .filter(|&n| n > 0)
                    .ok_or_else(|| FetchError::new(FetchErrorKind::NetworkDenied, raw, "invalid port in URL"))?;
                (h, Some(parsed))
            }
            None => (authority, None),
        };
        if h.is_empty() || h.contains(':') || h.contains('[') || h.contains(']') {
            return Err(FetchError::new(FetchErrorKind::NetworkDenied, raw, "invalid host in URL"));
        }
        (h.to_ascii_lowercase(), port)
    };

    let default_port = if scheme == "https" { 443 } else { 80 };
    let port = port_opt.unwrap_or(default_port);
    let host_header = if port == default_port { host.clone() } else { format!("{host}:{port}") };
    let target = if tail.is_empty() {
        "/".to_string()
    } else if tail.starts_with('?') {
        format!("/{tail}")
    } else {
        tail.to_string()
    };
    let is_loopback = is_loopback_host(&host);
    Ok(ParsedUrl { scheme, host, port, target, host_header, is_loopback })
}

/// Resolve a `Location` header against the current URL.
pub(crate) fn resolve_redirect_url(current: &ParsedUrl, location: &str) -> Result<String, FetchError> {
    let loc = location.trim();
    if loc.is_empty() {
        return Err(FetchError::new(FetchErrorKind::FetchFailed, loc, "empty redirect Location header"));
    }
    if loc.starts_with('?') {
        let path = current.target.split('?').next().unwrap_or("/");
        return Ok(format!("{}://{}{path}{loc}", current.scheme, current.host_header));
    }
    if loc.split(['?', '#']).next().is_some_and(|path| path.contains("://")) {
        return Ok(loc.to_string());
    }
    if let Some(rest) = loc.strip_prefix("//") {
        return Ok(format!("{}://{rest}", current.scheme));
    }
    if loc.starts_with('/') {
        return Ok(format!("{}://{}{loc}", current.scheme, current.host_header));
    }
    let current_path = current.target.split('?').next().unwrap_or("/");
    let dir = match current_path.rfind('/') {
        Some(idx) => &current_path[..=idx],
        None => "/",
    };
    Ok(format!("{}://{}{dir}{loc}", current.scheme, current.host_header))
}

/// Return true if `ip` is blocked by SSRF protections.
///
/// Loopback addresses (`127.0.0.0/8`, `::1`, `::ffff:127.0.0.0/104`) are permitted **only** when
/// `allow_loopback` is true. Private, link-local, cloud metadata, CGNAT, NAT64, ULA, unspecified,
/// broadcast and multicast addresses are always blocked.
pub fn is_blocked_ip(ip: IpAddr, allow_loopback: bool) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_ipv4(v4, allow_loopback),
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ipv4(mapped, allow_loopback);
            }
            if v6.is_loopback() {
                return !allow_loopback;
            }
            if v6.is_unspecified() || v6.is_multicast() {
                return true;
            }
            let segs = v6.segments();
            // Unique local addresses fc00::/7 (includes fd00:ec2::254 AWS IMDSv2)
            if (segs[0] & 0xfe00) == 0xfc00 {
                return true;
            }
            // Link-local fe80::/10 and site-local fec0::/10
            if (segs[0] & 0xffc0) == 0xfe80 || (segs[0] & 0xffc0) == 0xfec0 {
                return true;
            }
            // NAT64 well-known 64:ff9b::/96 and local-use 64:ff9b:1::/48
            if segs[0] == 0x0064
                && segs[1] == 0xff9b
                && ((segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0) || segs[2] == 1)
            {
                return true;
            }
            // Discard prefix 100::/64
            if segs[0] == 0x0100 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 {
                return true;
            }
            // Documentation 2001:db8::/32
            if segs[0] == 0x2001 && segs[1] == 0x0db8 {
                return true;
            }
            // IPv4-compatible deprecated ::a.b.c.d
            if segs[0] == 0 && segs[1] == 0 && segs[2] == 0 && segs[3] == 0 && segs[4] == 0 && segs[5] == 0 {
                return true;
            }
            false
        }
    }
}

fn is_blocked_ipv4(v4: Ipv4Addr, allow_loopback: bool) -> bool {
    let [a, b, c, _] = v4.octets();
    if a == 127 {
        return !allow_loopback;
    }
    // 0.0.0.0/8 ("this network" / unspecified)
    if a == 0 {
        return true;
    }
    // RFC 1918 private: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16
    if a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168) {
        return true;
    }
    // RFC 6598 CGNAT / shared address space: 100.64.0.0/10
    if a == 100 && (64..=127).contains(&b) {
        return true;
    }
    // Link-local & cloud metadata (AWS/GCP/Azure 169.254.169.254): 169.254.0.0/16
    if a == 169 && b == 254 {
        return true;
    }
    // IETF protocol / TEST-NET / benchmarking
    if (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
    {
        return true;
    }
    // Multicast (224.0.0.0/4) and reserved / broadcast (240.0.0.0/4)
    a >= 224
}

/// Shared TLS configuration initialized once with Mozilla CA roots (`webpki-roots`) and optional
/// `SSL_CERT_FILE` PEM roots.
fn shared_tls_config() -> Result<Arc<ClientConfig>, String> {
    static CONFIG: OnceLock<Result<Arc<ClientConfig>, String>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            if let Ok(path) = std::env::var("SSL_CERT_FILE") {
                if !path.is_empty() {
                    if let Ok(bytes) = std::fs::read(&path) {
                        for cert in parse_pem_certs(&bytes) {
                            let _ = roots.add(cert);
                        }
                    }
                }
            }
            // `ring` is chosen over `aws-lc-rs` so static musl and Windows `+crt-static` builds
            // link cleanly without requiring CMake or NASM.
            #[allow(deprecated)]
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .map_err(|e| format!("TLS protocol initialization failed: {e}"))?
                .with_root_certificates(roots)
                .with_no_client_auth();
            Ok(Arc::new(config))
        })
        .clone()
}

/// Minimal PEM `CERTIFICATE` block extractor so optional `SSL_CERT_FILE` requires no extra crate.
fn parse_pem_certs(pem: &[u8]) -> Vec<CertificateDer<'static>> {
    use rustls::pki_types::pem::PemObject;
    CertificateDer::pem_slice_iter(pem).flatten().collect()
}

fn reserve(used: &AtomicUsize, amount: usize, limit: usize, url: &str, kind: &str) -> Result<(), FetchError> {
    let mut current = used.load(Ordering::Relaxed);
    loop {
        let Some(next) = current.checked_add(amount).filter(|&n| n <= limit) else {
            return Err(FetchError::new(
                FetchErrorKind::FetchFailed,
                url,
                format!("{kind} limit of {limit} bytes exceeded"),
            ));
        };
        match used.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return Ok(()),
            Err(actual) => current = actual,
        }
    }
}

struct Semaphore {
    in_flight: Mutex<usize>,
    limit: usize,
    ready: Condvar,
}

impl Semaphore {
    fn new(limit: usize) -> Self {
        Self { in_flight: Mutex::new(0), limit: limit.max(1), ready: Condvar::new() }
    }

    fn acquire(self: &Arc<Self>, fetcher: &Fetcher, url: &str, deadline: Instant) -> Result<Permit, FetchError> {
        let mut count = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            let wait = fetcher.remaining(url, deadline)?;
            if *count < self.limit {
                *count += 1;
                return Ok(Permit { sem: self.clone() });
            }
            count = self.ready.wait_timeout(count, wait).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

struct Permit {
    sem: Arc<Semaphore>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut count = self.sem.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        *count = count.saturating_sub(1);
        self.sem.ready.notify_one();
    }
}

/// Thread-safe controlled HTTPS fetcher enforcing [`NetworkPolicy`] and cumulative byte budgets.
#[derive(Clone)]
pub struct Fetcher {
    policy: NetworkPolicy,
    total_bytes: Arc<AtomicUsize>,
    active_bytes: Arc<AtomicUsize>,
    cancelled: Arc<AtomicBool>,
    semaphore: Arc<Semaphore>,
}

pub(crate) struct BodyBudget<'a> {
    fetcher: &'a Fetcher,
    held: usize,
    url: &'a str,
    deadline: Instant,
}

impl BodyBudget<'_> {
    fn reserve(&mut self, n: usize) -> Result<(), FetchError> {
        self.fetcher.remaining(self.url, self.deadline)?;
        let limit = self.fetcher.policy.max_in_flight_bytes;
        reserve(&self.fetcher.active_bytes, n, limit, self.url, "in-flight byte")?;
        self.held += n;
        Ok(())
    }
}
impl Drop for BodyBudget<'_> {
    fn drop(&mut self) {
        self.fetcher.active_bytes.fetch_sub(self.held, Ordering::Relaxed);
    }
}

impl Fetcher {
    pub fn new(policy: NetworkPolicy) -> Self {
        let semaphore = Arc::new(Semaphore::new(policy.max_concurrency));
        Self { policy, semaphore, total_bytes: Arc::default(), active_bytes: Arc::default(), cancelled: Arc::default() }
    }

    /// Permanently cancel this session, including queued calls and clones.
    /// OS resolver/socket operations may finish later, still holding their slot.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.semaphore.ready.notify_all();
    }

    pub fn in_flight_bytes(&self) -> usize {
        self.active_bytes.load(Ordering::Relaxed)
    }

    fn remaining(&self, url: &str, deadline: Instant) -> Result<Duration, FetchError> {
        if self.cancelled.load(Ordering::Acquire) {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, url, "request cancelled"));
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, url, "request timed out"));
        }
        Ok(left.min(Duration::from_millis(25)))
    }

    fn deadline(&self) -> Instant {
        let now = Instant::now();
        now.checked_add(self.policy.total_timeout).unwrap_or(now)
    }

    pub fn policy(&self) -> &NetworkPolicy {
        &self.policy
    }

    pub fn total_bytes_fetched(&self) -> usize {
        self.total_bytes.load(Ordering::Relaxed)
    }

    /// Check policy mode and URL scheme without touching DNS or sockets.
    pub fn verify_policy_and_url(&self, raw_url: &str) -> Result<ParsedUrl, FetchError> {
        match self.policy.mode {
            NetworkMode::Offline => {
                return Err(FetchError::new(
                    FetchErrorKind::Offline,
                    raw_url,
                    "offline mode is active; remote resources cannot be fetched",
                ));
            }
            NetworkMode::Disabled => {
                return Err(FetchError::new(
                    FetchErrorKind::NetworkDenied,
                    raw_url,
                    "network access is disabled by default; enable network access to fetch remote resources",
                ));
            }
            NetworkMode::Allowed => {}
        }
        let parsed = parse_url(raw_url)?;
        if parsed.scheme == "http" && !(self.policy.allow_loopback_http && parsed.is_loopback) {
            return Err(FetchError::new(
                FetchErrorKind::NetworkDenied,
                raw_url,
                "plain HTTP is not permitted; use https://",
            ));
        }
        Ok(parsed)
    }

    /// Reserve `additional` bytes against the cumulative session byte budget.
    fn reserve_bytes(&self, url: &str, additional: usize) -> Result<(), FetchError> {
        reserve(&self.total_bytes, additional, self.policy.max_total_bytes, url, "total network download")
    }

    /// Fetch raw bytes from `url`, optionally verifying `sha256` and `size`.
    pub fn fetch_bytes(&self, url: &str, integrity: Option<&IntegrityCheck>) -> Result<FetchResponse, FetchError> {
        self.fetch_bytes_with_accept(url, integrity, None)
    }

    /// Fetch raw bytes from `url` with an explicit `Accept` header (e.g. GitHub JSON API).
    pub fn fetch_bytes_with_accept(
        &self,
        url: &str,
        integrity: Option<&IntegrityCheck>,
        accept: Option<&str>,
    ) -> Result<FetchResponse, FetchError> {
        self.fetch_until(url, integrity, accept, self.deadline())
    }

    /// Apply an absolute deadline (also bounded by the per-request policy)
    /// across queueing, DNS, connection, redirects, body and integrity.
    pub fn fetch_until(
        &self,
        url: &str,
        integrity: Option<&IntegrityCheck>,
        accept: Option<&str>,
        deadline: Instant,
    ) -> Result<FetchResponse, FetchError> {
        use std::sync::mpsc::{sync_channel, RecvTimeoutError};
        let deadline = deadline.min(self.deadline());
        self.verify_policy_and_url(url)?;
        if [self.policy.connect_timeout, self.policy.read_timeout, self.policy.total_timeout].contains(&Duration::ZERO)
        {
            return Err(FetchError::new(
                FetchErrorKind::FetchFailed,
                url,
                "connect, read and total timeouts must be positive",
            ));
        }
        if self.policy.user_agent.chars().chain(accept.unwrap_or_default().chars()).any(char::is_control) {
            return Err(FetchError::new(FetchErrorKind::NetworkDenied, url, "invalid HTTP header value"));
        }
        let permit = self.semaphore.acquire(self, url, deadline)?;
        // Blocking system DNS has no portable timeout. Keep the permit on
        // the worker so even abandoned calls cannot exceed the session cap.
        let (tx, rx) = sync_channel(1);
        let worker = self.clone();
        let target = url.to_owned();
        let header = accept.map(str::to_owned);
        std::thread::Builder::new()
            .spawn(move || {
                let _permit = permit;
                let _ = tx.send(http::fetch(&worker, &target, header.as_deref(), deadline));
            })
            .map_err(|e| FetchError::new(FetchErrorKind::FetchFailed, url, e.to_string()))?;
        let response = loop {
            match rx.recv_timeout(self.remaining(url, deadline)?) {
                Ok(result) => {
                    // Cancellation or the total deadline can race an OS error.
                    self.remaining(url, deadline)?;
                    break result?;
                }
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(FetchError::new(FetchErrorKind::FetchFailed, url, "download worker stopped"))
                }
            }
        };
        self.reserve_bytes(url, response.bytes.len())?;
        if let Some(check) = integrity {
            check.verify(&response.url, &response.bytes)?;
        }
        self.remaining(url, deadline)?;
        Ok(response)
    }

    /// Fetch UTF-8 (with optional BOM stripped) or Latin-1 text from `url`, matching `rnl_files::codec::decode`.
    pub fn fetch_text(&self, url: &str, integrity: Option<&IntegrityCheck>) -> Result<String, FetchError> {
        let response = self.fetch_bytes(url, integrity)?;
        Ok(decode_text(&response.bytes))
    }

    /// Fetch multiple URLs concurrently, bounded by [`NetworkPolicy::max_concurrency`] and
    /// [`NetworkPolicy::max_total_bytes`], preserving request order in the returned vector.
    pub fn fetch_many(&self, requests: &[(String, Option<IntegrityCheck>)]) -> Vec<Result<FetchResponse, FetchError>> {
        let deadline = self.deadline();
        if requests.is_empty() {
            return Vec::new();
        }
        if requests.len() == 1 || self.policy.max_concurrency <= 1 {
            return requests.iter().map(|(u, c)| self.fetch_until(u, c.as_ref(), None, deadline)).collect();
        }
        let next_idx = AtomicUsize::new(0);
        let results: Mutex<Vec<Option<Result<FetchResponse, FetchError>>>> =
            Mutex::new((0..requests.len()).map(|_| None).collect());
        let workers = self.policy.max_concurrency.min(requests.len());
        std::thread::scope(|s| {
            for _ in 0..workers {
                s.spawn(|| loop {
                    let i = next_idx.fetch_add(1, Ordering::Relaxed);
                    if i >= requests.len() {
                        break;
                    }
                    let (ref url, ref check) = requests[i];
                    let res = self.fetch_until(url, check.as_ref(), None, deadline);
                    results.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(res);
                });
            }
        });
        results.into_inner().unwrap_or_else(|e| e.into_inner()).into_iter().map(|o| o.unwrap()).collect()
    }
}

/// Decode bytes as UTF-8 (stripping one leading BOM) or Latin-1, matching `rnl_files::codec::decode`.
pub fn decode_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.strip_prefix('\u{feff}').unwrap_or(s).to_string(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

/// Whether a string looks like an HTTP(S) URL.
pub fn is_http_url(s: &str) -> bool {
    let bytes = s.trim_start().as_bytes();
    [b"http://".as_slice(), b"https://"]
        .iter()
        .any(|prefix| bytes.get(..prefix.len()).is_some_and(|b| b.eq_ignore_ascii_case(prefix)))
}

#[cfg(test)]
mod tests {
    #[test]
    fn zero_timeouts_fail_before_connecting() {
        use super::{Duration, Fetcher, NetworkPolicy};
        let t = Duration::from_secs(1);
        let zero = Duration::ZERO;
        for (connect, read, total) in [(zero, t, t), (t, zero, t), (t, t, zero)] {
            let fetcher = Fetcher::new(NetworkPolicy::allowed().with_timeouts(connect, read, total));
            let err = fetcher.fetch_bytes("https://example.invalid/file", None).unwrap_err();
            assert!(err.message.contains("timeouts must be positive"), "{err}");
        }
    }

    #[test]
    fn redirect_replaces_only_the_specified_url_parts() {
        let current = super::parse_url("https://example.org:8443/lib/top.sp?v=1").unwrap();
        for (location, target) in [
            ("?v=2", "/lib/top.sp?v=2"),
            ("?next=https://example.org", "/lib/top.sp?next=https://example.org"),
            ("sub/cell.sp", "/lib/sub/cell.sp"),
            ("/cell.sp", "/cell.sp"),
        ] {
            assert_eq!(
                super::resolve_redirect_url(&current, location).unwrap(),
                format!("https://example.org:8443{target}")
            );
        }
    }
}
