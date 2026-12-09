//! RNL Viewer for older enterprise Linux (CentOS 7 / RHEL 8 / RHEL 9): the web viewer, served on the loopback address by one
//! program that has no libraries to find on the machine (a static build), and shown by a browser. It needs no root, no network
//! and no desktop libraries; it solves with the core's own solver here, writes the files the user saves where they were read
//! from, and tells the user when a file changed on disk. Over `ssh -L` the browser may be on another computer.
//!
//! The server and its command line are the crate `rnl-viewer-serve` (crates/rnl-viewer-serve): `rnl-viewer-local --help`.

// A static (musl) build allocates with mimalloc: musl's own allocator made the solver, which allocates the most of the core, about a
// quarter slower than glibc's did (CI times a solve with each, and with each of the two libraries: local-linux.yml).
#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    rnl_viewer_serve::cli::main(env!("CARGO_PKG_VERSION"));
}
