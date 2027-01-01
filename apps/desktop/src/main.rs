//! RNL Viewer: open a netlist, draw its levels, show its text and diagnostics, and follow an
//! instance or a net between the drawing and the text. It can edit the text, build it again from the
//! texts in memory, and write the files the user changed when the user saves them (decision 0011);
//! it can solve the netlist as a preview, and save a solved copy where the user says (decision
//! 0010); it saves a project's archive, and opens one into a folder, where the user says
//! (project.rs), and exports an image of a level where the user says (export.rs). It writes no
//! file otherwise, and as opened, objects without a position are not drawn.

// Viewer is a GUI application, including local fast/debug builds. The CLI keeps its console.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod agent;
mod comments;
mod core_thread;
mod export;
mod files;
mod formats;
mod library;
mod load_progress;
#[cfg(target_os = "macos")]
mod macos;
mod manifest;
mod menu;
mod network;
mod pool;
mod project;
mod public_packages;
mod reading;
mod serve;
mod session;
mod settings;
mod solve;
mod startup;
mod units;

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use core_thread::Core;
use files::{Saved, SavedFile};
use rnl_view::UnplacedDrawing;
use rnl_viewer_files::watch::Watcher;
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow, WindowEvent};
use tauri_plugin_dialog::DialogExt;

/// Whether the files of the document shown have changes that are not saved: for asking before the window closes
/// (decision 0011).
#[derive(Default)]
struct Unsaved(AtomicBool);

