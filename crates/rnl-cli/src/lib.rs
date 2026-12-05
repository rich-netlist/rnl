//! The pieces of the `rnl` command that only it uses: the effective model as JSON (`dump`), the
//! usages an object is a member of (`explain`), the groups of a level (`groups`) and PNG images
//! (`png`). The files on disk are `rnl-files`; reading, solving, writing back and previewing a
//! document are `rnl-solve`; what reads no files, such as dialect detection, the bundled packages
//! and the level status, comes from `rnl-view`; the solver is `rnl-solver`. The conformance tests
//! use them too.

pub mod dump;
pub mod explain;
pub mod groups;
#[cfg(feature = "png")]
pub mod png;

// the files on disk, from `rnl-files`, and the solve, from `rnl-solve`, where they were before
// those crates under these names
pub use rnl_files::{codec, path_str, provider, walk, FsProvider};
#[cfg(not(target_arch = "wasm32"))]
pub use rnl_solve::external_solver;
pub use rnl_solve::{
    bundled, interpret_file, interpret_file_with, is_spectre, junction_completion, junction_completion_driver,
    junction_completion_problem, level_status, preview, problem, profile, progress, read_host, replace, respace, solve,
    solver_table, status_lines, BUILD_COMMIT, CORE_VERSION,
};
