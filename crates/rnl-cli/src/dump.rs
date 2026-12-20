//! The effective model and the diagnostics as JSON.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::Instant;

use serde_json::{json, Value};

use rnl_runtime::diag::Sink;
use rnl_runtime::per_file;
use rnl_runtime::source::{dirname, join, normalize, Provider};
use rnl_runtime::Options;

use rnl_runtime::interp::obj::Lit;
use rnl_runtime::markup::{Line, Run};
use rnl_runtime::model::*;
use rnl_runtime::Interpretation;

fn lit(v: &Lit) -> Value {
    match v {
        Lit::Num(n) => json!(n),
        Lit::Str(s) => json!(s.as_str()),
        Lit::Bool(b) => json!(b),
        Lit::Arr(items) => Value::Array(items.iter().map(lit).collect()),
    }
}

fn style(s: &Style) -> Value {
    Value::Object(s.iter().map(|(k, v)| (k.clone(), lit(v))).collect())
}

fn runs(rs: &[Run]) -> Value {
    Value::Array(
        rs.iter()
            .map(|r| match r {
                Run::Text { text, style } => {
                    let mut value = json!({"text": text, "level": style.level, "bold": style.bold, "italic": style.italic, "overline": style.overline});
                    if style.upright { value["upright"] = json!(true); }
                    value
                },
                Run::Frac { num, den, .. } => json!({"frac": [runs(num), runs(den)]}),
                Run::Sqrt { radicand, .. } => json!({"sqrt": runs(radicand)}),
            })
            .collect(),
    )
}

fn lines(ls: &[Line]) -> Value {
    Value::Array(ls.iter().map(|l| runs(l)).collect())
}

fn pt(p: &(f64, f64)) -> Value {
    json!([p.0, p.1])
}

