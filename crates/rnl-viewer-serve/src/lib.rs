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
mod security;
mod service;
mod settings;

pub use control::{listen_window, Control};
pub use files::{save_as, save_solved, write_chosen, Roots, SavedAs, SavedSolve};