impl Unsaved {
    fn unsaved(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Close the app, or, with changes not saved, ask the page, which asks the user: it quits when they say.
fn request_exit(app: &AppHandle) {
    if app.state::<Unsaved>().unsaved() {
        let _ = app.emit_to("main", "close-requested", ());
    } else {
        app.exit(0);
    }
}

/// The switch that opens the WebView's DevTools port on 127.0.0.1, as in Chromium and Electron:
/// `--remote-debugging-port=PORT`, through which the smoke test drives the page. The app gives it to
/// WebView2 itself, which takes it from the app also where the app runs elevated, as on GitHub's
/// runners, and ignores WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS there.
const DEVTOOLS_SWITCH: &str = "--remote-debugging-port=";

/// What wry gives WebView2 when the app gives it nothing, which arguments of the app's own must
/// repeat: no mini menu, PDF menu nor SmartScreen, and media that may play by itself.
const WEBVIEW_ARGS: &str =
    "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

/// The port of the DevTools switch among the command line's arguments, if any.
fn devtools_port(args: impl IntoIterator<Item = OsString>) -> Option<u16> {
    args.into_iter().find_map(|a| a.to_str()?.strip_prefix(DEVTOOLS_SWITCH)?.parse().ok())
}

const MINIMAL_SWITCH: &str = "--minimal";

/// The window's arguments after removing the one-use session and its filename.
fn window_arguments(args: impl IntoIterator<Item = OsString>) -> impl Iterator<Item = OsString> {
    let mut args = args.into_iter();
    std::iter::from_fn(move || loop {
        let arg = args.next()?;
        if arg != "--session" {
            return Some(arg);
        }
        args.next();
    })
}

/// The first file among the window's arguments.
fn file_argument(args: impl IntoIterator<Item = OsString>) -> Option<OsString> {
    window_arguments(args)
        .find(|arg| arg != agent::FLAG && arg != MINIMAL_SWITCH && !arg.to_string_lossy().starts_with(DEVTOOLS_SWITCH))
}

#[tauri::command]
fn initial_minimal() -> bool {
    window_arguments(std::env::args_os().skip(1)).any(|arg| arg == MINIMAL_SWITCH)
}

/// Netlist and package extensions for both dialogs. Only Open also offers library manifests.
static NETLISTS: std::sync::LazyLock<Vec<&str>> = std::sync::LazyLock::new(rnl_view::listed_suffixes);

fn open_extensions() -> Vec<&'static str> {
    let mut supported = NETLISTS.to_vec();
    // The Windows backend of rfd 0.16 prefixes each extension with "*." and joins them
    // with semicolons for IFileDialog. Append the literal names to that last pattern.
    // Other backends take extensions only. All files and Open Library Folder still work there.
    #[cfg(windows)]
    supported.extend(["rnl.json", "rnl.lib.json;rnl.lib.json;rnl-library.json;rnl.json"]);
    #[cfg(not(windows))]
    supported.extend(["rnl.json", "rnl.lib.json"]);
    supported
}

/// Name the window `title`, which the page writes the same in every shell (apps/viewer-ui/window-title.js): the
/// document shown, with a dot before it while its files have changes not saved.
#[tauri::command]
fn set_title(window: WebviewWindow, title: String) {
    let _ = window.set_title(&title);
}

/// The drawings of the objects at `items` of `levels[level].unplaced` of the reading shown, the last one read with
/// `keep` (reading.rs): `{ svg }` each, in order. The page asks for the rows it shows, with their `names`, which must
/// be those of that reading: a request about another one is refused.
#[tauri::command]
async fn unplaced_drawings(
    core: State<'_, Core>,
    level: usize,
    items: Vec<usize>,
    names: Vec<String>,
) -> Result<Vec<UnplacedDrawing>, String> {
    let core = core.inner().clone();
    tauri::async_runtime::spawn_blocking(move || core.run(move |drawn| drawn.unplaced(level, &items, &names)))
        .await
        .map_err(|e| e.to_string())??
}

/// Write the files of the netlist at `entry` that the user chose to save where they were read from,
/// each in its encoding, and say which: nothing else is written (decision 0011). Unless the user
/// said to `overwrite`, a file that is not what it was when it was read is not written, nor are the
/// others; the names of those files are given back.
#[tauri::command]
async fn save_files(
    app: AppHandle,
    entry: String,
    files: Vec<SavedFile>,
    overwrite: Option<bool>,
    encoding: Option<rnl_files::codec::OutputEncoding>,
) -> Result<Saved, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let entry = std::path::absolute(&entry).map_err(|e| format!("{entry}: {e}"))?;
        let entry = entry.to_string_lossy();
        let saved =
            files::save_all_with_encoding(&entry, &files, overwrite.unwrap_or(false), encoding.unwrap_or_default())?;
        // the app's own writes are not changes on disk to tell of (rnl_viewer_files::watch)
        let watcher = app.state::<Watcher>();
        if !saved.written.is_empty() {
            for f in &files {
                watcher.wrote(std::path::Path::new(&files::located(&entry, &f.path)));
            }
        }
        Ok(saved)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The files of the document shown, which the page gives, are looked at for a change on disk once a second.
#[tauri::command]
fn watch_files(watcher: State<'_, Watcher>, paths: Vec<String>) {
    for path in paths.iter().map(std::path::Path::new).filter(|p| p.is_absolute()) {
        watcher.watch(path);
    }
}

/// Replace the folder watched for new, removed or changed comment files. No folder while a comment file is shown.
#[tauri::command]
async fn watch_comment_folder(app: AppHandle, folder: Option<String>) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let folder = folder.map(PathBuf::from).filter(|p| p.is_absolute() && p.is_dir());
        app.state::<Watcher>().watch_comment_folder("", folder);
    })
    .await
    .map_err(|e| e.to_string())
}

/// What changed on disk since `since`: the version now, the files as the page gave them, and whether to rediscover
/// comment files.
#[tauri::command]
fn file_changes(watcher: State<'_, Watcher>, since: u64) -> serde_json::Value {
    let (version, changed, folder) = watcher.since(since, "");
    let changed: Vec<String> = changed.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    serde_json::json!({ "version": version, "changed": changed, "commentFilesChanged": folder.unwrap_or(false) })
}

