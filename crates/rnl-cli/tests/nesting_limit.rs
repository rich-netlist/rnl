//! Sets and arrays nest as deep as the limit of the implementation and no deeper (1.6): a member
//! nested deeper fails with an error that says so, and the other members of its record are read.
//! On a stack of its own, as large as the command's: a debug build reads about 56 levels a MiB.
use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::syntax::NESTING_LIMIT;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

fn read(body: &str) -> Interpretation {
    let text = format!(
        "* deep\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a 0 1k\n* @RNL {{ (0,0) @TEXT(\"before\"); {body}; (3,0) @TEXT(\"after\") }}\n.end\n"
    );
    interpret_file(
        Path::new("t.sp"),
        None,
        &MemoryProvider::new().with("t.sp", &text),
        &Options { std: false, ..Options::default() },
    )
    .unwrap()
}

/// The errors of `r`: their kinds and columns.
fn errors(r: &Interpretation) -> Vec<(&'static str, u32)> {
    let errors = r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error);
    errors.map(|d| (d.code.name(), d.loc.as_ref().map_or(0, |l| l.col))).collect()
}

fn texts(r: &Interpretation) -> Vec<&str> {
    r.model.levels.iter().flat_map(|l| &l.texts).map(|t| t.markup.as_str()).collect()
}

fn on_a_large_stack(test: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(16 << 20).spawn(test).unwrap().join().unwrap();
}

#[test]
fn sets_nest_as_deep_as_the_limit_and_a_member_nested_deeper_fails() {
    on_a_large_stack(|| {
        let set = |d: usize| format!("%s = {}#R1{}", "{ ".repeat(d), " }".repeat(d));
        let r = read(&set(NESTING_LIMIT));
        assert_eq!(errors(&r), []);
        assert_eq!(texts(&r), ["before", "after"]);
        // at the `{` one level too deep
        let r = read(&set(NESTING_LIMIT + 1));
        let at = "* @RNL { (0,0) @TEXT(\"before\"); %s = ".len() + 2 * NESTING_LIMIT + 1;
        assert_eq!(errors(&r), [(codes::NESTING_TOO_DEEP.name(), at as u32)]);
        assert_eq!(texts(&r), ["before", "after"]);
    });
}

#[test]
fn arrays_count_with_the_sets_around_them() {
    on_a_large_stack(|| {
        let deep = |r: &Interpretation| r.diagnostics().iter().filter(|d| d.code == codes::NESTING_TOO_DEEP).count();
        let array = |d: usize| format!("$D = @DEFINE(roles={}\"a\"{}) {{}}", "[".repeat(d), "]".repeat(d));
        assert_eq!(deep(&read(&array(NESTING_LIMIT))), 0);
        assert_eq!(deep(&read(&array(NESTING_LIMIT + 1))), 1);
        // half sets, half arrays
        let half = NESTING_LIMIT / 2;
        let both = |d: usize| {
            format!(
                "%s = {}#R1 @SET-STYLE(x={}1{}){}",
                "{ ".repeat(half),
                "[".repeat(d),
                "]".repeat(d),
                " }".repeat(half)
            )
        };
        assert_eq!(deep(&read(&both(NESTING_LIMIT - half))), 0);
        let r = read(&both(NESTING_LIMIT - half + 1));
        assert_eq!(deep(&r), 1);
        assert_eq!(texts(&r), ["before", "after"]);
    });
}
