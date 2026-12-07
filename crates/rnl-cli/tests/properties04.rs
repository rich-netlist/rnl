//! Properties of a drawing that hold for any circuit, checked on circuits made at random from a
//! fixed seed: moving every coordinate written by the same amount moves the drawing by it and
//! changes nothing else, and the order of independent statements does not change the drawing.

use rnl_runtime::source::MemoryProvider;
use rnl_view::{BuildOptions, Document};
use serde_json::Value;

/// A small generator of numbers from a seed (xorshift), so that each case is the same on every run.
struct Random(u64);

impl Random {
    fn new(seed: u64) -> Random {
        Random(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// A number from `low` to `high`, both included.
    fn between(&mut self, low: i64, high: i64) -> i64 {
        low + (self.next() % (high - low + 1) as u64) as i64
    }

    fn chance(&mut self, in_four: u64) -> bool {
        self.next() % 4 < in_four
    }

    fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            items.swap(i, (self.next() % (i as u64 + 1)) as usize);
        }
    }
}

/// A circuit of two-terminal parts: its netlist lines and the RNL statements that draw it, each
/// one independent of the others, with every coordinate written moved by (`dx`, `dy`).
struct Circuit {
    devices: Vec<String>,
    statements: Vec<String>,
}

/// The symbol every part is drawn with, defined before the statements that use it.
const SYMBOL: &str = "$PART = @DEFINE-SYMBOL { (0, 2) @PIN(terminal=1); (0, -2) @PIN(terminal=2); \
                      (0, 0) @RECTANGLE(width=2, height=2) }";

fn circuit(seed: u64, dx: i64, dy: i64, auto_wires: bool) -> Circuit {
    let mut random = Random::new(seed);
    let parts = random.between(2, 8) as usize;
    let nets = random.between(2, parts as i64 + 1);
    let mut devices = Vec::new();
    let mut statements = Vec::new();
    // the pins on each net, as #Rk:t
    let mut on_net: Vec<Vec<String>> = vec![Vec::new(); nets as usize];
    for k in 1..=parts {
        let a = random.between(0, nets - 1);
        let mut b = random.between(0, nets - 1);
        if b == a {
            b = (a + 1) % nets;
        }
        devices.push(format!("R{k} n{a} n{b} 1k"));
        on_net[a as usize].push(format!("#R{k}:1"));
        on_net[b as usize].push(format!("#R{k}:2"));
        // parts on a grid of 10, so that they do not overlap however they are turned
        let (x, y) = (10 * random.between(-6, 6) + dx, 10 * random.between(-6, 6) + dy);
        let orient = ["", " => @ORIENT(\"R90\")", " => @ORIENT(\"R180\")", " => @ORIENT(\"MY\")"];
        statements.push(format!("#R{k} @PLACE({x}, {y}){}", orient[random.between(0, 3) as usize]));
        if random.chance(2) {
            let (tx, ty) = (random.between(-3, 3), random.between(-3, 3));
            statements.push(format!("#R{k} @TEXT(\"part {k}\", dx={tx}, dy={ty})"));
        }
    }
    for (n, pins) in on_net.iter().enumerate() {
        if pins.len() < 2 {
            continue;
        }
        if auto_wires {
            statements.push(format!("&n{n} @WIRE(mode=\"auto\") {{{}}}", pins.join(" ")));
        } else {
            // a straight wire from the first pin to each other, through a corner of its own
            for pin in &pins[1..] {
                let (cx, cy) = (10 * random.between(-6, 6) + 5 + dx, 10 * random.between(-6, 6) + 5 + dy);
                statements.push(format!("&n{n} @WIRE {{{} ({cx}, {cy}) {pin}}}", pins[0]));
            }
        }
    }
    if random.chance(2) {
        let (px, py) = (random.between(-80, 80) + dx, random.between(-80, 80) + dy);
        statements.push(format!("%mark = ({px}, {py}) @TEXT(\"mark\")"));
    }
    Circuit { devices, statements }
}

fn netlist(circuit: &Circuit, statements: &[String]) -> String {
    let mut text = String::from("* a circuit made at random\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\n");
    for device in &circuit.devices {
        text.push_str(device);
        text.push('\n');
    }
    let parts: Vec<String> = (1..=circuit.devices.len()).map(|k| format!("#R{k}")).collect();
    text.push_str(&format!("* @RNL {{\n*   {SYMBOL};\n*   {{{}}} @SET-SYMBOL $PART", parts.join(" ")));
    for statement in statements {
        text.push_str(&format!(";\n*   {statement}"));
    }
    text.push_str("\n* }\n.end\n");
    text
}

