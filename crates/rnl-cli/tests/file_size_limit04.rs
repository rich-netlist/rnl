//! A file larger than MOST_FILE_BYTES is not read, with an error that says so (1.6).
use rnl_runtime::{
    diag::codes,
    source::{MemoryProvider, MOST_FILE_BYTES},
    Options,
};
use rnl_solve::interpret_file;
use std::path::Path;

fn options() -> Options {
    Options { std: false, ..Default::default() }
}

#[test]
fn an_include_larger_than_the_limit_is_an_error_at_the_include() {
    let big = "*".repeat(MOST_FILE_BYTES + 1);
    let p = MemoryProvider::new()
        .with("/w/main.sp", "* main\n.include big.inc\n.include small.inc\n.end\n")
        .with("/w/big.inc", &big)
        .with("/w/small.inc", "* small\nR1 a b 1k\n");
    let r = interpret_file(Path::new("/w/main.sp"), None, &p, &options()).unwrap();
    let large: Vec<_> = r.diagnostics().into_iter().filter(|d| d.code == codes::HOST_FILE_TOO_LARGE).collect();
    assert_eq!(large.len(), 1, "{:?}", r.diagnostics());
    assert_eq!(
        large[0].message,
        "the included file big.inc is not read: it is larger than 256 MiB, a limit of this implementation (1.6)"
    );
    assert_eq!(large[0].loc.as_ref().unwrap().line, 2);
    assert!(r.diagnostics().iter().all(|d| d.code != codes::HOST_INCLUDE_NOT_FOUND));
    // the rest is read
    assert!(r.doc.levels.iter().any(|l| l.name == "small.inc"));
}

#[test]
fn an_entry_larger_than_the_limit_cannot_be_read_and_says_why() {
    let big = "*".repeat(MOST_FILE_BYTES + 1);
    let p = MemoryProvider::new().with("/w/big.sp", &big);
    let e = interpret_file(Path::new("/w/big.sp"), None, &p, &options()).err().unwrap();
    assert_eq!(e, "cannot read /w/big.sp: it is larger than 256 MiB, a limit of this implementation (1.6)");
    let e = interpret_file(Path::new("/w/none.sp"), None, &p, &options()).err().unwrap();
    assert_eq!(e, "cannot read /w/none.sp");
}
