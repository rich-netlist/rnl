//! Minimal, hardened HTTP/1.1 client over `TcpStream` + `rustls` with resolved-IP SSRF checks,
//! streaming size caps, bounded gzip decompression and opt-in hop-by-hop redirect validation.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

use flate2::read::MultiGzDecoder;
use rnl_runtime::source::MOST_FILE_BYTES;
use rustls::pki_types::ServerName;
use rustls::{ClientConnection, StreamOwned};

use crate::{
    is_blocked_ip, resolve_redirect_url, shared_tls_config, FetchError, FetchErrorKind, FetchResponse, Fetcher,
    ParsedUrl, HARD_MAX_REDIRECTS,
};

const MAX_HEADER_BYTES: usize = 64 * 1024;
const MAX_HEADERS: usize = 128;

pub(crate) fn fetch(
    fetcher: &Fetcher,
    initial_url: &str,
    mut accept: Option<&str>,
    deadline: Instant,
) -> Result<FetchResponse, FetchError> {
    let policy = fetcher.policy();

    let max_hops = if policy.allow_redirects { policy.max_redirects.min(HARD_MAX_REDIRECTS) } else { 0 };

    let mut current_url = initial_url.to_string();
    let mut hops = 0usize;

    loop {
        fetcher.remaining(&current_url, deadline)?;
        let parsed = fetcher.verify_policy_and_url(&current_url)?;
        let outcome = fetch_one_hop(fetcher, &current_url, &parsed, accept, deadline)?;
        match outcome {
            HopOutcome::Response(resp) => return Ok(resp),
            HopOutcome::Redirect { status, location } => {
                if !policy.allow_redirects {
                    return Err(FetchError::new(
                        FetchErrorKind::NetworkDenied,
                        &current_url,
                        format!("HTTP {status} redirect to {location:?} is blocked by policy"),
                    )
                    .with_status(status));
                }
                if hops >= max_hops {
                    return Err(FetchError::new(
                        FetchErrorKind::FetchFailed,
                        &current_url,
                        format!("exceeded maximum redirect limit ({max_hops})"),
                    )
                    .with_status(status));
                }
                current_url = resolve_redirect_url(&parsed, &location)?;
                if changes_origin(fetcher, &parsed, &current_url)? {
                    accept = None;
                }
                hops += 1;
            }
        }
    }
}

fn changes_origin(fetcher: &Fetcher, current: &ParsedUrl, url: &str) -> Result<bool, FetchError> {
    let next = fetcher.verify_policy_and_url(url)?;
    if current.scheme == "https" && next.scheme != "https" {
        return Err(FetchError::new(FetchErrorKind::NetworkDenied, url, "HTTPS downgrade is forbidden"));
    }
    Ok(current.scheme != next.scheme || current.host != next.host || current.port != next.port)
}

enum HopOutcome {
    Response(FetchResponse),
    Redirect { status: u16, location: String },
}

// Blocking sockets report an expired read/write timer as WouldBlock on
// some systems and TimedOut on others. TLS also forwards those I/O errors.
fn io_failure(url: &str, operation: &str, error: io::Error) -> FetchError {
    let message = match error.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "request timed out".to_string(),
        _ => format!("{operation}: {error}"),
    };
    FetchError::new(FetchErrorKind::FetchFailed, url, message)
}

fn remaining_timeout(deadline: Instant, cap: Duration, url: &str) -> Result<Duration, FetchError> {
    let Some(left) = deadline.checked_duration_since(Instant::now()) else {
        return Err(FetchError::new(FetchErrorKind::FetchFailed, url, "request timed out"));
    };
    if left.is_zero() {
        return Err(FetchError::new(FetchErrorKind::FetchFailed, url, "request timed out"));
    }
    Ok(left.min(cap))
}

fn resolve_and_verify_addrs(
    fetcher: &Fetcher,
    raw_url: &str,
    parsed: &ParsedUrl,
) -> Result<Vec<SocketAddr>, FetchError> {
    let host_unbracketed = parsed.host.trim_start_matches('[').trim_end_matches(']');
    let addrs: Vec<SocketAddr> = (host_unbracketed, parsed.port)
        .to_socket_addrs()
        .map_err(|e| io_failure(raw_url, "DNS resolution failed", e))?
        .collect();
    if addrs.is_empty() {
        return Err(FetchError::new(
            FetchErrorKind::FetchFailed,
            raw_url,
            format!("DNS resolution returned no addresses for {}", parsed.host),
        ));
    }
    let allow_loopback = fetcher.policy().allow_loopback_http && parsed.is_loopback;
    for addr in &addrs {
        if is_blocked_ip(addr.ip(), allow_loopback) {
            return Err(FetchError::new(
                FetchErrorKind::NetworkDenied,
                raw_url,
                format!("connection to {} ({}) is blocked by private/loopback network policy", parsed.host, addr.ip()),
            ));
        }
    }
    Ok(addrs)
}

