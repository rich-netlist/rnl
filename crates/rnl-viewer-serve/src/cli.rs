//! The command line of the local viewer (apps/local), which calls [`main`]: the web viewer, served on the loopback address by
//! one program, and shown by a browser. It solves with the core's own solver here, writes the files the user saves where they
//! were read from, and tells the user when a file changed on disk. Over `ssh -L` the browser may be on another computer.
//!
//!   rnl-viewer-local [OPTIONS] [FILE]...
//!
//!   --port N          the port to listen on (default: one the system gives); the same on both sides of `ssh -L`
//!   --no-browser      show no browser: print the address, which works once, to open in one, on the first line
//!   --browser PATH    the browser to use, a name on the PATH or a path ($RNL_BROWSER does too)
//!   --reload-on-change  read a file shown again at once when it changes on disk, in this run (File > Reload Changed
//!                     Files Automatically, not saved)
//!   --allow FOLDER    let the page read and write below FOLDER too (the folder of each file opened, and the one above it,
//!                     are allowed already; for a library's manifest, the folders it names); may be repeated
//!   --site DIR        serve the web viewer from DIR instead of the copy in the program
//!   --settings FILE   keep the settings in FILE
//!   --version, --help

use std::cell::Cell;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::app::{self, App};
use crate::{assets, files, http, launch, security, settings};

/// The version of the program that runs this: its own, which is the Viewer's, not this crate's, which is the core's. Set
/// once by [`main`].
static VERSION: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

fn version() -> &'static str {
    VERSION.get().copied().unwrap_or("")
}

/// How many requests are served at once, once their heads are in: the page asks for its files in parallel.
const MAX_ACTIVE: usize = 96;

/// How many requests that are not of the session (the page's own files, which anyone who can reach the port may have) are
/// served at once: fewer than `MAX_ACTIVE`, so that places are left for the page that holds the key, whatever the others do
/// (a client that does not read its answer holds its place until the write times out).
const MAX_ANONYMOUS: usize = 40;

/// How many connections may be waiting for their request's head at once. When another comes, the one that has waited longest is
/// closed: a client that sends a byte at a time cannot keep the places for itself, and the page, whose head comes in the first
/// moment, always has one, so that the program stays the user's to use, and does not stop for want of the page's asking.
const MAX_WAITING: usize = 48;

/// The connections that are waiting for the head of a request, and the requests being served.
#[derive(Default)]
struct Gate {
    waiting: Mutex<Vec<(u64, TcpStream)>>,
    next: AtomicU64,
    active: AtomicUsize,
    anonymous: AtomicUsize,
}

impl Gate {
    /// A connection comes: it waits for its head, in a place that is its own until the head has come or another has taken it.
    fn enter(&self, stream: &TcpStream) -> Option<u64> {
        let kept = stream.try_clone().ok()?;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let mut waiting = self.waiting.lock().ok()?;
        if waiting.len() >= MAX_WAITING {
            let (_, oldest) = waiting.remove(0);
            let _ = oldest.shutdown(Shutdown::Both);
        }
        waiting.push((id, kept));
        Some(id)
    }

    fn leave(&self, id: u64) {
        if let Ok(mut waiting) = self.waiting.lock() {
            waiting.retain(|(i, _)| *i != id);
        }
    }
}

/// The page asks what changed every second, but a browser slows the timers of a tab it does not show to one a minute: a page
/// that has not asked for this many seconds is gone.
const GONE_AFTER: u64 = 180;

#[derive(Debug)]
struct Options {
    port: u16,
    browser: bool,
    named_browser: Option<String>,
    reload_on_change: bool,
    allow: Vec<PathBuf>,
    site: Option<PathBuf>,
    settings: Option<PathBuf>,
    files: Vec<PathBuf>,
}

const HELP: &str = "\
RNL Viewer, local: the web viewer served on this computer, shown by a browser

