//! Serve mode, `rnl-viewer --serve [OPTIONS] [FILE]...`: the web viewer served on the loopback address and shown by a
//! browser, as the local viewer serves it (crates/rnl-viewer-serve, with the same security: a one-time address, a key of
//! the session, the folders allowed), for an agent's browser panel, or a browser of the user's. `main()` comes here first,
//! before Tauri: no window and no WebView are made. Without `--no-browser` the page opens in the system's default browser,
//! and the program stops when the page has been silent for three minutes; with it, the first line printed is the address.
//!
//! It keeps the desktop's own settings (`settings.json` in the app's configuration folder, kept per key by
//! rnl_viewer_files::settings, so that the window and serve mode, both open, lose nothing of each other's), and finds the
//! public packages where the desktop finds them (public_packages.rs). The page's fonts are the ones the window embeds
//! (apps/viewer-ui/fonts), which the site leaves out (rnl-viewer-serve's feature `page-fonts-from-program`).

use std::ffi::OsString;
use std::path::PathBuf;

use rnl_viewer_files::bundled::DIR;
use rnl_viewer_serve::cli::{serve_as, Program, Shows};

/// The option that asks for serve mode: the first of the command line.
pub const FLAG: &str = "--serve";

const HELP: &str = "\
RNL Viewer, serve mode: the web viewer served on this computer, shown by a browser

