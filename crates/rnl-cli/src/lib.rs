//! The pieces of the `rnl` command that only it uses: the effective model as JSON (`dump`), the
//! usages an object is a member of (`explain`), the groups of a level (`groups`), the comments of
//! each level (`comments`) and PNG images (`png`). The files on disk are `rnl-files`; reading,
//! solving, writing back and previewing a document are `rnl-solve`; what reads no files, such as
//! dialect detection, the bundled packages and the level status, comes from `rnl-view`; the solver
//! is `rnl-solver`. The conformance tests use them too.

pub mod comments;
pub mod dump;
pub mod explain;
pub mod groups;
#[cfg(feature = "png")]
pub mod png;
