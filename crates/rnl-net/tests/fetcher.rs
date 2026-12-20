use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpListener};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use flate2::write::GzEncoder;
use flate2::Compression;
use rnl_net::{is_blocked_ip, parse_url, FetchErrorKind, Fetcher, IntegrityCheck, NetworkPolicy};
use rnl_runtime::numbering::{hex, sha256};

fn spawn_test_server(
    handler: impl Fn(String) -> Vec<u8> + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let count_clone = count.clone();
    let handler = Arc::new(handler);
    let handle = thread::spawn(move || {
        listener.set_nonblocking(false).unwrap();
        // Serve up to 32 connections or until the test exits.
        for _ in 0..32 {
            let Ok((mut stream, _)) = listener.accept() else { break };
            count_clone.fetch_add(1, Ordering::Relaxed);
            let h = handler.clone();
            thread::spawn(move || {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let resp = h(req);
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            });
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), count, handle)
}

#[test]
fn default_disabled_and_offline_return_distinct_error_kinds() {
    let disabled = Fetcher::new(NetworkPolicy::disabled());
    let err = disabled.fetch_bytes("https://example.com/a.sp", None).unwrap_err();
    assert_eq!(err.kind, FetchErrorKind::NetworkDenied);

    let offline = Fetcher::new(NetworkPolicy::offline());
    let err = offline.fetch_bytes("https://example.com/a.sp", None).unwrap_err();
    assert_eq!(err.kind, FetchErrorKind::Offline);
}

#[test]
fn url_validation_rejects_plain_http_userinfo_and_control_chars() {
    let allowed = Fetcher::new(NetworkPolicy::allowed());
    assert_eq!(allowed.fetch_bytes("http://example.com/a.sp", None).unwrap_err().kind, FetchErrorKind::NetworkDenied);
    assert_eq!(
        allowed.fetch_bytes("http://127.0.0.1:8080/a.sp", None).unwrap_err().kind,
        FetchErrorKind::NetworkDenied
    );
    assert_eq!(
        allowed.fetch_bytes("https://user:pass@example.com/a.sp", None).unwrap_err().kind,
        FetchErrorKind::NetworkDenied
    );
    assert_eq!(
        allowed.fetch_bytes("https://example.com/a\r\nb.sp", None).unwrap_err().kind,
        FetchErrorKind::NetworkDenied
    );
    assert_eq!(parse_url("file:///etc/passwd").unwrap_err().kind, FetchErrorKind::NetworkDenied);
}

#[test]
fn ssrf_ip_blocklist_blocks_private_metadata_nat64_and_mapped_ipv6() {
    let always_blocked: &[IpAddr] = &[
        IpAddr::V4(Ipv4Addr::new(0, 0, 0, 0)),
        IpAddr::V4(Ipv4Addr::new(10, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(100, 64, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254)),
        IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(172, 31, 255, 254)),
        IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1)),
        IpAddr::V4(Ipv4Addr::new(224, 0, 0, 1)),
        IpAddr::V4(Ipv4Addr::new(255, 255, 255, 255)),
        IpAddr::V4(Ipv4Addr::new(240, 0, 0, 1)),
        IpAddr::V6("ff02::1".parse().unwrap()),
        IpAddr::V6("::ffff:100.127.255.255".parse().unwrap()),
        IpAddr::V6(Ipv6Addr::UNSPECIFIED),
        IpAddr::V6("fe80::1".parse().unwrap()),
        IpAddr::V6("fc00::1".parse().unwrap()),
        IpAddr::V6("fd00:ec2::254".parse().unwrap()),
        IpAddr::V6("::ffff:169.254.169.254".parse().unwrap()),
        IpAddr::V6("::ffff:10.0.0.1".parse().unwrap()),
        IpAddr::V6("64:ff9b::10.0.0.1".parse().unwrap()),
    ];
    for &ip in always_blocked {
        assert!(is_blocked_ip(ip, false), "expected {ip} blocked (allow_loopback=false)");
        assert!(is_blocked_ip(ip, true), "expected {ip} blocked (allow_loopback=true)");
    }

    // Loopback is blocked by default, permitted only when explicitly opted in.
    for ip in [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
        IpAddr::V6("::ffff:127.0.0.1".parse().unwrap()),
    ] {
        assert!(is_blocked_ip(ip, false), "expected loopback {ip} blocked by default");
        assert!(!is_blocked_ip(ip, true), "expected loopback {ip} allowed with opt-in");
    }

    // Public IPs pass.
    for ip in
        [IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)), IpAddr::V6("2606:2800:220:1:248:1893:25c8:1946".parse().unwrap())]
    {
        assert!(!is_blocked_ip(ip, false), "expected public {ip} allowed");
    }
}

