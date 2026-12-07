//! The formats a netlist's files can be read with, and the choice of each file's.
//!
//! A frontend lists the formats ([`formats`]) and may set one for a file by its path
//! ([`crate::BuildOptions::formats`]). A file whose format is not set is read by [`detect_format`],
//! the main file by the dialect a frontend gives before it.

use std::collections::BTreeMap;

use rnl_runtime::host::format::{Format, Formats};
use rnl_runtime::source::{normalize, Provider};
use serde::Serialize;

/// The formats, in the order a frontend lists them: SPICE, the format of a file no other claims,
/// first; the RNL package format, that of a package file (2.7), after the netlists'; and text, that
/// of a file that is not a netlist, last.
pub(crate) static FORMATS: [&dyn Format; 4] = [
    &rnl_host_spice::Spice,
    &rnl_host_spectre::Spectre,
    &rnl_runtime::host::package::Package,
    &rnl_runtime::host::text::Text,
];

/// A format a file can be read with, as `formats` lists them.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS))]
pub struct FormatInfo {
    /// Its name, as settings and requests give it, such as "spice".
    pub name: String,
    /// Its name as shown, such as "SPICE".
    pub title: String,
    /// The suffixes of the files it reads when none is set, lower case and without the dot.
    pub extensions: Vec<String>,
    /// The format of a file that no other format claims: exactly one has it.
    pub fallback: bool,
    /// The suffixes of the files of this format that a frontend lists, lower case and without the dot, in the
    /// order it lists them: in its file dialogs, for files dropped on it, in a folder it includes and in a
    /// PATH folder. They are not how a file's format is found ([`detect_format`]): SPICE reads a file of any
    /// suffix. [`listed_suffixes`] gives those of all formats.
    pub listed: Vec<String>,
    /// Those of `listed` whose files are netlists opened on their own, which a frontend offers first as the
    /// file to open; the others, such as `inc` and `rnl`, are mostly included or used by a netlist.
    pub entries: Vec<String>,
}

/// The suffixes a frontend lists for each format, by its name, and how many of them, from the first, are
/// those of netlists opened on their own. Verilog-A files (`va`, `vams`) are listed, as a netlist includes
/// them, though they are read as text; the other suffixes of text are not.
fn listed(name: &str) -> (&'static [&'static str], usize) {
    match name {
        "spice" => (&["sp", "spi", "spice", "cir", "ckt", "net", "netlist", "inc", "lib"], 7),
        "spectre" => (&["scs"], 1),
        "rnl" => (&["rnl"], 0),
        "text" => (&["va", "vams"], 0),
        _ => (&[], 0),
    }
}

/// The formats a file can be read with.
pub fn formats() -> Vec<FormatInfo> {
    FORMATS
        .iter()
        .map(|f| {
            let (suffixes, entries) = listed(f.name());
            FormatInfo {
                name: f.name().to_string(),
                title: f.title().to_string(),
                extensions: f.extensions().iter().map(|e| e.to_string()).collect(),
                fallback: f.name() == "spice",
                listed: suffixes.iter().map(|s| s.to_string()).collect(),
                entries: suffixes[..entries].iter().map(|s| s.to_string()).collect(),
            }
        })
        .collect()
}

/// The suffixes of the files a frontend lists, of every format: the netlists opened on their own first, then
/// the files they include or use, each group in the order of the formats. Lower case, without the dot.
pub fn listed_suffixes() -> Vec<&'static str> {
    let all: Vec<_> = FORMATS.iter().map(|f| listed(f.name())).collect();
    let entries = all.iter().flat_map(|(s, n)| s[..*n].iter().copied());
    let parts = all.iter().flat_map(|(s, n)| s[*n..].iter().copied());
    entries.chain(parts).collect()
}

/// Whether a frontend lists the file at `path`: its suffix, in any case, is among [`listed_suffixes`].
pub fn is_listed(path: &str) -> bool {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && listed_suffixes().iter().any(|s| s.eq_ignore_ascii_case(ext)))
}

/// The name of the format of index `k`.
pub(crate) fn name(k: usize) -> &'static str {
    FORMATS[k].name()
}

/// The index of the format named `name`.
fn index(name: &str) -> Option<usize> {
    FORMATS.iter().position(|f| f.name() == name)
}

/// Check a requested format, naming the rejected value, its source and the available formats.
pub fn validate_format(name: &str, path: &str) -> Result<(), String> {
    checked_index(name, path).map(|_| ())
}