pub fn level(lv: &LevelView) -> Value {
    let mut out = json!({
        "title": lv.title,
        "kind": lv.kind,
        "file": lv.file,
        "symbols": lv.symbols.iter().map(|s| json!({
            "name": s.name,
            "box": s.bbox,
            "box_written": s.box_written,

            "default": s.default,
            "pins": s.pins.iter().map(|p| {
                let mut pin = json!({"pos": pt(&p.pos), "terminals": p.terminals, "label": p.label, "dir": p.dir});
                if p.label_name_formats {
                    pin["label_name_formats"] = json!(true);
                }
                pin
            }).collect::<Vec<_>>(),
            "prims": s.prims.iter().map(|p| json!({"shape": p.shape.as_str(), "points": p.points.iter().map(pt).collect::<Vec<_>>(), "style": style(&p.style)})).collect::<Vec<_>>(),
            "nested": s.nested.iter().map(|n| json!({"symbol": n.symbol, "at": pt(&n.at), "orient": n.orient.as_str()})).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "items": lv.items.iter().map(|i| json!({
            "id": i.id, "kind": i.kind, "symbol": i.symbol, "at": pt(&i.at), "orient": i.orient.as_str(),
            "style": style(&i.style), "layer": i.layer.as_str(),
            "texts": i.texts.iter().map(|(k, l)| (k.clone(), lines(l))).collect::<serde_json::Map<_, _>>(),
        })).collect::<Vec<_>>(),
        "wires": lv.wires.iter().map(|w| json!({
            "id": w.id, "nets": w.nets, "points": w.points.iter().map(pt).collect::<Vec<_>>(), "mode": w.mode,
            "style": style(&w.style), "layer": w.layer.as_str(),
        })).collect::<Vec<_>>(),
        "shapes": lv.shapes.iter().map(|s| json!({
            "shape": s.shape.as_str(), "points": s.points.iter().map(pt).collect::<Vec<_>>(), "style": style(&s.style), "layer": s.layer.as_str(),
        })).collect::<Vec<_>>(),
        "texts": lv.texts.iter().map(|t| json!({
            "id": t.id, "anchor": pt(&t.anchor), "lines": lines(&t.lines), "halign": t.halign, "valign": t.valign,
            "rotate": t.rotate, "orient": t.orient.as_str(), "style": style(&t.style), "layer": t.layer.as_str(),
        })).collect::<Vec<_>>(),
        "flylines": lv.flylines.iter().map(|f| json!([pt(&f.a), pt(&f.b)])).collect::<Vec<_>>(),
        "constraints": lv.constraints.iter().map(|c| json!({"label": c.label, "kind": c.kind, "status": c.status, "priority": c.priority})).collect::<Vec<_>>(),
        "unplaced": lv.unplaced,
    });
    if !lv.annotations.is_empty() {
        out["annotations"] = json!(lv.annotations.iter().map(|a| json!({
            "id": a.object_id, "source_kind": a.source_kind, "source": a.source,
            "anchor_kind": a.anchor_kind, "anchor_object": a.anchor_object, "anchor": pt(&a.anchor),
            "rotate": a.rotate, "mirror": a.mirror, "style": style(&a.style), "layer": a.layer.as_str(), "order": a.order,
            "graphics": a.graphics.iter().map(|g| {
                let p = &g.primitive;
                json!({
                    "shape": p.shape.as_str(), "order": p.order, "points": p.points.iter().map(pt).collect::<Vec<_>>(),
                    "width": p.params.width, "height": p.params.height, "radius": p.params.radius,
                    "fill": p.params.fill, "arrow": p.params.arrow, "style": style(&p.style),
                    "text": p.text, "lines": lines(&g.lines), "text_name_formats": p.text_name_formats,
                    "modern_text": p.modern_text, "halign": p.halign, "valign": p.valign,
                    "rotate": p.rotate, "fix_rotate": p.fix_rotate, "upright": p.upright,
                    "text_refs": g.text_refs.iter().map(|r| match r {
                        AnnotationTextRef::X => "x", AnnotationTextRef::Y => "y", AnnotationTextRef::Empty => "empty",
                    }).collect::<Vec<_>>(),
                })
            }).collect::<Vec<_>>(),
        })).collect::<Vec<_>>());
    }
    out
}

pub fn interpretation(r: &Interpretation) -> Value {
    json!({
        "failed": r.model.failed,
        "levels": r.model.levels.iter().map(level).collect::<Vec<_>>(),
        "diagnostics": r.diagnostics().iter().map(|d| json!({
            "severity": d.severity.as_str(),
            "code": d.code.number(),
            "name": d.code.name(),
            "message": d.message,
            "file": d.loc.as_ref().map(|l| l.file.clone()),
            "line": d.loc.as_ref().map(|l| l.line),
            "col": d.loc.as_ref().map(|l| l.col),
            "origin": d.origin,
        })).collect::<Vec<_>>(),
    })
}

/// What the conformance corpus records (7.6): the effective model, and each diagnostic's level,
/// kind and place. Messages are left out: their wording is the implementation's; the kind is its
/// number in the toolkit's list (`rnl_runtime::diag::codes`), and its short name.
pub fn conformance(r: &Interpretation) -> Value {
    json!({
        "failed": r.model.failed.is_some(),
        "levels": r.model.levels.iter().map(level).collect::<Vec<_>>(),
        "diagnostics": r.diagnostics().iter().map(|d| json!({
            "severity": d.severity.as_str(),
            "code": d.code.number(),
            "name": d.code.name(),
            "file": d.loc.as_ref().map(|l| l.file.clone()),
            "line": d.loc.as_ref().map(|l| l.line),
            "col": d.loc.as_ref().map(|l| l.col),
        })).collect::<Vec<_>>(),
    })
}

/// The name in the document read from `entry` of the file `given`: the name itself, or a path to
/// it, relative to the current directory or absolute, as `entry` is given.
pub fn file_in(
    entry: &Path,
    dialect: Option<&str>,
    formats: &BTreeMap<String, String>,
    provider: &dyn Provider,
    options: &Options,
    given: &str,
) -> Result<String, String> {
    let doc =
        rnl_view::read_host_context(&entry.to_string_lossy(), dialect, formats, provider, options, &mut Sink::new())?;
    let names = per_file::files(&doc);
    let entry_dir = dirname(&normalize(&entry.to_string_lossy().replace('\\', "/")));
    let wanted = normalize(&given.replace('\\', "/"));
    names
        .iter()
        .find(|n| **n == wanted || normalize(&join(&entry_dir, n)) == wanted)
        .cloned()
        .ok_or_else(|| format!("{given} is not a file of the document; its files are {}", names.join(", ")))
}

/// Read each file of the document alone ([`Options::only_file`]) and compare it with the reading of
/// the whole document ([`per_file::differences`]), both with the problems of the levels: for each
/// file its levels, the time it took and its differences, what no reading of one file reports
/// ([`per_file::unreported`]), and how many differences there are in all.
pub fn each_file(
    entry: &Path,
    dialect: Option<&str>,
    formats: &BTreeMap<String, String>,
    provider: &dyn Provider,
    options: &Options,
) -> Result<Value, String> {
    let options = &Options { problems: true, ..options.clone() };
    let start = Instant::now();
    let whole = rnl_solve::interpret_file_with(entry, dialect, formats, provider, options)?;
    let whole_ms = start.elapsed().as_secs_f64() * 1000.0;
    let mut found: HashSet<String> = HashSet::new();
    let mut files = Vec::new();
    let mut count = 0;
    for file in per_file::files(&whole.doc) {
        let alone = Options { only_file: Some(file.clone()), ..options.clone() };
        let start = Instant::now();
        let part = rnl_solve::interpret_file_with(entry, dialect, formats, provider, &alone)?;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let differences = per_file::differences(&whole, &part, &file);
        count += differences.len();
        found.extend(per_file::reported(&part));
        files.push(json!({
            "file": file,
            "levels": part.model.levels.iter().map(|l| l.title.clone()).collect::<Vec<_>>(),
            "ms": (ms * 10.0).round() / 10.0,
            "differences": differences,
        }));
    }
    let unreported = per_file::unreported(&whole, &found);
    count += unreported.len();
    Ok(json!({
        "whole_ms": (whole_ms * 10.0).round() / 10.0,
        "files": files,
        "unreported": unreported,
        "differences": count,
    }))
}