#[test]
fn loopback_http_supports_plain_chunked_gzip_integrity_and_error_kinds() {
    let body_plain = b"* netlist\nR1 a 0 1k\n.end\n";
    let plain_hash = hex(&sha256(body_plain));

    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(body_plain).unwrap();
    let gz_body = gz.finish().unwrap();

    let mut gz_bomb = GzEncoder::new(Vec::new(), Compression::default());
    gz_bomb.write_all(&vec![b'A'; 4096]).unwrap();
    let gz_bomb_body = gz_bomb.finish().unwrap();

    let (base, _count, _handle) = spawn_test_server(move |req| {
        // Ensure no cookies or Authorization headers are ever transmitted.
        assert!(!req.to_ascii_lowercase().contains("cookie:"));
        assert!(!req.to_ascii_lowercase().contains("authorization:"));
        let target = req.lines().next().unwrap_or("").split_whitespace().nth(1).unwrap_or("/");
        match target {
            "/plain.sp" => format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body_plain.len(),
                std::str::from_utf8(body_plain).unwrap()
            )
            .into_bytes(),
            "/chunked.sp" => {
                let p1 = &body_plain[..10];
                let p2 = &body_plain[10..];
                format!(
                    "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                    p1.len(),
                    std::str::from_utf8(p1).unwrap(),
                    p2.len(),
                    std::str::from_utf8(p2).unwrap()
                )
                .into_bytes()
            }
            "/gzip.sp" => {
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    gz_body.len()
                )
                .into_bytes();
                out.extend_from_slice(&gz_body);
                out
            }
            "/gzip-bomb.sp" => {
                let mut out = format!(
                    "HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    gz_bomb_body.len()
                )
                .into_bytes();
                out.extend_from_slice(&gz_bomb_body);
                out
            }
            "/redir" => {
                b"HTTP/1.1 302 Found\r\nLocation: /plain.sp\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
            }
            "/redir-evil" => {
                b"HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .to_vec()
            }
            "/missing" => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            "/err500" => b"HTTP/1.1 500 Internal Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        }
    });

    let fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_max_file_bytes(1024));

    // Plain + integrity pass
    let ok_check = IntegrityCheck { sha256: Some(plain_hash.to_uppercase()), size: Some(body_plain.len() as u64) };
    let resp = fetcher.fetch_bytes(&format!("{base}/plain.sp"), Some(&ok_check)).unwrap();
    assert_eq!(resp.bytes, body_plain);

    // Integrity mismatch (hash and size)
    let bad_hash = IntegrityCheck { sha256: Some("0".repeat(64)), size: None };
    assert_eq!(
        fetcher.fetch_bytes(&format!("{base}/plain.sp"), Some(&bad_hash)).unwrap_err().kind,
        FetchErrorKind::IntegrityMismatch
    );
    let bad_size = IntegrityCheck { sha256: None, size: Some(999) };
    assert_eq!(
        fetcher.fetch_bytes(&format!("{base}/plain.sp"), Some(&bad_size)).unwrap_err().kind,
        FetchErrorKind::IntegrityMismatch
    );

    // Chunked & gzip
    assert_eq!(fetcher.fetch_bytes(&format!("{base}/chunked.sp"), None).unwrap().bytes, body_plain);
    assert_eq!(fetcher.fetch_bytes(&format!("{base}/gzip.sp"), None).unwrap().bytes, body_plain);

    // Gzip bomb blocked by max_file_bytes
    assert_eq!(
        fetcher.fetch_bytes(&format!("{base}/gzip-bomb.sp"), None).unwrap_err().kind,
        FetchErrorKind::FetchFailed
    );

    // 404 -> NotFound, 500 -> FetchFailed
    let not_found = fetcher.fetch_bytes(&format!("{base}/missing"), None).unwrap_err();
    assert_eq!(not_found.kind, FetchErrorKind::NotFound);
    assert_eq!(not_found.status, Some(404));
    assert_eq!(fetcher.fetch_bytes(&format!("{base}/err500"), None).unwrap_err().kind, FetchErrorKind::FetchFailed);

    // Redirects denied by default
    assert_eq!(fetcher.fetch_bytes(&format!("{base}/redir"), None).unwrap_err().kind, FetchErrorKind::NetworkDenied);

    // Redirects when explicitly enabled follow safe targets and still block SSRF hops
    let redir_fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_redirects(2));
    assert_eq!(redir_fetcher.fetch_bytes(&format!("{base}/redir"), None).unwrap().bytes, body_plain);
    assert_eq!(
        redir_fetcher.fetch_bytes(&format!("{base}/redir-evil"), None).unwrap_err().kind,
        FetchErrorKind::NetworkDenied
    );

    // Cumulative total byte budget enforced
    let tight_budget = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_max_total_bytes(30));
    assert!(tight_budget.fetch_bytes(&format!("{base}/plain.sp"), None).is_ok());
    assert_eq!(
        tight_budget.fetch_bytes(&format!("{base}/plain.sp"), None).unwrap_err().kind,
        FetchErrorKind::FetchFailed
    );

    // Concurrent fetch_many preserves order
    let batch_fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_max_concurrency(3));
    let batch = batch_fetcher.fetch_many(&[
        (format!("{base}/plain.sp"), None),
        (format!("{base}/missing"), None),
        (format!("{base}/chunked.sp"), None),
    ]);
    assert_eq!(batch.len(), 3);
    assert_eq!(batch[0].as_ref().unwrap().bytes, body_plain);
    assert_eq!(batch[1].as_ref().unwrap_err().kind, FetchErrorKind::NotFound);
    assert_eq!(batch[2].as_ref().unwrap().bytes, body_plain);
}

