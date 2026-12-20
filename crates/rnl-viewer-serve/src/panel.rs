//! One panel transaction. No regular viewer session, settings, control queue or file routes.

mod files;
mod server;
#[cfg(test)]
mod tests;

use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Map, Value};

use crate::{assets::Site, cli::Program, control, launch, security};

pub(crate) fn is_mode(arg: &str) -> bool {
    matches!(arg, "--panel-push" | "--panel-pull" | "--panel-exec")
}

pub(crate) fn help(name: &str) {
    println!(
        "
usage: {name} --panel-push [--port P] [--key K] [--level NAME] [--lang TAG] [--timeout SEC]
       [--no-browser] [--site DIR] [--include-std] [--auto-include] (FILE | --manifest PATH [--entry NAME])
       {name} --panel-pull --port P [--key K] [--out FILE] [--force] [--keep] [--timeout SEC]
       {name} --panel-exec --port P [--key K] [--out FILE] [--timeout SEC] COMMAND
       [--arg KEY=VALUE]... [--json KEY=JSON]...

  Serve one sidebar job on loopback. Push prints the private URL and port/key before waiting
  (default 60 seconds). Push sends the host locale when available. Use --lang zh-CN, for
  example, to choose a language. For an open page reuse its port and key with --no-browser. Pull and
  exec wait 15 seconds by default. Set RNL_PANEL_KEY instead of giving --key. Only --out
  writes a file. Pull --keep leaves edits pending. Pull --force overrides a disk conflict."
    );
}

struct Push {
    file: PathBuf,
    manifest: bool,
    entry: Option<String>,
    level: Option<String>,
    lang: Option<String>,
    browser: bool,
    include_std: bool,
    auto_include: bool,
}

enum Task {
    Push(Push),
    Pull { keep: bool, force: bool },
    Exec { command: String, args: Map<String, Value> },
}

struct Options {
    task: Task,
    port: u16,
    key: String,
    timeout: Duration,
    out: Option<PathBuf>,
    site: Site,
}

fn token(s: &str) -> bool {
    (8..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn language_tag(s: &str) -> Option<String> {
    let tag = s.trim();
    (tag.as_bytes().first()?.is_ascii_alphanumeric()
        && tag.len() <= 32
        && tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    .then(|| tag.replace('_', "-"))
}

#[cfg(any(unix, test))]
fn normalize_posix_locale(locale: &str) -> Option<String> {
    let tag = locale.split(['.', '@']).next()?.trim();
    if tag.eq_ignore_ascii_case("C") || tag.eq_ignore_ascii_case("POSIX") {
        return None;
    }
    language_tag(tag)
}

#[cfg(unix)]
fn system_locale() -> Option<String> {
    // Even C or POSIX in a higher-priority variable overrides a lower-priority language.
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|s| !s.trim().is_empty())?;
    normalize_posix_locale(&locale)
}

#[cfg(windows)]
fn system_locale() -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(lp_locale_name: *mut u16, cch_locale_name: i32) -> i32;
    }
    const LOCALE_NAME_MAX_LENGTH: usize = 85;
    let mut buf = [0u16; LOCALE_NAME_MAX_LENGTH];
    // SAFETY: buf is writable for the supplied number of UTF-16 code units, including the terminator.
    let len = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    let name = buf.get(..len as usize)?.strip_suffix(&[0])?;
    language_tag(&String::from_utf16(name).ok()?)
}

#[cfg(not(any(unix, windows)))]
fn system_locale() -> Option<String> {
    None
}

impl Push {
    fn url(&self, port: u16, key: &str) -> String {
        let query = self.lang.as_ref().map_or_else(String::new, |tag| format!("&lang={tag}"));
        format!("http://127.0.0.1:{port}/?shell=panel{query}#k={key}")
    }

    fn job(&self, id: &str, system_lang: Option<String>) -> Result<Value, Value> {
        let (entry, comment, files, manifest) = if self.manifest {
            files::collect_manifest(&self.file, self.entry.as_deref()).map_err(|e| failure("read", e))?
        } else {
            let (entry, comment, files) = files::collect(&self.file).map_err(|e| failure("read", e))?;
            (entry, comment, files, Value::Null)
        };
        Ok(json!({
            "id": id, "op": "push", "entry": entry, "commentFile": comment, "files": files, "manifest":manifest,
            "level": self.level, "lang": self.lang, "systemLang": system_lang,
            "includeStd": self.include_std, "autoInclude": self.auto_include
        }))
    }
}