/// Ask where to save the text of the netlist, write it there, and give its path; None when the
/// dialog is cancelled. `entry` is the file the netlist was opened from, if it was, for the folder
/// the dialog starts in. The dialog has asked before a file of that name is replaced; a link is
/// never written through (rnl-viewer-files).
#[tauri::command]
async fn save_file_as(
    window: WebviewWindow,
    entry: Option<String>,
    name: String,
    text: String,
    encoding: Option<rnl_files::codec::OutputEncoding>,
    new_only: Option<bool>,
) -> Result<Option<String>, String> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or("netlist.sp").to_string();
    let mut dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(menu::text(window.app_handle(), "Save As"))
        .set_file_name(name)
        .add_filter(menu::text(window.app_handle(), "Netlists and packages"), &NETLISTS[..]);
    if let Some(dir) =
        entry.as_ref().map(PathBuf::from).and_then(|p| p.parent().map(PathBuf::from)).filter(|d| d.is_dir())
    {
        dialog = dialog.set_directory(dir);
    }
    let chosen =
        tauri::async_runtime::spawn_blocking(move || dialog.blocking_save_file()).await.map_err(|e| e.to_string())?;
    let Some(chosen) = chosen else { return Ok(None) };
    let to = chosen.into_path().map_err(|e| e.to_string())?;
    files::save_as(
        entry.as_deref().map(std::path::Path::new),
        &to,
        &text,
        encoding.unwrap_or_default(),
        !new_only.unwrap_or_default(),
    )?;
    window.state::<Watcher>().wrote(&to);
    agent::allow_file(window.app_handle(), &to);
    Ok(Some(to.to_string_lossy().into_owned()))
}

/// The page says whether files have changes that are not saved: closing the window asks the page first.
#[tauri::command]
fn set_dirty(unsaved: State<'_, Unsaved>, dirty: bool) {
    unsaved.0.store(dirty, Ordering::SeqCst);
}

/// Close the app, which the page asked the user about.
#[tauri::command]
fn quit(app: AppHandle) {
    app.exit(0);
}

/// The initialized page is ready to replace the native Windows startup surface.
#[tauri::command]
fn finish_startup(window: WebviewWindow, startup: State<'_, startup::Startup>) -> Result<(), String> {
    startup.finish(&window)
}

/// The file listener and initial document are ready, independently of the early native paint handoff.
#[tauri::command]
fn open_events_ready(app: AppHandle) {
    #[cfg(target_os = "macos")]
    macos::ready(&app);
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

/// Ask for a file to open; None when the dialog is cancelled.
#[tauri::command]
async fn pick_file(window: WebviewWindow) -> Option<String> {
    let dialog = window
        .dialog()
        .file()
        .set_parent(&window)
        .set_title(menu::text(window.app_handle(), "Open"))
        .add_filter(menu::text(window.app_handle(), "Netlists, packages and library manifests"), &open_extensions())
        .add_filter(menu::text(window.app_handle(), "Netlists and packages"), &NETLISTS[..])
        .add_filter(menu::text(window.app_handle(), "All files"), &["*"]);
    let picked = tauri::async_runtime::spawn_blocking(move || dialog.blocking_pick_file()).await.ok()??;
    let path = picked.into_path().ok()?;
    agent::allow_file(window.app_handle(), &path);
    Some(path.to_string_lossy().into_owned())
}

/// The file named on the command line, if any.
#[tauri::command]
fn initial_file(app: AppHandle) -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Some(path) = macos::initial(&app) {
        agent::allow_file(&app, std::path::Path::new(&path));
        return Some(path);
    }
    let arg = file_argument(std::env::args_os().skip(1))?;
    let path = std::path::absolute(PathBuf::from(arg)).ok()?;
    agent::allow_file(&app, &path);
    Some(path.to_string_lossy().into_owned())
}

