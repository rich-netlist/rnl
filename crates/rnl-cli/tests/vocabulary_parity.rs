//! Published vocabulary of 0.4 versus the signatures actually used by the interpreter.
//! Handler-owned defaults and cross-parameter rules are checked through execution below.
//! This is vocabulary parity, not exhaustive semantic conformance.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use rnl_runtime::diag::Severity;
use rnl_runtime::interp::unit::READ_VERSIONS;
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::words::{words, Literal, ParamSpec, ParamType, ParamsSpec, Positions, Takes};
use rnl_runtime::{Interpretation, Options};
use rnl_solve::interpret_file;
use serde_json::{json, Value};

fn published() -> Value {
    serde_json::from_str(include_str!("../../../spec/rnl-words-0.4.json")).unwrap()
}

// Every field is accounted for. These are the only prose-only exemptions: descriptions,
// human-readable form/sentence templates (with ellipses), and explanations of keys/array items.
// They cannot be compared as machine signatures; their rules have separate behavior regressions.
// A new structured field must acquire a comparison or executable check, not disappear here.
fn keys(value: &Value, allowed: &[&str]) {
    for key in value.as_object().unwrap().keys() {
        assert!(allowed.contains(&key.as_str()), "unreviewed vocabulary field {key}: {value}");
    }
}

fn names(items: &Value) -> BTreeSet<String> {
    items.as_array().unwrap().iter().map(|v| v["name"].as_str().unwrap().to_string()).collect()
}

fn strings(items: &[String]) -> BTreeSet<String> {
    items.iter().cloned().collect()
}

fn ty(ty: &ParamType) -> (String, Value) {
    let name = match ty {
        ParamType::Number => "number",
        ParamType::String => "string",
        ParamType::Bool => "bool",
        ParamType::Array => "array",
        ParamType::Term => "terminal",
        ParamType::Color => "color",
        ParamType::Any => "any",
        ParamType::Enum(values) => {
            return (
                "enum".into(),
                Value::Array(
                    values
                        .iter()
                        .map(|v| match v {
                            Literal::Str(s) => json!(s),
                            Literal::Num(n) => json!(n),
                        })
                        .collect(),
                ),
            );
        }
    };
    (name.into(), Value::Null)
}

fn number_normalized(value: &Value) -> Value {
    // The runtime stores enum numbers as f64; JSON distinguishes 0 from 0.0 syntactically.
    match value {
        Value::Number(n) => json!(n.as_f64().unwrap()),
        Value::Array(a) => Value::Array(a.iter().map(number_normalized).collect()),
        _ => value.clone(),
    }
}

fn parameter(actual: &ParamSpec, expected: &Value) {
    keys(expected, &["name", "type", "values", "required", "default", "items", "since", "whole"]);
    if let Some(whole) = expected.get("whole") {
        // The handlers enforce whole terminal counts and group spacings; pin_selections,
        // assertions and group_spacing04 execute their boundary cases.
        assert!(matches!(actual.name.as_str(), "terminals" | "spacing_x" | "spacing_y"));
        assert_eq!(whole, &json!(true));
        assert!(matches!(actual.ty, ParamType::Number));
    }
    assert_eq!(actual.name, expected["name"].as_str().unwrap());
    let (kind, values) = ty(&actual.ty);
    assert_eq!(kind, expected["type"].as_str().unwrap(), "{} type", actual.name);
    assert_eq!(values, number_normalized(&expected["values"]), "{} enum", actual.name);
    assert_eq!(actual.required, expected["required"].as_bool().unwrap_or(false), "{} required", actual.name);
    // A parameter's version is its own `since`, the embedded 0.2 vocabulary's when it has none. The
    // supported 0.3 additions are the header supplement below, not a silently ignored `since` field.
    let since = actual.since.as_deref().unwrap_or(&words().language_version);
    assert_eq!(expected["since"], since, "{} version", actual.name);
}

