//! Optional detail for a static review. Use only the files and geometry of this reading.
use super::geometry::{absolute, extent, union, Bounds};
use super::spatial::{reference, scene};
use super::{summary, Selection};
use crate::{Comment, CommentMark, Document, Level, PinObject};
use rnl_runtime::geom::fmt_num;
use rnl_runtime::model::quoted;
use rnl_runtime::numbering::{hex, sha256};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SummaryOptions {
    /// Include offsets, absolute scene points and a reconstructed statement for each mark.
    #[serde(default)]
    pub with_marks: bool,
    /// Include file hashes and the geometry and source of the reported candidates.
    #[serde(default)]
    pub with_context: bool,
}

fn literal(value: &Value) -> String {
    match value {
        Value::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
        Value::Number(n) => fmt_num(n.as_f64().unwrap()),
        Value::Array(a) => format!("[{}]", a.iter().map(literal).collect::<Vec<_>>().join(", ")),
        _ => value.to_string(),
    }
}

fn statement(mark: &CommentMark) -> String {
    let mut args = Vec::new();
    if let Some(text) = &mark.text {
        args.push(literal(&Value::String(text.clone())));
    }
    let params: BTreeMap<_, _> = mark.params.iter().collect();
    args.extend(params.into_iter().map(|(key, value)| format!("{key}={}", literal(value))));
    let mut call = format!("@{}", mark.kind);
    if !args.is_empty() {
        call.push_str(&format!("({})", args.join(", ")));
    }
    let points =
        mark.points.iter().map(|[x, y]| format!("({}, {})", fmt_num(*x), fmt_num(*y))).collect::<Vec<_>>().join(" ");
    if mark.points.len() == 1 {
        format!("{points} {call}")
    } else {
        format!("{call} {{ {points} }}")
    }
}

fn marks(c: &Comment) -> Value {
    Value::Array(
        c.marks
            .iter()
            .map(|m| {
                let points = c.origin.map(|origin| m.points.iter().map(|&p| absolute(p, origin)).collect::<Vec<_>>());
                let mut item = json!(m);
                item["scene_points"] = json!(points);
                item["statement"] = Value::String(statement(m));
                item
            })
            .collect(),
    )
}

// Each path and decoded text is prefixed with its UTF-8 byte length as a big-endian u64.
// This keeps boundaries unambiguous and independent of the host pointer width.
fn revision(doc: &Document) -> Value {
    let mut data = Vec::new();
    let mut sources = Vec::new();
    for (i, f) in doc.files.iter().enumerate() {
        for field in [&f.path, &f.text] {
            data.extend_from_slice(&(field.len() as u64).to_be_bytes());
            data.extend_from_slice(field.as_bytes());
        }
        sources.push(json!({"file_index":i, "path":f.path,"name":f.name,"sha256":hex(&sha256(f.text.as_bytes()))}));
    }
    json!({"document_sha256":hex(&sha256(&data)), "sources":sources})
}

const MAX_LINES: usize = 16;
const MAX_BYTES: usize = 1024;

struct Context<'a> {
    doc: &'a Document,
    objects: HashMap<usize, HashMap<String, usize>>,
    pins: HashMap<usize, Vec<&'a PinObject>>,
    lines: HashMap<usize, Vec<&'a str>>,
    revision: Value,
}

