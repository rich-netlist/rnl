//! The pieces of the `rnl` command: reading files, JSON output and `rnl solve`. What reads no
//! files, such as dialect detection, the bundled packages and the level status, comes from
//! `rnl-view`; the solver is `rnl-solver`. The conformance tests use them too.

pub mod dump;
pub mod explain;
#[cfg(not(target_arch = "wasm32"))]
pub mod external_solver;
pub mod groups;
pub mod junction_completion;
pub mod junction_completion_driver;
pub mod junction_completion_problem;
#[cfg(feature = "png")]
pub mod png;
pub mod preview;
pub mod problem;
pub mod profile;
pub mod progress;
pub mod replace;
pub mod respace;
pub mod solve;
pub mod solver_table;

/// Core version and source revision shared by the CLI and the desktop About dialog.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const BUILD_COMMIT: &str = env!("RNL_BUILD_COMMIT");

use std::collections::BTreeMap;
use std::path::Path;

use rnl_runtime::diag::Sink;
use rnl_runtime::host::HostDocument;
use rnl_runtime::source::Provider;
use rnl_runtime::{Interpretation, Options};

// the files on disk, from `rnl-files`, where they were before it under these names
pub use rnl_files::{codec, path_str, provider, walk, FsProvider};
pub use rnl_view::{bundled, is_spectre, level_status, status_lines};

/// Read a host document with the adapter its dialect needs, with the bundled packages under
/// `provider`.
pub fn read_host(
    file: &Path,
    dialect: Option<&str>,
    provider: &dyn Provider,
    sink: &mut Sink,
) -> Result<HostDocument, String> {
    rnl_view::read_host(&file.to_string_lossy(), dialect, provider, sink)
}

/// Read and interpret a file: a netlist, or a package file (`.rnl`) checked on its own, with the
/// bundled packages under `provider`.
pub fn interpret_file(
    file: &Path,
    dialect: Option<&str>,
    provider: &dyn Provider,
    options: &Options,
) -> Result<Interpretation, String> {
    rnl_view::interpret(&file.to_string_lossy(), dialect, provider, options)
}

/// [`interpret_file`], with the formats set for files by path (`rnl_view::BuildOptions::formats`).
pub fn interpret_file_with(
    file: &Path,
    dialect: Option<&str>,
    formats: &BTreeMap<String, String>,
    provider: &dyn Provider,
    options: &Options,
) -> Result<Interpretation, String> {
    rnl_view::interpret_with(&file.to_string_lossy(), dialect, formats, provider, options)
}