usage: rnl-viewer-local [OPTIONS] [FILE]...

  --port N          the port to listen on (default: one the system gives); use the same on both sides of ssh -L
  --no-browser      show no browser: print the address, which works once, to open in one, on the first
                    line; nothing then stops the program but Ctrl-C (or the end of its process)
  --browser PATH    the browser to use: a name on the PATH or a path ($RNL_BROWSER does too)
  --reload-on-change  read a file shown again at once when it changes on disk, keeping the view, in this
                    run (File > Reload Changed Files Automatically, which this does not save)
  --allow FOLDER    let the page read and write below FOLDER too; may be repeated. The folder of each file
                    opened, and the one above it, are allowed already; for a library's manifest, the
                    folders it names
  --site DIR        serve the web viewer from DIR instead of the copy in the program
  --settings FILE   keep the settings in FILE (default: ~/.config/rnl-viewer-local/settings.json)
  --version, --help
";

fn parse(args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut o = Options {
        port: 0,
        browser: true,
        named_browser: std::env::var("RNL_BROWSER").ok().filter(|b| !b.is_empty()),
        reload_on_change: false,
        allow: Vec::new(),
        site: None,
        settings: None,
        files: Vec::new(),
    };
    let mut args = args.peekable();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--port" => {
                o.port = value("--port")?.parse().map_err(|_| "--port takes a number from 0 to 65535".to_string())?
            }
            "--no-browser" => o.browser = false,
            "--reload-on-change" => o.reload_on_change = true,
            "--browser" => o.named_browser = Some(value("--browser")?),
            "--allow" => o.allow.push(PathBuf::from(value("--allow")?)),
            "--site" => o.site = Some(PathBuf::from(value("--site")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            "--help" | "-h" => return Err(String::new()),
            "--version" | "-V" => {
                println!(
                    "rnl-viewer-local {} (core {} {})",
                    version(),
                    rnl_solve::CORE_VERSION,
                    rnl_solve::BUILD_COMMIT
                );
                std::process::exit(0);
            }
            flag if flag.starts_with("--") => return Err(format!("{flag} is not an option (--help lists them)")),
            file => o.files.push(PathBuf::from(file)),
        }
    }
    Ok(o)
}

/// Run the program as its command line says, and end the process when it is done or wrong. `version` is the program's own
/// (its `CARGO_PKG_VERSION`, the Viewer's).
pub fn main(version: &'static str) {
    let _ = VERSION.set(version);
    let options = match parse(std::env::args().skip(1)) {
        Ok(o) => o,
        Err(message) => {
            if message.is_empty() {
                print!("{HELP}");
                return;
            }
            eprintln!("rnl-viewer-local: {message}");
            std::process::exit(2);
        }
    };
    if let Err(message) = run(options) {
        eprintln!("rnl-viewer-local: {message}");
        std::process::exit(1);
    }
}

/// The public packages of the package that bundles them: the folder `public-packages` beside the program, or the one the
/// Debian package of the public packages puts in /usr/share/rnl-viewer, as the desktop finds them; none in the program alone.
fn bundled_packages() -> Option<std::path::PathBuf> {
    use rnl_viewer_files::bundled::{find, DIR};
    let beside = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent).map(|d| d.join(DIR));
    let system = std::path::PathBuf::from("/usr/share/rnl-viewer").join(DIR);
    find(beside.into_iter().chain([system])).and_then(|root| files::canonical(&root))
}