/// `at_least_one` as groups: one group may be written as a list of names (0.3), several as a list of
/// lists (0.4).
fn at_least_one(value: Option<&Value>) -> Value {
    match value.and_then(Value::as_array) {
        Some(a) if a.iter().all(Value::is_array) => json!(a),
        Some(a) => json!([a]),
        None => json!([]),
    }
}

#[test]
fn runtime_signatures_match_every_published_word_and_structured_field() {
    compare(&published(), "0.4");
}

/// The published list `p` of the language version `version` against the runtime's signatures as a
/// file of that version has them.
fn compare(p: &Value, version: &str) {
    keys(
        p,
        &[
            "$schema",
            "language",
            "version",
            "description",
            "record",
            "kinds",
            "pseudo_kinds",
            "takes",
            "subobjects",
            "attributes",
            "truth_values",
            "style_properties",
            "style_groups",
            "reserved",
            "removed",
            "keywords",
        ],
    );
    let schema = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../spec").join(p["$schema"].as_str().unwrap());
    assert!(schema.is_file(), "{}", schema.display());
    assert_eq!(p["language"], "RNL");
    assert_eq!(p["version"], version);
    assert!(READ_VERSIONS.contains(&version));
    let w = words();
    let removed: Vec<_> = w
        .removed
        .iter()
        .filter(|r| w.removed_in(&r.word, version).any(|active| active.until == r.until && active.what == r.what))
        .map(|r| json!({"word":r.word, "what":r.what, "until":r.until, "see":r.see}))
        .collect();
    assert_eq!(json!(removed), p.get("removed").cloned().unwrap_or(json!([])), "removed");
    for item in p["removed"].as_array().into_iter().flatten() {
        keys(item, &["word", "what", "until", "see"]);
    }
    let kinds = w.kinds_in(version);
    for (category, actual) in [("kinds", &kinds), ("subobjects", &w.subobjects), ("attributes", &w.attributes)] {
        assert_eq!(strings(actual), names(&p[category]), "{category}");
        for item in p[category].as_array().unwrap() {
            keys(item, &["name", "since"]);
            let since = if category == "kinds" {
                w.kind_versions
                    .iter()
                    .find(|(name, _, _)| item["name"] == name.as_str())
                    .and_then(|(_, since, _)| since.as_deref())
                    .unwrap_or(&w.language_version)
            } else {
                &w.language_version
            };
            assert_eq!(item["since"], since, "{category}: {item}");
        }
    }
    let record = &p["record"];
    keys(record, &["marker", "section", "fields"]);
    let record_fields = record["fields"].as_array().unwrap();
    // Exercise the marker as syntax, not a duplicated expected string.
    assert!(rnl_runtime::syntax::parse_record(&format!("{} {{}}", record["marker"].as_str().unwrap())).error.is_none());
    assert_eq!(record["section"], "2.8");
    let headers: BTreeMap<_, _> = w.header_fields.iter().map(|f| (f.name.as_str(), f)).collect();
    assert_eq!(headers.len(), record_fields.len());
    for field in record_fields {
        keys(field, &["name", "type", "values", "default", "affects_interpretation", "since"]);
        let name = field["name"].as_str().unwrap();
        let actual = headers.get(name).unwrap_or_else(|| panic!("missing header field {name}"));
        assert_eq!(field["type"], if actual.values.is_some() { "enum" } else { "string" });
        assert_eq!(field["values"], json!(actual.values));
        assert_eq!(field["affects_interpretation"], actual.affects);
        let since = match name {
            "numbering" => "0.3",
            "language" | "circuit" | "text" | "anchor" | "id" | "by" | "time" | "status" | "reply" | "layer" => "0.4",
            _ => &w.language_version,
        };
        assert_eq!(field["since"], since);
    }
    assert_eq!(
        w.style_props.iter().filter(|s| s.in_version(version)).count(),
        p["style_properties"].as_array().unwrap().len()
    );
    for prop in p["style_properties"].as_array().unwrap() {
        let actual = w.style_prop(prop["name"].as_str().unwrap()).unwrap();
        let mut param = ParamSpec::new(actual.name.clone(), actual.ty.clone());
        param.since = actual.since.clone();
        assert!(actual.in_version(version));
        parameter(&param, prop);
    }
    let groups: BTreeMap<_, _> = w
        .groups
        .iter()
        .map(|(k, v)| {
            (
                k.strip_suffix("_style").unwrap(),
                v.iter().filter(|name| w.style_prop(name).unwrap().in_version(version)).collect::<Vec<_>>(),
            )
        })
        .collect();
    assert_eq!(json!(groups), p["style_groups"]);
    let published_names: BTreeSet<&str> =
        p["keywords"].as_array().unwrap().iter().map(|k| k["keyword"].as_str().unwrap()).collect();
    let runtime_names: BTreeSet<&str> = w.keywords_in(version).map(|k| k.name.as_str()).collect();
    assert_eq!(runtime_names, published_names, "keywords of {version}");
    let mut pseudo = BTreeSet::new();
    let mut takes = BTreeSet::new();
    let mut all_words = BTreeSet::new();
    for k in p["keywords"].as_array().unwrap() {
        keys(
            k,
            &[
                "keyword",
                "since",
                "group",
                "summary",
                "section",
                "where",
                "slots",
                "role_slots",
                "params",
                "definition_params",
                "style",
                "positional",
                "at_least_one",
                "open_params",
                "together",
                "exclusive",
                "shape_params",
                "output",
                "output_kind",
                "rewrites",
                "selects",
                "key_subobject",
                "override",
                "key",
                "form",
                "sentence",
            ],
        );
        let name = k["keyword"].as_str().unwrap();
        let a = w.keyword_in(name, version).unwrap_or_else(|| panic!("missing keyword {name}"));
        assert_eq!(k["since"], a.since.as_deref().unwrap_or(&w.language_version), "{name} since");
        assert_eq!(k["section"], a.section, "{name} section");
        assert_eq!(k["where"], json!(a.where_), "{name} contexts");
        assert_eq!(
            k.get("positional").cloned().unwrap_or(json!([])),
            json!(a.positional_in(version)),
            "{name} positional"
        );
        assert_eq!(at_least_one(k.get("at_least_one")), json!(a.at_least_one_in(version)), "{name} at_least_one");
        assert_eq!(k["open_params"].as_bool().unwrap_or(false), a.open_params, "{name} open params");
        assert_eq!(k["override"], json!(a.override_), "{name} override");
        assert_eq!(k["definition_params"].as_bool().unwrap_or(false), a.definition_params, "{name} definition params");
        let params = if matches!(a.params, ParamsSpec::Definition) { w.usage_params() } else { a.params_in(version) };
        assert_eq!(params.len(), k["params"].as_array().unwrap().len(), "{name} params");
        for e in k["params"].as_array().unwrap() {
            parameter(params.iter().find(|v| e["name"] == v.name).unwrap(), e);
            all_words.insert(e["name"].as_str().unwrap().to_string());
            for v in e["values"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                all_words.insert(v.into());
            }
        }
        let style = if matches!(a.params, ParamsSpec::Style) {
            Some("all")
        } else {
            a.style.as_deref().map(|s| s.strip_suffix("_style").unwrap())
        };
        assert_eq!(k["style"], json!(style), "{name} style");
        let mut slots = Vec::new();
        if matches!(a.positions, Positions::Definition) {
            slots.push(json!({"name":"definition", "takes":"definition", "kinds":["general"], "mode":"absorb", "at":a.definition_at}));
        } else {
            assert!(a.definition_at.is_none());
            for s in a.position_list() {
                let (take, kinds) = match s.takes_in(version) {
                    Takes::One => ("one", s.kinds_in(version)),
                    Takes::Set => ("set", s.kinds_in(version)),
                    Takes::Any => ("any", s.kinds_in(version)),
                    Takes::Shape => ("shape", s.kinds_in(version)),
                    Takes::Body => ("body", s.kinds_in(version)),
                    Takes::Def(kind) => {
                        ("definition", vec![if kind == "definition" { "general".into() } else { kind.clone() }])
                    }
                };
                let mut slot =
                    json!({"name":s.name, "takes":take, "mode":if take == "body" {"enclose"} else {"absorb"}});
                if !kinds.is_empty() {
                    slot["kinds"] = json!(kinds);
                }
                if s.optional {
                    slot["optional"] = json!(true);
                }
                slots.push(slot);
            }
        }
        assert_eq!(k["role_slots"].as_bool().unwrap_or(false), matches!(a.positions, Positions::Definition));
        assert_eq!(json!(slots), k["slots"], "{name} slots");
        for slot in &slots {
            keys(slot, &["name", "takes", "kinds", "mode", "optional", "at"]);
            takes.insert(slot["takes"].as_str().unwrap().to_string());
            all_words.insert(slot["name"].as_str().unwrap().to_string());
            if slot["takes"] != "definition" {
                for kind in slot["kinds"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    // Definition kinds can also share an ordinary slot with an object
                    // (ANNOTATION source). They are not pseudo object kinds.
                    if !kinds.iter().any(|k| k == kind) && !matches!(kind, "style" | "symbol" | "general") {
                        pseudo.insert(kind.to_string());
                    }
                }
            }
        }
        let output = match k["output"].as_str().unwrap() {
            "none" => "none".to_string(),
            "same" => "pass".into(),
            "target" => "pass-target".into(),
            "definition" => format!(
                "def:{}",
                if k["output_kind"] == "general" { "definition" } else { k["output_kind"].as_str().unwrap() }
            ),
            "new" if k.get("selects").is_some() => {
                assert_eq!(k["output_kind"], "set");
                format!("new:select:{}", k["selects"].as_str().unwrap())
            }
            "new" => format!("new:{}", k["output_kind"].as_str().unwrap()),
            other => panic!("unhandled output {other}"),
        };
        assert_eq!(a.output, output, "{name} output");
    }
    assert_eq!(pseudo, names(&p["pseudo_kinds"]));
    assert_eq!(takes, names(&p["takes"]));
    for list in ["pseudo_kinds", "takes"] {
        for item in p[list].as_array().unwrap() {
            keys(item, &["name", "meaning"]);
        }
    }
    for category in ["kinds", "subobjects", "attributes", "style_properties"] {
        all_words.extend(names(&p[category]));
        for item in p[category].as_array().unwrap() {
            for v in item["values"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                all_words.insert(v.into());
            }
        }
    }
    for truth in p["truth_values"].as_array().unwrap() {
        let name = truth.as_str().unwrap();
        let ast = rnl_runtime::syntax::parse_record(&format!("@RNL {{ @TEXT(text={name}) }}"));
        let body = ast.body.unwrap();
        let value = &body.members[0].segments[0].call.as_ref().unwrap().params.as_ref().unwrap().named[0].value;
        assert!(matches!(value, rnl_runtime::syntax::Value::Bool(_)), "{truth} must parse as a boolean");
        all_words.insert(name.into());
    }
    all_words.extend(p["reserved"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()));
    assert_eq!(all_words, w.all_words_in(version), "all standard/reserved words");
}