fn build(text: &str) -> Document {
    let files = MemoryProvider::new().with("/w/top.sp", text);
    let options = BuildOptions { primitives: true, hints: true, svg: false, ..BuildOptions::default() };
    rnl_view::build("/w/top.sp", &files, &options).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// The primitives of every level, as JSON.
fn primitives(document: &Document) -> Vec<Value> {
    document
        .levels
        .iter()
        .flat_map(|level| level.primitives.iter().flatten())
        .map(|p| serde_json::to_value(p).unwrap())
        .collect()
}

/// What a reading says, by code: its diagnostics, and the hints of each level by code and kind.
fn findings(document: &Document) -> Vec<String> {
    let mut found: Vec<String> = document.diagnostics.iter().map(|d| d.code.clone()).collect();
    for level in &document.levels {
        found.extend(level.hints.iter().map(|h| format!("{} {}", h.code, h.kind)));
    }
    found
}

/// `value` moved by (`dx`, `dy`): every point, a pair of numbers, and the box; not the strokes,
/// whose pairs are dashes, nor the drawing order.
fn moved(value: &Value, dx: f64, dy: f64) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| {
                    let v = match k.as_str() {
                        "strokes" | "order" => v.clone(),
                        "bbox" => {
                            let b: Vec<f64> = v.as_array().unwrap().iter().map(|n| n.as_f64().unwrap()).collect();
                            serde_json::json!([b[0] + dx, b[1] + dy, b[2] + dx, b[3] + dy])
                        }
                        _ => moved(v, dx, dy),
                    };
                    (k.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) if items.len() == 2 && items.iter().all(Value::is_number) => {
            serde_json::json!([items[0].as_f64().unwrap() + dx, items[1].as_f64().unwrap() + dy])
        }
        Value::Array(items) => Value::Array(items.iter().map(|v| moved(v, dx, dy)).collect()),
        other => other.clone(),
    }
}

/// Whether `a` and `b` are the same, numbers within a millionth of their size.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            (x - y).abs() <= 1e-6 * x.abs().max(y.abs()).max(1.0)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(x, y)| same(x, y)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same(v, w)))
        }
        _ => a == b,
    }
}

const CASES: u64 = 24;

#[test]
fn moving_every_coordinate_written_moves_the_drawing_and_changes_nothing_else() {
    for seed in 1..=CASES {
        for auto_wires in [false, true] {
            let mut random = Random::new(seed + 1000);
            let (dx, dy) = (random.between(-500, 500), random.between(-500, 500));
            let here = circuit(seed, 0, 0, auto_wires);
            let there = circuit(seed, dx, dy, auto_wires);
            let (a, b) = (build(&netlist(&here, &here.statements)), build(&netlist(&there, &there.statements)));
            let text = netlist(&here, &here.statements);
            assert_eq!(findings(&a), findings(&b), "seed {seed}, moved by ({dx}, {dy}):\n{text}");
            let (pa, pb) = (primitives(&a), primitives(&b));
            assert!(!pa.is_empty(), "seed {seed}: nothing drawn:\n{text}");
            assert_eq!(pa.len(), pb.len(), "seed {seed}, moved by ({dx}, {dy}):\n{text}");
            for (p, q) in pa.iter().zip(&pb) {
                let expected = moved(p, dx as f64, dy as f64);
                assert!(same(&expected, q), "seed {seed}, moved by ({dx}, {dy}): {expected}\nis drawn as {q}\n{text}");
            }
        }
    }
}

#[test]
fn the_order_of_independent_statements_does_not_change_the_drawing() {
    for seed in 1..=CASES {
        let made = circuit(seed, 0, 0, false);
        let mut shuffled = made.statements.clone();
        Random::new(seed + 2000).shuffle(&mut shuffled);
        let (text, text2) = (netlist(&made, &made.statements), netlist(&made, &shuffled));
        let (a, b) = (build(&text), build(&text2));
        let sorted = |mut v: Vec<String>| {
            v.sort();
            v
        };
        assert_eq!(sorted(findings(&a)), sorted(findings(&b)), "seed {seed}:\n{text}\nshuffled:\n{text2}");
        // the names of wires and texts, and the drawing order, follow the statements; what is
        // drawn may not
        let drawn = |d: &Document| {
            let shapes = primitives(d).into_iter().map(|mut p| {
                let map = p.as_object_mut().unwrap();
                map.remove("owner");
                map.remove("order");
                p.to_string()
            });
            sorted(shapes.collect())
        };
        assert_eq!(drawn(&a), drawn(&b), "seed {seed}:\n{text}\nshuffled:\n{text2}");
    }
}
