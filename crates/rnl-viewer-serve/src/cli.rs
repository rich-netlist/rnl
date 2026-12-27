//! The command line of a program that serves the web viewer on the loopback address, shown by a browser: the local viewer
//! (apps/local), which calls [`main`], and the desktop viewer's serve mode (`rnl-viewer --serve`, apps/desktop), which calls
//! [`serve_as`] with a [`Program`] of its own. It solves with the core's own solver here, writes the files the user saves where
//! they were read from, and tells the user when a file changed on disk. Over `ssh -L` the browser may be on another computer.
//!
//!   rnl-viewer-local [OPTIONS] [FILE]...
//!   rnl-viewer --serve [OPTIONS] [FILE]...    (no --browser: the system's default browser shows the page)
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
//!   --minimal         open the page in minimal mode for this launch
//!   --agent-control   let an agent run the page's commands through the program: the address and the token to ask with
//!                     are printed on a line `control: URL token=TOKEN` unless a private session file was requested
//!   --session-file PATH  publish the private control session at PATH
//!   --version, --help
//!
//!   rnl-viewer-local --control URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...
//!   rnl-viewer-local --control URL --list | --state
//!
//! asks the program at URL to run a command of its page, with the token in $RNL_VIEWER_CONTROL (or `--token TOKEN`), and
//! prints the page's answer: [`control_client`].

use std::cell::Cell;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::app::{self, App};
use crate::{assets, files, http, launch, security, settings};

/// The version of the program that runs this: its own, which is the Viewer's, not this crate's, which is the core's. Set
/// once by [`serve_as`].
static VERSION: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();

fn version() -> &'static str {
    VERSION.get().copied().unwrap_or("")
}

/// Files of the page that a program gives besides the ones embedded: the bytes of a path below the site's root, as
/// [`Program::also`] says.
pub type Also = Box<dyn Fn(&str) -> Option<std::borrow::Cow<'static, [u8]>> + Send + Sync>;

/// A program that serves the web viewer: what it is called, where it keeps its settings and the file it opens a browser
/// with, where its public packages may be, and how it shows the page.
pub struct Program {
    /// How a message names the program, `rnl-viewer-local` or `rnl-viewer --serve`.
    pub name: &'static str,
    /// What the program says it is on its line of the address, `RNL Viewer, local` or `RNL Viewer`.
    pub title: &'static str,
    /// The program's version, which is the Viewer's.
    pub version: &'static str,
    /// What `--help` prints.
    pub help: String,
    /// The settings file, unless `--settings` names another.
    pub settings: PathBuf,
    /// The folder of the program's own files that are not the user's: the file a browser is opened with goes in a new
    /// folder in it, when there is no `$XDG_RUNTIME_DIR`.
    pub cache: PathBuf,
    /// The folders the public packages may be in, the first that has them taken (`rnl_viewer_files::bundled::find`).
    pub bundled: Vec<PathBuf>,
    /// How the page is shown, without `--no-browser`.
    pub shows: Shows,
    /// The files of the page the program gives besides the ones embedded, asked for after them: the desktop viewer's
    /// fonts, which its window embeds, and which the site then leaves out (the feature `page-fonts-from-program`).
    pub also: Option<Also>,
}

/// How a program shows the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shows {
    /// A browser the program finds (`--browser`, `$RNL_BROWSER`, the PATH, one beside it), in a profile of its own, which it
    /// watches: the program stops when the browser is closed (the local viewer).
    FoundBrowser,
    /// The system's default browser, opened as the system opens a file: the program stops when the page has said nothing for
    /// `GONE_AFTER` seconds (the desktop viewer's serve mode).
    SystemBrowser,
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
    minimal: bool,
    agent_control: bool,
    session_file: Option<PathBuf>,
    allow: Vec<PathBuf>,
    manifests: Vec<PathBuf>,
    site: Option<PathBuf>,
    settings: Option<PathBuf>,
    files: Vec<PathBuf>,
}

/// What the local viewer's `--help` prints.
const HELP: &str = "\
RNL Viewer, local: the web viewer served on this computer, shown by a browser