fn interpret(body: &str, head: &str) -> Interpretation {
    let text = format!("* vocabulary parity\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\nR1 a b 1k\n* @RNL{head} {{ {body} }}\n.end\n");
    read(&text)
}

fn read(text: &str) -> Interpretation {
    let files = MemoryProvider::new().with("v.sp", text);
    interpret_file(Path::new("v.sp"), None, &files, &Options { std: false, problems: true, ..Options::default() })
        .unwrap()
}

fn no_errors(r: &Interpretation) {
    let errors: Vec<_> =
        r.diagnostics().into_iter().filter(|d| d.severity == Severity::Error).map(|d| r.sink.render(d)).collect();
    assert!(errors.is_empty(), "{errors:?}");
}

fn view(r: &Interpretation) -> String {
    no_errors(r);
    // Explicit default style properties and omitted properties differ in source/model metadata,
    // so compare their rendered result, plus nonvisual wire/route/priority semantics.
    format!(
        "{:?}|{:?}|{:?}|{:?}",
        r.model.levels.iter().map(|l| rnl_render::primitives(l, &Default::default())).collect::<Vec<_>>(),
        r.model.levels.iter().flat_map(|l| l.wires.iter().map(|w| &w.mode)).collect::<Vec<_>>(),
        r.problems.iter().flat_map(|p| p.routes.iter().map(|r| &r.mode)).collect::<Vec<_>>(),
        r.model.levels.iter().flat_map(|l| l.constraints.iter().map(|c| (&c.kind, &c.priority))).collect::<Vec<_>>()
    )
}

