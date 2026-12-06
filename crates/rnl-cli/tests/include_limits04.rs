//! Includes nest at most MOST_INCLUDE_DEPTH files deep, one reading reads at most
//! MOST_FILE_READINGS files and sections, and a file that includes itself is found as the provider
//! compares paths (1.6).
use rnl_runtime::{
    diag::codes,
    host::format::{MOST_FILE_READINGS, MOST_INCLUDE_DEPTH},
    host::LevelKind,
    source::{MemoryProvider, Provider},
    Interpretation, Options,
};
use rnl_solve::interpret_file;
use std::path::Path;

fn read(provider: &dyn Provider) -> Interpretation {
    interpret_file(Path::new("/w/main.sp"), None, provider, &Options { std: false, ..Default::default() }).unwrap()
}

fn files(r: &Interpretation) -> usize {
    r.doc.levels.iter().filter(|l| l.kind == LevelKind::File).count()
}

/// A main file and a chain of `n` files, each including the next.
fn chain(n: usize) -> MemoryProvider {
    let mut p = MemoryProvider::new().with("/w/main.sp", "* main\n.include f1.inc\n.end\n");
    for k in 1..=n {
        let next = if k < n { format!(".include f{}.inc\n", k + 1) } else { String::new() };
        p = p.with(&format!("/w/f{k}.inc"), &format!("* f{k}\nR{k} a b 1k\n{next}"));
    }
    p
}

#[test]
fn includes_nest_as_deep_as_the_limit() {
    // the main file and MOST - 1 files below it
    let r = read(&chain(MOST_INCLUDE_DEPTH - 1));
    assert!(r.diagnostics().iter().all(|d| d.code != codes::HOST_INCLUDE_TOO_DEEP));
    assert_eq!(files(&r), MOST_INCLUDE_DEPTH);
    let r = read(&chain(MOST_INCLUDE_DEPTH + 5));
    let deep: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::HOST_INCLUDE_TOO_DEEP).collect();
    assert_eq!(deep.len(), 1, "{deep:?}");
    assert_eq!(
        deep[0].message,
        format!(
            "the include of f{MOST_INCLUDE_DEPTH}.inc nests files more than {MOST_INCLUDE_DEPTH} deep, a limit of this \
             implementation; it is not read (1.6)"
        )
    );
    let loc = deep[0].loc.as_ref().unwrap();
    assert!(loc.file.ends_with(&format!("f{}.inc", MOST_INCLUDE_DEPTH - 1)), "{loc:?}");
    assert_eq!(loc.line, 3);
    assert_eq!(files(&r), MOST_INCLUDE_DEPTH);
    // however long the chain, without running out of stack
    let r = read(&chain(2_000));
    assert_eq!(files(&r), MOST_INCLUDE_DEPTH);
}

#[test]
fn a_reading_reads_at_most_the_limit_of_files_and_sections() {
    // each section includes the next twice: 2^15 readings of the last
    let mut lib = String::from("* lib\n");
    for k in 0..15 {
        lib += &format!(".lib s{k}\n.lib 'lib.lib' s{0}\n.lib 'lib.lib' s{0}\n.endl s{k}\n", k + 1);
    }
    lib += ".lib s15\nR1 a b 1k\n.endl s15\n";
    let p = MemoryProvider::new().with("/w/main.sp", "* main\n.lib 'lib.lib' s0\n.end\n").with("/w/lib.lib", &lib);
    let r = read(&p);
    let many: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::HOST_INCLUDE_TOO_MANY).collect();
    assert_eq!(many.len(), 1, "told once: {many:?}");
    assert!(
        many[0].message.ends_with(&format!(
            "would read more than {MOST_FILE_READINGS} files and sections in all, a limit of this implementation; it \
             and the includes after it are not read (1.6)"
        )),
        "{}",
        many[0].message
    );
    assert_eq!(files(&r), MOST_FILE_READINGS);
}

/// Files whose paths compare without case, as on Windows and macOS.
struct Folded(MemoryProvider);

impl Provider for Folded {
    fn read(&self, path: &str) -> Option<String> {
        self.0.read(&path.to_lowercase())
    }
    fn path_key(&self, path: &str) -> String {
        path.to_lowercase()
    }
}

#[test]
fn a_file_that_includes_itself_is_found_as_the_provider_compares_paths() {
    let p = Folded(
        MemoryProvider::new()
            .with("/w/main.sp", "* main\n.include a.inc\n.end\n")
            .with("/w/a.inc", "* a\nR1 x y 1k\n.include A.INC\n"),
    );
    let r = read(&p);
    let cycles: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::HOST_INCLUDE_CYCLE).collect();
    assert_eq!(cycles.len(), 1, "{cycles:?}");
    assert_eq!(cycles[0].loc.as_ref().unwrap().line, 3);
    // the main file and a.inc, not A.INC read once more
    assert_eq!(files(&r), 2);
}
