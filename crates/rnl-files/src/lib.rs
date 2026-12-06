//! The files of RNL documents on disk, for the `rnl` command and the viewers that read and write
//! the user's files: the text encodings of a netlist (`codec`), the files of a folder as the
//! viewers list them (`walk`), the provider that reads files and package directories from the file
//! system (`provider`), and writing a file whole or not at all (`atomic`). What reads no files
//! comes from `rnl-view` and `rnl-runtime`.

pub mod atomic;
pub mod codec;
pub mod provider;
pub mod walk;

pub use provider::{path_str, read_bounded, read_text_bounded, FsProvider};