fn run(options: Options) -> Result<(), String> {
    let site = match &options.site {
        Some(dir) => assets::Site::Directory(dir.clone()),
        None => assets::Site::Embedded,
    };
    if site.is_empty() {
        return Err("this program has no web viewer in it: build it with `node apps/web/build.mjs` and rebuild, or give --site DIR".into());
    }
    let settings = settings::Settings::open(options.settings.clone().unwrap_or_else(settings::default_path))?;
    let roots = files::Roots::default();
    for dir in &options.allow {
        roots.allow(dir)?;
    }
    let mut initial = Vec::new();
    for file in &options.files {
        let absolute = std::path::absolute(file).map_err(|e| format!("{}: {e}", file.display()))?;
        if !absolute.is_file() {
            return Err(format!("{} is not a file", file.display()));
        }
        // (a library's manifest allows the folders it names when the page opens it, and not its own: library.rs)
        if rnl_viewer_files::library::manifest_text(&absolute).is_none() {
            roots.allow_file(&absolute)?;
        }
        initial.push(files::canonical(&absolute).unwrap_or(absolute));
    }

    let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, options.port)))
        .map_err(|e| format!("cannot listen on 127.0.0.1:{}: {e}", options.port))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let (auth, token) = security::Auth::new();
    let app = Arc::new(App {
        site,
        auth,
        roots,
        settings,
        watcher: rnl_viewer_files::watch::Watcher::default(),
        initial,
        heartbeat: Mutex::new(None),
        unsaved: AtomicUsize::new(0),
        version: format!("{} (core {} {})", version(), rnl_solve::CORE_VERSION, rnl_solve::BUILD_COMMIT),
        address_file: Mutex::new(None),
        run_dirs: Mutex::new(Vec::new()),
        bodies: AtomicUsize::new(0),
        last_solve: Default::default(),
        project_root: Mutex::new(None),
        bundled: bundled_packages(),
        reload_on_change: options.reload_on_change,
    });
    for file in &app.initial {
        app.watcher.watch(file);
    }

    let address = format!("http://127.0.0.1:{port}/__start?t={token}");
    // (with no browser of its own, the first line is the address alone, for a program that started this one, such as an
    // agent that shows the page in its browser panel, to take as it is)
    if !options.browser {
        println!("{address}");
    }
    println!("RNL Viewer, local {}: serving on http://127.0.0.1:{port}/ (this computer only)", version());
    let mut browser_child = None;
    let mut browser_started: Option<(launch::Browser, PathBuf)> = None;
    let mut address_file = None;
    if options.browser {
        let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
        match launch::find(options.named_browser.as_deref(), beside.as_deref()) {
            Ok(browser) => {
                if !launch::acceptable(browser.kind, browser.major) {
                    eprintln!("{}", launch::too_old(&browser));
                    std::process::exit(1);
                }
                let profile = launch::profile_dir()?;
                let file = match launch::address_file(&address) {
                    Ok(file) => file,
                    Err(message) => {
                        let _ = std::fs::remove_dir_all(&profile);
                        return Err(message);
                    }
                };
                // (a profile for this run alone: the one of an earlier run may still be locked)
                if let Ok(mut dirs) = app.run_dirs.lock() {
                    dirs.push(profile.clone());
                }
                match launch::open(&browser, &launch::file_url(&file), &profile) {
                    Ok(child) => {
                        println!(
                            "Opened in {} {}.",
                            browser.path.display(),
                            browser.major.map_or(String::new(), |v| v.to_string())
                        );
                        browser_child = Some(child);
                        browser_started = Some((browser.clone(), profile.clone()));
                        address_file = Some(file);
                    }
                    Err(message) => {
                        app.set_address_file(Some(file));
                        app.clean_up();
                        return Err(message);
                    }
                }
            }
            Err(message) => {
                eprintln!("{message}");
                eprintln!("No browser was started; the address to open one with is below.");
                print_address(&address, port);
            }
        }
    } else {
        print_address("the address on the first line", port);
        println!(
            "Nothing watches the page: the program, process {}, runs until it is stopped (Ctrl-C, or by ending that process), while the page is hidden or closed too.",
            std::process::id()
        );
    }
    app.set_address_file(address_file);

    // the watcher: the files the page has read, once a second
    {
        let app = app.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_secs(1));
            app.watcher.poll();
        });
    }
    // a browser opened by this program, and then closed: so is the program. The browser's own process ends with its window,
    // unless the program that was started only started another and ended (a wrapper script): then the page's silence says so.
    if let Some(mut child) = browser_child {
        let app = app.clone();
        let started = std::time::Instant::now();
        std::thread::spawn(move || {
            let mut watching = true;
            let mut warned = false;
            loop {
                std::thread::sleep(Duration::from_secs(2));
                if let (true, Ok(Some(status))) = (watching, child.try_wait()) {
                    // (a browser that ends at once, and not well, did not show the page: said, with what it said, and nobody waits)
                    if started.elapsed() <= Duration::from_secs(5) && !status.success() {
                        if let Some((browser, profile)) = &browser_started {
                            eprintln!("{}", launch::ended_at_once(browser, &status, profile));
                        }
                        app.clean_up();
                        std::process::exit(1);
                    }
                    if started.elapsed() > Duration::from_secs(5) {
                        match app.has_unsaved() {
                            0 => println!("The browser was closed: stopping."),
                            n => println!("The browser was closed with {n} file(s) whose changes were not saved: stopping. Those changes are gone."),
                        }
                        app.clean_up();
                        std::process::exit(0);
                    }
                    watching = false;
                }
                if app.quiet_for().is_some_and(|s| s > GONE_AFTER) {
                    // (a page that was said to have changes not saved is not taken for gone: they are in it and nowhere else, and a
                    // tab that is hidden or a computer that was asleep answers late, not never: the program waits, and says so once)
                    if app.has_unsaved() > 0 {
                        if !warned {
                            warned = true;
                            println!(
                                "The page has said nothing for {GONE_AFTER} seconds and had {} file(s) with changes not saved: the program keeps running, so that they can still be saved. Press Ctrl-C to stop it.",
                                app.has_unsaved()
                            );
                        }
                    } else {
                        println!("The page was closed: stopping.");
                        app.clean_up();
                        std::process::exit(0);
                    }
                } else {
                    warned = false;
                }
                // (the browser that was started ended at once, and no page came: it was not shown, and nobody is to wait on it)
                if app.quiet_for().is_none() && started.elapsed() > Duration::from_secs(GONE_AFTER) {
                    eprintln!("The page was never opened: the browser did not show it. Stopping; start the program again, or with --no-browser.");
                    app.clean_up();
                    std::process::exit(1);
                }
            }
        });
    }

    let gate = Arc::new(Gate::default());
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (app, gate) = (app.clone(), gate.clone());
        std::thread::spawn(move || serve(&app, &gate, stream));
    }
    Ok(())
}