usage: rnl-viewer-local [OPTIONS] [FILE]...

  --port N          the port to listen on (default: one the system gives); use the same on both sides of ssh -L
  --no-browser      show no browser: print the address, which works once, to open in one, on the first
                    line; nothing then stops the program but Ctrl-C (or the end of its process)
  --browser PATH    the browser to use: a name on the PATH or a path ($RNL_BROWSER does too)
  --reload-on-change  read a file shown again at once when it changes on disk, keeping the view, in this
                    run (File > Reload Changed Files Automatically, which this does not save)
  --minimal         open the page in minimal mode for this launch
  --manifest PATH   authorize a local Format 3 manifest and its declared local resources; may be repeated
  --allow FOLDER    let the page read and write below FOLDER too; may be repeated. The folder of each file
                    opened, and the one above it, are allowed already; for a library's manifest, the
                    folders it names
  --site DIR        serve the web viewer from DIR instead of the copy in the program
  --settings FILE   keep the settings in FILE (default: ~/.config/rnl-viewer-local/settings.json)
  --agent-control   let an agent run the page's commands through the program: the address and the token
                    to ask with are printed on a line `control: URL token=TOKEN`
  --session-file PATH  write the control token to PATH instead of stdout (requires --agent-control)
  --version, --help

usage: rnl-viewer-local --control URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...
       rnl-viewer-local --control URL --list | --state

  asks the program at URL, started with --agent-control, to run a command of its page (--list lists
  them, --state tells the page's state), with the token in $RNL_VIEWER_CONTROL or --token TOKEN, and
  prints the page's answer as JSON. --arg gives an argument as text (true and false as such), --json
  as JSON. The page runs one request at a time; one that shows a dialog answers with what it asks.
";

fn parse(program: &Program, args: impl Iterator<Item = String>) -> Result<Options, String> {
    let finds = program.shows == Shows::FoundBrowser;
    let mut o = Options {
        port: 0,
        browser: true,
        named_browser: std::env::var("RNL_BROWSER").ok().filter(|b| finds && !b.is_empty()),
        reload_on_change: false,
        minimal: false,
        agent_control: false,
        session_file: None,
        allow: Vec::new(),
        manifests: Vec::new(),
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
            "--minimal" => o.minimal = true,
            "--agent-control" => o.agent_control = true,
            "--session-file" => o.session_file = Some(value("--session-file")?.into()),
            "--browser" if finds => o.named_browser = Some(value("--browser")?),
            "--manifest" => o.manifests.push(PathBuf::from(value("--manifest")?)),
            "--allow" => o.allow.push(PathBuf::from(value("--allow")?)),
            "--site" => o.site = Some(PathBuf::from(value("--site")?)),
            "--settings" => o.settings = Some(PathBuf::from(value("--settings")?)),
            "--help" | "-h" => return Err(String::new()),
            "--version" | "-V" => {
                println!(
                    "{} {} (core {} {})",
                    program.name,
                    program.version,
                    rnl_solve::CORE_VERSION,
                    rnl_solve::BUILD_COMMIT
                );
                std::process::exit(0);
            }
            flag if flag.starts_with("--") => return Err(format!("{flag} is not an option (--help lists them)")),
            file => o.files.push(PathBuf::from(file)),
        }
    }
    if o.session_file.is_some() && !o.agent_control {
        return Err("--session-file requires --agent-control".into());
    }
    Ok(o)
}

/// Run the local viewer as its command line says, and end the process when it is done or wrong. `version` is the program's
/// own (its `CARGO_PKG_VERSION`, the Viewer's).
pub fn main(version: &'static str) {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().is_some_and(|first| first == CONTROL) {
        std::process::exit(control_client("rnl-viewer-local --control", args.skip(1)));
    }
    serve_as(local(version), args);
}

/// The option, first on the command line, that asks a program started with `--agent-control` to run a command of its page:
/// [`control_client`].
pub const CONTROL: &str = "--control";