/// Windows owns the choice of a default application; show its supported settings UI.
#[tauri::command]
fn open_default_apps(app: AppHandle) -> Result<(), String> {
    #[cfg(windows)]
    {
        use tauri_plugin_opener::OpenerExt;
        app.opener().open_url("ms-settings:defaultapps", None::<&str>).map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        Err("File associations are configured in the operating system.".into())
    }
}

#[tauri::command]
fn core_build_info() -> serde_json::Value {
    serde_json::json!({ "version": rnl_solve::CORE_VERSION, "commit": rnl_solve::BUILD_COMMIT })
}

/// The app's context, from tauri.conf.json: made in this one place, which the window and serve mode both take.
fn context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

const HELP: &str = "\
RNL Viewer: desktop schematic viewer for Rich Netlist (RNL) documents

usage: rnl-viewer [OPTIONS] [FILE]
       rnl-viewer --serve [OPTIONS] [FILE]...
       rnl-viewer --serve --panel-push | --panel-pull | --panel-exec ...
       rnl-viewer --control URL COMMAND [--arg KEY=VALUE]... [--json KEY=JSON]...

  --minimal         open the desktop window in minimal mode for this launch
  --agent-control   allow an agent to control the desktop window over loopback
  --serve           serve the viewer in a browser or agent panel (--serve --help for options)
  --control         send a command to a viewer started with --agent-control
  --version, -V     print the Viewer and core versions and exit
  --help, -h        print this message and exit
";

/// Whether the first argument asks for top-level `--version` / `--help` without launching the GUI.
fn cli_info_asked(args: impl IntoIterator<Item = OsString>) -> Option<&'static str> {
    match args.into_iter().next().as_deref().and_then(|s| s.to_str()) {
        Some("--version" | "-V") => Some("version"),
        Some("--help" | "-h") => Some("help"),
        _ => None,
    }
}

