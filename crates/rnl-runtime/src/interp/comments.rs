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

/// A comment record read in a level, for its list in the model.
#[derive(Clone, Debug)]
pub(crate) struct PendingComment {
    rec: RecId,
    targets: CommentTargets,
    scope: Option<String>,
    head: CommentHead,
    marks: Vec<CommentMark>,
    incomplete: bool,
}

/// The levels a comment is about, or its own level when its scope has no match.
#[derive(Clone, Debug)]
enum CommentTargets {
    Levels(Vec<LevelId>),
    MissingScope { level: LevelId, scope: String },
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
        let Some(targets) = self.comment_targets(level, scope) else { return };
        let tu = self.text_unit(u, Some(rec));
        let pkg = self.units[u].pkg().to_string();
        let mut marks = Vec::new();
        let mut incomplete = false;
        let mut count = 0;
        for m in ast.body.iter().flat_map(|b| b.members.iter()) {
            if let Some(err) = &m.error {
                incomplete = true;
                let loc = self.recs[rec].loc(m.error_pos);
                self.diag_in(Severity::Error, err.code, err.message.clone(), Some(loc), &pkg);
                self.note_failed(Some(rec), m.start, m.end, false);
                continue;
            }
            match self.mark(m, tu, rec, &pkg, &mut incomplete) {
                Ok(mark) => {
                    count += mark.points.len();
                    if marks.len() == MAX_MARKS || count > MAX_COMMENT_POINTS {
                        incomplete = true;
                        self.mark_error(rec, m.start, codes::COMMENT_BODY_STATEMENT,
                            format!("a comment exceeds {MAX_MARKS} marks or {MAX_COMMENT_POINTS} points; the remaining marks are omitted (1.6, 2.10)"), &pkg);
                        break;
                    }
                    marks.push(mark);
                }
                Err(NotAMark { off, what }) => {
                    incomplete = true;
                    let loc = self.recs[rec].loc(off);
                    let message = format!(
                        "{what}: the body of a comment holds only TEXT, LINE, RECTANGLE, CIRCLE, ELLIPSE, ARC and BEZIER at literal coordinates, and refers to no object; this statement is not drawn (2.10)"
                    );
                    self.diag_in(Severity::Error, codes::COMMENT_BODY_STATEMENT, message, Some(loc), &pkg);
                    self.note_failed(Some(rec), m.start, m.end, false);
                }
            }
        }
        self.comments.push(PendingComment {
            rec,
            targets,
            scope: scope.map(str::to_owned),
            head: head.clone(),
            marks,
            incomplete,
        });
    }

    /// Resolve scope in the full host tree. Only check a comment's body if this reading gives
    /// one of its targets, or its writing level when there is no matching scope.
    fn comment_targets(&self, level: LevelId, scope: Option<&str>) -> Option<CommentTargets> {
        let Some(scope) = scope else {
            return self.gives(level).then(|| CommentTargets::Levels(vec![level]));
        };
        let below: Vec<LevelId> = self
            .doc
            .descendants(level)
            .into_iter()
            .filter(|&d| self.doc.levels[d].kind == LevelKind::Subckt && self.doc.names_level(d, scope))
            .collect();
        if below.is_empty() {
            self.gives(level).then(|| CommentTargets::MissingScope { level, scope: scope.to_string() })
        } else {
            below.iter().any(|&d| self.gives(d)).then_some(CommentTargets::Levels(below))
        }
    }

    /// A statement of a comment's body as a mark: one graphic, at literal points, with literal
    /// parameters. A parameter written wrong is left out of the mark, with the error a statement of
    /// the level would give.
    fn mark(
        &mut self,
        m: &Member,
        tu: UnitId,
        rec: RecId,
        pkg: &str,
        incomplete: &mut bool,
    ) -> Result<CommentMark, NotAMark> {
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
            literal_points(&arg.obj, &mut points, incomplete)?;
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
        // A mark can survive a rejected parameter. Compare the values themselves rather
        // than counting diagnostics, which can be shared by repeated readings of a record.
        if let Some(written) = &call.params {
            *incomplete |= written.positional.len() + written.named.len() != params.len() + usize::from(text.is_some());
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
        if self.comments.is_empty() {
            return;
        }
        let mut points = vec![0usize; self.doc.levels.len()];
        for c in std::mem::take(&mut self.comments) {
            let count: usize = c.marks.iter().map(|m| m.points.len()).sum();
            let ast = self.parse(c.rec);
            let field_off = |name: &str| {
                ast.header.as_ref().and_then(|h| h.named.iter().find(|n| n.name == name)).map_or(0, |n| n.off)
            };
            let levels = match &c.targets {
                CommentTargets::Levels(levels) => levels,
                CommentTargets::MissingScope { level, scope } => {
                    let loc = self.rec_loc(Some(c.rec), field_off("scope"));
                    let message = format!(
                        "scope=\"{scope}\" finds no subcircuit below this level: the comment is kept, without the level it is about (2.6, 2.10)"
                    );
                    self.sink.hint(codes::COMMENT_SCOPE_NOT_FOUND, message, loc);
                    if let Some(view) = model.levels.iter_mut().find(|v| v.level == *level) {
                        let keep = self.comment_budget(&mut points[*level], count, c.rec);
                        view.comments.push(self.comment_view(&c, Located::NotFound, keep));
                    }
                    continue;
                }
            };
            for &d in levels {
                if !self.gives(d) {
                    continue;
                }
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
                let keep = self.comment_budget(&mut points[d], count, c.rec);
                let comment = self.comment_view(&c, located, keep);
                model.levels[k].comments.push(comment);
            }
        }
        // comments are ordered by time, then by the text (2.10)
        for view in &mut model.levels {
            view.comments.sort_by(|a, b| (&a.time, &a.text).cmp(&(&b.time, &b.text)));
        }
    }

    fn comment_budget(&mut self, used: &mut usize, count: usize, rec: RecId) -> bool {
        if *used + count > MAX_LEVEL_POINTS {
            self.mark_error(rec, 0, codes::COMMENT_BODY_STATEMENT,
                format!("comment marks exceed {MAX_LEVEL_POINTS} points on this level; the comment is kept without marks (1.6, 2.10)"), "");
            return false;
        }
        *used += count;
        true
    }

    fn comment_view(&self, c: &PendingComment, located: Located, keep: bool) -> CommentView {
        let (target, origin) = match located {
            Located::NotFound => (None, None),
            Located::Found { target, origin } => ((!target.is_empty()).then_some(target), origin),
        };
        let loc = self.rec_loc(Some(c.rec), 0);
        let (file, line) = loc.map_or((String::new(), 0), |l| (l.file, l.line));
        CommentView {
            layer: c.head.layer.clone(),
            scope: c.scope.clone(),
            modified: c.head.modified.clone(),
            over_budget: !keep,
            incomplete: c.incomplete || !keep,
            id: c.head.id.clone(),
            reply: c.head.reply.clone(),
            by: c.head.by.clone(),
            time: c.head.time.clone(),
            resolved: c.head.resolved,
            text: c.head.text.clone().unwrap_or_default().replace("\\\\", "\n"),
            anchor: c.head.anchor.clone(),
            target,
            origin,
            marks: if keep { c.marks.clone() } else { Vec::new() },
            file,
            line,
        }
    }

    /// Where the anchor of a comment is in the level as drawn (2.10): one host reference, name or
    /// net of the level, or a sub-object of one of them (6.5).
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
        if r.prefix == '&' {
            let level = &self.doc.levels[d];
            let key = self.doc.net_key_in(d, name, &level.file);
            let net = |n: &String| self.doc.net_key_in(d, n, &level.file) == key;
            let found = level.ports.iter().any(net) || level.instances.iter().any(|i| i.nodes.iter().any(net));
            return match (found, r.path.as_slice()) {
                (true, []) => {
                    Located::Found { target: format!("&{}", crate::model::quoted(name)), origin: Some((0.0, 0.0)) }
                }
                _ => Located::NotFound,
            };
        }
        // an instance by the case rule of its file; a `%` name, as written (3.6): a usage, a bundle,
        // a point or another object the level names
        let object = match r.prefix {
            '#' => {
                let key = self.doc.key_in(d, name);
                view.objects.iter().find(|o| {
                    o.kind == "instance" && o.id.strip_prefix('#').is_some_and(|n| self.doc.key_in(d, n) == key)
                })
            }
            '%' => view.objects.iter().find(|o| o.id == format!("%{name}")),
            _ => return Located::NotFound,
        };
        match (r.prefix, object, r.path.as_slice()) {
            ('#', Some(o), []) => Located::Found { target: o.id.clone(), origin: o.at },
            ('%', _, []) => match self.main_position(view, &format!("%{name}"), self.chain_bound(view)) {
                Some(origin) => Located::Found { target: anchor.to_string(), origin },
                None => Located::NotFound,
            },
            (_, Some(o), [item]) if item.sub.is_none() && item.sep == Sep::Term => {
                self.anchor_terminal(view, o, &item.name)
            }
            (_, Some(o), [item]) if item.sub.is_none() => self.anchor_subobject(view, o, &item.name, anchor),
            _ => Located::NotFound,
        }
    }

    /// A terminal of an instance or a bundle, `#M1:2` or `#M1:d`, at its pin (6.4, 11.8); a
    /// terminal without a pin has no position (2.10). A bundle has the terminals of its first
    /// member.
    fn anchor_terminal(&self, view: &LevelView, o: &crate::model::ObjectInfo, name: &str) -> Located {
        let d = view.level;
        let level = &self.doc.levels[d];
        // the host instance by its id, as the model writes it (`model::quoted`)
        let Some(member) = o.host.first() else { return Located::NotFound };
        let Some(k) = level.instances.iter().position(|i| format!("#{}", crate::model::quoted(&i.name)) == *member)
        else {
            return Located::NotFound;
        };
        let names = view.terminal_names.get(k).map(Vec::as_slice).unwrap_or(&[]);
        let number = match name.parse::<usize>() {
            Ok(n) if n >= 1 && n <= names.len() => n,
            Ok(_) => return Located::NotFound,
            Err(_) => {
                let same = |n: &String| if level.case_sensitive { n == name } else { n.eq_ignore_ascii_case(name) };
                match names.iter().position(|n| n.as_ref().is_some_and(same)) {
                    Some(p) => p + 1,
                    None => return Located::NotFound,
                }
            }
        };
        let terminal = format!("{}:{number}", o.id);
        let pin = o.pins.iter().find(|p| p.terminals.contains(&terminal));
        Located::Found { target: terminal, origin: pin.and_then(|p| p.at) }
    }

    /// A sub-object of an object of the level, `object::name` (6.5), looked up in the order of 6.5:
    /// `position`, the object itself; a role of a usage, what fills it; a pin of the object's symbol,
    /// at the pin; a key of a text, at the point the text is drawn at. Until the
    /// object has a symbol, a name that may be one of its pins has no position.
    fn anchor_subobject(&self, view: &LevelView, o: &crate::model::ObjectInfo, name: &str, anchor: &str) -> Located {
        if name == "position" {
            return Located::Found { target: o.id.clone(), origin: o.at };
        }
        if let Some((_, filled)) = o.attach.iter().find(|(role, _)| role == name) {
            let origin = self.attach_position(view, filled, self.chain_bound(view));
            return Located::Found { target: anchor.to_string(), origin };
        }
        if let Some(pin) =
            o.pins.iter().find(|p| p.identity.as_ref().is_some_and(|i| i.names.iter().any(|n| n == name)))
        {
            return Located::Found { target: anchor.to_string(), origin: pin.at };
        }
        let key = format!("{}::{name}", o.id);
        if let Some(t) = view.texts.iter().find(|t| t.object_id == key) {
            return Located::Found { target: key, origin: Some(t.anchor) };
        }
        if o.symbol.is_none() {
            return Located::Found { target: anchor.to_string(), origin: None };
        }
        Located::NotFound
    }

    /// The longest chain of usages, each filling the first role of the next, that a level can have:
    /// a role is filled by an object made before the usage, so the chain follows the order in which
    /// the objects are made and never comes back to one of them; it cannot be longer than the
    /// objects and points of the level (2.10, 13.6).
    fn chain_bound(&self, view: &LevelView) -> usize {
        view.objects.len() + view.points.len() + 1
    }

    /// Where the marks of a comment on the object `id` start, as 2.10 lists it: None when the level
    /// has no such object, Some(None) when it has no position. A usage without a symbol is placed by
    /// its main object, the one that fills its first role, and so on down; a net gives the origin.
    /// A point the level names is at its position, a graphic at its first point, and a text at the
    /// point it is drawn at.
    fn main_position(&self, view: &LevelView, id: &str, depth: usize) -> Option<Option<Pt>> {
        if id.starts_with('&') {
            return Some(Some((0.0, 0.0)));
        }
        if let Some(p) = view.points.iter().find(|p| p.id == id) {
            return Some(p.at);
        }
        if let Some(o) = view.objects.iter().find(|o| o.id == id) {
            if o.kind != "usage" || o.symbol.is_some() || o.own_point {
                return Some(o.at);
            }
            return Some(match o.attach.first() {
                Some((_, filled)) => self.attach_position(view, filled, depth),
                None => None,
            });
        }
        // a terminal, `#M1:1`, at its pin
        if let Some(pin) = view.objects.iter().flat_map(|o| &o.pins).find(|p| p.terminals.iter().any(|t| t == id)) {
            return Some(pin.at);
        }
        // a graphic at its first point, a text at the point it is drawn at
        if let Some(s) = view.shapes.iter().find(|s| s.object_id == id) {
            return Some(s.points.first().copied());
        }
        view.texts.iter().find(|t| t.object_id == id).map(|t| Some(t.anchor))
    }

    /// Where what fills a role is: an object or a point, the first member of a set.
    fn attach_position(&self, view: &LevelView, filled: &Attach, depth: usize) -> Option<Pt> {
        match filled {
            Attach::Object(id) if depth > 0 => self.main_position(view, id, depth - 1).flatten(),
            Attach::At(p) => Some(*p),
            Attach::Set(members) => members.first().and_then(|m| self.attach_position(view, m, depth)),
            Attach::Object(_) => {
                debug_assert!(false, "a chain of main objects that comes back on itself");
                None
            }
        }
    }
}

