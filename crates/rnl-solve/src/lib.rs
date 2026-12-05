//! A document read, solved level by level, written back and previewed: what the `rnl` command, the
//! desktop app, the local program and the WebAssembly solver run between the reading of a document
//! (`rnl-view`) and the solver (`rnl-solver`). `solve` reads the levels, has each solved and writes
//! its record back, junction dots and the check of the record read back among them; `preview`
//! solves a request as a viewer shows it; `respace` spaces each solved level again to the spacing
//! of its settings; `replace` replaces the records of one level in its file; `progress` and
//! `profile` tell how a solve goes; `solver_table` is the solver's settings as the viewers list
//! them; `external_solver` runs a solver program over the solver protocol. The files on disk come
//! from `rnl-files`.

#[cfg(not(target_arch = "wasm32"))]
pub mod external_solver;
pub mod junction_completion;
pub mod junction_completion_driver;
pub mod junction_completion_problem;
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