fn main() {
    // serve mode: the web viewer for a browser, with no window (serve.rs)
    if serve::asked(std::env::args_os().skip(1)) {
        return serve::main(context());
    }
    // and the client that asks a viewer to run a command of its page (serve.rs)
    if serve::control_asked(std::env::args_os().skip(1)) {
        serve::control();
    }
    // top-level --version / --help: answer on stdout without starting a Tauri GUI window
    if let Some(kind) = cli_info_asked(std::env::args_os().skip(1)) {
        #[cfg(windows)]
        serve::console::attach();
        if kind == "version" {
            println!(
                "rnl-viewer {} (core {} {})",
                env!("CARGO_PKG_VERSION"),
                rnl_solve::CORE_VERSION,
                rnl_solve::BUILD_COMMIT
            );
        } else {
            print!("{HELP}");
        }
        let _ = std::io::Write::flush(&mut std::io::stdout());
        return;
    }
    let startup = startup::Startup::new();
    let session = session::read(std::env::args_os().skip(1)).expect("the viewer session could not be read");
    let mut context = context();
    // Keep the small-logo strokes in the title bar and taskbar, including at higher system DPI.
    #[cfg(windows)]
    context.set_default_window_icon(Some(tauri::include_image!("icons/32x32.png")));
    if let Some(position) = session.as_ref().and_then(|s| s.get("position")) {
        if let Some(window) = context.config_mut().app.windows.first_mut() {
            window.x = position["x"].as_f64();
            window.y = position["y"].as_f64();
        }
    }
    if let Some(port) = devtools_port(std::env::args_os().skip(1)) {
        for window in &mut context.config_mut().app.windows {
            window.additional_browser_args = Some(format!("{WEBVIEW_ARGS} {DEVTOOLS_SWITCH}{port}"));
        }
    }
    let builder = tauri::Builder::default();
    #[cfg(target_os = "macos")]
    let builder = builder.manage(macos::OpenedFiles::default());
    builder
        .plugin(tauri_plugin_dialog::init())
        // opens a release's page for Help > Check for Updates; the capability limits it to the repository's
        .plugin(tauri_plugin_opener::init())
        .manage(solve::Solves::default())
        .manage(Unsaved::default())
        .manage(settings::Settings::default())
        .manage(session::Initial(Mutex::new(session)))
        .manage(Core::new())
        .manage(library::Library::default())
        .manage(project::Choices::default())
        .manage(Watcher::default())
        .manage(menu::Drawn::default())
        .manage(network::NetworkAccess::default())
        .manage(reading::KeptTexts::default())
        .manage(agent::Scope::default())
        .manage(startup)
        .setup(|app| {
            public_packages::init(app.handle());
            let control = if agent::asked(std::env::args_os().skip(1)) {
                agent::start(app.handle())?
            } else {
                agent::WindowControl::default()
            };
            app.manage(control);
            // the files of the document shown, looked at once a second (rnl_viewer_files::watch)
            let handle = app.handle().clone();
            std::thread::spawn(move || loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
                handle.state::<Watcher>().poll();
            });
            Ok(())
        })
        .menu(menu::menu)
        .on_menu_event(|app, event| match event.id().as_ref() {
            "exit" => request_exit(app),
            id => {
                let _ = app.emit_to("main", "menu", id);
            }
        })
        .on_page_load(|webview, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Started {
                if let Some(control) = webview.try_state::<agent::WindowControl>() {
                    agent::page_left(&control);
                }
                if let Some(network) = webview.try_state::<network::NetworkAccess>() {
                    network.clear_session();
                }
            }
        })
        // the window that is asked to close with changes not saved stays, and the page asks the user
        .on_window_event(|window, event| {
            if matches!(event, WindowEvent::Destroyed) {
                if let Some(control) = window.try_state::<agent::WindowControl>() {
                    agent::shutdown(&control);
                }
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.state::<Unsaved>().unsaved() {
                    api.prevent_close();
                    let _ = window.emit("close-requested", ());
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            core_build_info,
            agent::agent_bridge_status,
            agent::agent_bridge_start,
            agent::agent_bridge_stop,
            agent::agent_bridge_rotate,
            agent::control_start,
            agent::control_next,
            agent::control_done,
            agent::agent_path,
            agent::agent_include,
            agent::agent_save_as,
            agent::agent_write,
            reading::reading_core,
            reading::read_outline,
            reading::project_outline,
            reading::read_file,
            reading::read_rest,
            reading::file_hashes,
            reading::file_texts,
            reading::file_symbols,
            reading::prepare_save,
            comments::edit_comments,
            comments::comment_file,
            comments::create_comment_file,
            comments::comment_names,
            comments::confirm_comment_file,
            set_title,
            unplaced_drawings,
            save_files,
            save_file_as,
            watch_files,
            watch_comment_folder,
            file_changes,
            set_dirty,
            quit,
            finish_startup,
            open_events_ready,
            pick_file,
            initial_file,
            initial_minimal,
            open_default_apps,
            session::initial_session,
            session::new_window,
            settings::load_settings,
            settings::save_setting,
            pool::pick_pool,
            pool::dropped_files,
            pool::bundled_files,
            pool::path_packages,
            public_packages::public_packages,
            export::export_svg,
            export::comment_summary,
            export::save_image,
            project::read_bytes,
            project::encode_like,
            project::write_project_archive,
            project::write_project_file,
            project::pick_project,
            project::pick_project_save,
            project::pick_project_folder,
            project::existing_files,
            library::update_library,
            library::library_hashes,
            formats::formats,
            formats::detect_format,
            units::library_manifest,
            units::pick_library,
            manifest::parse_manifest,
            manifest::merge_manifests,
            manifest::detect_manifest,
            network::network_fetch,
            network::network_grant,
            menu::set_view_check,
            menu::set_command_enabled,
            menu::set_menu,
            menu::set_minimal_menu,
            menu::ui_languages,
            menu::ui_catalog,
            solve::solve_preview,
            solve::solver_table,
            solve::check_solver_settings,
            solve::cancel_solve,
            solve::agent_save_solved,
            solve::save_solved_copy
        ])
        .build(context)
        .expect("the viewer window could not be started")
        .run(|app, event| {
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = event {
                macos::opened(app, urls);
            }
            #[cfg(not(target_os = "macos"))]
            let _ = (app, event);
        });
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    use serde_json::Value;

    use super::{devtools_port, file_argument};

    #[test]
    fn open_offers_only_library_patterns_besides_the_netlist_filter() {
        let extensions = super::open_extensions();
        assert!(extensions.starts_with(&super::NETLISTS));
        let extra = &extensions[super::NETLISTS.len()..];
        #[cfg(windows)]
        {
            let patterns = extra.iter().map(|s| format!("*.{s}")).collect::<Vec<_>>().join(";");
            assert_eq!(patterns, "*.rnl.json;*.rnl.lib.json;rnl.lib.json;rnl-library.json;rnl.json");
        }
        #[cfg(not(windows))]
        assert_eq!(extra, ["rnl.json", "rnl.lib.json"]);
        assert!(!super::NETLISTS.contains(&"json"));
        assert!(!rnl_view::is_listed("settings.json"));
    }

    fn config() -> Value {
        serde_json::from_str(include_str!("../tauri.conf.json")).expect("tauri.conf.json is JSON")
    }

    /// The DevTools switch opens the port, and the file is the other argument, before or after it.
    #[test]
    fn the_devtools_switch_is_not_the_file() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(devtools_port(args(&["--remote-debugging-port=9222", "a.sp"])), Some(9222));
        assert_eq!(file_argument(args(&["--remote-debugging-port=9222", "a.sp"])), Some("a.sp".into()));
        assert_eq!(file_argument(args(&["a.sp", "--remote-debugging-port=9222"])), Some("a.sp".into()));
        assert_eq!(devtools_port(args(&["a.sp"])), None);
        assert_eq!(file_argument(args(&["a.sp"])), Some("a.sp".into()));
        assert_eq!(devtools_port(args(&["--remote-debugging-port=a.sp"])), None);
        assert_eq!(file_argument(args(&["--remote-debugging-port=9222"])), None);
        assert_eq!(file_argument(args(&["--session", "session.json", "--remote-debugging-port=9222"])), None);
        assert_eq!(file_argument(args(&["--session", "session.json", "a.sp"])), Some("a.sp".into()));
        assert_eq!(file_argument(args(&["--minimal", "a.sp"])), Some("a.sp".into()));
        assert_eq!(file_argument(args(&["--minimal"])), None);
    }

    #[test]
    fn top_level_version_and_help_only_match_first_argument() {
        let args = |a: &[&str]| a.iter().map(OsString::from).collect::<Vec<_>>();
        assert_eq!(super::cli_info_asked(args(&["--version"])), Some("version"));
        assert_eq!(super::cli_info_asked(args(&["-V"])), Some("version"));
        assert_eq!(super::cli_info_asked(args(&["--help"])), Some("help"));
        assert_eq!(super::cli_info_asked(args(&["-h"])), Some("help"));
        assert_eq!(super::cli_info_asked(args(&["a.sp", "--version"])), None);
        assert_eq!(super::cli_info_asked(args(&["--minimal", "--help"])), None);
        assert_eq!(super::cli_info_asked(args(&[])), None);
    }

    /// The core's version in `[workspace.package]` of a Cargo manifest.
    fn workspace_version(manifest: &str) -> Option<&str> {
        let section = manifest.split("\n[").find(|s| s.starts_with("workspace.package]"))?;
        let line = section.lines().find(|l| l.trim_start().starts_with("version"))?;
        line.split('"').nth(1)
    }

    /// The app and installers share the Viewer version; core metadata follows the workspace.
    #[test]
    fn one_version() {
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(config()["version"], version, "tauri.conf.json");
        assert_eq!(workspace_version(include_str!("../../../Cargo.toml")), Some(rnl_solve::CORE_VERSION));
        assert_eq!(super::core_build_info()["version"], rnl_solve::CORE_VERSION);
        assert_eq!(super::core_build_info()["commit"], rnl_solve::BUILD_COMMIT);
    }

    /// The licence that the installers show and install next to the app: the repository's MIT
    /// License, and the fonts' copyright notice with the SIL Open Font License, word for word, with a
    /// line per paragraph for the installers' windows to wrap, and the dashes in ASCII, since the
    /// MSI's licence dialog reads the text as Windows-1252.
    #[test]
    fn the_installers_licence_has_both_licences() {
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let text = include_str!("../LICENSE.txt");
        assert_eq!(config()["bundle"]["licenseFile"], "LICENSE.txt");
        assert!(text.is_ascii());
        assert!(words(text).contains(&words(include_str!("../../../LICENSE"))));
        let dash = char::from_u32(0x2014).unwrap();
        assert!(words(text).contains(&words(&include_str!("../../../LICENSES/OFL-1.1.txt").replace(dash, "--"))));
        assert!(text.contains("Copyright 2014-2021 Adobe (http://www.adobe.com/)"));
    }

    /// File > Export Image > Export PNG draws the SVG as an image from a blob: URL in the page (`export-image.js`), which
    /// the content security policy must let it load, or the PNG fails with "The source image cannot be decoded".
    #[test]
    fn the_png_export_may_draw_its_blob_image() {
        let config = config();
        let csp = config["app"]["security"]["csp"].as_str().unwrap_or_default();
        let images = csp.split(';').map(str::trim).find(|d| d.starts_with("img-src ")).unwrap_or_default();
        assert!(images.split_whitespace().any(|s| s == "blob:"), "{csp}");
    }

    /// Help > Check for Updates: the page may ask GitHub's API for the releases, and may open the
    /// repository's pages on GitHub in the default browser, but no other address.
    #[test]
    fn the_update_check_reaches_github_and_opens_only_the_repository() {
        let config = config();
        let csp = config["app"]["security"]["csp"].as_str().unwrap_or_default();
        let connect = csp.split(';').map(str::trim).find(|d| d.starts_with("connect-src ")).unwrap_or_default();
        assert!(connect.split_whitespace().any(|s| s == "https://api.github.com"), "{csp}");

        let capability: Value =
            serde_json::from_str(include_str!("../capabilities/default.json")).expect("the capability is JSON");
        let opener: Vec<&Value> = capability["permissions"]
            .as_array()
            .expect("the capability's permissions")
            .iter()
            .filter(|p| p.as_str().or(p["identifier"].as_str()).is_some_and(|id| id.starts_with("opener:")))
            .collect();
        let scope = "https://github.com/rich-netlist/rnl/*";
        let allowed = serde_json::json!({ "identifier": "opener:allow-open-url", "allow": [
            { "url": scope },
            { "url": "https://rich-netlist.github.io/rnl/en/packages.html" },
            { "url": "https://plain-analog.github.io/" },
            { "url": "https://plain-analog.github.io/zh/" }
        ] });
        assert_eq!(opener, [&allowed]);

        // the addresses the page asks for and opens
        let page = include_str!("../../viewer-ui/updates.js");
        assert!(page.contains("\"https://api.github.com/repos/rich-netlist/rnl/releases?"));
        assert!(page.contains(&format!("\"{}releases\"", scope.trim_end_matches('*'))));
        let commands = include_str!("../../viewer-ui/commands.js");
        assert!(commands.contains("\"https://plain-analog.github.io/\""));
        assert!(commands.contains("\"https://plain-analog.github.io/zh/\""));
    }
}