impl<'a> Context<'a> {
    fn new(doc: &'a Document) -> Self {
        let mut objects = HashMap::<usize, HashMap<String, usize>>::new();
        let mut nets = HashMap::new();
        let mut pins = HashMap::<usize, Vec<&PinObject>>::new();
        for (i, o) in doc.objects.iter().enumerate() {
            let names = objects.entry(o.level).or_default();
            names.entry(reference(o)).or_insert(i);
            if o.kind == "net" {
                nets.insert((o.level, reference(o).to_ascii_lowercase()), i);
            }
            if let Some(pin) = &o.pin {
                pins.entry(pin.owner).or_default().push(pin);
                let owner = &doc.objects[pin.owner];
                let base = reference(owner);
                for name in &pin.names {
                    names.entry(format!("{base}::{}", quoted(name))).or_insert(i);
                }
            }
        }
        // Only the host can decide whether a spelling resolves in this level (including
        // case-sensitive dialects). Match its confirmed targets to the net's display name.
        let ground = rnl_host_spice::dialect().ground_aliases;
        for level in &doc.levels {
            let Some(names) = objects.get_mut(&level.host) else { continue };
            for target in level.comments.iter().filter_map(|c| c.target.as_deref()) {
                let Some(net) = target.strip_prefix('&') else { continue };
                if names.contains_key(target) {
                    continue;
                }
                let matched = nets.get(&(level.host, target.to_ascii_lowercase())).copied().or_else(|| {
                    if ground.iter().any(|g| g.eq_ignore_ascii_case(net)) {
                        names.get("&0").copied()
                    } else {
                        None
                    }
                });
                if let Some(i) = matched {
                    names.insert(target.to_string(), i);
                }
            }
        }
        Self { doc, objects, pins, lines: HashMap::new(), revision: revision(doc) }
    }

    fn source(&mut self, [index, first, last]: [u32; 3]) -> Option<Value> {
        let i = index as usize;
        let file = self.doc.files.get(i)?;
        let lines = self.lines.entry(i).or_insert_with(|| file.text.lines().collect());
        let start = first.checked_sub(1)? as usize;
        let end = (last as usize).min(start + MAX_LINES).min(lines.len());
        let mut truncated = end < last as usize;
        let mut text = String::new();
        for (n, line) in lines.get(start..end)?.iter().enumerate() {
            if n > 0 {
                if text.len() == MAX_BYTES {
                    truncated = true;
                    break;
                }
                text.push('\n');
            }
            let room = MAX_BYTES - text.len();
            if line.len() > room {
                let mut cut = room;
                while !line.is_char_boundary(cut) {
                    cut -= 1;
                }
                text.push_str(&line[..cut]);
                truncated = true;
                break;
            }
            text.push_str(line);
        }
        let mut source = json!({"file":file.path,"file_index":index,"first_line":first,"last_line":last,"text":text});
        if truncated {
            source["truncated"] = Value::Bool(true);
        }
        Some(source)
    }

    // A physical pin index is not a terminal number. The runtime supplies the location
    // of a resolved terminal even when several pins occupy that point.
    fn pin_anchor(&mut self, level: &Level, target: &str, c: &Comment) -> Option<Value> {
        use rnl_runtime::syntax::{parse_record, ObjExpr, Sep};

        if c.target.as_deref() != Some(target) || !target.starts_with('#') || !target.contains(':') {
            return None;
        }
        // Use the reference grammar so quoted instance and pin names can contain colons.
        let body = parse_record(&format!("@RNL {{ {target} }}")).body?;
        let ObjExpr::Ref(r) = &body.members.first()?.segments.first()?.args.first()?.obj else { return None };
        let part = r.path.first()?;
        let name = r.name.as_deref()?;
        let names = self.objects.get(&level.host)?;
        // Only a host-confirmed target can use a different spelling of its instance.
        let owner = names.get(&format!("#{}", quoted(name))).copied().or_else(|| {
            self.doc
                .objects
                .iter()
                .position(|o| o.level == level.host && o.kind == "instance" && o.name.eq_ignore_ascii_case(name))
        })?;
        let mut pins = self.pins.get(&owner).into_iter().flatten();
        let is_pin = match part.sep {
            Sep::Sub => pins.any(|p| p.names.contains(&part.name)),
            Sep::Term => c.origin.is_some_and(|at| {
                pins.filter(|p| p.at.is_some_and(|pos| super::geometry::distance(pos, at) <= 1e-6)).take(2).count() == 1
            }),
        };
        if part.sep == Sep::Sub && !is_pin {
            return None;
        }
        let kind = if is_pin { "pin" } else { "terminal" };
        let mut item = json!({"ref":target,"kind":kind,"bounds":null,"at":c.origin});
        if let Some(source) = self.doc.objects[owner].lines.and_then(|lines| self.source(lines)) {
            item["source"] = source;
        }
        Some(item)
    }

