//! Selections from a pool of nets: the devices and terminals on each net of the pool, net by net
//! in the order of the pool (10.1).

use rnl_runtime::diag::Severity;
use rnl_runtime::problem::{FactKind, PointRef};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

fn read(body: &str) -> Interpretation {
    let body = body.replace('\n', "\n* ");
    let source = format!(
        "* pools\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\nR2 b c 1k\nR3 c d 1k\nR4 d 0 1k\n* @RNL {{ {body} }}\n.end\n"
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
fn devices_of_a_pool_of_nets_come_net_by_net_in_the_order_of_the_pool() {
    let nets = "%d = # @SELECT-NET(name=\"d\"); %a = # @SELECT-NET(name=\"a\"); %c = # @SELECT-NET(name=\"c\");";
    // one net
    assert_eq!(order(&format!("{nets} %i = {{%d}} @SELECT-INSTANCE; %i @ORDER(\"left-to-right\")")), ["#R3", "#R4"]);
    // several, each device once, where it first comes
    assert_eq!(
        order(&format!("{nets} %i = {{%d %a %c}} @SELECT-INSTANCE; %i @ORDER(\"left-to-right\")")),
        ["#R3", "#R4", "#R1", "#R2"]
    );
}
