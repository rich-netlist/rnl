//! Comment records, `type="comment"` (2.10): not interpreted as RNL of the level, they are read
//! for the comment list of each level. Their bodies hold only marks, graphics at literal
//! coordinates, checked when the record is read; their anchors are found in the level as it is
//! drawn, when the model is built.

use crate::diag::{codes, Code, Severity};
use crate::geom::Pt;
use crate::host::{LevelId, LevelKind};
use crate::model::{Attach, CommentMark, CommentView, LevelView, Model};
use crate::syntax::{Coord, Member, ObjExpr, RecordAst, Sep, Value};
use crate::words::{words, ParamType};

use super::obj::{Lit, WStr};
use super::unit::{CommentHead, UnitKind};
use super::{Interp, RecId, UnitId};

/// The keywords of the marks a comment's body may hold (2.10).
const MARKS: [&str; 7] = ["TEXT", "LINE", "RECTANGLE", "CIRCLE", "ELLIPSE", "ARC", "BEZIER"];

/// How far the main object of a usage without a symbol is followed down (2.10, 13.6).
const MAIN_OBJECT_DEPTH: usize = 64;

/// A comment record read in a level, for its list in the model.
#[derive(Clone, Debug)]
pub(crate) struct PendingComment {
    rec: RecId,
    /// The level whose records it is among: where it is written, or the level an include line
    /// splices it into (6.1).
    level: LevelId,
    scope: Option<String>,
    head: CommentHead,
    marks: Vec<CommentMark>,
}

/// Why a statement of a comment's body is not a mark.
struct NotAMark {
    off: usize,
    what: String,
}

/// Where a comment's anchor is in the level as drawn.
enum Located {
    NotFound,
    Found { target: String, origin: Option<Pt> },
}