fn graphic(keyword: &str, params: &str) -> String {
    let points = match keyword {
        "LINE" => "{(0,0) (4,3)}",
        "ARC" => "{(0,0) (2,3) (4,0)}",
        "BEZIER" => "{(0,0) (1,3) (3,3) (4,0)}",
        "RECTANGLE" | "ELLIPSE" | "CIRCLE" => "{(0,0) (4,3)}",
        _ => panic!("add a default/shape probe for {keyword}"),
    };
    format!("{points} @{keyword}({params})")
}

fn default_body(keyword: &str, param: &str) -> String {
    match keyword {
        "LINE" | "RECTANGLE" | "CIRCLE" | "ELLIPSE" | "ARC" | "BEZIER" => graphic(keyword, param),
        "TEXT" => format!("(2,3) @TEXT(text=\"wide text\"{comma}{param})", comma=if param.is_empty() {""} else {","}),
        "WIRE" => format!("&a @WIRE({param}) {{(0,0) (5,3)}}"),
        "ROUTE-NET" => format!("$S = @DEFINE-SYMBOL {{ (0,0) @PIN(terminal=1); (2,2) @PIN(terminal=2) }}; #R1 @SET-SYMBOL $S => @PLACE(0,0); &a @ROUTE-NET({param})"),
        "ROUTE-OBJECT" => format!("$S = @DEFINE-SYMBOL {{ (0,0) @PIN(terminal=1); (2,2) @PIN(terminal=2) }}; #R1 @SET-SYMBOL $S => @PLACE(0,0); #R1 @ROUTE-OBJECT({param})"),
        "ANNOTATION" => format!("$A = @DEFINE-SYMBOL {{ @LINE {{(0,0) (2,1)}}; (1,0) @TEXT(\"a\") }}; (2,3) @ANNOTATION({param}) $A"),
        "TABLE" => format!("%p = (_, _); %q = (_, _); %r = (_, _); @TABLE({param}) layout: {{{{%p %q}} {{%r}}}}"),
        _ => panic!("unhandled default on {keyword}"),
    }
}