/// How to open the page: `address` is the one-time address, or where it was printed.
fn print_address(address: &str, port: u16) {
    if address.starts_with("http") {
        println!("Open this address in a browser on this computer (it works once):\n  {address}");
    } else {
        println!("Open {address} in a browser on this computer: it works once.");
    }
    // (the key of the session is in the tab's own storage: a reload, or the page's own address, keeps it; a new tab has none)
    println!("To read the page again, reload it in the same tab (F5), or open its own address there: http://127.0.0.1:{port}/?shell=local");
    println!("To use a browser on another computer, start the program with --port {port} (or any port) on both sides of\n  ssh -L {port}:127.0.0.1:{port} THIS-HOST\nand open the address in that computer's browser.");
}

/// One connection: a request and its answer at a time, and the connection kept for the next while both ends can (a page reads
/// some 250 files, and a connection for each used up a Windows computer's ports for them: `http::KEEP_IDLE`). Each request
/// waits for its head in a place of the gate, which is taken from it if too many wait: the idle time of a connection kept
/// open too, so that kept connections cannot hold the places. The head then has `http::HEAD_TIME` to come; once it is in, the
/// request is one of at most `MAX_ACTIVE`.
fn serve(app: &App, gate: &Gate, stream: TcpStream) {
    serve_kept(app, gate, stream, http::KEEP_IDLE);
}