fn parse(mode: &str, mut args: impl Iterator<Item = String>, key: Option<String>) -> Result<Options, String> {
    let push = mode == "--panel-push";
    let pull = mode == "--panel-pull";
    let mut key = key.filter(|k| !k.is_empty());
    let mut port = 0;
    let mut timeout = if push { 60 } else { 15 };
    let (mut level, mut out, mut operand) = (None, None, None);
    let (mut manifest, mut entry) = (None, None);
    let mut lang = None;
    let (mut browser, mut include_std, mut auto_include) = (true, false, false);
    let (mut force, mut keep) = (false, false);
    let mut site = Site::Embedded;
    let mut fields = Map::new();
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--key" => key = Some(value()?),
            "--port" => port = value()?.parse().map_err(|_| "invalid port")?,
            "--timeout" => timeout = value()?.parse::<u32>().map_err(|_| "invalid timeout")?,
            "--site" if push => site = Site::Directory(value()?.into()),
            "--manifest" if push && manifest.is_none() => manifest = Some(value()?),
            "--entry" if push && entry.is_none() => entry = Some(value()?),
            "--level" if push => level = Some(value()?),
            "--lang" if push => {
                lang = Some(language_tag(&value()?).ok_or("--lang needs 1 to 32 ASCII letters, digits, '-' or '_'")?);
            }
            "--no-browser" if push => browser = false,
            "--include-std" if push => include_std = true,
            "--auto-include" if push => auto_include = true,
            "--out" if !push => out = Some(PathBuf::from(value()?)),
            "--force" if pull => force = true,
            "--keep" if pull => keep = true,
            "--arg" | "--json" if !push && !pull => {
                let (k, v) = control::argument(&arg, &value()?)?;
                fields.insert(k, v);
            }
            s if s.starts_with("--") || pull || operand.is_some() => {
                return Err(format!("unexpected argument for {mode}"))
            }
            _ => operand = Some(arg),
        }
    }
    if !push && port == 0 {
        return Err(format!("{mode} needs a nonzero --port"));
    }
    if force && out.is_none() {
        return Err("--force needs --out".into());
    }
    let key = match key {
        Some(k) if token(&k) => k,
        Some(_) => return Err("the panel key must be 8 to 128 letters, digits, '-' or '_'".into()),
        None if push => security::random_hex()[..24].to_string(),
        None => return Err("give --key or set RNL_PANEL_KEY".into()),
    };
    let task = if push {
        if manifest.is_some() && operand.is_some() || entry.is_some() && manifest.is_none() {
            return Err("choose a file or --manifest PATH [--entry NAME]".into());
        }
        Task::Push(Push {
            manifest: manifest.is_some(),
            entry,
            file: manifest.or(operand).ok_or("--panel-push needs a file or --manifest")?.into(),
            level,
            lang,
            browser,
            include_std,
            auto_include,
        })
    } else if pull {
        Task::Pull { keep, force }
    } else {
        Task::Exec { command: operand.filter(|s| !s.is_empty()).ok_or("--panel-exec needs a command")?, args: fields }
    };
    Ok(Options { task, port, key, timeout: Duration::from_secs(timeout.into()), out, site })
}

fn failure(code: &str, message: impl ToString) -> Value {
    json!({"ok":false, "code":code, "error":message.to_string()})
}

fn print_line(value: &Value) -> io::Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{value}")?;
    out.flush()
}

pub(crate) fn run(mut args: impl Iterator<Item = String>, program: &Program) -> i32 {
    let mode = args.next().unwrap();
    let args: Vec<_> = args.collect();
    if matches!(args.as_slice(), [arg] if arg == "--help" || arg == "-h") {
        help(program.name);
        return 0;
    }
    let options = match parse(&mode, args.into_iter(), std::env::var("RNL_PANEL_KEY").ok()) {
        Ok(o) => o,
        Err(e) => {
            let _ = print_line(&failure("usage", e));
            return 2;
        }
    };
    match start(options) {
        Ok(()) => 0,
        Err(error) => {
            let _ = print_line(&error);
            1
        }
    }
}

fn start(options: Options) -> Result<(), Value> {
    let mut code = "bind";
    let (listener, port) = crate::cli::viewer_listener(options.port, |requested| {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, requested)).map_err(|e| {
            if e.kind() == io::ErrorKind::AddrInUse {
                code = "port-in-use";
            }
            e.to_string()
        })?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        Ok((listener, port))
    })
    .map_err(|e| failure(code, e))?;
    let id = security::random_hex();
    let key = &options.key;
    let job = match &options.task {
        Task::Push(push) => {
            let url = push.url(port, key);
            {
                let mut stdout = io::stdout().lock();
                writeln!(stdout, "{url}\npanel: port={port} key={key}")
                    .and_then(|_| stdout.flush())
                    .map_err(|e| failure("stdout", e))?;
            }
            let job = push.job(&id, system_locale())?;
            if push.browser {
                if options.site.is_empty() {
                    return Err(failure("site", "no panel site to open, give --site DIR"));
                }
                launch::open_with_system(Path::new(&url)).map_err(|e| failure("browser", e))?;
            }
            job
        }
        Task::Pull { keep, .. } => json!({"id":id,"op":"pull","keep":keep}),
        Task::Exec { command, args } => {
            json!({"id":id,"op":"exec","command":command,"args":args,"wantsFile":options.out.is_some()})
        }
    };
    server::serve(listener, options, port, job)
}

impl Task {
    /// No path supplied by the page is ever used to address the file system.
    fn finish(&self, port: u16, out: Option<&Path>, result: Value, ack: &mut Value) -> Result<Value, String> {
        match self {
            Self::Push(_) => Ok(json!({"ok":true,"op":"push","port":port,"result":result})),
            Self::Pull { force, .. } => {
                let files = result["files"].as_array().ok_or("expected a files array")?;
                let mut output =
                    json!({"ok":true,"op":"pull","pendingCount":result["pendingCount"],"summary":result["summary"]});
                if let Some(path) = out {
                    match files.as_slice() {
                        [] => {}
                        [one] => {
                            let name = one["path"].as_str().ok_or("missing comment path")?;
                            let (bytes, hash) = files::save_comment(path, one, *force)?;
                            ack["baseHashes"] = json!({(name): hash});
                            output["bytes"] = bytes.into();
                            output["path"] = json!(path);
                        }
                        _ => return Err("more than one changed file for --out".into()),
                    }
                } else {
                    output["files"] = result["files"].clone();
                }
                Ok(output)
            }
            Self::Exec { command, .. } => {
                if let Some(path) = out {
                    let bytes = files::export(path, &result)?;
                    Ok(json!({"ok":true,"op":"exec","command":command,"path":path,"bytes":bytes}))
                } else {
                    Ok(json!({"ok":true,"op":"exec","command":command,"result":result}))
                }
            }
        }
    }
}