fn selection(keyword: &str, parameter: &str) -> Interpretation {
    // Give the created usage its symbol directly, and its own point a place, as a solver would, so
    // that it is drawn (9.4).
    // Ancestor selection uses a recursive inner selection: a direct #R1 reference
    // resolves only in its own level and would mask the recursive=false behavior.
    let definitions = "$S = @DEFINE-SYMBOL { (0,0) @PIN(terminal=1); (2,2) @PIN(terminal=2) }; $BOX = @DEFINE-SYMBOL { (0,0) @RECTANGLE(width=2,height=2) }; $U = @DEFINE(roles=[\"r\"]) {}";
    let setup = "#R1 @SET-SYMBOL $S => @PLACE(0,0); %u = #R1 @AS $U => @SET-SYMBOL $BOX => @PLACE(0,0); #R1 @TEXT(\"label\",key=\"label\"); (2,2) @CIRCLE(radius=1); &a @WIRE {#R1:1 (5,0)}";
    let (scope, definition, action) = match keyword {
        "SELECT-INSTANCE" | "SELECT-TERMINAL" | "SELECT-PIN" | "SELECT-NET" | "SELECT-WIRE" => {
            ("#", "", "@TEXT(\"selected\",key=\"selected\")")
        }
        "SELECT-LABEL" | "SELECT-ANNOTATION" => ("#", "", "@LAYER(\"top\")"),
        "SELECT-USAGE" => ("#", "$U", "@LAYER(\"top\")"),
        "SELECT-ANCESTOR-USAGE" => ("{# @SELECT-INSTANCE}", "$U", "@LAYER(\"top\")"),
        _ => panic!("unhandled recursive default {keyword}"),
    };
    read(&format!("* recursive\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\") }}\n* @RNL {{ {definitions} }}\n.subckt cell a b\nR1 a b 1k\n* @RNL {{ {setup} }}\n.ends cell\nR1 a b 1k\nX1 a b cell\n* @RNL {{ {setup}; {scope} @{keyword}({parameter}) {definition} => {action} }}\n.end\n"))
}

