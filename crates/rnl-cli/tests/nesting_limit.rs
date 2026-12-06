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

#[test]
fn sets_nested_through_names_count_as_written_ones() {
    on_a_large_stack(|| {
        let deep = |r: &Interpretation| r.diagnostics().iter().filter(|d| d.code == codes::NESTING_TOO_DEEP).count();
        let named = |d: usize| {
            let mut body = String::from("%s0 = {#R1}");
            for k in 0..d {
                body += &format!("; %s{} = {{%s{k}}}", k + 1);
            }
            body + &format!("; %s{d} @GROUP")
        };
        // %s0 is one set deep, %s<k> is k + 1
        let r = read(&named(NESTING_LIMIT - 1));
        assert_eq!(errors(&r), []);
        let r = read(&named(NESTING_LIMIT));
        assert_eq!(deep(&r), 1, "{:?}", errors(&r));
        assert_eq!(texts(&r), ["before", "after"]);
        // a written set inside a named one counts both
        let r = read(&format!(
            "%a = {}#R1{}; %b = {{ {{ %a }} }}",
            "{ ".repeat(NESTING_LIMIT - 2),
            " }".repeat(NESTING_LIMIT - 2)
        ));
        assert_eq!(errors(&r), []);
        let r = read(&format!(
            "%a = {}#R1{}; %b = {{ {{ {{ %a }} }} }}",
            "{ ".repeat(NESTING_LIMIT - 2),
            " }".repeat(NESTING_LIMIT - 2)
        ));
        assert_eq!(deep(&r), 1, "{:?}", errors(&r));
    });
}

#[test]
fn names_and_applications_are_evaluated_as_deep_as_the_limit_together() {
    use rnl_runtime::interp::eval::MOST_EVALUATION_DEPTH as MOST;
    on_a_large_stack(|| {
        let too_deep =
            |r: &Interpretation| r.diagnostics().iter().filter(|d| d.code == codes::EVALUATION_TOO_DEEP).count();
        // a statement and the names it forces before their statements, one inside another
        let names = |n: usize| {
            let chain: Vec<String> = (0..n).map(|k| format!("%a{k} = %a{}", k + 1)).collect();
            format!("{}; %a{n} = #R1; %a0 @PLACE(0, 0)", chain.join("; "))
        };
        assert_eq!(too_deep(&read(&names(MOST - 1))), 0);
        let r = read(&names(MOST));
        assert_eq!(too_deep(&r), 1, "{:?}", errors(&r));
        assert_eq!(texts(&r), ["before", "after"]);
        // a statement and the applications of definitions inside it
        let definitions = |n: usize, last: &str| {
            let chain: Vec<String> =
                (0..n).map(|k| format!("$D{k} = @DEFINE(roles=[\"x\"]) {{ ?x @AS $D{} }}", k + 1)).collect();
            format!("{}; $D{n} = @DEFINE(roles=[\"x\"]) {{ {last} }}; #R1 @AS $D0", chain.join("; "))
        };
        assert_eq!(too_deep(&read(&definitions(MOST - 2, "?x @PLACE(0, 0)"))), 0);
        let r = read(&definitions(MOST - 1, "?x @PLACE(0, 0)"));
        assert_eq!(too_deep(&r), 1, "{:?}", errors(&r));
        assert_eq!(texts(&r), ["before", "after"]);
        // counted together: names forced inside the deepest application
        let first_too_deep = |body: &str| (MOST - 8..MOST).find(|&n| too_deep(&read(&definitions(n, body))) > 0);
        let two = first_too_deep("%b0 @GROUP; %b0 = %b1; %b1 = ?x");
        let three = first_too_deep("%b0 @GROUP; %b0 = %b1; %b1 = %b2; %b2 = ?x");
        // without them the first too deep is MOST - 1 definitions; each forced name takes a level
        assert_eq!((two, three), (Some(MOST - 3), Some(MOST - 4)));
        // and names forced inside a set
        let in_set = |n: usize| {
            let chain: Vec<String> = (0..n).map(|k| format!("%c{k} = %c{}", k + 1)).collect();
            format!("{{ %c0 @PLACE(0, 0); {}; %c{n} = #R1 }} @GROUP", chain.join("; "))
        };
        let set_first = (MOST - 8..MOST + 4).find(|&n| too_deep(&read(&in_set(n))) > 0);
        // the statement and n + 1 names, as with names outside a set
        assert_eq!(set_first, Some(MOST - 1));
    });
}