    fn objects(&mut self, level: &Level, bounds: &HashMap<usize, Bounds>, row: &Value, c: &Comment) -> Value {
        let mut refs = BTreeMap::new();
        for item in std::iter::once(&row["explicit_anchor"]).chain(
            ["intersects", "encloses", "nearby"].into_iter().flat_map(|key| row[key].as_array().into_iter().flatten()),
        ) {
            if let Some(name) = item["ref"].as_str() {
                refs.insert(name, &item["kind"]);
            }
        }
        let mut objects = Vec::new();
        for (name, kind) in refs {
            if let Some(pin) = self.pin_anchor(level, name, c) {
                objects.push(pin);
                continue;
            }
            let mut item = json!({"ref":name,"kind":kind,"bounds":null,"at":null});
            // The runtime has already located the exact terminal, even for reordered symbol pins.
            // A net's origin is the scene origin, not the location of the net.
            let anchor = c.origin.filter(|_| c.target.as_deref() == Some(name) && !name.starts_with('&'));
            if let Some(&i) = self.objects.get(&level.host).and_then(|m| m.get(name)) {
                let object = &self.doc.objects[i];
                let pin = object.pin.as_ref();
                let b = bounds.get(&i);
                let at =
                    pin.and_then(|p| anchor.or(p.at)).or_else(|| b.map(|[x, y, r, t]| [(x + r) / 2., (y + t) / 2.]));
                item["kind"] = json!(object.kind);
                item["bounds"] = json!(b);
                item["at"] = json!(at);
                let lines = object.lines.or_else(|| pin.and_then(|p| self.doc.objects[p.owner].lines));
                if let Some(source) = lines.and_then(|lines| self.source(lines)) {
                    item["source"] = source;
                }
            } else if let Some(at) = anchor {
                item["at"] = json!(at);
            }
            objects.push(item);
        }
        json!({"objects":objects})
    }
}

fn level_bounds(doc: &Document, level: &Level) -> HashMap<usize, Bounds> {
    let mut bounds = HashMap::<usize, Bounds>::new();
    let at = |p| scene(p, level.scale);
    for hit in &level.hits {
        if !matches!(hit.kind, "box" | "wire") {
            continue;
        }
        let Some(b) = extent(hit.points.iter().copied().map(at)) else { continue };
        for &i in &hit.objects {
            // A port symbol also names its net. Only wires define a net's extent.
            if (doc.objects[i].kind == "net") == (hit.kind == "wire") {
                bounds.entry(i).and_modify(|old| *old = union(*old, b)).or_insert(b);
            }
        }
    }
    for u in &level.usages {
        if let Some(frame) = &u.frame {
            let [x, y, r, t] = frame.bounds;
            bounds.entry(u.object).or_insert([x / level.scale, -t / level.scale, r / level.scale, -y / level.scale]);
        }
    }
    bounds
}

/// Extend the compact inspection in place. Candidate selection and ordering are identical.
pub fn summary_with(doc: &Document, selection: &[Selection<'_>], options: SummaryOptions) -> Vec<Value> {
    let mut rows = summary(doc, selection);
    if options == SummaryOptions::default() {
        return rows;
    }
    let mut context = options.with_context.then(|| Context::new(doc));
    for (row, s) in rows.iter_mut().zip(selection) {
        let bounds = options.with_context.then(|| level_bounds(doc, s.level));
        let mut paths = BTreeSet::new();
        for (item, &i) in row["comments"].as_array_mut().unwrap().iter_mut().zip(&s.indices) {
            let c = &s.level.comments[i];
            if options.with_marks {
                item["marks"] = marks(c);
            }
            if let (Some(ctx), Some(bounds)) = (&mut context, &bounds) {
                let path = c.file_index.and_then(|k| doc.files.get(k)).map_or(&c.file, |f| &f.path);
                paths.insert(path);
                item["context"] = ctx.objects(s.level, bounds, item, c);
            }
        }
        if let Some(ctx) = &context {
            row["revision"] = ctx.revision.clone();
            row["revision"]["comment_files"] = json!(paths);
        }
    }
    rows
}
