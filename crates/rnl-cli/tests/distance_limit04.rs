//! A bound of DISTANCE is a length no longer than this implementation's limit (1.6).
use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

fn read(body: &str) -> Interpretation {
    let text = format!(
        "* distance\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a 0 1k\nR2 b 0 2k\n* @RNL {{ {body} }}\n"
    );
    interpret_file(
        Path::new("main.sp"),
        None,
        &MemoryProvider::new().with("main.sp", &text),
        &Options { std: false, ..Options::solver() },
    )
    .unwrap()
}
fn too_long(r: &Interpretation) -> Vec<String> {
    r.diagnostics().into_iter().filter(|d| d.code == codes::LENGTH_TOO_LARGE).map(|d| d.message.clone()).collect()
}

#[test]
fn a_bound_at_the_limit_is_taken() {
    for bound in ["exact=1000000", "min=0, max=1000000", "min=1000000"] {
        let r = read(&format!("#R1 #R2 @DISTANCE(\"left-to-right\", {bound})"));
        assert!(!r.diagnostics().iter().any(|d| d.severity == Severity::Error), "{bound}: {:?}", r.diagnostics());
        assert_eq!(r.problems[0].facts.len(), 1, "{bound}");
    }
}

#[test]
fn a_bound_past_the_limit_fails_the_statement() {
    for (bound, name) in
        [("exact=1000001", "exact=1000001"), ("max=1e9", "max=1000000000"), ("min=2000000", "min=2000000")]
    {
        let r = read(&format!("#R1 #R2 @DISTANCE(\"left-to-right\", {bound})"));
        let messages = too_long(&r);
        assert_eq!(messages.len(), 1, "{bound}: {:?}", r.diagnostics());
        assert!(messages[0].starts_with(&format!("{name} of DISTANCE is longer than")), "{}", messages[0]);
        assert!(r.problems[0].facts.is_empty(), "{bound}");
    }
}
