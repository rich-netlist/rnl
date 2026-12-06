//! Names bound inside a nested `{…}` (6.7): seen there and in the sets inside it, including those
//! bound later in it, hiding a name of the same spelling around it, and not seen outside it.

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::problem::{FactKind, PointRef};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

fn read(body: &str) -> Interpretation {
    let body = body.replace('\n', "\n* ");
    let source = format!(
        "* scopes\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\nR2 b c 1k\nR3 c d 1k\nR4 d 0 1k\n* @RNL {{ {body} }}\n.end\n"
    );
    let files = MemoryProvider::new().with("t.sp", &source);
    interpret_file(Path::new("t.sp"), None, &files, &Options { std: false, ..Options::solver() }).unwrap()
}

/// The members of the ORDER fact of `body`, by label.
fn order(body: &str) -> Vec<String> {
    let r = read(body);
    let errors: Vec<_> = r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{body}: {errors:?}");
    let p = &r.problems[0];
    p.facts
        .iter()
        .find_map(|f| match &f.kind {
            FactKind::Order { members, .. } => Some(
                members
                    .iter()
                    .map(|pnt| match pnt {
                        PointRef::Origin(i) => p.objects[*i].label.clone(),
                        other => panic!("expected an object, got {other:?}"),
                    })
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

#[test]
fn a_name_bound_in_a_nested_set_is_seen_there_and_in_the_sets_inside_it() {
    // bound later in the same set
    assert_eq!(order("%s = { %y @ORDER(\"left-to-right\"); %y = {#R2 #R1} }"), ["#R2", "#R1"]);
    // a name of the set around it
    assert_eq!(order("%y = {#R1 #R2}; %s = { { %y @ORDER(\"left-to-right\") } }"), ["#R1", "#R2"]);
    // bound in the set around it after the inner set is written
    assert_eq!(order("%s = { { %w @ORDER(\"left-to-right\") }; %w = {#R3 #R1} }"), ["#R3", "#R1"]);
    // the same spelling bound inside hides the one around it
    assert_eq!(order("%y = {#R1 #R2}; %s = { %y = {#R4 #R3}; %y @ORDER(\"left-to-right\") }"), ["#R4", "#R3"]);
}

#[test]
fn a_name_bound_in_a_nested_set_is_not_seen_outside_it() {
    let r = read("%s = { %z = {#R1 #R2} }; %z @ORDER(\"left-to-right\")");
    assert!(r.diagnostics().iter().any(|d| d.code == codes::REF_NOT_FOUND), "{:?}", r.diagnostics());
}