/// The client of agent control: `URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...`, `URL --list` or `URL --state`
/// (`args`), with the token in `$RNL_VIEWER_CONTROL` or `--token TOKEN`. Prints the page's answer, as JSON, and gives the
/// process's exit status: 0 when the page did what it was asked, 1 when it did not (the answer says why), 2 when the command
/// line is wrong, 3 when the program could not be asked. `name` names the program in its messages.
pub fn control_client(name: &str, args: impl Iterator<Item = String>) -> i32 {
    match crate::control::client(args.collect(), std::env::var("RNL_VIEWER_CONTROL").ok()) {
        Ok((answer, done)) => {
            println!("{answer}");
            if done {
                0
            } else {
                1
            }
        }
        Err(crate::control::ClientError::Usage(message)) => {
            eprintln!("{name}: {message}");
            2
        }
        Err(crate::control::ClientError::Unreachable(message)) => {
            eprintln!("{name}: {message}");
            3
        }
    }
}

/// The local viewer, of the version `version`.
fn local(version: &'static str) -> Program {
    Program {
        name: "rnl-viewer-local",
        title: "RNL Viewer, local",
        version,
        help: HELP.to_string(),
        settings: settings::default_path(),
        cache: launch::cache_dir(),
        bundled: bundled_folders(),
        shows: Shows::FoundBrowser,
        also: None,
    }
}

/// Serve the web viewer as `program`, with the arguments of its command line (`args`, the program's name not among them), and
/// end the process when it is done or wrong: it never gives back once the page is served.
pub fn serve_as(mut program: Program, args: impl Iterator<Item = String>) {
    let _ = VERSION.set(program.version);
    if let Some(also) = program.also.take() {
        assets::also_from(also);
    }
    let mut args = args.peekable();
    if args.peek().is_some_and(|arg| crate::panel::is_mode(arg)) {
        std::process::exit(crate::panel::run(args, &program));
    }
    let options = match parse(&program, args) {
        Ok(o) => o,
        Err(message) => {
            if message.is_empty() {
                print!("{}", program.help);
                crate::panel::help(program.name);
                return;
            }
            eprintln!("{}: {message}", program.name);
            std::process::exit(2);
        }
    };
    if let Err(message) = run(options, &program) {
        eprintln!("{}: {message}", program.name);
        std::process::exit(1);
    }
}

/// Where the local viewer's public packages may be: the folder `public-packages` beside the program, or the one the Debian
/// package of the public packages puts in /usr/share/rnl-viewer, as the desktop finds them; none in the program alone.
fn bundled_folders() -> Vec<PathBuf> {
    use rnl_viewer_files::bundled::DIR;
    let beside = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent).map(|d| d.join(DIR));
    beside.into_iter().chain([PathBuf::from("/usr/share/rnl-viewer").join(DIR)]).collect()
}

// HTTP(S) bad ports from https://fetch.spec.whatwg.org/#port-blocking.
// Some systems allocate ephemeral ports in this range, including the IRC ports.
const BAD_PORTS: &[u16] = &[
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101, 102, 103, 104, 109,
    110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427, 465, 512, 513, 514, 515, 526, 530, 531,
    532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990, 993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060,
    5061, 6000, 6566, 6665, 6666, 6667, 6668, 6669, 6679, 6697, 10080,
];
const PORT_ATTEMPTS: usize = 16;

/// Keep rejected listeners bound until selection finishes so the OS cannot immediately
/// hand back the same port. Serve on the accepted listener without a second bind.
pub(crate) fn viewer_listener<T>(
    port: u16,
    mut bind: impl FnMut(u16) -> Result<(T, u16), String>,
) -> Result<(T, u16), String> {
    if port != 0 {
        return bind(port);
    }
    let mut rejected = Vec::new();
    for _ in 0..PORT_ATTEMPTS {
        let (listener, assigned) = bind(0)?;
        if !BAD_PORTS.contains(&assigned) {
            return Ok((listener, assigned));
        }
        rejected.push(listener);
    }
    Err(format!("could not find a browser-compatible port after {PORT_ATTEMPTS} attempts; specify --port N"))
}

pub(crate) struct SessionFile {
    path: PathBuf,
    port: u16,
    token: String,
}

