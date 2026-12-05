//! A long chain of sets added to one another (`@ADD-TO`, 5.2.2) is read on a small stack: the
//! members of a set are expanded on a stack of their own, not by recursion over the chain.

use rnl_runtime::source::MemoryProvider;
use rnl_runtime::Options;

/// A netlist whose set `%s{n}` holds `#R1` through a chain of `n` sets, each added to the next.
fn chain(n: usize) -> String {
    let mut body = vec!["*   %s0 = {#R1};".to_string()];
    for k in 1..=n {
        body.push(format!("*   %s{k} = {{}};"));
        body.push(format!("*   %s{} @ADD-TO %s{k};", k - 1));
    }
    body.push(format!("*   %s{n} @ALIGN(\"y\")"));
    format!(
        "* chain\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a 0 1k\n* @RNL {{\n{}\n* }}\n.end\n",
        body.join("\n")
    )
}

/// The codes of the diagnostics of a chain of `n` sets, read on a thread with a stack of 256 KB.
/// With one call frame for each set of the chain, 600 sets already need more than that in a debug
/// build; an overflow ends the test process.
fn codes(n: usize) -> Vec<String> {
    std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let files = MemoryProvider::new().with("chain.sp", &chain(n));
            let r = rnl_view::interpret("chain.sp", None, &files, &Options::default()).unwrap();
            r.diagnostics().iter().map(|d| d.code.number()).collect::<Vec<_>>()
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn a_chain_of_1000_added_sets_is_read_on_a_small_stack() {
    // and as a short one is
    assert_eq!(codes(1000), codes(1));
}

#[test]
#[cfg_attr(debug_assertions, ignore = "about a minute in a debug build; runs in a release build")]
fn a_chain_of_3000_added_sets_is_read_on_a_small_stack() {
    assert_eq!(codes(3000), codes(1));
}
