//! The optional bundle extends the same records and candidates as the compact summary.
use rnl_runtime::numbering::{hex, sha256};
use rnl_runtime::source::MemoryProvider;
use rnl_view::review::{select, summary, summary_with, Filter, SummaryOptions};
use rnl_view::{build, BuildOptions, Document};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const SOURCE: &str = r##"* review
* @RNL(type="header") { @VERSION("0.4") }
R1 a b 1k
R2 b 0 2k
* @RNL { #R1 @PLACE(10,20); #R2 @PLACE(10,40); &b @WIRE {#R1:2 (10,30) #R2:1}; %pair = {#R1 #R2} @GROUP }
* @RNL(type="comment", id="parent",anchor="#R1",text="Look") { @LINE(cap="round", arrow="end") {(0,0) (4,2)}; (0,3) @TEXT("Check ""R1""",size=2) }
* @RNL(type="comment", id="pin001",anchor="#R1:1",text="pin") {}
* @RNL(type="comment", id="net001",anchor="&b",text="net") {}
* @RNL(type="comment", id="bad001",anchor="#R9",text="gone") { @LINE {(0,0) (2,1)} }
.end
"##;

fn document(source: &str) -> Document {
    build("review.sp", &MemoryProvider::new().with("review.sp", source), &BuildOptions::default()).unwrap()
}

fn bundle(doc: &Document, id: &str) -> Value {
    let selection = select(doc, &Filter { id: Some(id.into()), ..Default::default() }).unwrap();
    summary_with(doc, &selection, SummaryOptions { with_marks: true, with_context: true }).remove(0)
}

#[test]
fn default_bytes_and_independent_switches() {
    let doc = document(SOURCE);
    let selection = select(&doc, &Filter::default()).unwrap();
    let plain = summary(&doc, &selection);
    assert_eq!(
        serde_json::to_vec(&plain).unwrap(),
        serde_json::to_vec(&summary_with(&doc, &selection, SummaryOptions::default())).unwrap()
    );
    for with_marks in [false, true] {
        for with_context in [false, true] {
            let opts = SummaryOptions { with_marks, with_context };
            let mut rich = summary_with(&doc, &selection, opts);
            assert_eq!(
                serde_json::to_vec(&rich).unwrap(),
                serde_json::to_vec(&summary_with(&doc, &selection, opts)).unwrap()
            );
            assert_eq!(rich[0].as_object_mut().unwrap().remove("revision").is_some(), with_context);
            for row in rich[0]["comments"].as_array_mut().unwrap() {
                let map = row.as_object_mut().unwrap();
                assert_eq!(map.remove("marks").is_some(), with_marks);
                assert_eq!(map.remove("context").is_some(), with_context);
            }
            assert_eq!(plain, rich);
        }
    }
}

#[test]
fn statements_read_back_and_scene_points_need_a_located_origin() {
    let doc = document(SOURCE);
    let marks = &bundle(&doc, "parent")["comments"][0]["marks"];
    assert_eq!(marks[0]["scene_points"], json!([[10., 20.], [14., 22.]]));
    assert_eq!(marks[0]["points"], json!([[0., 0.], [4., 2.]]));
    assert_eq!(marks[0]["statement"], r#"@LINE(arrow="end", cap="round") { (0, 0) (4, 2) }"#);
    assert_eq!(marks[1]["statement"], r#"(0, 3) @TEXT("Check ""R1""", size=2)"#);
    let statements =
        marks.as_array().unwrap().iter().map(|m| m["statement"].as_str().unwrap()).collect::<Vec<_>>().join("; ");
    let rebuilt = document(&format!("* review\n* @RNL(type=\"comment\",id=\"parent\") {{ {statements} }}\n.end\n"));
    assert_eq!(
        serde_json::to_value(&rebuilt.levels[0].comments[0].marks).unwrap(),
        serde_json::to_value(&doc.levels[0].comments.iter().find(|c| c.id.as_deref() == Some("parent")).unwrap().marks)
            .unwrap()
    );
    let missing = bundle(&doc, "bad001");
    assert_eq!(missing["comments"][0]["marks"][0].get("scene_points"), Some(&Value::Null));
    assert_eq!(missing["comments"][0]["context"]["objects"][0]["ref"], "#R9");
    assert!(missing["comments"][0]["context"]["objects"][0]["at"].is_null());
}

#[test]
fn object_context_covers_the_same_unique_references_in_scene_units() {
    let doc = document(SOURCE);
    let row = &bundle(&doc, "parent")["comments"][0];
    let mut refs = BTreeSet::from(["#R1"]);
    for field in ["intersects", "encloses", "nearby"] {
        refs.extend(row[field].as_array().unwrap().iter().map(|v| v["ref"].as_str().unwrap()));
    }
    let objects = row["context"]["objects"].as_array().unwrap();
    assert_eq!(
        refs.into_iter().collect::<Vec<_>>(),
        objects.iter().map(|o| o["ref"].as_str().unwrap()).collect::<Vec<_>>()
    );
    let r = objects.iter().find(|o| o["ref"] == "#R1").unwrap();
    assert_eq!(r["at"], json!([10., 20.]));
    assert_eq!(r["bounds"], json!([9., 19., 11., 21.]));
    assert_eq!(r["source"], json!({"file":"review.sp","file_index":0,"first_line":3,"last_line":3,"text":"R1 a b 1k"}));
    let pin = &bundle(&doc, "pin001")["comments"][0]["context"]["objects"][0];
    assert_eq!(pin["kind"], "pin");
    assert_eq!(pin["at"], json!([9., 20.]));
    assert!(pin["bounds"].is_null());
    assert_eq!(pin["source"], r["source"]);
    let net = &bundle(&doc, "net001")["comments"][0]["context"]["objects"][0];
    assert_eq!(net["bounds"], json!([9., 20., 11., 40.]));
    assert!(net.get("source").is_none());
}

#[test]
fn snippets_are_bounded_by_lines_and_utf8_bytes() {
    let mut doc = document(SOURCE);
    let i = doc.objects.iter().position(|o| o.name == "R1").unwrap();
    doc.objects[i].lines = Some([0, 1, 20]);
    for (source, expected) in [("abc\n".repeat(20), vec!["abc"; 16].join("\n")), ("€".repeat(400), "€".repeat(341))]
    {
        doc.files[0].text = source;
        let pin = bundle(&doc, "pin001");
        let source = &pin["comments"][0]["context"]["objects"][0]["source"];
        assert_eq!(source["text"], expected);
        assert_eq!(source["truncated"], true);
        assert_eq!(source["last_line"], 20);
    }
}

#[test]
fn revision_hashes_the_whole_reading_but_lists_only_selected_comment_paths() {
    let sidecar =
        "* review\n.include review.sp\n* @RNL(type=\"comment\", id=\"answer\", reply=\"parent\", text=\"ok\") {}\n";
    let files = MemoryProvider::new().with("z.comment.rnl", sidecar).with("review.sp", SOURCE);
    let doc = build("z.comment.rnl", &files, &BuildOptions::default()).unwrap();
    let revision = &bundle(&doc, "answer")["revision"];
    assert_eq!(revision["comment_files"], json!(["z.comment.rnl"]));
    let all = select(&doc, &Filter::default()).unwrap();
    let full = summary_with(&doc, &all, SummaryOptions { with_context: true, ..Default::default() });
    assert_eq!(full[0]["revision"]["comment_files"], json!(["review.sp", "z.comment.rnl"]));
    assert_eq!(revision["document_sha256"], full[0]["revision"]["document_sha256"]);
    assert_eq!(revision["sources"].as_array().unwrap().len(), doc.files.len());
    for (i, f) in doc.files.iter().enumerate() {
        assert_eq!(
            revision["sources"][i],
            json!({"name":f.name,"path":f.path,"file_index":i,"sha256":hex(&sha256(f.text.as_bytes()))})
        );
    }
    assert_ne!(
        bundle(&document(SOURCE), "parent")["revision"]["document_sha256"],
        bundle(&document(&SOURCE.replace("1k", "3k")), "parent")["revision"]["document_sha256"]
    );
}

#[test]
fn a_pin_can_have_multiple_names_and_a_different_terminal_order() {
    let doc = document(
        r##"* custom
R1 a b 1k
* @RNL { $S = @DEFINE-SYMBOL { %n=(0,-2) @PIN(terminal=2); %p=(0,2) @PIN(terminal=1) => %alias }; #R1 @SET-SYMBOL $S => @PLACE(10,20) }
* @RNL(type="comment",id="number",anchor="#R1:1",text="one") {}
* @RNL(type="comment",id="named1",anchor="#R1::p",text="one") {}
* @RNL(type="comment",id="alias1",anchor="#R1::alias",text="one") {}
.end
"##,
    );
    for id in ["number", "named1", "alias1"] {
        let pin = &bundle(&doc, id)["comments"][0]["context"]["objects"][0];
        assert_eq!(pin["kind"], "pin", "{id}");
        assert_eq!(pin["at"], json!([10., 22.]), "{id}");
        assert_eq!(pin["source"]["text"], "R1 a b 1k");
    }
}

#[test]
fn located_names_and_spice_net_aliases_keep_their_written_references() {
    let doc = document(
        r##"* circuit
R1 a b 1k
R2 b 0 2k
R3 0 z 3k
* @RNL { #R1 @PLACE(10,20); #R2 @PLACE(10,40); #R3 @PLACE(10,60); &b @WIRE {#R1:2 (10,30) #R2:1}; &0 @WIRE {#R2:2 (10,50) #R3:1}; %pos = (100,0) }
* @RNL(type="comment",id="net001",anchor="&B",text="net") {}
* @RNL(type="comment",id="gnd001",anchor="&gnd",text="ground") {}
* @RNL(type="comment",id="pos001",anchor="%pos",text="pos") {}
.end
"##,
    );
    for (id, name, y) in [("net001", "&B", 30.), ("gnd001", "&gnd", 50.)] {
        let net = &bundle(&doc, id)["comments"][0]["context"]["objects"][0];
        assert_eq!(net["ref"], name);
        assert_eq!(net["at"], json!([10., y]));
        assert_eq!(net["bounds"], json!([9., y - 10., 11., y + 10.]));
    }
    let point = &bundle(&doc, "pos001")["comments"][0]["context"]["objects"][0];
    assert_eq!(point["at"], json!([100., 0.]));
    assert!(point["bounds"].is_null());
}

#[test]
fn unresolved_spectre_names_do_not_borrow_spice_wire_geometry() {
    let source = r#"// circuit
simulator lang=spectre
R1 (a b) resistor r=1k
R2 (b 0) resistor r=2k
R3 (0 z) resistor r=3k
// @RNL { #R1 @PLACE(10,20); #R2 @PLACE(10,40); #R3 @PLACE(10,60); &b @WIRE {#R1:2 (10,30) #R2:1}; &0 @WIRE {#R2:2 (10,50) #R3:1} }
// @RNL(type="comment",id="net001",anchor="&B",text="net") {}
// @RNL(type="comment",id="gnd001",anchor="&gnd",text="ground") {}
"#;
    let doc =
        build("circuit.scs", &MemoryProvider::new().with("circuit.scs", source), &BuildOptions::default()).unwrap();
    assert_eq!(doc.levels[0].hits.iter().filter(|h| h.kind == "wire").count(), 2);
    for id in ["net001", "gnd001"] {
        let row = &bundle(&doc, id)["comments"][0];
        assert!(row["target"].is_null());
        let net = &row["context"]["objects"][0];
        assert!(net["bounds"].is_null() && net["at"].is_null());
    }
}

#[test]
fn a_missing_terminal_does_not_borrow_the_first_drawn_pin() {
    let doc = document(
        r##"* partial symbol
R1 a b 1k
* @RNL { $S = @DEFINE-SYMBOL { %q=(0,-2) @PIN(terminal=2) }; #R1 @SET-SYMBOL $S => @PLACE(10,20) }
* @RNL(type="comment",id="first1",anchor="#R1:1",text="one") {}
* @RNL(type="comment",id="second",anchor="#R1:2",text="two") {}
* @RNL(type="comment",id="named1",anchor="#R1::q",text="named") {}
* @RNL(type="comment",id="lower1",anchor="#r1::q",text="lower") {}
.end
"##,
    );
    let missing = &bundle(&doc, "first1")["comments"][0];
    assert_eq!(missing.get("origin"), Some(&Value::Null));
    let terminal = &missing["context"]["objects"][0];
    assert_eq!(terminal["kind"], "terminal");
    assert_eq!(terminal.get("at"), Some(&Value::Null));
    assert_eq!(terminal.get("bounds"), Some(&Value::Null));
    assert_eq!(terminal["source"]["text"], "R1 a b 1k");
    for id in ["second", "named1", "lower1"] {
        let pin = &bundle(&doc, id)["comments"][0]["context"]["objects"][0];
        assert_eq!(pin["kind"], "pin", "{id}");
        assert_eq!(pin["at"], json!([10., 18.]), "{id}");
        assert_eq!(pin["source"]["text"], "R1 a b 1k");
    }
}

#[test]
fn coincident_pins_locate_a_terminal_without_identifying_a_unique_pin() {
    let doc = document(
        r##"* coincident pins
R1 a b 1k
* @RNL { $S = @DEFINE-SYMBOL { %p=(0,-2) @PIN(terminal=1); %q=(0,-2) @PIN(terminal=2) }; #R1 @SET-SYMBOL $S => @PLACE(10,20) }
* @RNL(type="comment",id="second",anchor="#R1:2",text="two") {}
.end
"##,
    );
    let terminal = &bundle(&doc, "second")["comments"][0]["context"]["objects"][0];
    assert_eq!(terminal["kind"], "terminal");
    assert_eq!(terminal["at"], json!([10., 18.]));
    assert_eq!(terminal["source"]["text"], "R1 a b 1k");
}