#[test]
fn every_published_default_matches_omission_in_the_running_toolkit() {
    let p = published();
    for keyword in p["keywords"].as_array().unwrap() {
        let name = keyword["keyword"].as_str().unwrap();
        for param in keyword["params"].as_array().unwrap() {
            let Some(default) = param.get("default") else { continue };
            let key = param["name"].as_str().unwrap();
            let explicit = format!("{key}={default}");
            if key == "recursive" {
                let omitted = view(&selection(name, ""));
                assert_eq!(omitted, view(&selection(name, &explicit)), "{name}.{key} default");
                let opposite = format!("{key}={}", !default.as_bool().unwrap());
                assert_ne!(
                    omitted,
                    view(&selection(name, &opposite)),
                    "{name}: probe must observe recursive inheritance"
                );
            } else {
                assert_eq!(
                    view(&interpret(&default_body(name, ""), "")),
                    view(&interpret(&default_body(name, &explicit), "")),
                    "{name}.{key} default"
                );
            }
        }
    }
    for prop in p["style_properties"].as_array().unwrap() {
        if let Some(default) = prop.get("default") {
            let name = prop["name"].as_str().unwrap();
            let explicit = format!("{name}={default}");
            // a property of lines on a LINE, one of texts alone on a TEXT
            let on_line = words().groups["line_style"].iter().any(|n| n == name);
            let probe = |params: &str| if on_line { graphic("LINE", params) } else { default_body("TEXT", params) };
            assert_eq!(
                view(&interpret(&probe(""), "")),
                view(&interpret(&probe(&explicit), "")),
                "style default {prop}"
            );
        }
    }
    for field in p["record"]["fields"].as_array().unwrap() {
        if let Some(default) = field.get("default") {
            let name = field["name"].as_str().unwrap();
            // a field that only comment records have is written in one (2.8, 2.10)
            let comment = if name == "status" { "type=\"comment\"" } else { "" };
            let head = format!("({comment}{}{name}={default})", if comment.is_empty() { "" } else { ", " });
            let plain = if comment.is_empty() { String::new() } else { format!("({comment})") };
            if comment.is_empty() {
                let body = "#R1 @PLACE(2,3); %p = (4,5); %p #R1 @ALIGN(\"x\")";
                assert_eq!(view(&interpret(body, &plain)), view(&interpret(body, &head)), "record default {field}");
            } else {
                // a comment's body holds only marks; the comment list is what the field changes
                let body = "@LINE {(0, 0) (2, 3)}";
                let (a, b) = (interpret(body, &plain), interpret(body, &head));
                assert_eq!(view(&a), view(&b), "record default {field}");
                let comments = |r: &Interpretation| format!("{:?}", r.model.levels[0].comments);
                assert_eq!(comments(&a), comments(&b), "record default {field}");
            }
        }
    }
}