impl SessionFile {
    fn write(path: PathBuf, port: u16, token: &str) -> Result<Self, String> {
        use std::io::Write;
        if path.exists() {
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            let old = serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default();
            if !bytes.is_empty() && !(old["version"] == 1 && old["kind"] == "control") {
                return Err("refusing to overwrite a non-control session file".into());
            }
        }
        let updated = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        let data = serde_json::json!({
            "version": 1, "kind": "control", "port": port, "token": token,
            "url": format!("http://127.0.0.1:{port}"), "pid": std::process::id(),
            "updatedAt": updated.as_millis().to_string()
        });
        let temp = path.with_file_name(format!(".session-{}", security::random_hex()));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut file = options.open(&temp).map_err(|e| format!("cannot create session file: {e}"))?;
        let written = writeln!(file, "{data}").and_then(|_| file.sync_all());
        drop(file);
        if let Err(e) = written.and_then(|_| std::fs::rename(&temp, &path)) {
            let _ = std::fs::remove_file(temp);
            return Err(format!("cannot publish session file: {e}"));
        }
        Ok(Self { path, port, token: token.into() })
    }

    pub(crate) fn remove(&self) {
        let Ok(bytes) = std::fs::read(&self.path) else { return };
        let Ok(data) = serde_json::from_slice::<serde_json::Value>(&bytes) else { return };
        if data["kind"] == "control" && data["port"] == self.port && data["token"] == self.token {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

impl Drop for SessionFile {
    fn drop(&mut self) {
        self.remove();
    }
}

// The static site is public even before the browser signs in.
fn check_session_location(site: &assets::Site, file: &std::path::Path) -> Result<(), String> {
    let assets::Site::Directory(root) = site else { return Ok(()) };
    let root = files::canonical(root).ok_or("cannot resolve --site")?;
    let absolute = std::path::absolute(file).map_err(|e| e.to_string())?;
    let parent = absolute.parent().and_then(files::canonical).ok_or("cannot resolve --session-file folder")?;
    if parent.starts_with(&root) || files::canonical(file).is_some_and(|p| p.starts_with(&root)) {
        return Err("--session-file must be outside --site".into());
    }
    Ok(())
}

fn run(options: Options, program: &Program) -> Result<(), String> {
    let site = match &options.site {
        Some(dir) => assets::Site::Directory(dir.clone()),
        None => assets::Site::Embedded,
    };
    if site.is_empty() {
        return Err("this program has no web viewer in it: build it with `node apps/web/build.mjs` and rebuild, or give --site DIR".into());
    }
    if let Some(file) = &options.session_file {
        check_session_location(&site, file)?;
    }
    let settings = settings::Settings::open(options.settings.clone().unwrap_or_else(|| program.settings.clone()))?;
    let roots = files::Roots::default();
    for dir in &options.allow {
        roots.allow(dir)?;
    }
    for path in &options.manifests {
        crate::library::authorize(&roots, path)?;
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

    let (listener, port) = viewer_listener(options.port, |requested| {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, requested)))
            .map_err(|e| format!("cannot listen on 127.0.0.1:{requested}: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok((listener, port))
    })?;
    let (auth, token) = security::Auth::new();
    let (control, control_token) = match options.agent_control.then(crate::control::Control::new) {
        Some((control, token)) => (Some(control), Some(token)),
        None => (None, None),
    };
    let session_file = options
        .session_file
        .zip(control_token.as_deref())
        .map(|(path, key)| SessionFile::write(path, port, key))
        .transpose()?;
    let app = Arc::new(App {
        session_file,
        site,
        auth,
        roots,
        settings,
        network: Default::default(),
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
        bundled: rnl_viewer_files::bundled::find(program.bundled.iter().cloned())
            .and_then(|root| files::canonical(&root)),
        reload_on_change: options.reload_on_change,
        minimal: options.minimal,
        control,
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
    // Keep the original protocol unless the caller chose private file delivery.
    if let (Some(token), None) = (&control_token, &app.session_file) {
        println!("control: http://127.0.0.1:{port}/control token={token}");
    }
    println!("{} {}: serving on http://127.0.0.1:{port}/ (this computer only)", program.title, version());
    let mut browser_child = None;
    let mut browser_started: Option<(launch::Browser, PathBuf)> = None;
    let mut address_file = None;
    let mut watch_page = false;
    if options.browser && program.shows == Shows::SystemBrowser {
        let file = launch::address_file(&address, &program.cache)?;
        match launch::open_with_system(&file) {
            Ok(()) => {
                println!("Opened in the system's default browser.");
                address_file = Some(file);
                watch_page = true;
            }
            Err(message) => {
                let _ = std::fs::remove_file(&file);
                eprintln!("{message}");
                eprintln!("No browser was shown; the address to open one with is below.");
                print_address(&address, port);
            }
        }
    } else if options.browser {
        let beside = std::env::current_exe().ok().and_then(|p| p.parent().map(PathBuf::from));
        match launch::find(options.named_browser.as_deref(), beside.as_deref()) {
            Ok(browser) => {
                if !launch::acceptable(browser.kind, browser.major) {
                    eprintln!("{}", launch::too_old(&browser));
                    app.clean_up();
                    std::process::exit(1);
                }
                let profile = launch::profile_dir()?;
                let file = match launch::address_file(&address, &program.cache) {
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

    // the system's browser, which the program cannot watch: the page's silence says it was closed
    if watch_page {
        let app = app.clone();
        std::thread::spawn(move || page_watch(&app));
    }

    let gate = Arc::new(Gate::default());
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (app, gate) = (app.clone(), gate.clone());
        std::thread::spawn(move || serve(&app, &gate, stream));
    }
    Ok(())
}

/// Stop the program once the page has said nothing for `GONE_AFTER` seconds, as one whose browser was closed: unless it had
/// changes not saved, which are in it and nowhere else, or never came, which is said.
fn page_watch(app: &App) {
    let started = std::time::Instant::now();
    let mut warned = false;
    loop {
        std::thread::sleep(Duration::from_secs(2));
        match app.quiet_for() {
            Some(quiet) if quiet > GONE_AFTER => {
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
            }
            Some(_) => warned = false,
            None if started.elapsed() > Duration::from_secs(GONE_AFTER) => {
                eprintln!("The page was never opened: the browser did not show it. Stopping; start the program again, or with --no-browser.");
                app.clean_up();
                std::process::exit(1);
            }
            None => {}
        }
    }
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
            // Keep the connection within its concurrency limit while discarding a rejected body.
            if written.is_ok() && answered.unread_body {
                http::close_with_unread_body(&mut stream);
            }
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
        parse(&local("test"), list.iter().map(|s| s.to_string()))
    }

    #[test]
    fn private_sessions_cannot_be_published_in_the_static_site() {
        let (_guard, dir) = crate::test_dir("private-session");
        let root = dir.join("site");
        std::fs::create_dir_all(root.join("nested")).unwrap();
        let site = assets::Site::Directory(root.clone());
        for file in [root.clone(), root.join("session"), root.join("nested/session")] {
            assert!(check_session_location(&site, &file).is_err());
        }
        check_session_location(&site, &dir.join("session")).unwrap();
    }

    #[test]
    fn session_file_requires_control_and_removes_only_its_own_record() {
        assert!(args(&["--session-file", "session"]).unwrap_err().contains("--agent-control"));
        assert!(args(&["--agent-control"]).unwrap().session_file.is_none());
        assert_eq!(
            args(&["--session-file", "session", "--agent-control"]).unwrap().session_file,
            Some("session".into())
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session");
        std::fs::write(&path, "legacy panel file").unwrap();
        assert!(SessionFile::write(path.clone(), 1234, "first").is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "legacy panel file");
        std::fs::remove_file(&path).unwrap();
        let first = SessionFile::write(path.clone(), 1234, "first").unwrap();
        let data: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(data["version"], 1);
        assert_eq!(data["kind"], "control");
        assert_eq!(data["url"], "http://127.0.0.1:1234");
        assert_eq!(data["token"], "first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        }
        let second = SessionFile::write(path.clone(), 1234, "second").unwrap();
        drop(first);
        assert!(path.exists());
        let third = SessionFile::write(path.clone(), 4321, "second").unwrap();
        drop(second);
        assert!(path.exists());
        drop(third);
        assert!(!path.exists());
    }

    #[test]
    fn automatic_ports_keep_rejected_listeners_until_the_first_usable_one() {
        for requested in [args(&[]).unwrap().port, args(&["--port", "0"]).unwrap().port] {
            let mut ports = [6669, 6697, 6000, 6665, 6666, 6667, 6668, 6679, 10080, 8080].into_iter();
            let live = Arc::new(());
            let mut attempts = 0;
            let (listener, port) = viewer_listener(requested, |p| {
                assert_eq!(p, 0);
                assert_eq!(Arc::strong_count(&live), attempts + 1);
                attempts += 1;
                Ok((live.clone(), ports.next().unwrap()))
            })
            .unwrap();
            assert_eq!(port, 8080);
            assert!(ports.next().is_none());
            assert!(Arc::ptr_eq(&listener, &live));
            assert_eq!(Arc::strong_count(&live), 2);
        }
    }

    #[test]
    fn automatic_ports_stop_on_success_exhaustion_or_bind_failure() {
        for port in [80, 443, 6664, 6670, 8080, 49152, 65535] {
            let mut once = Some(port);
            assert_eq!(viewer_listener(0, |_| Ok(((), once.take().unwrap()))).unwrap().1, port);
        }
        let mut attempts = 0;
        let err = viewer_listener(0, |_| {
            attempts += 1;
            Ok(((), 6697))
        })
        .unwrap_err();
        assert_eq!(attempts, PORT_ATTEMPTS);
        assert!(err.contains("--port"));
        let mut results = [Ok(((), 6669)), Err("bind failed".to_string())].into_iter();
        assert_eq!(viewer_listener(0, |_| results.next().unwrap()).unwrap_err(), "bind failed");
    }

    #[test]
    fn explicit_ports_are_bound_once_even_when_browsers_restrict_them() {
        for port in [6669, 6697, 8080] {
            let requested = args(&["--port", &port.to_string()]).unwrap().port;
            for answer in [Ok(((), port)), Err("address in use".to_string())] {
                let mut once = Some(answer.clone());
                let result = viewer_listener(requested, |p| {
                    assert_eq!(p, port);
                    once.take().unwrap()
                });
                assert_eq!(result, answer);
            }
        }
    }

    #[test]
    fn a_program_that_shows_the_systems_browser_takes_no_browser_of_its_own() {
        let system = Program { shows: Shows::SystemBrowser, ..local("test") };
        let parsed = parse(&system, ["--no-browser", "a.sp"].iter().map(|s| s.to_string())).unwrap();
        assert!(!parsed.browser);
        assert_eq!(parsed.files, vec![PathBuf::from("a.sp")]);
        let refused = parse(&system, ["--browser", "firefox"].iter().map(|s| s.to_string())).unwrap_err();
        assert!(refused.contains("--browser is not an option"), "{refused}");
        // the local viewer takes it
        assert_eq!(args(&["--browser", "firefox"]).unwrap().named_browser.as_deref(), Some("firefox"));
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
        assert!(!o.minimal);
        assert!(args(&["--minimal", "a.sp"]).unwrap().minimal);
        let options = args(&["--manifest", "a.json", "--manifest", "b.json", "entry.sp"]).unwrap();
        assert_eq!(options.manifests, vec![PathBuf::from("a.json"), PathBuf::from("b.json")]);
        assert_eq!(options.files, vec![PathBuf::from("entry.sp")]);
        assert!(args(&["--manifest"]).is_err());
        assert!(args(&["--port"]).is_err());
        assert!(args(&["--port", "x"]).is_err());
        assert!(args(&["--port", "70000"]).is_err());
        assert!(args(&["--nope"]).unwrap_err().contains("not an option"));
        assert_eq!(args(&["--help"]).err(), Some(String::new()));
    }
}
