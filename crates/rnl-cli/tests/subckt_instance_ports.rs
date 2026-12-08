//! An instance whose nodes are not as many as the ports of the subcircuit or module it names: its
//! nodes are paired with the ports in order (6.4), and the level gives one warning for each
//! definition and node count, naming up to eight of its instances.

use std::path::Path;

use rnl_runtime::diag::{codes, Severity};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

fn read(main: &str, text: &str) -> Interpretation {
    let module =
        "module vco(vin, out, vdd, vss);\n  inout vin, out, vdd, vss;\n  electrical vin, out, vdd, vss;\nendmodule\n";
    let files = MemoryProvider::new().with(main, text).with("vco.va", module);
    interpret_file(Path::new(main), None, &files, &Options { std: false, ..Options::default() }).unwrap()
}

/// The messages of the port-count warnings, with their lines.
fn warnings(r: &Interpretation) -> Vec<(u32, String)> {
    r.diagnostics()
        .into_iter()
        .filter(|d| d.code == codes::SUBCKT_INSTANCE_PORTS)
        .map(|d| {
            assert_eq!(d.severity, Severity::Warning);
            (d.loc.as_ref().map_or(0, |l| l.line), d.message.clone())
        })
        .collect()
}

const CELL: &str = "* t\n.subckt cell a b c\nR1 a b 1k\nR2 b c 1k\n.ends\n";

#[test]
fn an_instance_with_fewer_nodes_leaves_the_last_ports_without_one() {
    let r = read("t.sp", &format!("{CELL}X1 n1 n2 cell\nX2 n1 cell\n.end\n"));
    assert_eq!(
        warnings(&r),
        [
            (6, "X1 has 2 nodes and the subcircuit cell has 3 ports: they are paired in order; the port c has no node".to_string()),
            (7, "X2 has 1 node and the subcircuit cell has 3 ports: they are paired in order; the ports b, c have no node".to_string()),
        ]
    );
}

#[test]
fn an_instance_with_more_nodes_has_nodes_without_a_port_name() {
    let r = read("t.sp", &format!("{CELL}X1 n1 n2 n3 n4 n5 cell\n.end\n"));
    assert_eq!(
        warnings(&r),
        [(6, "X1 has 5 nodes and the subcircuit cell has 3 ports: they are paired in order; the nodes from 4 on have no port name".to_string())]
    );
}

#[test]
fn instances_with_the_same_count_give_one_warning_that_names_eight() {
    let lines: String = (1..=10).map(|k| format!("X{k} n1 n2 cell\n")).collect();
    let r = read("t.sp", &format!("{CELL}{lines}X11 n1 n2 n3 n4 cell\n.end\n"));
    assert_eq!(
        warnings(&r),
        [
            (6, "X1, X2, X3, X4, X5, X6, X7, X8 and 2 more have 2 nodes and the subcircuit cell has 3 ports: they are paired in order; the port c has no node".to_string()),
            (16, "X11 has 4 nodes and the subcircuit cell has 3 ports: they are paired in order; the nodes from 4 on have no port name".to_string()),
        ]
    );
}

#[test]
fn a_matching_instance_and_an_undefined_subcircuit_give_none() {
    let r = read("t.sp", &format!("{CELL}X1 n1 n2 n3 cell\nX2 n1 n2 other\n.end\n"));
    assert!(warnings(&r).is_empty(), "{:?}", warnings(&r));
}

#[test]
fn each_level_tells_of_its_own_instances() {
    let text =
        "* t\n.subckt cell a b\nR1 a b 1k\n.ends\n.subckt top p q\nX1 p cell\n.ends\nX2 n1 cell\nX3 n1 n2 top\n.end\n";
    let r = read("t.sp", text);
    let mut lines: Vec<u32> = warnings(&r).iter().map(|(l, _)| *l).collect();
    lines.sort();
    assert_eq!(lines, [6, 8]);
}

#[test]
fn a_spectre_instance_and_a_module_instance_are_told_too() {
    let text = "// t\nsimulator lang=spectre\nahdl_include \"vco.va\"\nsubckt cell (a b c)\nR1 (a b) resistor r=1k\nends cell\n\
        X1 (n1 n2) cell\nI1 (ctl out vdd) vco\nI2 (ctl out vdd 0) vco\n";
    let r = read("t.scs", text);
    assert_eq!(
        warnings(&r),
        [
            (
                7,
                "X1 has 2 nodes and the subcircuit cell has 3 ports: they are paired in order; the port c has no node"
                    .to_string()
            ),
            (
                8,
                "I1 has 3 nodes and the module vco has 4 ports: they are paired in order; the port vss has no node"
                    .to_string()
            ),
        ]
    );
}

#[test]
fn the_ports_without_a_node_are_named_up_to_eight() {
    let ports: Vec<String> = (1..=11).map(|k| format!("p{k}")).collect();
    let text = format!("* t\n.subckt wide {}\nR1 p1 p2 1k\n.ends\nX1 n1 wide\n.end\n", ports.join(" "));
    let r = read("t.sp", &text);
    assert_eq!(
        warnings(&r),
        [(5, "X1 has 1 node and the subcircuit wide has 11 ports: they are paired in order; the ports p2, p3, p4, p5, p6, p7, p8, p9 and 2 more have no node".to_string())]
    );
}