usage: rnl-viewer --serve [OPTIONS] [FILE]...

  --port N          the port to listen on (default: one the system gives); use the same on both sides of ssh -L
  --no-browser      show no browser: print the address, which works once, to open in one, on the first
                    line (for an agent's browser panel); nothing then stops the program but Ctrl-C (or the
                    end of its process). Without it the system's default browser shows the page, and the
                    program stops when the page has said nothing for three minutes
  --reload-on-change  read a file shown again at once when it changes on disk, keeping the view, in this
                    run (File > Reload Changed Files Automatically, which this does not save)
  --minimal         open the page in minimal mode for this launch
  --allow FOLDER    let the page read and write below FOLDER too; may be repeated. The folder of each file
                    opened, and the one above it, are allowed already; for a library's manifest, the
                    folders it names
  --site DIR        serve the web viewer from DIR instead of the copy in the program
  --settings FILE   keep the settings in FILE (default: the desktop viewer's own)
  --agent-control   let an agent run the page's commands through the program: the address and the token
                    to ask with are printed on a line `control: URL token=TOKEN`, and nowhere else
  --version, --help

usage: rnl-viewer --control URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...
       rnl-viewer --control URL --list | --state

  asks the viewer at URL, started with --agent-control in window or serve mode, to run a command (--list
  lists them, --state tells the page's state), with the token in $RNL_VIEWER_CONTROL or --token TOKEN,
  and prints the page's answer as JSON. --arg gives an argument as text (true and false as such),
  --json as JSON. The page runs one request at a time; one that shows a dialog answers with what it asks.

The settings are the desktop viewer's: PATH, the language, the View menu's choices.
";

/// Whether the command line asks for serve mode: `--serve` first.
pub fn asked(mut args: impl Iterator<Item = OsString>) -> bool {
    args.next().is_some_and(|first| first == FLAG)
}

/// Whether the command line asks a viewer to run a command of its page: `--control` first.
pub fn control_asked(mut args: impl Iterator<Item = OsString>) -> bool {
    args.next().is_some_and(|first| first == rnl_viewer_serve::cli::CONTROL)
}

/// Ask a viewer started with `--agent-control` to run a command of its page, as the command line after
/// `--control` says, print its answer, and end the process (rnl-viewer-serve `cli::control_client`).
pub fn control() -> ! {
    #[cfg(windows)]
    console::attach();
    std::process::exit(rnl_viewer_serve::cli::control_client("rnl-viewer --control", std::env::args().skip(2)))
}

/// Serve the web viewer as the command line after `--serve` says, and end the process when it is done or wrong. `context` is
/// the app's (tauri.conf.json), for its identifier and the folder of its resources.
pub fn main<R: tauri::Runtime>(context: tauri::Context<R>) {
    #[cfg(windows)]
    console::attach();
    let identifier = context.config().identifier.clone();
    let config = dirs::config_dir().map(|d| d.join(&identifier));
    // (the smoke tests keep the settings apart, as the window's do: settings.rs)
    #[cfg(debug_assertions)]
    let config = std::env::var_os("RNL_VIEWER_TEST_CONFIG_DIR").map(PathBuf::from).or(config);
    let Some(config) = config else {
        eprintln!("rnl-viewer --serve: the folder of the settings cannot be found");
        std::process::exit(1);
    };
    let cache =
        dirs::cache_dir().map(|d| d.join(&identifier)).unwrap_or_else(|| std::env::temp_dir().join(&identifier));
    // the public packages, where the desktop finds them: in the resources, beside the program, in /usr/share/rnl-viewer
    let resources = tauri::utils::platform::resource_dir(context.package_info(), &tauri::Env::default()).ok();
    let beside = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent).map(|d| d.to_path_buf());
    let bundled = [resources, beside, Some(PathBuf::from("/usr/share/rnl-viewer"))]
        .into_iter()
        .flatten()
        .map(|d| d.join(DIR))
        .collect();
    // the page's fonts: the window's own, which the context holds for the whole run
    let context: &'static tauri::Context<R> = Box::leak(Box::new(context));
    let assets = context.assets();
    let also: rnl_viewer_serve::cli::Also = Box::new(move |path: &str| {
        if !path.starts_with("fonts/") {
            return None;
        }
        assets.get(&tauri::utils::assets::AssetKey::from(path))
    });
    let program = Program {
        name: "rnl-viewer --serve",
        title: "RNL Viewer",
        version: env!("CARGO_PKG_VERSION"),
        help: HELP.to_string(),
        settings: config.join("settings.json"),
        cache,
        bundled,
        shows: Shows::SystemBrowser,
        also: Some(also),
    };
    serve_as(program, std::env::args().skip(2));
}

/// The output of a program of the Windows GUI subsystem, which has no console of its own.
#[cfg(windows)]
pub(crate) mod console {
    use windows_sys::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    use windows_sys::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE,
    };

    /// Write where the user or the agent that started the program reads: a pipe or a file given to it (an agent's, which
    /// reads the address on the first line) is written to as it is; else, started from a console's shell, the program
    /// writes to that console, which it attaches to. The shell does not wait for it, so its prompt and the program's lines
    /// may mix; Ctrl-C stops it, and its process number is printed.
    pub fn attach() {
        // SAFETY: the standard handles are the process's; one that was given (a pipe, a file) is kept, and the console's
        // output, opened by its name, is given to both only when there was none.
        unsafe {
            let out = GetStdHandle(STD_OUTPUT_HANDLE);
            if !out.is_null() && out != INVALID_HANDLE_VALUE {
                return;
            }
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                return;
            }
            let name: Vec<u16> = "CONOUT$\0".encode_utf16().collect();
            let console = CreateFileW(
                name.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            );
            if console != INVALID_HANDLE_VALUE {
                SetStdHandle(STD_OUTPUT_HANDLE, console);
                let err = GetStdHandle(STD_ERROR_HANDLE);
                if err.is_null() || err == INVALID_HANDLE_VALUE {
                    SetStdHandle(STD_ERROR_HANDLE, console);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = OsString> {
        list.iter().map(OsString::from).collect::<Vec<_>>().into_iter()
    }

    #[test]
    fn serve_mode_is_asked_for_by_serve_first_and_by_nothing_else() {
        assert!(asked(args(&["--serve"])));
        assert!(asked(args(&["--serve", "--no-browser", "a.sp"])));
        // a file named so, or the option after a file, is the window's: as the window takes them (session.rs)
        assert!(!asked(args(&["a.sp", "--serve"])));
        assert!(!asked(args(&[])));
        assert!(!asked(args(&["--serve-x"])));
        // and the client of a program in serve mode: the same
        assert!(control_asked(args(&["--control", "http://127.0.0.1:1/control", "fit"])));
        assert!(!control_asked(args(&["a.sp", "--control"])));
        assert!(!control_asked(args(&["--serve", "--control"])));
    }
}