#[test]
fn published_shape_rules_and_keyed_outputs_are_executed_by_the_handlers() {
    for keyword in published()["keywords"].as_array().unwrap() {
        let name = keyword["keyword"].as_str().unwrap();
        if let Some(shape) = keyword.get("shape_params") {
            let params: Vec<_> =
                shape.as_array().unwrap().iter().map(|p| format!("{}=2", p.as_str().unwrap())).collect();
            no_errors(&interpret(&format!("(0,0) @{name}({})", params.join(",")), ""));
            no_errors(&interpret(&graphic(name, ""), ""));
            assert!(
                interpret(&format!("(0,0) @{name}"), "").diagnostics().iter().any(|d| d.severity == Severity::Error),
                "{name}: centre needs dimensions"
            );
        }
        for group in keyword["together"].as_array().into_iter().flatten() {
            for parameter in group.as_array().unwrap() {
                let r = interpret(&format!("(0,0) @{name}({}=2)", parameter.as_str().unwrap()), "");
                assert!(r.diagnostics().iter().any(|d| d.severity == Severity::Error), "{name}: {group}");
            }
        }
        for pair in keyword["exclusive"].as_array().into_iter().flatten() {
            let params: Vec<_> =
                pair.as_array().unwrap().iter().map(|v| format!("{}=2", v.as_str().unwrap())).collect();
            no_errors(&interpret(&format!("(0,0) (4,0) @{name}(\"left-to-right\",{})", params[0]), ""));
            let r = interpret(&format!("(0,0) (4,0) @{name}(\"left-to-right\",{})", params.join(",")), "");
            assert!(r.diagnostics().iter().any(|d| d.severity == Severity::Error), "{name}: {pair}");
        }
        if let Some(kind) = keyword.get("rewrites") {
            assert_eq!(kind, "wire", "add a rewrite probe for {name}");
            let r =
                interpret(&format!("%w = &a @WIRE {{(0,0) (4,0)}}; %w @{name}(mode=\"straight\") {{(0,0) (4,3)}}"), "");
            no_errors(&r);
            assert_eq!(r.model.levels[0].wires.len(), 1);
            assert_eq!(r.model.levels[0].wires[0].points, [(0.0, 0.0), (4.0, 3.0)]);
        }
        if let Some(keyed) = keyword.get("key_subobject") {
            assert_eq!(keyed, true, "add a key-subobject probe for {name}");
            let r = interpret(&format!("#R1 @PLACE(0,0); #R1 @{name}(\"old\",key=\"note\"); #R1 @{name}(\"new\",key=\"note\"); #R1::note @PLACE(2,3)"), "");
            no_errors(&r);
            // The default resistor symbol also supplies a name label. Count the key under
            // test rather than treating unrelated symbol labels as duplicate keyed output.
            let notes: Vec<_> =
                r.model.levels[0].texts.iter().filter(|text| text.key.as_deref() == Some("note")).collect();
            assert_eq!(notes.len(), 1);
            assert_eq!(notes[0].object_id, "#R1::note");
            assert_eq!(notes[0].markup, "new");
            assert_eq!(notes[0].anchor, (2.0, 3.0));
            assert!(!r.model.levels[0].texts.iter().any(|text| text.markup == "old"));
        }
    }
}

#[test]
fn corrected_signature_metadata_preserves_existing_dispatch() {
    let interpret = |body: &str| interpret(body, "");
    // SELECT-USAGE accepts a set of member objects, not only a level/usage. Kinds are
    // descriptive metadata; select_usages already implements this scope.
    let r =
        interpret("$D = @DEFINE(roles=[\"r\"]) {}; %u = #R1 @AS $D; {#R1} @SELECT-USAGE $D => @PRIORITY(\"disabled\")");
    no_errors(&r);
    // DEFINE-STYLE checks that its enclosed statements produce styles.
    let good = interpret("$base = @DEFINE-STYLE(linecolor=\"#ff0000\") {}; $s = @DEFINE-STYLE {$base}");
    no_errors(&good);
    let bad = interpret("$s = @DEFINE-STYLE {(0,0)}");
    assert!(bad.diagnostics().iter().any(|d| d.severity == Severity::Error), "non-style body accepted");
}
