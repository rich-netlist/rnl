//! Names not found in a record of the solver (7.6, 17): a host reference or a name that is not
//! found makes its statement take no effect, without an error; the record gives one warning at its
//! head, with the first that is not found and the number of statements that take no effect, and its
//! other statements take effect.

use std::path::Path;

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

fn read(text: &str) -> Interpretation {
    let files = MemoryProvider::new().with("t.sp", text);
    interpret_file(Path::new("t.sp"), None, &files, &Options { std: false, ..Options::default() }).unwrap()
}

/// The diagnostics but hints, as (severity, code, line, message).
fn shown(r: &Interpretation) -> Vec<(Severity, String, u32, String)> {
    r.diagnostics()
        .into_iter()
        .filter(|d| d.severity != Severity::Hint)
        .map(|d| (d.severity, d.code.to_string(), d.loc.as_ref().map_or(0, |l| l.line), d.message.clone()))
        .collect()
}

/// The position of an instance of the top level as drawn.
fn at(r: &Interpretation, name: &str) -> Option<(f64, f64)> {
    let level = r.model.levels.iter().find(|l| l.title == "t.sp").unwrap();
    level.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).and_then(|o| o.at)
}

/// A netlist of R1 and R2 with a record of the solver of `body`, its head on line 4.
fn solved(body: &str) -> String {
    format!("* t\nR1 a b 1k\nR2 b 0 1k\n* @RNL(type=\"generated\", priority=\"high\") {{\n{body}\n* }}\n.end\n")
}

#[test]
fn an_instance_the_level_no_longer_has_leaves_the_rest_of_the_record() {
    let r = read(&solved("*   #R1 @PLACE(4, 0);\n*   #R9 @PLACE(8, 0);\n*   #R2 @PLACE(0, 4)"));
    assert_eq!(
        shown(&r),
        [(
            Severity::Warning,
            codes::GENERATED_NAME_NOT_FOUND.to_string(),
            4,
            "1 statement of this record of the solver names what the level no longer has, #R9: it takes no effect; solve the level again (17)".to_string()
        )]
    );
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert_eq!(at(&r, "R2"), Some((0.0, 4.0)));
}

#[test]
fn the_warning_names_the_first_and_counts_the_statements_that_fail_because_of_it() {
    // %p names an instance that is gone, and the statement that uses %p fails with it; %q names
    // a name that the record does not make
    let body = "*   #R1 @PLACE(4, 0);\n*   %p = #R7;\n*   %p @PLACE(1, 1);\n*   %q = %nothing;\n*   #R2 @PLACE(0, 4)";
    let r = read(&solved(body));
    let shown = shown(&r);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].0, Severity::Warning);
    assert_eq!(
        shown[0].3,
        "3 statements of this record of the solver name what the level no longer has, first #R7: they take no effect; solve the level again (17)"
    );
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert_eq!(at(&r, "R2"), Some((0.0, 4.0)));
}

#[test]
fn a_renamed_port_of_a_subcircuit_is_a_name_not_found() {
    let text = "* t\n.subckt cell a c\nR1 a c 1k\n.ends\nX1 n1 n2 cell\nR2 n2 0 1k\n\
                * @RNL(type=\"generated\", priority=\"high\") {\n*   %t = #X1:b;\n*   #R2 @PLACE(0, 4)\n* }\n.end\n";
    let r = read(text);
    let shown = shown(&r);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].1, codes::GENERATED_NAME_NOT_FOUND.to_string());
    assert_eq!(shown[0].2, 7);
    assert!(shown[0]
        .3
        .starts_with("1 statement of this record of the solver names what the level no longer has, #X1:b:"));
    assert_eq!(at(&r, "R2"), Some((0.0, 4.0)));
}

#[test]
fn in_an_authored_record_a_name_not_found_is_still_an_error() {
    let text = "* t\nR1 a b 1k\n* @RNL { #R1 @PLACE(4, 0); #R9 @PLACE(8, 0) }\n.end\n";
    let r = read(text);
    let shown = shown(&r);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!((shown[0].0, shown[0].1.as_str()), (Severity::Error, codes::REF_NO_INSTANCE.to_string().as_str()));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
}

#[test]
fn a_definition_not_found_in_a_record_of_the_solver_is_a_name_not_found() {
    // a $ name is a name like any other (6.6): a package changed or dropped can leave a record of
    // the solver naming a definition that is gone
    let r = read(&solved("*   #R1 @PLACE(4, 0);\n*   %d = $NO_SUCH_DEFINITION @ATTACH #R1;\n*   #R2 @PLACE(0, 4)"));
    let shown = shown(&r);
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(
        (shown[0].0, shown[0].1.as_str(), shown[0].2),
        (Severity::Warning, codes::GENERATED_NAME_NOT_FOUND.to_string().as_str(), 4)
    );
    assert!(
        shown[0].3.starts_with(
            "1 statement of this record of the solver names what the level no longer has, $NO_SUCH_DEFINITION:"
        ),
        "{shown:?}"
    );
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert_eq!(at(&r, "R2"), Some((0.0, 4.0)));
}

#[test]
fn a_name_not_found_in_a_definition_body_is_still_an_error() {
    // the body of an authored definition that a record of the solver applies is not the record's
    // text: what it names is checked where it is written
    let text = "* t\nR1 a b 1k\nR2 b 0 1k\n* @RNL { $D = @DEFINE(roles=[\"r\"]) { %x = $GONE @ATTACH r } }\n\
                * @RNL(type=\"generated\", priority=\"high\") {\n*   #R1 @AS $D;\n*   #R2 @PLACE(0, 4)\n* }\n.end\n";
    let r = read(text);
    let shown = shown(&r);
    assert!(shown.iter().any(|d| d.0 == Severity::Error && d.1 == codes::REF_NOT_FOUND.to_string()), "{shown:?}");
    assert!(!shown.iter().any(|d| d.1 == codes::GENERATED_NAME_NOT_FOUND.to_string()), "{shown:?}");
    assert_eq!(at(&r, "R2"), Some((0.0, 4.0)));
}