impl Interp<'_> {
    /// Read a comment record of the unit `u`: check its body, keep its marks, and keep it for the
    /// comment list of its level ([`Self::place_comments`]). A comment record of a package has no
    /// level and is not listed.
    pub(crate) fn read_comment(
        &mut self,
        u: UnitId,
        rec: RecId,
        ast: &RecordAst,
        scope: Option<&str>,
        head: &CommentHead,
    ) {
        let Some(level) = self.units[u].level.filter(|_| self.units[u].kind == UnitKind::Level) else { return };
        let tu = self.text_unit(u, Some(rec));
        let pkg = self.units[u].pkg().to_string();
        let mut marks = Vec::new();
        for m in ast.body.iter().flat_map(|b| b.members.iter()) {
            if let Some(err) = &m.error {
                let loc = self.recs[rec].loc(m.error_pos);
                self.diag_in(Severity::Error, err.code, err.message.clone(), Some(loc), &pkg);
                self.note_failed(Some(rec), m.start, m.end, false);
                continue;
            }
            match self.mark(m, tu, rec, &pkg) {
                Ok(mark) => marks.push(mark),
                Err(NotAMark { off, what }) => {
                    let loc = self.recs[rec].loc(off);
                    let message = format!(
                        "{what}: the body of a comment holds only TEXT, LINE, RECTANGLE, CIRCLE, ELLIPSE, ARC and BEZIER at literal coordinates, and refers to no object; this statement is not drawn (2.10)"
                    );
                    self.diag_in(Severity::Error, codes::COMMENT_BODY_STATEMENT, message, Some(loc), &pkg);
                    self.note_failed(Some(rec), m.start, m.end, false);
                }
            }
        }
        self.comments.push(PendingComment { rec, level, scope: scope.map(String::from), head: head.clone(), marks });
    }

    /// A statement of a comment's body as a mark: one graphic, at literal points, with literal
    /// parameters. A parameter written wrong is left out of the mark, with the error a statement of
    /// the level would give.
    fn mark(&mut self, m: &Member, tu: UnitId, rec: RecId, pkg: &str) -> Result<CommentMark, NotAMark> {
        if let Some(bind) = m.binds.first() {
            return Err(NotAMark { off: bind.off, what: "it binds a name".into() });
        }
        let [segment] = m.segments.as_slice() else {
            return Err(NotAMark { off: m.segments[1].start, what: "a pipe makes more than one graphic".into() });
        };
        let Some(call) = &segment.call else {
            return Err(NotAMark { off: segment.start, what: "it is not a graphic".into() });
        };
        let kw = self.kw(&call.kw, tu);
        let Some(&kind) = MARKS.iter().find(|k| **k == kw) else {
            return Err(NotAMark { off: call.start, what: format!("@{kw} is not a graphic") });
        };
        let mut points = Vec::new();
        for arg in &segment.args {
            literal_points(&arg.obj, &mut points)?;
        }
        if kind == "TEXT" && points.len() != 1 {
            return Err(NotAMark { off: segment.start, what: "a TEXT is written at one point".into() });
        }
        if points.is_empty() {
            return Err(NotAMark { off: call.start, what: format!("@{kind} has no point") });
        }
        let sig = words().keyword(kind).expect("a standard keyword");
        let version = self.units[tu].version.clone();
        let positional = sig.positional_in(&version);
        let specs = sig.params_in(&version);
        let style: Vec<String> = sig.style.as_deref().map(|g| words().group(g).to_vec()).unwrap_or_default();
        let mut written: Vec<(String, &Value, usize)> = Vec::new();
        if let Some(params) = &call.params {
            for (k, value) in params.positional.iter().enumerate() {
                match positional.get(k) {
                    Some(name) => written.push((name.clone(), value, params.start)),
                    None => {
                        let (code, message) = if positional.is_empty() {
                            crate::parameter_errors::positional(kind, crate::parameter_errors::Site::Body, true)
                        } else {
                            crate::parameter_errors::too_many(kind, &positional, params.positional.len())
                        };
                        self.mark_error(rec, params.start, code, message, pkg);
                        break;
                    }
                }
            }
            for named in &params.named {
                let name = self.word(&named.name, tu);
                if specs.iter().any(|p| p.name == name) || style.contains(&name) {
                    written.push((name, &named.value, named.off));
                } else {
                    let mut choices: Vec<&str> = specs.iter().map(|p| p.name.as_str()).collect();
                    choices.extend(style.iter().map(String::as_str));
                    let site = crate::parameter_errors::Site::Body;
                    let (code, message) = crate::parameter_errors::unknown(kind, named, &name, &choices, site, true);
                    self.mark_error(rec, named.off, code, message, pkg);
                }
            }
        }
        let mut text = None;
        let mut params = Vec::new();
        for (name, value, off) in written {
            if matches!(value, Value::Hole(_)) {
                return Err(NotAMark { off, what: format!("the {name} of @{kind} is a parameter of a definition") });
            }
            if params.iter().any(|(n, _): &(String, Lit)| *n == name) || (name == "text" && text.is_some()) {
                let (code, message) = crate::parameter_errors::twice(kind, &name);
                self.mark_error(rec, off, code, message, pkg);
                continue;
            }
            let ty = match specs.iter().find(|p| p.name == name) {
                Some(spec) => spec.ty.clone(),
                None => words().style_prop(&name).map_or(ParamType::Any, |s| s.ty.clone()),
            };
            let lit = match self.mark_value(kind, &name, value, &ty, tu) {
                Ok(lit) => lit,
                Err((code, message)) => {
                    self.mark_error(rec, off, code, message, pkg);
                    continue;
                }
            };
            if kind == "TEXT" && name == "text" {
                let Lit::Str(s) = &lit else { unreachable!("the text of TEXT is a string") };
                if s.as_str().contains("${") {
                    return Err(NotAMark { off, what: "a ${…} in a TEXT refers to an object".into() });
                }
                text = Some(s.as_str().to_string());
            } else {
                params.push((name, lit));
            }
        }
        if kind == "TEXT" && text.is_none() {
            let message = "@TEXT lacks the parameter text (5.3)".to_string();
            self.mark_error(rec, call.start, codes::PARAM_MISSING_REQUIRED, message, pkg);
            return Err(NotAMark { off: call.start, what: "a TEXT without text draws nothing".into() });
        }
        if matches!(kind, "RECTANGLE" | "ELLIPSE") {
            let has = |n: &str| params.iter().any(|(p, _)| p == n);
            if has("width") != has("height") {
                let message = format!("write both width and height of @{kind} (9.2.5)");
                self.mark_error(rec, call.start, codes::PARAM_GRAPHIC_WIDTH_HEIGHT, message, pkg);
                params.retain(|(p, _)| p != "width" && p != "height");
            }
        }
        Ok(CommentMark { kind, points, text, params })
    }

    fn mark_error(&mut self, rec: RecId, off: usize, code: Code, message: String, pkg: &str) {
        let loc = self.recs[rec].loc(off);
        self.diag_in(Severity::Error, code, message, Some(loc), pkg);
    }

    /// A parameter of a mark as a literal of its type, or the error a statement would give.
    fn mark_value(&self, kw: &str, name: &str, v: &Value, ty: &ParamType, tu: UnitId) -> Result<Lit, (Code, String)> {
        let lit = match v {
            Value::Num { value, .. } => Lit::Num(*value),
            Value::Str(s) => Lit::Str(WStr::new(s, None)),
            Value::Bool(b) => Lit::Bool(*b),
            Value::Word(w) => match self.word(w, tu).as_str() {
                "true" => Lit::Bool(true),
                "false" => Lit::Bool(false),
                _ => {
                    return Err((
                        codes::PARAM_BARE_WORD,
                        format!("`{w}` is written as a string: enumerations are in quotes (3.7)"),
                    ))
                }
            },
            Value::Arr(items) => {
                let mut out = Vec::new();
                for x in items {
                    out.push(self.mark_value(kw, name, x, &ParamType::Any, tu)?);
                }
                Lit::Arr(out)
            }
            Value::Hole(_) => unreachable!("a hole is not a mark's parameter"),
        };
        let ok = match (ty, &lit) {
            (ParamType::Enum(vals), Lit::Str(s)) => {
                let s = self.word(s.as_str(), tu);
                let found = vals.iter().any(|x| matches!(x, crate::words::Literal::Str(a) if *a == s));
                if !found {
                    let shown: Vec<String> = vals
                        .iter()
                        .map(|x| match x {
                            crate::words::Literal::Str(s) => format!("{s:?}"),
                            crate::words::Literal::Num(n) => crate::geom::fmt_num(*n),
                        })
                        .collect();
                    let message =
                        format!("the {name} of @{kw} cannot be {}; one of {} (16.4)", lit.show(), shown.join(", "));
                    return Err((codes::PARAM_BAD_ENUM, message));
                }
                return Ok(Lit::Str(WStr::new(&s, None)));
            }
            (ParamType::Enum(vals), Lit::Num(n)) => {
                vals.iter().any(|x| matches!(x, crate::words::Literal::Num(a) if a == n))
            }
            (ParamType::Enum(_), _) => false,
            (ParamType::Number, l) => matches!(l, Lit::Num(_)),
            (ParamType::String, l) => matches!(l, Lit::Str(_)),
            (ParamType::Bool, l) => matches!(l, Lit::Bool(_)),
            (ParamType::Array, l) => matches!(l, Lit::Arr(_)),
            (ParamType::Color, Lit::Str(s)) => {
                if !super::eval::is_color(s.as_str()) {
                    return Err((
                        codes::PARAM_BAD_COLOUR,
                        format!("a colour is written like \"#RRGGBB\" (9.3), not {:?}", s.as_str()),
                    ));
                }
                true
            }
            (ParamType::Color, _) => false,
            (ParamType::Term | ParamType::Any, _) => true,
        };
        if ok {
            Ok(lit)
        } else {
            Err((codes::PARAM_WRONG_TYPE, super::unit::parameter_type_message(kw, name, ty)))
        }
    }

    /// Put each comment read into the comment list of its level in the model, its anchor found in
    /// the level as drawn, with a hint where the anchor, or a scope, is not found or the anchor has
    /// no position (2.6, 2.10).
    pub(crate) fn place_comments(&mut self, model: &mut Model) {
        for c in std::mem::take(&mut self.comments) {
            if !self.gives(c.level) {
                continue;
            }
            let ast = self.parse(c.rec);
            let field_off = |name: &str| {
                ast.header.as_ref().and_then(|h| h.named.iter().find(|n| n.name == name)).map_or(0, |n| n.off)
            };
            let levels: Vec<LevelId> = match &c.scope {
                None => vec![c.level],
                Some(target) => {
                    let below: Vec<LevelId> = self
                        .doc
                        .descendants(c.level)
                        .into_iter()
                        .filter(|&d| self.doc.levels[d].kind == LevelKind::Subckt && self.doc.names_level(d, target))
                        .collect();
                    if below.is_empty() {
                        let loc = self.rec_loc(Some(c.rec), field_off("scope"));
                        let message = format!(
                            "scope=\"{target}\" finds no subcircuit below this level: the comment is kept, without the level it is about (2.6, 2.10)"
                        );
                        self.sink.hint(codes::COMMENT_SCOPE_NOT_FOUND, message, loc);
                        // listed where it is written, without a target
                        if let Some(view) = model.levels.iter_mut().find(|v| v.level == c.level) {
                            let comment = self.comment_view(&c, Located::NotFound);
                            view.comments.push(comment);
                        }
                        continue;
                    }
                    below
                }
            };
            for d in levels {
                let Some(k) = model.levels.iter().position(|v| v.level == d) else { continue };
                let located = match &c.head.anchor {
                    None => Located::Found { target: String::new(), origin: Some((0.0, 0.0)) },
                    Some(anchor) => self.locate(&model.levels[k], anchor),
                };
                let loc = || self.rec_loc(Some(c.rec), field_off("anchor"));
                match (&located, &c.head.anchor) {
                    (Located::NotFound, Some(anchor)) => {
                        let message = format!(
                            "the anchor {anchor} of this comment is not found in {}: the comment is kept, and its marks are not drawn (2.10)",
                            model.levels[k].title
                        );
                        self.sink.hint(codes::COMMENT_ANCHOR_NOT_FOUND, message, loc());
                    }
                    (Located::Found { origin: None, .. }, Some(anchor)) if !c.marks.is_empty() => {
                        let message = format!(
                            "the anchor {anchor} of this comment has no position yet: its marks are not drawn until it has one (2.10)"
                        );
                        self.sink.hint(codes::COMMENT_ANCHOR_UNPLACED, message, loc());
                    }
                    _ => {}
                }
                let comment = self.comment_view(&c, located);
                model.levels[k].comments.push(comment);
            }
        }
        // comments are ordered by time, then by the text (2.10)
        for view in &mut model.levels {
            view.comments.sort_by(|a, b| (&a.time, &a.text).cmp(&(&b.time, &b.text)));
        }
    }

    fn comment_view(&self, c: &PendingComment, located: Located) -> CommentView {
        let (target, origin) = match located {
            Located::NotFound => (None, None),
            Located::Found { target, origin } => ((!target.is_empty()).then_some(target), origin),
        };
        let loc = self.rec_loc(Some(c.rec), 0);
        let (file, line) = loc.map_or((String::new(), 0), |l| (l.file, l.line));
        CommentView {
            id: c.head.id.clone(),
            reply: c.head.reply.clone(),
            by: c.head.by.clone(),
            time: c.head.time.clone(),
            resolved: c.head.resolved,
            text: c.head.text.clone().unwrap_or_default().replace("\\\\", "\n"),
            anchor: c.head.anchor.clone(),
            target,
            origin,
            marks: c.marks.clone(),
            file,
            line,
        }
    }

    /// Where the anchor of a comment is in the level as drawn (2.10): one host reference, name or
    /// net of the level.
    fn locate(&self, view: &LevelView, anchor: &str) -> Located {
        let ast = crate::syntax::parse_record(&format!("@RNL {{ {anchor} }}"));
        let r = match ast.body.as_ref().map(|b| b.members.as_slice()) {
            Some([m]) if m.error.is_none() && m.binds.is_empty() => match m.segments.as_slice() {
                [s] if s.call.is_none() => match s.args.as_slice() {
                    [arg] if arg.role.is_none() => match &arg.obj {
                        ObjExpr::Ref(r) if r.sub.is_none() && r.places.is_none() && r.number.is_none() => r.clone(),
                        _ => return Located::NotFound,
                    },
                    _ => return Located::NotFound,
                },
                _ => return Located::NotFound,
            },
            _ => return Located::NotFound,
        };
        let Some(name) = r.name.as_deref() else { return Located::NotFound };
        let d = view.level;
        match (r.prefix, r.path.as_slice()) {
            ('&', []) => {
                let level = &self.doc.levels[d];
                let key = self.doc.net_key_in(d, name, &level.file);
                let net = |n: &String| self.doc.net_key_in(d, n, &level.file) == key;
                if level.ports.iter().any(net) || level.instances.iter().any(|i| i.nodes.iter().any(net)) {
                    Located::Found { target: format!("&{}", crate::model::quoted(name)), origin: Some((0.0, 0.0)) }
                } else {
                    Located::NotFound
                }
            }
            ('#', path) => {
                let key = self.doc.key_in(d, name);
                let instance = view.objects.iter().find(|o| match o.kind {
                    "instance" => o.id.strip_prefix('#').is_some_and(|n| self.doc.key_in(d, n) == key),
                    _ => o.id == anchor,
                });
                let Some(o) = instance else { return Located::NotFound };
                match path {
                    [] => Located::Found { target: o.id.clone(), origin: o.at },
                    [item] if item.sep == Sep::Term && item.sub.is_none() && o.kind == "instance" => {
                        let level = &self.doc.levels[d];
                        let Some(k) = level.instances.iter().position(|i| self.doc.key_in(d, &i.name) == key) else {
                            return Located::NotFound;
                        };
                        let names = view.terminal_names.get(k).map(Vec::as_slice).unwrap_or(&[]);
                        let number = match item.name.parse::<usize>() {
                            Ok(n) if n >= 1 && n <= names.len() => n,
                            Ok(_) => return Located::NotFound,
                            Err(_) => {
                                let same = |n: &String| {
                                    if level.case_sensitive {
                                        *n == item.name
                                    } else {
                                        n.eq_ignore_ascii_case(&item.name)
                                    }
                                };
                                match names.iter().position(|n| n.as_ref().is_some_and(same)) {
                                    Some(p) => p + 1,
                                    None => return Located::NotFound,
                                }
                            }
                        };
                        let terminal = format!("{}:{number}", o.id);
                        let pin = o.pins.iter().find(|p| p.terminals.contains(&terminal));
                        // a terminal without a pin has no position (2.10)
                        Located::Found { target: terminal, origin: pin.and_then(|p| p.at) }
                    }
                    _ => Located::NotFound,
                }
            }
            ('%', []) => match self.main_position(view, &format!("%{name}"), MAIN_OBJECT_DEPTH) {
                Some(origin) => Located::Found { target: anchor.to_string(), origin },
                None => Located::NotFound,
            },
            _ => Located::NotFound,
        }
    }

    /// Where the marks of a comment on the object `id` start, as 2.10 lists it: None when the level
    /// has no such object, Some(None) when it has no position. A usage without a symbol is placed by
    /// its main object, the one that fills its first role, and so on down; a net gives the origin.
    /// Any other object the level names, such as a graphic, gives the origin as well.
    fn main_position(&self, view: &LevelView, id: &str, depth: usize) -> Option<Option<Pt>> {
        if id.starts_with('&') {
            return Some(Some((0.0, 0.0)));
        }
        if let Some(p) = view.points.iter().find(|p| p.id == id) {
            return Some(p.at);
        }
        if let Some(o) = view.objects.iter().find(|o| o.id == id) {
            if o.kind != "usage" || o.symbol.is_some() || o.own_point || depth == 0 {
                return Some(o.at);
            }
            let mut first = o.attach.first().map(|(_, a)| a);
            while let Some(Attach::Set(members)) = first {
                first = members.first();
            }
            return Some(match first {
                Some(Attach::Object(main)) => self.main_position(view, main, depth - 1).flatten(),
                Some(Attach::At(p)) => Some(*p),
                _ => None,
            });
        }
        let named = view.shapes.iter().any(|s| s.object_id == id) || view.texts.iter().any(|t| t.object_id == id);
        named.then_some(Some((0.0, 0.0)))
    }
}