#[test]
fn unicode_paths_are_not_url_prefixes() {
    for path in ["芯片设计.json", "回路図.json", "123456é.sp", "1234567🚀", "短"] {
        assert!(!rnl_net::is_http_url(path));
    }
    assert!(rnl_net::is_http_url(" HTTPS://example.org/a"));
}

#[test]
fn active_body_reservations_are_shared_and_released_independently_of_session_totals() {
    use std::sync::mpsc::channel;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let (release, wait) = channel();
    let server = thread::spawn(move || {
        let respond = || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            assert!(s.read(&mut buf).unwrap() > 0);
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\n\r\n").unwrap();
            s
        };
        let mut first = respond();
        drop(respond());
        wait.recv_timeout(Duration::from_secs(10)).unwrap();
        first.write_all(b"data").unwrap();
        respond().write_all(b"next").unwrap();
    });
    let fetch = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_max_in_flight_bytes(6));
    let other = fetch.clone();
    let target = url.clone();
    let first = thread::spawn(move || other.fetch_bytes(&target, None));
    let start = std::time::Instant::now();
    while fetch.in_flight_bytes() != 4 {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
    let err = fetch.fetch_bytes(&url, None).unwrap_err();
    assert!(err.message.contains("in-flight"), "{err}");
    release.send(()).unwrap();
    assert_eq!(first.join().unwrap().unwrap().bytes, b"data");
    assert_eq!(fetch.fetch_bytes(&url, None).unwrap().bytes, b"next");
    server.join().unwrap();
    assert_eq!(fetch.in_flight_bytes(), 0);
    assert_eq!(fetch.total_bytes_fetched(), 8);
}

#[test]
fn queued_and_active_calls_observe_deadlines_and_cancellation() {
    use std::time::Instant;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    let f = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_max_concurrency(1));
    let other = f.clone();
    let target = url.clone();
    let pending = thread::spawn(move || other.fetch_bytes(&target, None));
    let (socket, _) = listener.accept().unwrap();
    let err = f.fetch_until(&url, None, None, Instant::now() + Duration::from_millis(50)).unwrap_err();
    assert!(err.message.contains("timed out"));
    f.cancel();
    assert!(pending.join().unwrap().unwrap_err().message.contains("cancelled"));
    assert!(f.fetch_bytes(&url, None).unwrap_err().message.contains("cancelled"));
    drop(socket);
    let f = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true));
    assert!(f
        .fetch_until(&url, None, None, Instant::now() + Duration::from_millis(100))
        .unwrap_err()
        .message
        .contains("timed out"));
}

#[test]
fn batch_preserves_failures_and_rechecks_redirects_and_encodings() {
    let (base, _, _) = spawn_test_server(|req| {
        let header = if req.starts_with("GET /redirect ") {
            "302 Found\r\nLocation: https://[::ffff:10.1.2.3]/"
        } else if req.starts_with("GET /unknown ") {
            "200 OK\r\nContent-Encoding: br"
        } else {
            "200 OK\r\nContent-Encoding: identity"
        };
        format!("HTTP/1.1 {header}\r\nContent-Length: 2\r\n\r\nok").into_bytes()
    });
    let f = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_redirects(2));
    let results = f.fetch_many(&["redirect", "ok", "unknown"].map(|p| (format!("{base}/{p}"), None)));
    assert_eq!(results[0].as_ref().unwrap_err().kind, FetchErrorKind::NetworkDenied);
    assert_eq!(results[1].as_ref().unwrap().bytes, b"ok");
    assert!(results[2].as_ref().unwrap_err().message.contains("Content-Encoding"));
    assert!(f.fetch_bytes_with_accept(&base, None, Some("text/plain\r\nX: foo")).is_err());
    let tls = base.replace("http:", "https:");
    assert_eq!(f.fetch_bytes(&tls, None).unwrap_err().kind, FetchErrorKind::FetchFailed);
}

#[test]
fn changing_origins_drops_the_request_specific_accept_value() {
    let (destination, _, _) = spawn_test_server(|request| {
        assert!(request.contains("Accept: */*\r\n"));
        assert!(!request.contains("application/vnd.example"));
        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()
    });
    let (origin, _, _) = spawn_test_server(move |request| {
        assert!(request.contains("Accept: application/vnd.example\r\n"));
        format!("HTTP/1.1 302 Found\r\nLocation: {destination}/resource\r\nContent-Length: 0\r\n\r\n").into_bytes()
    });
    let fetcher = Fetcher::new(NetworkPolicy::allowed().with_loopback_http(true).with_redirects(1));
    let response = fetcher.fetch_bytes_with_accept(&origin, None, Some("application/vnd.example")).unwrap();
    assert_eq!(response.bytes, b"ok");
}