/// [`serve`], with the time a connection kept open waits for its next request.
fn serve_kept(app: &App, gate: &Gate, mut stream: TcpStream, idle: Duration) {
    for served in 0..http::KEEP_MAX {
        // (each answer's own: an answer that is not of the session leaves a shorter one, of its own time, on the connection)
        let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
        let waiting = gate.enter(&stream);
        // (a connection kept open, and closed when no request comes on it in time, or when its place was taken)
        if served > 0 && !http::next_request_comes(&stream, idle) {
            if let Some(id) = waiting {
                gate.leave(id);
            }
            return;
        }
        // (which count it is in: what the session's page asks is not kept waiting by what is not of it)
        let counted: Cell<Option<&AtomicUsize>> = Cell::new(None);
        let of_session = Cell::new(false);
        let answered = app::respond(app, &mut stream, |signed| {
            if let Some(id) = waiting {
                gate.leave(id);
            }
            let (count, most) = if signed { (&gate.active, MAX_ACTIVE) } else { (&gate.anonymous, MAX_ANONYMOUS) };
            if count.fetch_add(1, Ordering::SeqCst) >= most {
                count.fetch_sub(1, Ordering::SeqCst);
                return false;
            }
            counted.set(Some(count));
            of_session.set(signed);
            true
        });
        if let Some(id) = waiting {
            gate.leave(id);
        }
        // (the last request a connection serves says so)
        let keep = answered.keep_alive && served + 1 < http::KEEP_MAX;
        let written = if of_session.get() {
            http::write_response(&mut stream, &answered.response, answered.head_only, keep)
        } else {
            // (what is not of the session is given a time for the whole answer, by its size: 30 seconds, and 64 KiB each second)
            let total = Duration::from_secs(30 + answered.response.body.len() as u64 / (64 * 1024));
            http::write_response_within(&mut stream, &answered.response, answered.head_only, total, keep)
        };
        if let Some(count) = counted.get() {
            count.fetch_sub(1, Ordering::SeqCst);
        }
        if !keep || written.is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Result<Options, String> {
        parse(list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn when_too_many_wait_for_their_head_the_one_that_waited_longest_is_closed() {
        use std::io::Read;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let gate = Gate::default();
        let mut clients = Vec::new();
        let mut servers = Vec::new();
        for _ in 0..MAX_WAITING + 1 {
            clients.push(TcpStream::connect(listener.local_addr().unwrap()).unwrap());
            let (server, _) = listener.accept().unwrap();
            gate.enter(&server).unwrap();
            servers.push(server);
        }
        assert_eq!(gate.waiting.lock().unwrap().len(), MAX_WAITING);
        // the first was closed to make room for the last: it reads the end of the stream, the others still wait
        // (macOS refuses a time limit on a socket that was shut down, which then reads its end at once)
        let _ = servers[0].set_read_timeout(Some(Duration::from_millis(500)));
        assert_eq!(servers[0].read(&mut [0u8; 1]).unwrap_or(0), 0);
        let last = servers.last_mut().unwrap();
        last.set_read_timeout(Some(Duration::from_millis(100))).unwrap();
        assert!(last.read(&mut [0u8; 1]).is_err(), "a place that was given is not closed");
        // a connection that has its head leaves, and its place is free again
        let id = gate.enter(&servers[1]).unwrap();
        gate.leave(id);
        assert!(gate.waiting.lock().unwrap().iter().all(|(i, _)| *i != id));
    }

    /// A test app served on a connection of its own by `serve_kept`, with the idle time given: the client's end of it, the
    /// app's token, the gate, and the thread that serves it, which ends when the connection does.
    fn kept(idle: Duration) -> (TcpStream, String, Arc<Gate>, std::thread::JoinHandle<()>) {
        let (app, token, _dir) = app::tests::app(assets::Site::Embedded);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (server, _) = listener.accept().unwrap();
        let gate = Arc::new(Gate::default());
        let served = gate.clone();
        let thread = std::thread::spawn(move || serve_kept(&app, &served, server, idle));
        client.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        (client, token, gate, thread)
    }

    /// One response read from the connection, by its length: its status, its head, and its body.
    fn response(client: &mut TcpStream) -> (u16, String, Vec<u8>) {
        use std::io::Read;
        let mut got = Vec::new();
        let mut byte = [0u8; 1];
        while !got.ends_with(b"\r\n\r\n") {
            assert_eq!(client.read(&mut byte).unwrap(), 1, "the connection ended before a response: {got:?}");
            got.push(byte[0]);
        }
        let head = String::from_utf8(got).unwrap();
        let length = head
            .lines()
            .find_map(|l| l.strip_prefix("Content-Length: "))
            .map_or(0, |n| n.trim().parse::<usize>().unwrap());
        let mut body = vec![0u8; length];
        client.read_exact(&mut body).unwrap();
        (head[9..12].parse().unwrap(), head, body)
    }

    /// Whether the server has closed the connection: it reads its end.
    fn ended(client: &mut TcpStream) -> bool {
        use std::io::Read;
        matches!(client.read(&mut [0u8; 1]), Ok(0))
    }

    #[test]
    fn a_connection_serves_request_after_request_until_the_client_says_close() {
        use std::io::Write;
        let (mut client, token, _gate, thread) = kept(http::KEEP_IDLE);
        let get = |path: &str, extra: &str| format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:1\r\n{extra}\r\n");
        // a file of the page (not of the session), the session's way in, and requests of the session: each answered on the
        // same connection
        client.write_all(get("/", "").as_bytes()).unwrap();
        let (_, head, _) = response(&mut client);
        assert!(head.contains("Connection: keep-alive"), "{head}");
        client.write_all(get(&format!("/__start?t={token}"), "").as_bytes()).unwrap();
        let (status, head, _) = response(&mut client);
        assert_eq!(status, 302);
        let key = head.lines().find_map(|l| l.strip_prefix("Location: /?shell=local#k=")).unwrap().to_string();
        for _ in 0..3 {
            client.write_all(get("/api/session", &format!("X-RNL-Key: {key}\r\n")).as_bytes()).unwrap();
            let (status, head, body) = response(&mut client);
            assert_eq!(status, 200, "{}", String::from_utf8_lossy(&body));
            assert!(head.contains("Connection: keep-alive"), "{head}");
        }
        // the client's close: answered, and the connection ends
        client
            .write_all(get("/api/session", &format!("X-RNL-Key: {key}\r\nConnection: close\r\n")).as_bytes())
            .unwrap();
        let (status, head, _) = response(&mut client);
        assert_eq!(status, 200);
        assert!(head.contains("Connection: close"), "{head}");
        assert!(ended(&mut client));
        thread.join().unwrap();
    }

    #[test]
    fn a_request_refused_by_its_head_is_answered_and_its_connection_closed() {
        use std::io::Write;
        // (not of the session, to what is the session's: refused before its body, as a page of another site would be)
        let (mut client, _token, _gate, thread) = kept(http::KEEP_IDLE);
        client.write_all(b"GET /api/session HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\n").unwrap();
        let (status, head, _) = response(&mut client);
        assert_eq!(status, 403);
        assert!(head.contains("Connection: close"), "{head}");
        assert!(ended(&mut client));
        thread.join().unwrap();
    }

    #[test]
    fn a_kept_connection_waits_in_a_place_of_the_gate_and_is_closed_when_nothing_comes() {
        use std::io::Write;
        let (mut client, _token, gate, thread) = kept(Duration::from_millis(400));
        client.write_all(b"GET / HTTP/1.1\r\nHost: 127.0.0.1:1\r\n\r\n").unwrap();
        assert!(response(&mut client).1.contains("Connection: keep-alive"));
        // (waiting for the next request, it has a place of the gate, which another connection can take from it)
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(gate.waiting.lock().unwrap().len(), 1);
        let started = std::time::Instant::now();
        assert!(ended(&mut client), "the connection was not closed");
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
        thread.join().unwrap();
        assert!(gate.waiting.lock().unwrap().is_empty());
    }

    #[test]
    fn a_request_whose_body_is_not_read_is_answered_and_its_connection_closed() {
        use std::io::Write;
        let (mut client, _token, _gate, thread) = kept(http::KEEP_IDLE);
        // (refused before its body: what is left of it on the connection is not to be taken for a request)
        client
            .write_all(
                b"POST /api/settings HTTP/1.1\r\nHost: 127.0.0.1:1\r\nX-RNL: 1\r\nContent-Length: 5\r\n\r\nGET /",
            )
            .unwrap();
        let (status, head, _) = response(&mut client);
        assert_eq!(status, 403);
        assert!(head.contains("Connection: close"), "{head}");
        assert!(ended(&mut client));
        thread.join().unwrap();
    }

    #[test]
    fn the_command_line_names_files_and_options() {
        let o = args(&["--port", "8765", "--no-browser", "--allow", "/data", "a.sp", "b.sp", "--site", "/s"]).unwrap();
        assert_eq!((o.port, o.browser), (8765, false));
        assert_eq!(o.allow, vec![PathBuf::from("/data")]);
        assert_eq!(o.files, vec![PathBuf::from("a.sp"), PathBuf::from("b.sp")]);
        assert_eq!(o.site, Some(PathBuf::from("/s")));
        assert!(!o.reload_on_change);
        assert!(args(&["--reload-on-change", "a.sp"]).unwrap().reload_on_change);
        assert!(args(&["--port"]).is_err());
        assert!(args(&["--port", "x"]).is_err());
        assert!(args(&["--port", "70000"]).is_err());
        assert!(args(&["--nope"]).unwrap_err().contains("not an option"));
        assert_eq!(args(&["--help"]).err(), Some(String::new()));
    }
}