const MAX_MARK_POINTS: usize = 4096;
const MAX_MARKS: usize = 1024;
const MAX_COMMENT_POINTS: usize = 32768;
const MAX_LEVEL_POINTS: usize = 262144;

/// Flatten literal point sets in source order, without recursion or copying the syntax tree.
fn literal_points(obj: &ObjExpr, out: &mut Vec<Pt>, incomplete: &mut bool) -> Result<(), NotAMark> {
    let mut pending = vec![obj];
    while let Some(obj) = pending.pop() {
        match obj {
            ObjExpr::Point(p) => {
                if out.len() == MAX_MARK_POINTS {
                    return Err(NotAMark {
                        off: p.start,
                        what: format!("a mark exceeds {MAX_MARK_POINTS} points (1.6)"),
                    });
                }
                match (&p.x, &p.y) {
                    (Coord::Num(x), Coord::Num(y)) if x.is_finite() && y.is_finite() => out.push((*x, *y)),
                    (Coord::Free, _) | (_, Coord::Free) => {
                        return Err(NotAMark { off: p.start, what: "`_` is not a literal coordinate".into() })
                    }
                    _ => {
                        return Err(NotAMark {
                            off: p.start,
                            what: "a coordinate is a parameter of a definition or is non-finite".into(),
                        })
                    }
                }
            }
            ObjExpr::Set(set) => {
                for m in set.members.iter().rev() {
                    // A recovered member has no segments, even when its siblings supply valid points.
                    *incomplete |= m.error.is_some();
                    if let Some(bind) = m.binds.first() {
                        return Err(NotAMark { off: bind.off, what: "it binds a name".into() });
                    }
                    for s in m.segments.iter().rev() {
                        if let Some(call) = &s.call {
                            return Err(NotAMark {
                                off: call.start,
                                what: "a point of a mark is written as a literal".into(),
                            });
                        }
                        pending.extend(s.args.iter().rev().map(|a| &a.obj));
                    }
                }
            }
            ObjExpr::Ref(r) => {
                return Err(NotAMark { off: r.start, what: format!("{} refers to an object", r.text()) })
            }
        }
    }
    Ok(())
}