fn connect_verified(
    addrs: &[SocketAddr],
    raw_url: &str,
    connect_cap: Duration,
    read_cap: Duration,
    deadline: Instant,
) -> Result<TcpStream, FetchError> {
    let mut last_err: Option<io::Error> = None;
    for addr in addrs {
        let timeout = remaining_timeout(deadline, connect_cap, raw_url)?;
        match TcpStream::connect_timeout(addr, timeout) {
            Ok(stream) => {
                let rw_timeout = remaining_timeout(deadline, read_cap, raw_url)?;
                stream
                    .set_read_timeout(Some(rw_timeout))
                    .map_err(|e| io_failure(raw_url, "setting read timeout", e))?;
                stream
                    .set_write_timeout(Some(rw_timeout))
                    .map_err(|e| io_failure(raw_url, "setting write timeout", e))?;
                let _ = stream.set_nodelay(true);
                return Ok(stream);
            }
            Err(e) => last_err = Some(e),
        }
    }
    Err(io_failure(raw_url, "could not connect", last_err.unwrap_or_else(|| io::Error::other("no reachable address"))))
}

fn fetch_one_hop(
    fetcher: &Fetcher,
    raw_url: &str,
    parsed: &ParsedUrl,
    accept: Option<&str>,
    deadline: Instant,
) -> Result<HopOutcome, FetchError> {
    let policy = fetcher.policy();
    let addrs = resolve_and_verify_addrs(fetcher, raw_url, parsed)?;
    fetcher.remaining(raw_url, deadline)?;
    let stream = connect_verified(&addrs, raw_url, policy.connect_timeout, policy.read_timeout, deadline)?;

    if parsed.scheme == "https" {
        let tls_config = shared_tls_config().map_err(|e| FetchError::new(FetchErrorKind::FetchFailed, raw_url, e))?;
        let host_unbracketed = parsed.host.trim_start_matches('[').trim_end_matches(']');
        let server_name = ServerName::try_from(host_unbracketed.to_string()).map_err(|_| {
            FetchError::new(FetchErrorKind::NetworkDenied, raw_url, format!("invalid TLS server name {}", parsed.host))
        })?;
        let conn = ClientConnection::new(tls_config, server_name)
            .map_err(|e| FetchError::new(FetchErrorKind::FetchFailed, raw_url, format!("TLS setup failed: {e}")))?;
        let mut tls = StreamOwned::new(conn, stream);
        exchange_http(fetcher, &mut tls, raw_url, parsed, accept, deadline)
    } else {
        let mut plain = stream;
        exchange_http(fetcher, &mut plain, raw_url, parsed, accept, deadline)
    }
}

