//! The public packages that this build bundles (scripts/bundle_packages.py), found without a network.
//!
//! The viewer never downloads a package. A build of the release that bundles them has them as files in
//! a folder `public-packages`: beside the Windows installers' `bin` directory or the single executable,
//! among its resources (the macOS bundle and
//! the AppImage with packages), or in `/usr/share/rnl-viewer` (the Debian package of the public packages). Nothing is copied or written: the program
//! alone, as the plain single executable is, has none. The folder is `<name>/<version>/…` for each
//! package, whose `<name>` is a directory of the search path that package lookup reads (16.2), a lock
//! file `public-packages.json`, and the licences. They are searched after the user's own PATH
//! directories, and are read only (rnl_viewer_files::bundled, as the local program reads them).

use rnl_viewer_files::bundled::{self, Info, DIR};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use tauri::{AppHandle, Manager};

static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Find the packages of this build, once, at the start of the program.
pub fn init(app: &AppHandle) {
    ROOT.get_or_init(|| find(app));
}

fn find(app: &AppHandle) -> Option<PathBuf> {
    bundled::find(package_candidates(app.path().resource_dir().ok()))
}

/// The window and serve mode search for packages in the same places.
pub(crate) fn package_candidates(resources: Option<PathBuf>) -> impl Iterator<Item = PathBuf> {
    let exe = std::env::current_exe().ok();
    let beside = exe.as_deref().and_then(Path::parent);
    // The Windows installers keep the command directory clear of other files. LICENSE.txt identifies
    // the install root, without searching above an arbitrary portable EXE in a folder called bin.
    #[cfg(windows)]
    let install = beside
        .filter(|d| d.file_name().is_some_and(|name| name.eq_ignore_ascii_case("bin")))
        .and_then(Path::parent)
        .filter(|d| d.join("LICENSE.txt").is_file())
        .map(Path::to_path_buf);
    #[cfg(not(windows))]
    let install = None;
    let system = PathBuf::from("/usr/share/rnl-viewer");
    [resources, beside.map(Path::to_path_buf), install, Some(system)].into_iter().flatten().map(|d| d.join(DIR))
}

/// The folder of the packages this build bundles, if it does.
pub fn root() -> Option<&'static Path> {
    ROOT.get().and_then(|r| r.as_deref())
}

/// The provider of files for a build: the user's PATH directories (`paths`) for packages and for bare includes,
/// and after them the directories of the bundled public packages for packages only, so that no bare include is
/// looked for in them, nor named among the places that were searched.
pub fn provider(paths: &[PathBuf]) -> rnl_files::FsProvider {
    provider_with(paths, &[], &[])
}

/// [`provider`], with a library read in place's own package folders and search paths before PATH's (units.rs).
pub fn provider_with(paths: &[PathBuf], package_dirs: &[PathBuf], search_paths: &[PathBuf]) -> rnl_files::FsProvider {
    let packages: Vec<PathBuf> = package_dirs.iter().chain(paths).cloned().chain(dirs()).collect();
    let search: Vec<PathBuf> = search_paths.iter().chain(paths).cloned().collect();
    rnl_files::FsProvider::new(&packages).with_search_paths(&search)
}

/// The directories of the bundled packages, one for each package, in the order of their names.
fn dirs() -> Vec<PathBuf> {
    root().map(bundled::directories).unwrap_or_default()
}

/// What this build bundles: nothing when it is the build without the public packages.
#[tauri::command]
pub fn public_packages() -> Info {
    root().map(|r| bundled::info(r, rnl_files::path_str)).unwrap_or_default()
}
