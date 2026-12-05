//! A reading of one level of a document (`Options::only_level`) builds the level the reading of the
//! whole document builds, and reports nothing it does not (`rnl_runtime::per_file`): on every
//! netlist of the repository's corpora, each level read alone, as a viewer and as a solver read it.

use std::collections::BTreeMap;
use std::path::Path;

use rnl_runtime::per_file;
use rnl_runtime::source::Provider;
use rnl_runtime::Options;

/// The files of the repository, read from the disk.
struct Disk;

impl Provider for Disk {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
}

/// Read each level of the document `entry` alone and compare it with the reading of the whole, with
/// `options` and the problems of the levels. Gives how many levels were read alone.
fn each_level(entry: &str, options: &Options) -> usize {
    let formats = BTreeMap::new();
    let options = Options { problems: true, ..options.clone() };
    let whole = rnl_view::interpret_with(entry, None, &formats, &Disk, &options).unwrap();
    let levels: Vec<usize> = whole.model.levels.iter().map(|l| l.level).collect();
    for &level in &levels {
        let alone = Options { only_level: Some(level), ..options.clone() };
        let part = rnl_view::interpret_with(entry, None, &formats, &Disk, &alone).unwrap();
        let differences = per_file::level_differences(&whole, &part, level);
        assert!(differences.is_empty(), "{entry}, level {level}:\n{}", differences.join("\n"));
        let given: Vec<usize> = part.model.levels.iter().map(|l| l.level).collect();
        assert_eq!(given, vec![level], "{entry}: the levels a reading of level {level} gives");
    }
    levels.len()
}

/// The netlists of a directory of the repository.
fn netlists(dir: &str) -> Vec<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(dir);
    let mut out: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "sp" || x == "scs"))
        .map(|p| rnl_runtime::source::normalize(&p.to_string_lossy().replace('\\', "/")))
        .collect();
    out.sort();
    out
}

#[test]
fn each_level_of_the_corpora_reads_alone_as_in_the_whole_document() {
    let mut dirs = vec!["tests/conformance/cases-0.4/from-0.2", "tests/conformance/cases-0.4/from-0.3"];
    dirs.extend(["tests/conformance/equivalence-0.4", "skills/rnl/examples"]);
    dirs.extend(["tests/integration/solver-0.4", "tests/integration/solver-0.4/solved"]);
    let read: usize = dirs.iter().flat_map(|dir| netlists(dir)).map(|e| each_level(&e, &Options::default())).sum();
    assert!(read > 0);
}

#[test]
fn each_level_reads_alone_as_a_solver_reads_it() {
    let read: usize =
        netlists("tests/integration/solver-0.4/solved").iter().map(|e| each_level(e, &Options::solver())).sum();
    assert!(read > 0);
}
