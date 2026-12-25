//! The web viewer served on the loopback address to a browser, by the program that runs it: the local viewer
//! (`apps/local`, `rnl-viewer-local`), whose command line is [`cli::main`], and the desktop viewer's serve mode
//! (`apps/desktop`, `rnl-viewer --serve`), which gives [`cli::serve_as`] a [`cli::Program`] of its own. It serves the
//! page, which it embeds (build.rs), reads and writes the files of the machine for it below the folders it allows, solves
//! with the core's own solver, and tells the page what changed on disk; `apps/local/README.md` says how, and what it keeps out.

mod app;
mod assets;
pub mod cli;
mod control;
mod files;
mod http;
mod launch;
mod library;
mod network;
mod panel;
mod security;
mod service;
mod settings;

pub use control::{listen_window, listen_window_managed, Control, WindowListener};
pub use files::{save_as, save_solved, write_chosen, Roots, SavedAs, SavedSolve};

/// Keep the guard alive until the test's file handles have closed. Use the same canonical
/// spelling as the server, including when the system temp path is a link or a short name.
#[cfg(test)]
fn test_dir(name: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let guard = tempfile::Builder::new().prefix(&format!("rnl-local-{name}-")).tempdir().unwrap();
    let path = files::canonical(guard.path()).unwrap();
    (guard, path)
}

#[test]
fn test_directories_are_isolated_and_removed_even_on_unwind() {
    let (guard, first) = test_dir("cleanup");
    let (other, second) = test_dir("cleanup");
    assert_ne!(first, second);
    let file = std::fs::File::create(second.join("open.sp")).unwrap();
    let result = std::panic::catch_unwind(move || {
        let _guard = other;
        let _file = file;
        panic!("simulate a failed test");
    });
    assert!(result.is_err());
    assert!(!second.try_exists().unwrap());
    assert!(first.is_dir());
    drop(guard);
    assert!(!first.try_exists().unwrap());
}