fn exchange_http<S: Read + Write>(
    fetcher: &Fetcher,
    stream: &mut S,
    raw_url: &str,
    parsed: &ParsedUrl,
    accept: Option<&str>,
    deadline: Instant,
) -> Result<HopOutcome, FetchError> {
    let policy = fetcher.policy();
    fetcher.remaining(raw_url, deadline)?;
    let accept_val = accept.unwrap_or("*/*");
    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: {}\r\nAccept: {}\r\nAccept-Encoding: gzip\r\nConnection: close\r\n\r\n",
        parsed.target, parsed.host_header, policy.user_agent, accept_val
    );
    stream
        .write_all(request.as_bytes())
        .and_then(|_| stream.flush())
        .map_err(|e| io_failure(raw_url, "request write failed", e))?;

    let mut reader = BufReader::new(stream);
    let (status, headers) = read_response_head(&mut reader, raw_url, deadline)?;

    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let location = header_value(&headers, "location").unwrap_or_default().to_string();
        return Ok(HopOutcome::Redirect { status, location });
    }
    if matches!(status, 404 | 410) {
        return Err(FetchError::new(
            FetchErrorKind::NotFound,
            raw_url,
            format!("remote resource not found (HTTP {status})"),
        )
        .with_status(status));
    }
    if !(200..300).contains(&status) {
        return Err(FetchError::new(
            FetchErrorKind::FetchFailed,
            raw_url,
            format!("remote server returned HTTP {status}"),
        )
        .with_status(status));
    }

    let max_file = policy.max_file_bytes.min(MOST_FILE_BYTES);
    let content_type = header_value(&headers, "content-type").map(String::from);
    let mut budget = crate::BodyBudget { fetcher, held: 0, url: raw_url, deadline };
    let mut encodings = headers.iter().filter(|(k, _)| k.eq_ignore_ascii_case("content-encoding"));
    let encoding = encodings.next().map_or("identity", |(_, v)| v.trim());
    let is_gzip = encoding.eq_ignore_ascii_case("gzip");
    if encodings.next().is_some() || !(is_gzip || encoding.eq_ignore_ascii_case("identity")) {
        return Err(FetchError::new(
            FetchErrorKind::FetchFailed,
            raw_url,
            "unsupported Content-Encoding (expected identity or gzip)",
        ));
    }
    let is_chunked = match header_value(&headers, "transfer-encoding") {
        None => false,
        Some(v) if v.trim().eq_ignore_ascii_case("chunked") => true,
        _ => return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "unsupported Transfer-Encoding")),
    };
    let wire_bytes = if is_chunked {
        read_chunked_body(&mut reader, raw_url, max_file, deadline, &mut budget)?
    } else if let Some(cl_raw) = header_value(&headers, "content-length") {
        let cl: usize = cl_raw.trim().parse().map_err(|_| {
            FetchError::new(FetchErrorKind::FetchFailed, raw_url, format!("invalid Content-Length header {cl_raw:?}"))
        })?;
        if cl > max_file {
            return Err(FetchError::new(
                FetchErrorKind::FetchFailed,
                raw_url,
                format!("remote resource is {cl} bytes, exceeding the {max_file}-byte limit"),
            ));
        }
        let mut out = Vec::new();
        read_exact_bounded(&mut reader, cl, &mut out, &mut budget)?;
        out
    } else {
        read_to_eof_bounded(&mut reader, max_file, &mut budget)?
    };

    let bytes = if is_gzip {
        read_to_eof_bounded(&mut MultiGzDecoder::new(wire_bytes.as_slice()), max_file, &mut budget)?
    } else {
        wire_bytes
    };
    Ok(HopOutcome::Response(FetchResponse { url: raw_url.to_string(), status, content_type, bytes }))
}

fn read_line_bounded<R: BufRead>(
    reader: &mut R,
    raw_url: &str,
    max_len: usize,
    deadline: Instant,
) -> Result<String, FetchError> {
    if Instant::now() >= deadline {
        return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "request timed out"));
    }
    let mut buf = Vec::new();
    let mut total = 0usize;
    loop {
        let available = reader.fill_buf().map_err(|e| io_failure(raw_url, "failed reading response", e))?;
        if available.is_empty() {
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            let take = pos + 1;
            total += take;
            if total > max_len {
                return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "response header line too long"));
            }
            buf.extend_from_slice(&available[..take]);
            reader.consume(take);
            break;
        }
        total += available.len();
        if total > max_len {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "response header line too long"));
        }
        buf.extend_from_slice(available);
        let consumed = available.len();
        reader.consume(consumed);
    }
    let s = String::from_utf8(buf)
        .map_err(|_| FetchError::new(FetchErrorKind::FetchFailed, raw_url, "response header is not valid UTF-8"))?;
    Ok(s)
}

fn read_response_head<R: BufRead>(
    reader: &mut R,
    raw_url: &str,
    deadline: Instant,
) -> Result<(u16, Vec<(String, String)>), FetchError> {
    let status_line = read_line_bounded(reader, raw_url, 8192, deadline)?;
    if status_line.is_empty() {
        return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "empty response from remote server"));
    }
    let mut parts = status_line.split_whitespace();
    let version = parts.next().unwrap_or("");
    if !version.starts_with("HTTP/1.") {
        return Err(FetchError::new(
            FetchErrorKind::FetchFailed,
            raw_url,
            format!("unexpected HTTP response status line: {}", status_line.trim()),
        ));
    }
    let status: u16 = parts
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| FetchError::new(FetchErrorKind::FetchFailed, raw_url, "malformed HTTP status code"))?;

    let mut headers = Vec::new();
    let mut header_bytes = status_line.len();
    loop {
        let line = read_line_bounded(reader, raw_url, MAX_HEADER_BYTES - header_bytes.min(MAX_HEADER_BYTES), deadline)?;
        if line == "\r\n" || line == "\n" || line.is_empty() {
            break;
        }
        header_bytes += line.len();
        if header_bytes > MAX_HEADER_BYTES || headers.len() >= MAX_HEADERS {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "HTTP response headers exceed limit"));
        }
        if let Some((k, v)) = line.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    Ok((status, headers))
}