/// The points of an argument of a mark, each a literal point: a point, or a set of them.
fn literal_points(obj: &ObjExpr, out: &mut Vec<Pt>) -> Result<(), NotAMark> {
    match obj {
        ObjExpr::Point(p) => match (&p.x, &p.y) {
            (Coord::Num(x), Coord::Num(y)) => {
                out.push((*x, *y));
                Ok(())
            }
            (Coord::Free, _) | (_, Coord::Free) => {
                Err(NotAMark { off: p.start, what: "`_` is not a literal coordinate".into() })
            }
            _ => Err(NotAMark { off: p.start, what: "a coordinate is a parameter of a definition".into() }),
        },
        ObjExpr::Set(set) => {
            for m in &set.members {
                if let Some(bind) = m.binds.first() {
                    return Err(NotAMark { off: bind.off, what: "it binds a name".into() });
                }
                for s in &m.segments {
                    if let Some(call) = &s.call {
                        return Err(NotAMark {
                            off: call.start,
                            what: "a point of a mark is written as a literal".into(),
                        });
                    }
                    for arg in &s.args {
                        literal_points(&arg.obj, out)?;
                    }
                }
            }
            Ok(())
        }
        ObjExpr::Ref(r) => Err(NotAMark { off: r.start, what: format!("{} refers to an object", r.text()) }),
    }
}
