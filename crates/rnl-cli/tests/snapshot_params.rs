//! The parameters of a usage in the editor interface's snapshot (`ObjectView::params`): those the
//! statement that applies it writes (9.4), each value of the type it is written in, and not the
//! defaults of the definition. A tool that writes what it alone knows as the parameters of a
//! definition that draws nothing, as Analog Canvas does with its extension package, reads them back
//! from the snapshot. Defaults are available separately in `effective_params`.

use rnl_runtime::source::MemoryProvider;
use rnl_view::{BuildOptions, Parts};
use serde_json::{json, Value};

const NETLIST: &str = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
R1 a 0 1k\nR2 a 0 1k\nR3 a 0 1k\n* @RNL {\n\
*   $NOTE = @DEFINE(roles=[[\"dev\", \"instance\"]], parameters=[[\"name\", \"\"], [\"raw\", \"\"], [\"n\", 1], [\"on\", false], [\"pts\", []]]) {};\n\
*   $NOTE @ATTACH(name=\"M1\", raw=\"100fF\", n=2.5, on=true, pts=[1, \"a\"]) #R1 => %n1;\n\
*   $NOTE @ATTACH #R2 => %n2;\n\
*   {#R1 #R2 #R3} @AS(text=\"top to bottom\") $COMMENT => %flow;\n\
*   {#R2 #R3} @AS $COMMENT => %plain\n* }\n.end\n";

/// Usages that draw nothing attached to texts: a label by its key, and a named text without one.
const ON_TEXTS: &str =
    "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
R1 a 0 1k\n* @RNL {\n\
*   $TAG = @DEFINE(roles=[\"label\"], parameters=[[\"binding\", \"\"]]) {};\n\
*   #R1 @PLACE(0, 0);\n\
*   (0, 6) @TEXT(\"note\") => %t3;\n\
*   $TAG @ATTACH(binding=\"reference\") #R1::name => %tag;\n\
*   $TAG @ATTACH %t3 => %tag2\n* }\n.end\n";

/// The main level's model.
fn model(netlist: &str) -> Value {
    let files = MemoryProvider::new().with("/w/t.sp", netlist);
    let parts = Parts { drawing: false, host: false, model: true };
    let s = rnl_view::snapshot("/w/t.sp", &files, &BuildOptions::default(), parts).unwrap();
    let mut s = serde_json::to_value(s).unwrap();
    s["levels"][0]["model"].take()
}

/// The objects of the main level's model.
fn objects() -> Vec<Value> {
    model(NETLIST)["objects"].as_array().unwrap().clone()
}

fn object<'a>(objects: &'a [Value], id: &str) -> &'a Value {
    objects.iter().find(|o| o["id"] == id).unwrap_or_else(|| panic!("no {id} in {objects:?}"))
}

#[test]
fn a_usage_gives_the_parameters_its_statement_writes_as_written() {
    let objects = objects();
    let n1 = object(&objects, "%n1");
    assert_eq!(n1["definition"], "$NOTE");
    // a number as the snapshot writes every number, 1 as 1.0
    assert_eq!(n1["params"], json!({ "name": "M1", "raw": "100fF", "n": 2.5, "on": true, "pts": [1.0, "a"] }));
    assert_eq!(n1["effective_params"], n1["params"]);
    // a standard definition's parameter, written: the default is not repeated for the others
    assert_eq!(object(&objects, "%flow")["params"], json!({ "text": "top to bottom" }));
}

#[test]
fn a_usage_that_writes_none_and_an_instance_have_no_parameters() {
    let objects = objects();
    for id in ["%n2", "%plain", "#R1"] {
        assert!(object(&objects, id).get("params").is_none(), "{id}: {}", object(&objects, id));
    }
    // a usage that draws nothing is still among the objects
    let n2 = object(&objects, "%n2");
    assert_eq!(n2["effective_params"], json!({"name":"","raw":"","n":1.0,"on":false,"pts":[]}));
    assert_eq!(n2["state"], "in-effect");
    let bundled = model("* bundle\nR1 a 0 1k\nR2 a 0 1k\n* @RNL { %pair = {#R1 #R2} @BUNDLE }\n.end\n");
    for item in [object(&objects, "#R1"), object(bundled["objects"].as_array().unwrap(), "%pair")] {
        for field in ["effective_params", "definition_package", "state"] {
            assert!(item.get(field).is_none());
        }
    }
    assert_eq!((&n2["kind"], &n2["symbol"]["value"]), (&json!("usage"), &Value::Null));
}

#[test]
fn rule_and_body_usages_merge_only_parameters_that_have_values() {
    let m = model(
        r#"* types
R1 a b 1k
* @RNL { $FOO = @DEFINE(roles=["dev"],parameters=["optional",["n",2],["on",false],["tag","A"],["pts",[1,"x"]]]) {};
*   $WRAP = @DEFINE(roles=["dev"]) { %child = ?dev @AS(tag="B") $FOO };
*   %a = #R1 @AS $WRAP; # @SELECT-INSTANCE(name="R1") => @AS(n=3) $FOO
* }
.end
"#,
    );
    let objects = m["objects"].as_array().unwrap();
    assert!(object(objects, "%a").get("effective_params").is_none());
    let usages: Vec<_> = objects.iter().filter(|o| o["definition"] == "$FOO").collect();
    assert_eq!(usages.len(), 2);
    for (given, n, tag) in [(json!({"tag":"B"}), 2., "B"), (json!({"n":3.0}), 3., "A")] {
        let u = usages.iter().find(|o| o["params"] == given).unwrap();
        assert_eq!(u["effective_params"], json!({"tag":tag,"n":n,"on":false,"pts":[1.0,"x"]}));
    }
}

#[test]
fn definition_package_follows_the_resolved_definition_at_each_level() {
    let files = MemoryProvider::new()
        .with(
            "p.rnl",
            r#"@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="pack",version="1.0") }
@RNL { $FOO = @DEFINE(roles=["dev"]) {} }
"#,
        )
        .with(
            "t.sp",
            r#"* main
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="pack",version="1.0",path="p.rnl") }
R1 a b 1k
* @RNL { %a = #R1 @AS $FOO }
.subckt shadow a b
R2 a b 1k
* @RNL { $FOO = @DEFINE(roles=["dev"]) {}; %b = #R2 @AS $FOO }
.ends shadow
.subckt second a b
* @RNL { @USE-PACKAGE(name="pack",version="2.0") { $FOO = @DEFINE(roles=["dev"]) {} } }
R3 a b 1k
* @RNL { %c = #R3 @AS $FOO }
.ends second
.end
"#,
        );
    let s =
        rnl_view::snapshot("t.sp", &files, &BuildOptions::default(), Parts { drawing: false, host: true, model: true })
            .unwrap();
    let snapshot = serde_json::to_value(s).unwrap();
    let levels = snapshot["levels"].as_array().unwrap();
    assert_eq!(levels.len(), 3);
    for (level, id, version) in [(0, "%a", Some("1.0")), (1, "%b", None), (2, "%c", Some("2.0"))] {
        let u = object(levels[level]["model"]["objects"].as_array().unwrap(), id);
        assert_eq!(u["definition"], "$FOO");
        assert_eq!(u.get("definition_package").cloned(), version.map(|v| json!({"name":"pack","version":v})));
    }
}

#[test]
fn usage_state_follows_the_effective_priority_of_the_whole_chain() {
    let source = r#"* priority
R1 a b 1k
* @RNL { $FOO = @DEFINE(roles=["dev"]) {}; $WRAP = @DEFINE(roles=["dev"]) { %child = ?dev @AS $FOO };
*   %d = #R1 @AS $FOO; %d @PRIORITY("disabled");
*   %a = #R1 @AS(priority="disabled") $FOO; %a @PRIORITY("normal");
*   %outer = #R1 @AS $WRAP; %outer @PRIORITY("disabled")
* }
* @RNL(priority="disabled") { %off = #R1 @AS $FOO; %on = #R1 @AS(priority="normal") $FOO }
.end
"#;
    for (extra, child) in [("", "disabled"), ("%outer::child @PRIORITY(\"normal\")", "in-effect")] {
        let m = model(&source.replace(".end", &format!("* @RNL {{ {extra} }}\n.end")));
        let objects = m["objects"].as_array().unwrap();
        for (id, expected) in [
            ("%d", "disabled"),
            ("%a", "in-effect"),
            ("%outer", "disabled"),
            ("%off", "disabled"),
            ("%on", "in-effect"),
        ] {
            assert_eq!(object(objects, id)["state"], expected, "{id}");
        }
        let nested = objects.iter().find(|o| o["id"].as_str().unwrap().starts_with('@')).unwrap();
        assert_eq!(nested["definition"], "$FOO");
        assert_eq!(nested["state"], child);
    }
}

#[test]
fn a_usage_attached_to_a_text_names_it_as_the_texts_give_its_id() {
    let model = model(ON_TEXTS);
    let objects = model["objects"].as_array().unwrap();
    let texts = model["texts"].as_array().unwrap();
    let text = |id: &str| texts.iter().find(|t| t["id"] == id).unwrap_or_else(|| panic!("no {id} in {texts:?}"));
    for (usage, id) in [("%tag", "#R1::name"), ("%tag2", "%t3")] {
        let u = object(objects, usage);
        assert_eq!(u["attach"], json!({ "label": id }), "{u}");
        text(id);
    }
    assert_eq!(object(objects, "%tag")["params"], json!({ "binding": "reference" }));
}