fn header_value<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers.iter().rev().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

fn read_exact_bounded(
    reader: &mut impl Read,
    len: usize,
    out: &mut Vec<u8>,
    budget: &mut crate::BodyBudget<'_>,
) -> Result<(), FetchError> {
    budget.reserve(len)?;
    let start = out.len();
    out.resize(start + len, 0);
    let mut rest = &mut out[start..];
    while !rest.is_empty() {
        budget.fetcher.remaining(budget.url, budget.deadline)?;
        let n = reader.read(rest).map_err(|e| io_failure(budget.url, "failed reading body", e))?;
        if n == 0 {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, budget.url, "connection closed early"));
        }
        rest = &mut rest[n..];
    }
    Ok(())
}

fn read_to_eof_bounded(
    reader: &mut impl Read,
    max_bytes: usize,
    budget: &mut crate::BodyBudget<'_>,
) -> Result<Vec<u8>, FetchError> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        budget.fetcher.remaining(budget.url, budget.deadline)?;
        let n = reader.read(&mut chunk).map_err(|e| io_failure(budget.url, "failed reading body", e))?;
        if n == 0 {
            return Ok(out);
        }
        if out.len() + n > max_bytes {
            return Err(FetchError::new(
                FetchErrorKind::FetchFailed,
                budget.url,
                format!("response exceeds the {max_bytes}-byte limit"),
            ));
        }
        budget.reserve(n)?;
        out.extend_from_slice(&chunk[..n]);
    }
}

fn read_chunked_body<R: BufRead>(
    reader: &mut R,
    raw_url: &str,
    max_bytes: usize,
    deadline: Instant,
    budget: &mut crate::BodyBudget<'_>,
) -> Result<Vec<u8>, FetchError> {
    let mut out = Vec::new();
    loop {
        let size_line = read_line_bounded(reader, raw_url, 1024, deadline)?;
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_len = usize::from_str_radix(size_hex, 16).map_err(|_| {
            FetchError::new(FetchErrorKind::FetchFailed, raw_url, format!("malformed chunked size {size_hex:?}"))
        })?;
        if chunk_len == 0 {
            // Drain optional trailing headers until blank line.
            loop {
                let trailer = read_line_bounded(reader, raw_url, 4096, deadline)?;
                if trailer == "\r\n" || trailer == "\n" || trailer.is_empty() {
                    break;
                }
            }
            break;
        }
        if out.len().saturating_add(chunk_len) > max_bytes {
            return Err(FetchError::new(
                FetchErrorKind::FetchFailed,
                raw_url,
                format!("chunked response exceeds the {max_bytes}-byte limit"),
            ));
        }
        read_exact_bounded(reader, chunk_len, &mut out, budget)?;
        let crlf = read_line_bounded(reader, raw_url, 8, deadline)?;
        if crlf != "\r\n" && crlf != "\n" {
            return Err(FetchError::new(FetchErrorKind::FetchFailed, raw_url, "malformed chunked terminator"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NetworkPolicy;

    #[test]
    fn ordinary_io_failures_keep_the_operation_and_cause() {
        let e = io_failure("https://example.org", "setting read timeout", io::Error::other("socket unavailable"));
        assert_eq!(e.kind, FetchErrorKind::FetchFailed);
        assert_eq!(e.message, "setting read timeout: socket unavailable");
    }

    #[test]
    fn socket_timeouts_have_the_same_diagnostic_on_all_platforms() {
        for kind in [io::ErrorKind::WouldBlock, io::ErrorKind::TimedOut] {
            let error = io_failure("https://example.org", "read", io::Error::from(kind));
            assert_eq!(error.message, "request timed out");
        }
    }

    #[test]
    fn a_redirect_cannot_downgrade_even_to_an_allowed_loopback_endpoint() {
        let fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_redirects(2));
        let current = fetcher.verify_policy_and_url("https://localhost/a").unwrap();
        assert!(!changes_origin(&fetcher, &current, "https://localhost:443/b").unwrap());
        assert!(changes_origin(&fetcher, &current, "https://localhost:8443/b").unwrap());
        let err = changes_origin(&fetcher, &current, "http://localhost/b").unwrap_err();
        assert_eq!(err.kind, FetchErrorKind::NetworkDenied);
        assert!(err.message.contains("downgrade"));
    }
}
