//! The circuit check of a record of the solver (17): `circuit` in its head is the check of the
//! circuit of its level as the solver read it. When the level's check is now another, the record
//! takes no effect, with one hint; with the tool's option to ignore it, it takes effect.

use std::path::Path;

use rnl_runtime::diag::{codes, Code, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{circuit, Interpretation, Options};
use rnl_solve::interpret_file;

fn read_with(files: &[(&str, &str)], options: &Options) -> Interpretation {
    let mut provider = MemoryProvider::new();
    for (name, text) in files {
        provider = provider.with(name, text);
    }
    interpret_file(Path::new(files[0].0), None, &provider, options).unwrap()
}

fn read(text: &str) -> Interpretation {
    read_with(&[("t.sp", text)], &Options { std: false, ..Options::default() })
}

fn codes_of(r: &Interpretation, severity: Severity) -> Vec<Code> {
    r.diagnostics().into_iter().filter(|d| d.severity == severity).map(|d| d.code).collect()
}

/// The level of the document named `name`.
fn level(r: &Interpretation, name: &str) -> usize {
    r.doc.levels.iter().position(|l| l.name == name).unwrap()
}

/// The position of an instance of the top level as drawn.
fn at(r: &Interpretation, name: &str) -> Option<(f64, f64)> {
    let level = r.model.levels.iter().find(|l| l.title == "t.sp").unwrap();
    let o = level.objects.iter().find(|o| o.kind == "instance" && o.id == format!("#{name}")).unwrap();
    o.at
}

const AMP: &str = ".subckt amp in out vdd vss\nM1 out in vss vss nch\nR1 vdd out 10k\n.ends\n";

#[test]
fn the_example_of_17_gives_its_lines_and_check() {
    let r = read(&format!("* t\n{AMP}.end\n"));
    let amp = level(&r, "amp");
    assert_eq!(
        circuit::lines(&r.doc, amp),
        ["port 1", "port 2", "port 3", "port 4", "inst m1 nch 2 1 4 4", "inst r1 - 3 2"]
    );
    assert_eq!(circuit::check(&r.doc, amp), "1ba44e960acc55a4");
    // renaming a net leaves it; moving R1 to vdd and in, or adding an instance, changes it
    let renamed = read(&format!("* t\n{}.end\n", AMP.replace("out", "o2")));
    assert_eq!(circuit::check(&renamed.doc, level(&renamed, "amp")), "1ba44e960acc55a4");
    let moved = read(&format!("* t\n{}.end\n", AMP.replace("R1 vdd out", "R1 vdd in")));
    assert_ne!(circuit::check(&moved.doc, level(&moved, "amp")), "1ba44e960acc55a4");
    let added = read(&format!("* t\n{}.end\n", AMP.replace(".ends", "C1 out 0 1p\n.ends")));
    assert_ne!(circuit::check(&added.doc, level(&added, "amp")), "1ba44e960acc55a4");
}

#[test]
fn the_top_level_of_the_example_of_17_gives_its_check() {
    let text = "* Common-source stage\n.model nch nmos level=1\nM1 out in 0 0 nch W=4u L=1u\nRD vdd out 5k\nVDD vdd 0 1.8\nVIN in 0 DC 0.6 AC 1\n.end\n";
    let r = read(text);
    assert_eq!(circuit::lines(&r.doc, 0), ["inst m1 nch 1 2 3 3", "inst rd - 4 1", "inst vdd - 4 3", "inst vin - 2 3"]);
    assert_eq!(circuit::check(&r.doc, 0), "d89b9a9b9987a396");
}

#[test]
fn names_keep_their_case_where_the_file_compares_with_case() {
    let text =
        "// t\nsimulator lang=spectre\nsubckt cell (a b)\nR1 (a b) resistor r=1\nr1 (a b) resistor r=1\nends cell\n";
    let r = read_with(&[("t.scs", text)], &Options { std: false, ..Options::default() });
    let lines = circuit::lines(&r.doc, level(&r, "cell"));
    assert_eq!(lines, ["port 1", "port 2", "inst R1 resistor 1 2", "inst r1 resistor 1 2"]);
}

#[test]
fn an_instance_an_included_file_writes_outside_subcircuits_is_one_of_the_level() {
    let main = "* t\n.include \"inc.sp\"\nR1 a b 1k\n.end\n";
    let r = read_with(&[("t.sp", main), ("inc.sp", "R2 b 0 1k\n")], &Options { std: false, ..Options::default() });
    assert_eq!(circuit::lines(&r.doc, 0), ["inst r1 - 1 2", "inst r2 - 2 3"]);
}

/// A netlist with a record of the solver whose head has `head`.
fn solved(head: &str) -> String {
    format!("* t\nR1 a b 1k\nR2 b 0 1k\n* @RNL(type=\"generated\", priority=\"high\"{head}) {{\n*   #R1 @PLACE(4, 0)\n* }}\n.end\n")
}

#[test]
fn a_record_whose_circuit_has_changed_takes_no_effect_with_a_hint() {
    let now = circuit::check(&read(&solved("")).doc, 0);
    // the circuit it was made for: it takes effect, with no hint
    let r = read(&solved(&format!(", circuit=\"{now}\"")));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert!(!codes_of(&r, Severity::Hint).contains(&codes::GENERATED_CIRCUIT_CHANGED));
    // in capitals too: hexadecimal digits in either case
    let r = read(&solved(&format!(", circuit=\"{}\"", now.to_uppercase())));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    // another circuit: it takes no effect, with one hint
    let r = read(&solved(", circuit=\"0000000000000000\""));
    assert_eq!(at(&r, "R1"), None);
    assert_eq!(codes_of(&r, Severity::Hint).iter().filter(|c| **c == codes::GENERATED_CIRCUIT_CHANGED).count(), 1);
    assert!(codes_of(&r, Severity::Error).is_empty(), "{:?}", codes_of(&r, Severity::Error));
    // the tool's option: it takes effect, with no hint
    let options = Options { std: false, ignore_circuit: true, ..Options::default() };
    let r = read_with(&[("t.sp", &solved(", circuit=\"0000000000000000\""))], &options);
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    assert!(!codes_of(&r, Severity::Hint).contains(&codes::GENERATED_CIRCUIT_CHANGED));
    // without circuit, a record is not checked
    let r = read(&solved(""));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
}

#[test]
fn circuit_written_wrong_is_an_error_and_not_written() {
    // not 16 hexadecimal digits: the record is not checked, and takes effect
    let r = read(&solved(", circuit=\"12345\""));
    assert!(codes_of(&r, Severity::Error).contains(&codes::RECORD_HEADER_CIRCUIT_MALFORMED));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
    // in a record that is not the solver's
    let text = "* t\nR1 a b 1k\n* @RNL(circuit=\"0000000000000000\") { #R1 @PLACE(4, 0) }\n.end\n";
    let r = read(text);
    assert!(codes_of(&r, Severity::Error).contains(&codes::RECORD_HEADER_CIRCUIT_NOT_GENERATED));
    assert_eq!(at(&r, "R1"), Some((4.0, 0.0)));
}

#[test]
fn a_record_with_scope_is_checked_against_the_level_it_acts_in() {
    let text = |check: &str| {
        format!(
            "* t\n.subckt cell a b\nR1 a b 1k\n.ends\nX1 n1 n2 cell\n\
             * @RNL(type=\"generated\", scope=\"cell\", circuit=\"{check}\") {{ #R1 @PLACE(4, 0) }}\n.end\n"
        )
    };
    let r = read(&text("0000000000000000"));
    let cell = level(&r, "cell");
    let now = circuit::check(&r.doc, cell);
    assert_ne!(now, circuit::check(&r.doc, 0));
    assert_eq!(codes_of(&r, Severity::Hint).iter().filter(|c| **c == codes::GENERATED_CIRCUIT_CHANGED).count(), 1);
    let placed = |r: &Interpretation| {
        let level = r.model.levels.iter().find(|l| l.title == "cell").unwrap();
        let o = level.objects.iter().find(|o| o.id == "#R1").unwrap();
        o.at
    };
    assert_eq!(placed(&r), None);
    // the check of the subcircuit it acts in, not of the level it is written in
    let r = read(&text(&now));
    assert!(!codes_of(&r, Severity::Hint).contains(&codes::GENERATED_CIRCUIT_CHANGED));
    assert_eq!(placed(&r), Some((4.0, 0.0)));
}
