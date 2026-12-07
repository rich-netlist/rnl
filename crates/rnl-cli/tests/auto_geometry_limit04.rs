//! Coordinates lie within this implementation's limit (1.6), so a placed 0.4 auto wire always
//! has a path; a coordinate past the limit is an error where it is written.
use rnl_runtime::{diag::Severity, source::MemoryProvider, Interpretation, Options};
use rnl_solve::interpret_file;
use std::path::Path;

const MOST: &str = "1000000";
const PAST: &str = "1000001";
fn read(body: &str) -> Interpretation {
    let source = format!("* auto geometry limit\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\nM1 d g s b missing\n* @RNL {{ {} }}\n.end\n", body.replace('\n', "\n* "));
    interpret_file(
        Path::new("limit.sp"),
        None,
        &MemoryProvider::new().with("limit.sp", &source),
        &Options { std: false, problems: true, ..Default::default() },
    )
    .unwrap()
}
fn errors(r: &Interpretation, number: &str) -> usize {
    r.diagnostics().iter().filter(|d| d.severity == Severity::Error && d.code.number() == number).count()
}
/// A pin that faces up, at `x` on the axis.
fn prefix(x: &str) -> String {
    format!(
        r#"$S = @DEFINE-SYMBOL {{ %p = (0,0) @PIN(terminal=1,direction="up") }};
        #R1 @SET-SYMBOL $S => @PLACE({x},0)"#
    )
}

#[test]
fn an_auto_wire_at_the_largest_coordinate_has_a_path() {
    let r = read(&format!(r#"{}; &a @WIRE {{#R1::p ({MOST},-4)}}"#, prefix(MOST)));
    assert_eq!(errors(&r, "RNL9405"), 0, "{:?}", r.diagnostics());
    assert_eq!(errors(&r, "RNL9408"), 0, "{:?}", r.diagnostics());
    assert_eq!(r.model.levels[0].wires.len(), 1);
}

#[test]
fn a_coordinate_past_the_limit_is_an_error_where_it_is_written() {
    let r = read(&format!(r#"{}; &a @WIRE {{#R1::p ({PAST},-4)}}"#, prefix(PAST)));
    let diagnostics = r.diagnostics();
    let past: Vec<_> =
        diagnostics.iter().filter(|d| d.severity == Severity::Error && d.code.number() == "RNL9408").collect();
    assert_eq!(past.len(), 2, "the PLACE and the point: {:?}", r.diagnostics());
    assert!(past.iter().all(|d| d.message.contains("1000001") && d.message.contains("1,000,000")), "{past:?}");
    assert_eq!(errors(&r, "RNL9405"), 0, "{:?}", r.diagnostics());
    assert!(r.model.levels[0].wires.is_empty(), "no wire is drawn to a point that failed");
}

#[test]
fn a_negative_coordinate_past_the_limit_is_an_error_too() {
    let r = read(&format!("#R1 @PLACE(-{PAST}, 0); &a @WIRE(mode=\"straight\") {{(0,0) (0,-{PAST})}}"));
    assert_eq!(errors(&r, "RNL9408"), 2, "{:?}", r.diagnostics());
    let r = read(&format!("#R1 @PLACE(-{MOST}, {MOST})"));
    assert_eq!(errors(&r, "RNL9408"), 0, "{:?}", r.diagnostics());
}

#[test]
fn unresolved_gap_is_not_an_auto_geometry_error() {
    let r = read(&format!(r#"{}; &a @WIRE {{#R1::p (_,_)}}"#, prefix(MOST)));
    assert_eq!(errors(&r, "RNL9405"), 0, "{:?}", r.diagnostics());
}

#[test]
fn a_rewrite_past_the_limit_is_reported_once() {
    let r = read(&format!(
        r#"{}; %w = &a @WIRE(mode="straight") {{(0,0) (1,0)}};
        %w @WIRE {{#R1::p ({PAST},-4)}}"#,
        prefix(MOST)
    ));
    assert_eq!(errors(&r, "RNL9408"), 1, "{:?}", r.diagnostics());
    assert_eq!(errors(&r, "RNL9405"), 0, "{:?}", r.diagnostics());
}