fn checked_index(name: &str, path: &str) -> Result<usize, String> {
    index(name).ok_or_else(|| {
        let names: Vec<&str> = FORMATS.iter().map(|f| f.name()).collect();
        format!("unknown format \"{name}\" for {path}; the formats are {}", names.join(", "))
    })
}

/// The format a file is read with when none is set for it, by its path and its text: the first
/// that claims it, else SPICE. A netlist is told by its lines ([`rnl_runtime::host::scan`]): the
/// first that only SPICE or only Spectre reads decides, line 1 only when nothing else does or when
/// it is a `simulator` statement, and the suffix is the guess when no line decides, `.scs` for
/// Spectre; a file with a `simulator lang=spectre` among its first 50 lines, as the PDKs write their
/// model libraries, is Spectre's whatever it starts in. A line that neither reads, before any
/// decides, is an error of the reading, which reads the file with the guess. A file whose first record is a
/// header record with PACKAGE at the start of a line is a package file, and so is a `.rnl` file whose
/// first record starts a line, or that is empty, while one whose records are in comments is a
/// netlist; a file whose suffix marks a hardware description language, such as `.va`, is text, which
/// is not read.
pub fn detect_format(path: &str, text: &str) -> &'static str {
    FORMATS[detected(path, text)].name()
}

fn detected(path: &str, text: &str) -> usize {
    FORMATS.iter().position(|f| f.claims(path, text)).unwrap_or(0)
}

/// The formats set for files, by the key of each path ([`Provider::path_key`]), checked: an
/// unknown format name is an error, which names the formats there are.
pub(crate) fn set_formats(
    set: &BTreeMap<String, String>,
    files: &dyn Provider,
) -> Result<Vec<(String, usize)>, String> {
    set.iter()
        .map(|(path, name)| {
            checked_index(name, path).map(|k| (files.path_key(&normalize(&path.replace('\\', "/"))), k))
        })
        .collect()
}

/// [`set_formats`], leaving out a format name that is not known.
pub(crate) fn known_formats(set: &BTreeMap<String, String>, files: &dyn Provider) -> Vec<(String, usize)> {
    set.iter()
        .filter_map(|(path, name)| Some((files.path_key(&normalize(&path.replace('\\', "/"))), index(name)?)))
        .collect()
}

/// The format of the main file: the one set for it, else the one `dialect` names, else
/// [`detect_format`]'s; and the one it has when none is set for it. A `dialect` that names no
/// format is SPICE, as it has been.
pub(crate) fn main_format(
    path: &str,
    text: &str,
    dialect: Option<&str>,
    set: &[(String, usize)],
    files: &dyn Provider,
) -> (usize, usize) {
    let default = match dialect {
        Some(d) => index(d).unwrap_or(0),
        None => detected(path, text),
    };
    (chosen(path, set, files).unwrap_or(default), default)
}

/// Whether a format is set for the main file at `path`: by the formats set for files, or by the
/// `dialect` of the reading ([`main_format`]).
pub(crate) fn main_set(path: &str, dialect: Option<&str>, set: &[(String, usize)], files: &dyn Provider) -> bool {
    dialect.is_some() || chosen(path, set, files).is_some()
}

/// The format set for the file at `path`, if any.
fn chosen(path: &str, set: &[(String, usize)], files: &dyn Provider) -> Option<usize> {
    if set.is_empty() {
        return None;
    }
    let key = files.path_key(&normalize(path));
    set.iter().find(|(k, _)| *k == key).map(|(_, f)| *f)
}

/// Read with the formats of `FORMATS`: the main file with `main`, whose default is `main_default`
/// ([`main_format`]) and which `main_set` says is set for it, each included file whose format is
/// set with that one, and every other included file by its own path and text ([`detect_format`]),
/// its default.
pub(crate) fn with<T>(
    (main, main_default): (usize, usize),
    main_set: bool,
    set: &[(String, usize)],
    files: &dyn Provider,
    read: impl FnOnce(&Formats) -> T,
) -> T {
    let choose = |path: &str, text: &str, is_main: bool| {
        if is_main {
            (main, main_default, main_set)
        } else {
            let default = detected(path, text);
            let chosen = chosen(path, set, files);
            (chosen.unwrap_or(default), default, chosen.is_some())
        }
    };
    let list: &[&dyn Format] = &FORMATS;
    read(&Formats { list, choose: &choose })
}
