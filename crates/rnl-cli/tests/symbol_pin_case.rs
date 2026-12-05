//! Named pins are matched in the owning object's dialect, independently of the defining file.

use std::path::Path;

use rnl_runtime::diag::Severity;
use rnl_runtime::model::{ItemView, LevelView};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;

fn read(path: &str, text: &str) -> Interpretation {
    let files = MemoryProvider::new().with(path, text);
    let r = interpret_file(Path::new(path), None, &files, &Options { std: false, ..Options::solver() }).unwrap();
    let errors: Vec<_> = r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).collect();
    assert!(errors.is_empty(), "{:?}", errors.iter().map(|d| r.sink.render(d)).collect::<Vec<_>>());
    r
}

fn item<'a>(lv: &'a LevelView, name: &str) -> &'a ItemView {
    lv.items.iter().find(|i| i.id == name).unwrap()
}

#[test]
fn spectre_case_distinct_pins_and_wire_endpoints() {
    let r = read(
        "pins.scs",
        r#"simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
subckt cell (P p)
ends cell
I0 (upper lower) cell
// @RNL {
// $S = @DEFINE-SYMBOL { (-2,0) @PIN(terminal="P"); (2,0) @PIN(terminal="p") };
// #I0 @SET-SYMBOL $S => @PLACE(0,0);
// &upper @WIRE(mode="straight") {#I0:P (-5,0)};
// &lower @WIRE(mode="straight") {#I0:p (5,0)};
// #I0 @SELECT-TERMINAL(terminal="P") => @TEXT("upper", key="mark", dx=0, dy=1)
// }
"#,
    );
    let lv = &r.model.levels[0];
    let i = item(lv, "#I0");
    let pins = &lv.symbols[i.symbol].pins;
    assert_eq!(
        pins.iter().map(|p| (p.pos, p.terminals.clone())).collect::<Vec<_>>(),
        [((-2.0, 0.0), vec!["P".to_string()]), ((2.0, 0.0), vec!["p".to_string()])]
    );
    assert_eq!(i.pin_nets, [vec!["upper"], vec!["lower"]]);
    assert_eq!(lv.wires.iter().map(|w| w.points[0]).collect::<Vec<_>>(), [(-2.0, 0.0), (2.0, 0.0)]);
    assert_eq!(lv.texts.iter().filter(|t| t.markup == "upper").count(), 1);
}
#[test]
fn owner_dialect_resolves_terminal_bindings_without_collapsing_pin_declarations() {
    let r = read(
        "mixed.scs",
        r#"simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
simulator lang=spice
R1 positive negative 1k
* @RNL {
* $BASE = @DEFINE-SYMBOL { (-3,0) @PIN(terminal=["P","N"]) };
* $S = @DEFINE-SYMBOL { $BASE; (3,0) @PIN(terminal="p") };
* #R1 @SET-SYMBOL $S => @PLACE(10,0)
* }
simulator lang=spectre
subckt cell (P p N)
ends cell
I0 (upper lower other) cell
// @RNL { #I0 @SET-SYMBOL $S => @PLACE(0,0) }
"#,
    );
    let lv = &r.model.levels[0];
    let spice = item(lv, "#R1");
    let spectre = item(lv, "#I0");
    for i in [spice, spectre] {
        let pins = &lv.symbols[i.symbol].pins;
        assert_eq!(
            pins.iter().map(|p| (p.pos, p.terminals.clone())).collect::<Vec<_>>(),
            [((-3.0, 0.0), vec!["P".to_string(), "N".to_string()]), ((3.0, 0.0), vec!["p".to_string()])]
        );
    }
    assert_eq!(spice.pin_nets, [vec!["positive", "negative"], vec!["positive"]]);
    assert_eq!(spectre.pin_nets, [vec!["upper", "other"], vec!["lower"]]);
    assert_eq!(r.problems[0].symbols.len(), 1);
    assert!(r.problems[0].symbols.iter().all(|s| s.pins[0].terminals == ["P", "N"]));
}
#[test]
fn spice_case_folding_of_terminals_does_not_merge_usage_role_pins() {
    let r = read(
        "roles.sp",
        r#"* role names
* @RNL(type="header") { @VERSION("0.4") }
R1 positive negative 1k
* @RNL {
* $S = @DEFINE-SYMBOL { (-2,0) @PIN(terminal="P"); (2,0) @PIN(terminal="p") };
* $PAIR = @DEFINE(roles=["P","p"]) {};
* %pair = &positive(P) &negative(p) @AS $PAIR => @SET-SYMBOL $S => @PLACE(0,0);
* #R1 @SET-SYMBOL $S => @PLACE(10,0)
* }
.end
"#,
    );
    let lv = &r.model.levels[0];
    for id in ["#R1", "%pair"] {
        let i = item(lv, id);
        let pins = &lv.symbols[i.symbol].pins;
        assert_eq!(
            pins.iter().map(|p| (p.pos, p.terminals.clone())).collect::<Vec<_>>(),
            [((-2.0, 0.0), vec!["P".to_string()]), ((2.0, 0.0), vec!["p".to_string()])]
        );
    }
    assert_eq!(item(lv, "#R1").pin_nets, [vec!["positive"], vec!["positive"]]);
    assert_eq!(item(lv, "%pair").pin_nets, [vec!["positive"], vec!["negative"]]);
}
#[test]
fn block_symbol_keeps_case_distinct_pins_in_both_host_dialects() {
    for (path, text, id, nets) in [
        (
            "block.sp",
            r#"* block pins
* @RNL(type="header") { @VERSION("0.4") }
* @RNL { $S = @DEFINE-SYMBOL { (-2,0) @PIN(terminal="P"); (2,0) @PIN(terminal="p"); (0,-2) @PIN(terminal="n") } }
.subckt cell p n
R0 p n 1k
* @RNL { # @SET-SYMBOL $S }
.ends cell
X1 a b cell
* @RNL { #X1 @PLACE(0,0) }
.end
"#,
            "#X1",
            ["a", "a", "b"],
        ),
        (
            "block.scs",
            r#"simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
// @RNL { $S = @DEFINE-SYMBOL { (-2,0) @PIN(terminal="P"); (2,0) @PIN(terminal="p"); (0,-2) @PIN(terminal="n") } }
subckt cell (P p n)
R0 (p n) resistor r=1k
// @RNL { # @SET-SYMBOL $S }
ends cell
I0 (upper lower other) cell
// @RNL { #I0 @PLACE(0,0) }
"#,
            "#I0",
            ["upper", "lower", "other"],
        ),
    ] {
        let r = read(path, text);
        let top = &r.model.levels[0];
        let i = item(top, id);
        let pins = &top.symbols[i.symbol].pins;
        assert_eq!(
            pins.iter().map(|p| (p.pos, p.terminals.clone())).collect::<Vec<_>>(),
            [
                ((-2.0, 0.0), vec!["P".to_string()]),
                ((2.0, 0.0), vec!["p".to_string()]),
                ((0.0, -2.0), vec!["n".to_string()])
            ]
        );
        assert_eq!(i.pin_nets, nets.map(|n| vec![n]));
        let d = r.model.levels.iter().find(|l| l.title == "cell").unwrap().block_symbol.as_ref().unwrap();
        assert_eq!(d.view.pins, *pins);
        assert_eq!(d.info.name, "$S");
    }
}

#[test]
fn after_insensitive_yes_spectre_references_find_names_in_any_case() {
    // `simulator lang=spectre insensitive=yes` (3.6): `#r1` is R1, `&OUT` is out, and `#X1:a` the
    // terminal A of the subcircuit read there
    let r = read(
        "ins.scs",
        r#"// t
simulator lang=spectre insensitive=yes
// @RNL(type="header") { @VERSION("0.4") }
subckt cell A B
R0 (a b) resistor r=1
ends cell
R1 (out 0) resistor r=1
X1 (OUT 0) CELL
// @RNL { #r1 @PLACE(0, 0); #x1:a @ASSERT-TERMINAL(net="out") }
"#,
    );
    let top = &r.model.levels[0];
    assert!(top.objects.iter().any(|o| o.id == "#R1" && o.at.is_some()), "{:?}", top.objects);
}

/// The errors of reading `text`, rendered, for a file in which some must be found.
fn errors_of(path: &str, text: &str) -> Vec<String> {
    let files = MemoryProvider::new().with(path, text);
    let r = interpret_file(Path::new(path), None, &files, &Options { std: false, ..Options::solver() }).unwrap();
    r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).map(|d| r.sink.render(d)).collect()
}

#[test]
fn a_subcircuit_read_after_insensitive_yes_compares_its_names_without_case() {
    // `cell` is read where `insensitive=yes` is in effect (3.6): in its records `#r0` is R0, `&B` is
    // the net b, and `#x0:P` the terminal p of `leaf`, also read there
    let r = read(
        "sub.scs",
        r#"// t
simulator lang=spectre insensitive=yes
// @RNL(type="header") { @VERSION("0.4") }
subckt leaf p q
R0 (p q) resistor r=1
ends leaf
subckt cell A B
R0 (a b) resistor r=1
X0 (A b) leaf
// @RNL { #r0 @PLACE(0, 0); #x0:P @ASSERT-TERMINAL(net="a"); #X0:Q @ASSERT-TERMINAL(net="B") }
ends cell
X1 (n 0) CELL
"#,
    );
    let cell = r.model.levels.iter().find(|l| l.name == "cell").expect("cell is drawn");
    assert!(cell.objects.iter().any(|o| o.id == "#R0" && o.at.is_some()), "{:?}", cell.objects);
    // a subcircuit read before it compares its names by case, as Spectre does
    let errors = errors_of(
        "sub.scs",
        r#"// t
simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
subckt cell A B
R0 (a b) resistor r=1
// @RNL { #r0 @PLACE(0, 0) }
ends cell
simulator lang=spectre insensitive=yes
X1 (n 0) CELL
"#,
    );
    assert!(errors.iter().any(|e| e.contains("no instance r0")), "{errors:?}");
}

#[test]
fn the_circuit_that_holds_insensitive_yes_compares_its_names_without_case() {
    // the statement is written in `cell` (3.6): `cell` compares all its names without case, those
    // written before the statement too, while the top level, which holds no such statement, compares
    // them by case
    let r = read(
        "hold.scs",
        r#"// t
simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
subckt cell A B
R0 (a b) resistor r=1
simulator lang=spectre insensitive=yes
R1 (A B) resistor r=1
// @RNL { #r0 @PLACE(0, 0); #r1 @PLACE(4, 0); #R0:1 @ASSERT-TERMINAL(net="A") }
ends cell
simulator lang=spectre
X1 (n 0) cell
"#,
    );
    let cell = r.model.levels.iter().find(|l| l.name == "cell").expect("cell is drawn");
    for id in ["#R0", "#R1"] {
        assert!(cell.objects.iter().any(|o| o.id == id && o.at.is_some()), "{id}: {:?}", cell.objects);
    }
    let errors = errors_of(
        "hold.scs",
        r#"// t
simulator lang=spectre
// @RNL(type="header") { @VERSION("0.4") }
subckt cell A B
simulator lang=spectre insensitive=yes
R0 (a b) resistor r=1
ends cell
simulator lang=spectre
X1 (n 0) cell
// @RNL { #x1 @PLACE(0, 0) }
"#,
    );
    assert!(errors.iter().any(|e| e.contains("no instance x1")), "{errors:?}");
}
