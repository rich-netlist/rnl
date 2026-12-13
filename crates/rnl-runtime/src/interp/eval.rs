//! Evaluating members, segments and objects (standard chapters 5 and 6).
//!
//! Names are resolved lazily: a reference evaluates the member that binds the name, once per
//! drawing level. A failed statement yields a failed object (7.2); what depends on it fails too.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::diag::{codes, Code, DiagId, Extra, Severity};
use crate::host::LevelId;
use crate::model::{FailedSpan, HostRef, RefTarget};
use crate::syntax::{Coord, Member, ObjExpr, Params, PathItem, Point, Ref, Segment, Sep, SetExpr, Value};
use crate::words::{words, ParamSpec, ParamType, Takes};

use super::ctx::{Ctx, Defining, FrameKind, Nested, StmtSpan};
use super::obj::*;
use super::unit::{closest, Binding, Place, UnitKind};
use super::{Interp, Memo};

/// How far from 0 a coordinate written in a point or in PLACE may lie, in units, on either axis,
/// and how long a length written in a statement may be, such as a bound of DISTANCE or a spacing
/// (1.6); the solver holds the coordinates it solves to the same limit. The largest real drawings
/// measured reach a few hundred units, so this leaves a margin of more than a thousand, and it
/// keeps the solver's exact arithmetic and the drawing's grids within numbers they hold exactly.
pub const MOST_COORDINATE: f64 = 1_000_000.0;

/// [`MOST_COORDINATE`] as the messages write it, as the standard writes it (1.6).
pub const MOST_COORDINATE_TEXT: &str = "1,000,000";

/// How many names forced before their statement (6.6), at a level, in a definition's body or in a
/// set, and applications of definitions (9.4) may be evaluated one inside another, counted
/// together; the statement evaluated first counts as one. Each takes stack, most of all in the
/// WebAssembly module, where 195 applications or 458 names ran out of it; 64 leaves a margin of
/// three, and real designs nest a few levels.
pub const MOST_EVALUATION_DEPTH: usize = 64;

/// The error of an evaluation that would go deeper than [`MOST_EVALUATION_DEPTH`]: `what` is
/// "reference" or "application".
pub(crate) fn too_deep(what: &str) -> String {
    format!(
        "names forced before their statements and applications of definitions are evaluated more than \
         {MOST_EVALUATION_DEPTH} deep, a limit of this implementation; this {what} fails (1.6)"
    )
}

/// The statements of a record of the solver that name what the level no longer has (17): they take
/// no effect, and the record gives one warning at its head.
#[derive(Clone, Debug)]
pub(crate) struct Gone {
    /// The warning, once added.
    pub diag: Option<DiagId>,
    /// The first reference that names nothing, by its offset in the record, as written.
    pub first: (usize, String),
    /// The statements that take no effect, by their offsets in the record.
    pub statements: HashSet<usize>,
}

/// Why evaluation stopped.
#[derive(Clone, Debug)]
pub enum Stop {
    /// The statement fails (7.2), with its diagnostic.
    Fail(Option<DiagId>),
    /// A rule written at an upper level reached an object of that level (10.5).
    LocalRef,
    /// A rule whose selection has `recursive=false`, evaluated in a level below the one it is written
    /// in: it takes effect only there (10.4), and gives this level nothing, without a warning.
    OwnLevel,
    /// A statement that needs a circuit, read where there is none (a package, an included file level).
    NoCircuit,
    /// The statement lies outside the record's host language sections (2.8).
    Language,
}

pub type R<T> = Result<T, Stop>;

/// An evaluated object in a statement: the object, its role label, whether it came through a
/// selection, where it is written, and whether it is a written `{…}`.
#[derive(Clone, Debug)]
pub struct ArgV {
    pub obj: ObjId,
    pub dependencies: Vec<ObjId>,
    pub role: Option<String>,
    pub role_quoted: bool,
    pub sel: bool,
    pub off: usize,
    pub explicit: bool,
}

/// A name lookup result (6.2, 6.8, 6.9).
#[derive(Clone, Debug)]
pub enum Found {
    Binding(Binding),
    Local(ObjId, Vec<ObjId>),
    LocalMember(String),
    Nested(Nested),
    /// A body names the name it defines, and there is no outer definition of it (6.9).
    NoOuter,
}

pub type Bound = Vec<((char, String), ObjId, Vec<ObjId>)>;

/// A nested statement's result and the references on which that occurrence depends.
pub type CachedMember = (R<ObjId>, Vec<ObjId>);

/// Alias -> original.
pub type Aliases = Vec<(String, String)>;

/// Reads a written parameter name: (name, quoted, offset) -> the name it stands for.
pub type NameReader<'a, 'p> = &'a dyn Fn(&mut Interp<'p>, &str, bool, usize) -> R<String>;

pub fn ptr<T>(r: &T) -> usize {
    r as *const T as usize
}

impl<'p> Interp<'p> {
    // ------------------------------------------------------------------ objects

    pub(crate) fn new_obj(&mut self, mut data: ObjData) -> ObjId {
        if let ObjData::Set(s) = &mut data {
            // the members of a set never change, so one none of whose members can be lazy never is (10.3)
            s.not_lazy = matches!(s.kind, SetKind::Plain) && s.items.iter().all(|(o, _)| self.stays_not_lazy(*o));
            s.depth = 1 + self.deepest_set(&s.items);
        }
        self.objs.push(Obj { data, name: String::new() });
        ObjId(self.objs.len() as u32 - 1)
    }

    /// Evaluates a member of a definition's body or of a set that a name forces before its
    /// statement, one level deeper ([`MOST_EVALUATION_DEPTH`]); past the limit it fails at `off`.
    fn forced(&mut self, off: usize, ctx: &Ctx, evaluate: impl FnOnce(&mut Self) -> R<ObjId>) -> R<ObjId> {
        if self.evaluation_depth >= MOST_EVALUATION_DEPTH {
            return self.fail(ctx, codes::EVALUATION_TOO_DEEP, too_deep("reference"), off);
        }
        self.evaluation_depth += 1;
        let r = evaluate(self);
        self.evaluation_depth -= 1;
        r
    }

    /// How many sets deep the deepest set among `items` is, 0 when none is a set.
    pub(crate) fn deepest_set(&self, items: &[(ObjId, bool)]) -> u32 {
        items.iter().map(|(o, _)| if let ObjData::Set(s) = self.o(*o) { s.depth } else { 0 }).max().unwrap_or(0)
    }

    pub(crate) fn o(&self, id: ObjId) -> &ObjData {
        let id = self.input_value(id);
        &self.objs[id.0 as usize].data
    }

    pub(crate) fn om(&mut self, id: ObjId) -> &mut ObjData {
        let id = self.input_value(id);
        &mut self.objs[id.0 as usize].data
    }

    pub(crate) fn def(&self, id: ObjId) -> &DefData {
        match self.o(id) {
            ObjData::Definition(d) => d,
            _ => panic!("not a definition"),
        }
    }

    pub(crate) fn usage(&self, id: ObjId) -> &UsageData {
        match self.o(id) {
            ObjData::Usage(u) => u,
            _ => panic!("not a usage"),
        }
    }

    pub(crate) fn usage_mut(&mut self, id: ObjId) -> &mut UsageData {
        match self.om(id) {
            ObjData::Usage(u) => u,
            _ => panic!("not a usage"),
        }
    }

    pub(crate) fn set(&self, id: ObjId) -> &SetData {
        match self.o(id) {
            ObjData::Set(s) => s,
            _ => panic!("not a set"),
        }
    }

    pub(crate) fn set_mut(&mut self, id: ObjId) -> &mut SetData {
        match self.om(id) {
            ObjData::Set(s) => s,
            _ => panic!("not a set"),
        }
    }

    pub(crate) fn is_empty_node(&self, id: ObjId) -> bool {
        matches!(self.o(self.scene_value(id)), ObjData::EmptyNode { .. })
    }

    pub(crate) fn is_set(&self, id: ObjId) -> bool {
        matches!(self.o(id), ObjData::Set(_))
    }

    pub(crate) fn is_failed(&self, id: ObjId) -> bool {
        if self.late_failures.contains_key(&id) {
            return true;
        }
        match self.o(id) {
            ObjData::Failed(_) => true,
            ObjData::NamedSubobject { parent, resolved, .. } => {
                self.is_failed(*parent) || resolved.is_some_and(|value| self.is_failed(value))
            }
            ObjData::ScenePin { owner, .. } => self.is_failed(*owner),
            _ => false,
        }
    }

    pub(crate) fn kind_of(&self, id: ObjId) -> &'static str {
        if id == LEVEL {
            return "level";
        }
        if id == OWNER {
            return "owner";
        }
        if id == NOTHING {
            return "nothing";
        }
        match self.o(id) {
            ObjData::Failed(_) => "failed",
            ObjData::Marker => "marker",
            ObjData::EmptyNode { .. } => "empty node",
            ObjData::LevelObj { .. } => "level",
            ObjData::Inst { .. } => "instance",
            ObjData::Net { .. } => "net",
            ObjData::Term { .. } => "terminal",
            ObjData::SymbolPin { .. } | ObjData::ScenePin { .. } => "pin",
            ObjData::NamedSubobject { resolved, .. } => resolved.map_or("subobject", |value| self.kind_of(value)),
            ObjData::Point { .. } => "point",
            ObjData::Pos { .. } => "position",
            ObjData::Wire { .. } => "wire",
            ObjData::Route { .. } => "route",
            ObjData::Prim { .. } | ObjData::Annotation(_) => "annotation",
            ObjData::Text { .. } | ObjData::KeyText { .. } | ObjData::SymLabel { .. } => "text",
            ObjData::Usage(_) => "usage",
            ObjData::Bundle { .. } => "bundle",
            ObjData::Constraint(_) => "constraint",
            ObjData::Set(_) => "set",
            ObjData::Symbol(_) => "symbol",
            ObjData::Style(_) => "style",
            ObjData::Definition(_) => "definition",
        }
    }

    pub(crate) fn inst_name(&self, id: ObjId) -> String {
        match self.o(id) {
            ObjData::Inst { scene, idx, .. } => {
                let lv = self.scenes[*scene].level;
                self.doc.levels[lv].instances[*idx].name.clone()
            }
            _ => String::new(),
        }
    }

    /// How an object is shown in diagnostics.
    pub(crate) fn label(&self, id: ObjId) -> String {
        if id == LEVEL {
            return "#".into();
        }
        if id == OWNER {
            return "?".into();
        }
        if id == NOTHING {
            return "nothing".into();
        }
        let o = &self.objs[id.0 as usize];
        let named = |anon: &str| if o.name.is_empty() { anon.to_string() } else { format!("%{}", o.name) };
        match &o.data {
            ObjData::Failed(_) => "a failed object".into(),
            ObjData::Marker => "?".into(),
            ObjData::EmptyNode { .. } => "&".into(),
            ObjData::LevelObj { .. } => "#".into(),
            ObjData::Inst { .. } => format!("#{}", self.inst_name(id)),
            ObjData::Net { display, .. } => format!("&{display}"),
            ObjData::Term { owner, index, name } => {
                let base = if matches!(self.o(*owner), ObjData::LevelObj { .. }) {
                    "#".to_string()
                } else {
                    self.label(*owner)
                };
                match name {
                    Some(n) => format!("{base}:{n}"),
                    None => format!("{base}:{index}"),
                }
            }
            ObjData::Point { x, y, .. } => {
                if !o.name.is_empty() {
                    format!("%{}", o.name)
                } else {
                    let f = |v: &Option<f64>| v.map(crate::geom::fmt_num).unwrap_or_else(|| "_".into());
                    format!("({}, {})", f(x), f(y))
                }
            }
            ObjData::Pos { parent } => format!("{}::position", self.label(*parent)),
            ObjData::SymbolPin { .. } => named("a pin"),
            ObjData::ScenePin { owner, index } => format!("pin {} of {}", index + 1, self.label(*owner)),
            ObjData::NamedSubobject { parent, name, .. } => format!("{}::{name}", self.label(*parent)),
            ObjData::Wire { .. } => named("a wire"),
            ObjData::Route { net, .. } => {
                if o.name.is_empty() {
                    format!("the ROUTE of {}", self.label(*net))
                } else {
                    format!("%{}", o.name)
                }
            }
            ObjData::Prim { shape, .. } => shape.as_str().to_string(),
            ObjData::Annotation(_) => named("an annotation"),
            ObjData::Text { attach, .. } => {
                let _ = attach;
                "a text".into()
            }
            ObjData::KeyText { attach, key, .. } => format!("{}::{key}", self.label(*attach)),
            ObjData::SymLabel { .. } => "a text".into(),
            ObjData::Usage(u) => {
                if o.name.is_empty() {
                    format!("a usage of {}", self.label(u.definition))
                } else {
                    format!("%{}", o.name)
                }
            }
            ObjData::Bundle { .. } => named("a bundle"),
            ObjData::Constraint(c) => {
                if o.name.is_empty() {
                    match c.name_owner.map(|p| &self.objs[p.0 as usize].name).filter(|n| !n.is_empty()) {
                        Some(name) if name.starts_with('$') => name.clone(),
                        Some(name) => format!("%{name}"),
                        None => c.kind.as_str().to_string(),
                    }
                } else {
                    format!("%{}", o.name)
                }
            }
            ObjData::Set(s) => {
                if o.name.is_empty() {
                    match &s.kind {
                        SetKind::Select { keyword, .. } => keyword.clone(),
                        SetKind::Gen { .. } => "a generated set".into(),
                        SetKind::Constraints { .. } => "a set of constraints".into(),
                        _ => "a set".into(),
                    }
                } else if o.name.starts_with('$') || matches!(s.kind, SetKind::Select { .. } | SetKind::Gen { .. }) {
                    o.name.clone()
                } else {
                    format!("%{}", o.name)
                }
            }
            ObjData::Symbol(_) => {
                if o.name.is_empty() {
                    "a symbol".into()
                } else {
                    o.name.clone()
                }
            }
            ObjData::Style(_) => {
                if o.name.is_empty() {
                    "a style".into()
                } else {
                    o.name.clone()
                }
            }
            ObjData::Definition(_) => {
                if o.name.is_empty() {
                    "a definition".into()
                } else {
                    o.name.clone()
                }
            }
        }
    }

    /// A selection or generated set, or a set that holds one: evaluated where and when used (10.3).
    pub(crate) fn is_lazy(&self, id: ObjId) -> bool {
        if id == LEVEL || self.pending_constraints.contains_key(&id) || self.selected_by_selection_edit(id) {
            return true;
        }
        match self.o(id) {
            // the `::position` of a set whose members are known later (6.5)
            ObjData::NamedSubobject { parent, name, resolved: None, .. }
                if name == "position" && self.is_set(*parent) =>
            {
                true
            }
            ObjData::Set(s) => match &s.kind {
                SetKind::Select { .. } | SetKind::Gen { .. } => true,
                SetKind::Constraints { selected, .. } => *selected,
                SetKind::Union { source } => self.is_lazy(*source),
                SetKind::Plain => {
                    // a set that stays not lazy, such as $SUPPLY_NET_SET, which has no members, does
                    // not go through the edits that every level makes; nor does any set go through
                    // those whose sources stay not lazy, which are not kept (`add_mod`)
                    if s.not_lazy {
                        return false;
                    }
                    if !s.lazy_sources.is_empty() {
                        // the sources of the edits of every level, and of the rules classified
                        // before any level, are kept together, so they can lead back here although
                        // no level has a cycle of sets (5.2.2); here the set is taken as not lazy
                        if s.lazy_busy.replace(true) {
                            return false;
                        }
                        let edited = s.lazy_sources.iter().any(|o| self.is_lazy(*o));
                        s.lazy_busy.set(false);
                        if edited {
                            return false;
                        }
                    }
                    s.items.iter().any(|(o, _)| self.is_lazy(*o))
                }
            },
            _ => false,
        }
    }

    /// Is a value not lazy now and never so later? Only the edits of a set change with time, and
    /// they can only make a plain set not lazy (`SetData::not_lazy`).
    pub(crate) fn stays_not_lazy(&self, id: ObjId) -> bool {
        if id == LEVEL || self.selected_by_selection_edit(id) {
            return false;
        }
        match self.o(id) {
            ObjData::Set(s) => match &s.kind {
                SetKind::Select { .. } | SetKind::Gen { .. } => false,
                SetKind::Constraints { selected, .. } => !selected,
                SetKind::Union { source } => self.stays_not_lazy(*source),
                SetKind::Plain => s.not_lazy,
            },
            _ => true,
        }
    }

    /// Is a value lazy now and for good? A plain set is not, since an edit can make it not lazy.
    pub(crate) fn lazy_for_good(&self, id: ObjId) -> bool {
        if id == LEVEL {
            return true;
        }
        match self.o(id) {
            ObjData::Set(s) => match &s.kind {
                SetKind::Select { .. } | SetKind::Gen { .. } => true,
                SetKind::Constraints { selected, .. } => *selected,
                SetKind::Union { source } => self.lazy_for_good(*source),
                SetKind::Plain => false,
            },
            _ => false,
        }
    }

    /// Is a value tied to one drawing level?
    pub(crate) fn scene_bound(&self, id: ObjId) -> bool {
        if id == NOTHING || id == LEVEL || id == OWNER {
            return false;
        }
        match self.o(id) {
            ObjData::Symbol(_) | ObjData::Style(_) | ObjData::Definition(_) | ObjData::Failed(_) => false,
            _ if self.is_lazy(id) => false,
            ObjData::Set(s) => {
                // edits from ADD-TO / REMOVE-FROM apply per scene; only a level's own set is tied to it by them
                let own = s.writer.is_some_and(|w| self.units[w].kind == UnitKind::Level);
                s.items.iter().any(|(o, _)| self.scene_bound(*o)) || (!s.mods.is_empty() && own)
            }
            _ => true,
        }
    }

    // ------------------------------------------------------------------ diagnostics in a context

    pub(crate) fn ctx_pkg(&self, ctx: &Ctx) -> String {
        self.units[ctx.unit].pkg().to_string()
    }

    pub(crate) fn err(&mut self, ctx: &Ctx, code: Code, msg: impl Into<String>, off: usize) -> DiagId {
        self.err_cause(ctx, code, msg, off, None)
    }

    pub(crate) fn err_cause(
        &mut self,
        ctx: &Ctx,
        code: Code,
        msg: impl Into<String>,
        off: usize,
        cause: Option<DiagId>,
    ) -> DiagId {
        // a statement of a record of the solver that fails because of what the level no longer
        // has takes no effect too, and is counted in the record's one warning (17)
        if let Some(c) = cause.filter(|c| self.gone_diags.contains(c)) {
            if let Some(rec) = Self::solver_statement(ctx) {
                self.count_gone(rec, ctx, off);
                return c;
            }
        }
        let loc = self.rec_loc(ctx.rec, off);
        let pkg = self.ctx_pkg(ctx);
        self.sink.add(Severity::Error, code, msg, loc, Extra { cause, origin: ctx.origin.to_string(), in_package: pkg })
    }

    /// The record of the solver that `ctx` is a statement of, written in it, not in a definition
    /// body it applies (2.8, 17).
    fn solver_statement(ctx: &Ctx) -> Option<RecId> {
        ctx.rec.filter(|_| ctx.header.type_ == "generated" && ctx.frame.is_none())
    }

    /// A reference that names nothing: an error (6.6), but in a statement of a record of the solver
    /// the statement takes no effect, with the one warning of the record (7.6, 17). `written` is the
    /// reference as written.
    fn fail_not_found<T>(&mut self, ctx: &Ctx, code: Code, msg: String, off: usize, written: &str) -> R<T> {
        let Some(rec) = Self::solver_statement(ctx) else {
            return self.fail(ctx, code, msg, off);
        };
        let pkg = self.ctx_pkg(ctx);
        let gone = self.gone.entry(rec).or_insert_with(|| Gone {
            diag: None,
            first: (off, written.to_string()),
            statements: HashSet::new(),
        });
        if off < gone.first.0 {
            gone.first = (off, written.to_string());
        }
        let diag = match gone.diag {
            Some(d) => d,
            None => {
                let loc = self.rec_loc(Some(rec), 0);
                let extra = Extra { cause: None, origin: String::new(), in_package: pkg };
                let d = self.sink.add(Severity::Warning, codes::GENERATED_NAME_NOT_FOUND, String::new(), loc, extra);
                self.gone.get_mut(&rec).unwrap().diag = Some(d);
                self.gone_diags.insert(d);
                d
            }
        };
        self.count_gone(rec, ctx, off);
        Err(Stop::Fail(Some(diag)))
    }

    /// Count the statement of `ctx` among those of the record of the solver `rec` that take no
    /// effect, and write the record's warning again with the count.
    fn count_gone(&mut self, rec: RecId, ctx: &Ctx, off: usize) {
        let Some(gone) = self.gone.get_mut(&rec) else { return };
        gone.statements.insert(ctx.stmt.as_ref().map_or(off, |s| s.start));
        let (n, first) = (gone.statements.len(), gone.first.1.clone());
        let Some(d) = gone.diag else { return };
        let message = if n == 1 {
            format!("1 statement of this record of the solver names what the level no longer has, {first}: it takes no effect; solve the level again (17)")
        } else {
            format!("{n} statements of this record of the solver name what the level no longer has, first {first}: they take no effect; solve the level again (17)")
        };
        self.sink.set_message(d, message);
    }

    pub(crate) fn fail<T>(&mut self, ctx: &Ctx, code: Code, msg: impl Into<String>, off: usize) -> R<T> {
        Err(Stop::Fail(Some(self.err(ctx, code, msg, off))))
    }

    pub(crate) fn warn(&mut self, ctx: &Ctx, code: Code, msg: impl Into<String>, off: usize) {
        let loc = self.rec_loc(ctx.rec, off);
        let pkg = self.ctx_pkg(ctx);
        let extra = Extra { cause: None, origin: ctx.origin.to_string(), in_package: pkg };
        self.sink.add(Severity::Warning, code, msg, loc, extra);
    }

    pub(crate) fn hint_at(&mut self, ctx: &Ctx, code: Code, msg: impl Into<String>, off: usize) {
        let loc = self.rec_loc(ctx.rec, off);
        let pkg = self.ctx_pkg(ctx);
        let extra = Extra { cause: None, origin: ctx.origin.to_string(), in_package: pkg };
        self.sink.add(Severity::Hint, code, msg, loc, extra);
    }

    // ------------------------------------------------------------------ names (6.2–6.9)

    pub(crate) fn lookup(&mut self, prefix: char, name: &str, ctx: &Ctx) -> Option<Found> {
        let key = (prefix, name.to_string());
        let defining = ctx.defining.as_ref().and_then(|d| d.get(&key).cloned());
        if let Some(nested) = &ctx.nested {
            let hit = nested.borrow().get(&key);
            if let Some(hit) = hit {
                let is_defining = match (&defining, &hit) {
                    (Some((dm, _)), Nested::Member(m, _)) => m.same(dm),
                    _ => false,
                };
                if !is_defining {
                    return Some(Found::Nested(hit));
                }
            }
        }
        if let (Some(fr), '%') = (&ctx.frame, prefix) {
            let fr = fr.borrow();
            if fr.kind == FrameKind::Definition
                && fr.definition.is_some()
                && fr.local_members.iter().any(|(n, _, _)| n == name)
            {
                let resolved = fr.local_bindings.get(name).is_some_and(|(first, _, valid)| {
                    *valid
                        && fr.local(name).is_some()
                        && !fr
                            .local_members
                            .iter()
                            .any(|(n, _, index)| n == name && index < first && !fr.evaluated_members.contains(index))
                });
                if !resolved {
                    return Some(Found::LocalMember(name.to_string()));
                }
            }
            if let Some(v) = fr.local(name) {
                return Some(Found::Local(v, fr.local_dependencies.get(name).cloned().unwrap_or_default()));
            }
            if let Some((_, m, _)) = fr.local_members.iter().find(|(n, _, _)| n == name) {
                let is_defining = defining.as_ref().is_some_and(|(dm, _)| m.same(dm));
                if !is_defining {
                    return Some(Found::LocalMember(name.to_string()));
                }
            }
        }
        if let Some((member, unit)) = defining {
            return Some(self.outer_lookup(prefix, name, &member, unit, ctx.scene));
        }
        let u = self.name_unit(ctx);
        // of a name that a later file binds again, the binding in effect where it is used (6.6)
        let k = match &ctx.member_key {
            MemberKey::M { rec, k, .. } if Some(*rec) == ctx.rec => *k,
            _ => usize::MAX,
        };
        // a record spliced from an included file reads its names with that file's header packages
        // too (16.3), as the file's own top-level records
        let roots = if ctx.text != u { self.units[ctx.text].level } else { None };
        self.lookup_unit_from(prefix, name, u, false, ctx.scene, roots)
            .map(|b| Found::Binding(self.binding_in_effect(b, ctx.rec, k)))
    }

    /// The unit whose names a reference is resolved with: a body's names are those of where the
    /// definition is written (6.9).
    pub(crate) fn name_unit(&self, ctx: &Ctx) -> UnitId {
        if ctx.frame.is_some() {
            if let Some(u) = ctx.def_unit {
                return u;
            }
        }
        ctx.unit
    }

    /// The outer definition of a name whose own binding is `member`: the next one in the lookup
    /// order of 6.8 and 16.2, or NoOuter (6.9). `scene` is the level drawn, if any.
    pub(crate) fn outer_lookup(
        &mut self,
        prefix: char,
        name: &str,
        member: &MemberRef,
        unit: UnitId,
        scene: Option<SceneId>,
    ) -> Found {
        if let Some(b) = self.units[unit].names.get(&(prefix, name.to_string())).cloned() {
            let candidates = self.binding_candidates(&b);
            if candidates.iter().any(|candidate| Rc::ptr_eq(&candidate.member, &member.m)) {
                for candidate in candidates {
                    if Rc::ptr_eq(&candidate.member, &member.m) {
                        break;
                    }
                    let target = if self.places.rules.contains(&candidate.key()) {
                        scene
                    } else {
                        self.home_scene(candidate.owner)
                    };
                    match self.memo.get(&(candidate.key(), target)) {
                        Some(Memo::Val(value)) if !self.binding_result(&candidate, target, *value).1 => continue,
                        Some(Memo::Language | Memo::OwnLevel) => continue,
                        _ => return Found::Binding(candidate),
                    }
                }
            } else if !Rc::ptr_eq(&b.member, &member.m) {
                return Found::Binding(b);
            }
        }
        match self.lookup_unit(prefix, name, unit, true, scene) {
            Some(b) => Found::Binding(b),
            None => Found::NoOuter,
        }
    }

    /// skip_own: what a level's own binding hides, from the levels above and the packages (6.8,
    /// 16.2). In a package, after its own names, the packages it references and the standard
    /// package in effect where it is used, on the chain of the level drawn (`scene`) or else on
    /// its own first chain (16.2).
    pub(crate) fn lookup_unit(
        &mut self,
        prefix: char,
        name: &str,
        u: UnitId,
        skip_own: bool,
        scene: Option<SceneId>,
    ) -> Option<Binding> {
        self.lookup_unit_from(prefix, name, u, skip_own, scene, None)
    }

    /// [`Self::lookup_unit`], with the packages at the root those in effect at the level `roots`
    /// when given: the file level of an included file whose records are spliced into `u`'s level,
    /// whose header packages reach the names of its own top-level records (16.3, 6.1).
    pub(crate) fn lookup_unit_from(
        &mut self,
        prefix: char,
        name: &str,
        u: UnitId,
        skip_own: bool,
        scene: Option<SceneId>,
        roots: Option<LevelId>,
    ) -> Option<Binding> {
        let key = (prefix, name.to_string());
        if self.units[u].kind == UnitKind::Package {
            if !skip_own {
                if let Some(b) = self.units[u].names.get(&key) {
                    return Some(b.clone());
                }
            }
            if prefix != '$' {
                return None; // `%` names are private to each package
            }
            return self.package_lookup(name, u, scene);
        }
        if !skip_own {
            if let Some(b) = self.units[u].names.get(&key) {
                return Some(b.clone());
            }
        }
        if prefix == '%' {
            return None;
        }
        let lv = self.units[u].level?;
        let eff = self.effective_packages(lv);
        // the packages a level's USE-PACKAGEs bring in, the later first, and of what one brings
        // in, the package itself first, then what it references (16.2)
        let at_level = |l: LevelId| {
            let mut out: Vec<((usize, usize), usize, UnitId)> = eff
                .entries
                .iter()
                .filter_map(|e| match e.place {
                    Place::Level(at, p, j) if at == l => Some((p, j, e.unit)),
                    _ => None,
                })
                .collect();
            out.sort_by_key(|p| std::cmp::Reverse((p.0, p.1)));
            out
        };
        for (_, _, pu) in at_level(lv) {
            if let Some(b) = self.units[pu].names.get(&key) {
                if b.prefix != '%' {
                    return Some(b.clone());
                }
            }
        }
        for anc in self.doc.ancestors(lv) {
            let au = self.level_unit[anc];
            if let Some(b) = self.units[au].names.get(&key) {
                return Some(b.clone());
            }
            for (_, _, pu) in at_level(anc) {
                if let Some(b) = self.units[pu].names.get(&key) {
                    return Some(b.clone());
                }
            }
        }
        let root_eff = match roots {
            Some(file) => self.effective_packages(file),
            None => eff.clone(),
        };
        let mut roots: Vec<((usize, usize), UnitId)> = root_eff
            .entries
            .iter()
            .filter_map(|e| match e.place {
                Place::Root(k, j) => Some(((k, j), e.unit)),
                Place::Level(..) => None,
            })
            .collect();
        roots.sort_by_key(|r| std::cmp::Reverse(r.0));
        for (_, pu) in roots {
            if let Some(b) = self.units[pu].names.get(&key) {
                return Some(b.clone());
            }
        }
        None
    }

    /// The scene a host level's unit is drawn in.
    pub(crate) fn home_scene(&self, u: UnitId) -> Option<SceneId> {
        let unit = &self.units[u];
        if unit.kind == UnitKind::Level {
            if let Some(lv) = unit.level {
                if self.doc.levels[lv].circuit {
                    return self.level_scene[lv];
                }
            }
        }
        None
    }

    pub(crate) fn binding_value(&mut self, found: &Found, ctx: &Ctx) -> R<ObjId> {
        let b = match found {
            Found::Local(v, dependencies) => {
                ctx.depend_on(dependencies);
                return Ok(*v);
            }
            Found::LocalMember(name) => {
                let object = self.local_member(name, ctx)?;
                if let Some(frame) = &ctx.frame {
                    if let Some(dependencies) = frame.borrow().local_dependencies.get(name) {
                        ctx.depend_on(dependencies);
                    }
                }
                return Ok(object);
            }
            Found::Binding(b) => b.clone(),
            _ => return Ok(NOTHING),
        };
        self.first_valid_binding_value(&b, ctx)
    }

    pub(super) fn binding_value_one(&mut self, b: &super::unit::Binding, ctx: &Ctx) -> R<ObjId> {
        let home = self.home_scene(b.owner);
        let mkey = b.key();
        let scene = if self.places.rules.contains(&mkey) { ctx.scene } else { home };
        let val = match self.eval_member_at(
            b.owner,
            b.rec,
            b.index,
            b.embedded,
            &b.member,
            scene,
            b.header.clone(),
            None,
            "",
        ) {
            Err(Stop::NoCircuit) if ctx.scene.is_some() && scene != ctx.scene && self.places.rules.contains(&mkey) => {
                return self.binding_value_one(b, ctx);
            }
            other => other?,
        };
        let val = self.binding_result(b, scene, val).0;
        if let Some(bound) = self.bound_memo.get(&(mkey.clone(), scene)) {
            let hit = self.binding_slot(b, scene).and_then(|index| bound.get(index));
            if let Some((_, _, dependencies)) = hit {
                ctx.depend_on(dependencies);
            }
        }
        if ctx.scene.is_some() && scene != ctx.scene && self.scene_bound(val) {
            return Err(Stop::LocalRef);
        }
        Ok(val)
    }

    // ------------------------------------------------------------------ evaluation entry

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn eval_member_at(
        &mut self,
        u: UnitId,
        rec: Option<RecId>,
        k: usize,
        embedded: bool,
        m: &Rc<Member>,
        scene: Option<SceneId>,
        header: Rc<super::unit::Header>,
        pos: Option<Pos>,
        origin: &str,
    ) -> R<ObjId> {
        let mkey = MemberKey::M { unit: u, rec: rec.unwrap_or(usize::MAX), k, embedded };
        let skey = (mkey.clone(), scene);
        if header.languages != crate::host::language::Languages::ALL {
            if let Some(stop) = self.check_member_language(u, rec, k, embedded, m, scene, &header, &skey) {
                return Err(stop);
            }
        }
        if let Some(v) = self.memo.get(&skey) {
            return match v {
                Memo::Val(v) => Ok(*v),
                Memo::LocalRef => Err(Stop::LocalRef),
                Memo::OwnLevel => Err(Stop::OwnLevel),
                Memo::Language => Err(Stop::Language),
            };
        }
        if self.in_progress.contains(&skey) {
            let loc = self.rec_loc(rec, m.text_start());
            let d = self.sink.error(codes::REF_NAME_CYCLE, "the name refers to itself in a cycle (6.6)", loc);
            return Err(Stop::Fail(Some(d)));
        }
        if self.evaluation_depth >= MOST_EVALUATION_DEPTH {
            let loc = self.rec_loc(rec, m.text_start());
            let d = self.sink.error(codes::EVALUATION_TOO_DEEP, too_deep("reference"), loc);
            return Err(Stop::Fail(Some(d)));
        }
        self.in_progress.insert(skey.clone());
        let ctx = self.prepare_member_context(u, rec, k, embedded, m, scene, header, pos, origin, mkey);
        self.evaluation_depth += 1;
        let (r, bound) = self.eval_member(m, &ctx);
        self.evaluation_depth -= 1;
        self.in_progress.remove(&skey);
        let val = match r {
            Ok(v) => v,
            Err(Stop::LocalRef) => {
                self.memo.insert(skey, Memo::LocalRef);
                return Err(Stop::LocalRef);
            }
            Err(Stop::OwnLevel) => {
                self.memo.insert(skey, Memo::OwnLevel);
                return Err(Stop::OwnLevel);
            }
            Err(Stop::Language) => {
                self.memo.insert(skey, Memo::Language);
                return Err(Stop::Language);
            }
            Err(Stop::NoCircuit) => return Err(Stop::NoCircuit),
            Err(Stop::Fail(d)) => self.new_obj(ObjData::Failed(d)),
        };
        self.remember_binding_creation(&ctx.member_key, scene, &bound);
        self.bound_memo.insert(skey.clone(), bound);
        self.memo.insert(skey, Memo::Val(val));
        self.finish_specific_definitions();
        Ok(val)
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn check_member_language(
        &mut self,
        u: UnitId,
        rec: Option<RecId>,
        k: usize,
        embedded: bool,
        m: &Member,
        scene: Option<SceneId>,
        header: &super::unit::Header,
        skey: &(MemberKey, Option<SceneId>),
    ) -> Option<Stop> {
        let defines = m.segments.iter().any(|seg| {
            seg.call.as_ref().is_some_and(|call| {
                matches!(
                    self.kw(&call.kw, self.text_unit(u, rec)).as_str(),
                    "DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE"
                )
            })
        });
        if !defines {
            match scene {
                Some(s) if !header.languages.overlaps(self.doc.level_languages(self.scenes[s].level)) => {
                    self.memo.insert(skey.clone(), Memo::Language);
                    return Some(Stop::Language);
                }
                None => {
                    self.rules.insert(MemberKey::M { unit: u, rec: rec.unwrap_or(usize::MAX), k, embedded });
                    return Some(Stop::NoCircuit);
                }
                _ => {}
            }
        }
        None
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn prepare_member_context(
        &mut self,
        u: UnitId,
        rec: Option<RecId>,
        k: usize,
        embedded: bool,
        m: &Member,
        scene: Option<SceneId>,
        header: Rc<super::unit::Header>,
        pos: Option<Pos>,
        origin: &str,
        mkey: MemberKey,
    ) -> Box<Ctx> {
        let pos = match pos {
            Some(p) => p,
            None => match scene {
                Some(s) => self.position_of(s, u, rec, if embedded { None } else { Some(k) }),
                None => pos_of_ints(&[9, 0, rec.map(|r| r as i64).unwrap_or(0), k as i64]),
            },
        };
        Box::new(Ctx {
            scene,
            unit: u,
            text: self.text_unit(u, rec),
            rec,
            header,
            pos,
            frame: None,
            origin: Rc::from(origin),
            nested: None,
            member_key: mkey,
            selected: false,
            recursive_selection: false,
            written_selection: false,
            body_scene: None,
            defining: None,
            def_unit: None,
            scope_in: rec.is_some_and(|r| self.units[u].scope_places.contains_key(&r)),
            stmt: Some(StmtSpan { rec, start: m.start, end: m.end }),
            segments: Rc::new([]),
            modifier_input: Default::default(),
            reference_dependencies: Default::default(),
            language_inputs: Vec::new(),
        })
    }

    /// Segments in order; each `=> name` binds the handle its segment produced (5.5, PR8).
    pub(crate) fn eval_member(&mut self, m: &Rc<Member>, ctx: &Ctx) -> (R<ObjId>, Bound) {
        if ctx.frame_kind() == Some(FrameKind::Definition) {
            if let Some(&diagnostic) = self.body_member_errors.get(&ptr(&**m)) {
                self.note_failed(ctx.rec, m.start, m.end, false);
                return (Err(Stop::Fail(Some(diagnostic))), Vec::new());
            }
        }
        // the objects made while this member is evaluated, and not by a member it reads, are its
        // own: a name it binds to one of them is that object's own name (5.9)
        self.next_eval += 1;
        self.evals.push(self.next_eval);
        let out = self.eval_segments(m, ctx);
        self.evals.pop();
        out
    }

    fn eval_segments(&mut self, m: &Rc<Member>, ctx: &Ctx) -> (R<ObjId>, Bound) {
        let statement_ctx = self.statement_context(m, ctx);
        let ctx = statement_ctx.as_deref().unwrap_or(ctx);
        let mut val = NOTHING;
        let mut sel = false;
        let mut bound: Bound = Vec::new();
        let mut pipe_dependencies = Vec::new();
        for (k, seg) in m.segments.iter().enumerate() {
            let piped = if k > 0 { Some((val, sel)) } else { None };
            let segment_ctx = Self::segment_context(ctx, k);
            match self.eval_segment(seg, &segment_ctx, piped, &pipe_dependencies, m) {
                Ok((v, s)) => {
                    val = v;
                    sel = s;
                }
                Err(Stop::Fail(d)) => {
                    (val, sel) = self.handle_segment_fail(ctx, &segment_ctx, seg, k, piped, &pipe_dependencies, d, val);
                }
                Err(Stop::LocalRef) if self.local_ref_is_own_level(m, seg, k, ctx) => {
                    return (Err(Stop::OwnLevel), bound);
                }
                Err(other) => return (Err(other), bound),
            }
            pipe_dependencies = segment_ctx.reference_dependencies.borrow().clone();
            if !m.binds.is_empty() {
                self.bind_segment_handles(m, seg, k, ctx, &pipe_dependencies, &mut val, &mut bound);
            }
        }
        if ctx.nested.is_some() {
            ctx.depend_on(&pipe_dependencies);
        }
        if let ObjData::Failed(d) = self.o(val) {
            return (Err(Stop::Fail(*d)), bound);
        }
        (Ok(val), bound)
    }

    #[inline(never)]
    fn statement_context(&self, m: &Member, ctx: &Ctx) -> Option<Box<Ctx>> {
        let recursive_selection = ctx.recursive_selection || self.writes_recursive_selection(m, ctx);
        let written_selection = ctx.written_selection || self.writes_selection(m, ctx);
        if recursive_selection != ctx.recursive_selection || written_selection != ctx.written_selection {
            let mut next = Box::new(ctx.clone());
            next.recursive_selection = recursive_selection;
            next.written_selection = written_selection;
            Some(next)
        } else {
            None
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn handle_segment_fail(
        &mut self,
        ctx: &Ctx,
        segment_ctx: &Ctx,
        seg: &Segment,
        k: usize,
        piped: Option<(ObjId, bool)>,
        pipe_dependencies: &[ObjId],
        d: Option<DiagId>,
        val: ObjId,
    ) -> (ObjId, bool) {
        self.note_failed(ctx.rec, seg.start, seg.end, false);
        let out = seg
            .call
            .as_ref()
            .and_then(|c| words().keyword(&self.kw(&c.kw, ctx.text)))
            .map(|s| s.output.clone())
            .unwrap_or_default();
        let piped_ok = piped.is_some_and(|(p, _)| !self.is_failed(p));
        if k > 0 && out == "pass" && piped_ok {
            // a segment that only adds facts keeps the handle (5.5)
            segment_ctx.depend_on(pipe_dependencies);
            (val, piped.is_some_and(|(_, s)| s))
        } else {
            (self.new_obj(ObjData::Failed(d)), false)
        }
    }

    #[inline(never)]
    fn local_ref_is_own_level(&self, m: &Member, seg: &Segment, k: usize, ctx: &Ctx) -> bool {
        // A role of this usage can be a selection scope too. It is empty in
        // another level, rather than a foreign role of a generation (10.3).
        ctx.body_scene.is_some()
            && (seg.call.as_ref().or_else(|| {
                m.segments.get(k + 1).filter(|next| next.piped).and_then(|next| next.call.as_ref())
            }))
            .is_some_and(|call| self.kw(&call.kw, ctx.text).starts_with("SELECT-"))
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn bind_segment_handles(
        &mut self,
        m: &Member,
        seg: &Segment,
        k: usize,
        ctx: &Ctx,
        pipe_dependencies: &[ObjId],
        val: &mut ObjId,
        bound: &mut Bound,
    ) {
        for b in m.binds.iter().filter(|b| b.after == k) {
            if self.is_empty_node(*val) {
                let diagnostic = self.err(
                    ctx,
                    codes::NAME_EMPTY_NODE,
                    "the empty node has no object handle and cannot be bound to a name (6.3)",
                    seg.start,
                );
                *val = self.new_obj(ObjData::Failed(Some(diagnostic)));
            }
            bound.push(((b.prefix, b.name.clone()), *val, pipe_dependencies.to_vec()));
            // a name of a member of a record or of a definition body, which other members can
            // use; one bound inside a `{…}` holds only there (6.7) and is no name for 5.9
            if ctx.nested.is_none() {
                self.note_named(*val);
            }
            if *val != NOTHING && *val != LEVEL && *val != OWNER {
                let nameable = matches!(
                    self.o(*val),
                    ObjData::Usage(_)
                        | ObjData::Bundle { .. }
                        | ObjData::Wire { .. }
                        | ObjData::Constraint(_)
                        | ObjData::Set(_)
                        | ObjData::Text { .. }
                        | ObjData::Prim { .. }
                        | ObjData::Annotation(_)
                        | ObjData::Point { .. }
                        | ObjData::SymbolPin { .. }
                        | ObjData::Symbol(_)
                        | ObjData::Style(_)
                        | ObjData::Definition(_)
                );
                if nameable && self.objs[val.0 as usize].name.is_empty() {
                    self.objs[val.0 as usize].name =
                        if b.prefix == '%' { b.name.clone() } else { format!("${}", b.name) };
                }
            }
        }
    }

    pub(crate) fn eval_segment(
        &mut self,
        seg: &Segment,
        ctx: &Ctx,
        piped: Option<(ObjId, bool)>,
        pipe_dependencies: &[ObjId],
        member: &Rc<Member>,
    ) -> R<(ObjId, bool)> {
        let mut args: Vec<ArgV> = Vec::new();
        if let Some((p, s)) = piped {
            args.push(ArgV {
                obj: p,
                dependencies: pipe_dependencies.to_vec(),
                role: None,
                role_quoted: false,
                sel: s,
                off: seg.start,
                explicit: false,
            });
        }
        let kw0 = seg.call.as_ref().map(|c| self.kw(&c.kw, ctx.text));
        let keeps_input = kw0.as_ref().is_some_and(|kw| self.modifier_keeps_input(kw));
        let mut input_error = None;
        for a in &seg.args {
            if let Some(k) = &kw0 {
                if matches!(k.as_str(), "DEFINE-SYMBOL" | "DEFINE-STYLE" | "DEFINE" | "USE-PACKAGE") {
                    // a definition body is encapsulated: it is not evaluated as statements here (5.4)
                    args.push(ArgV {
                        obj: NOTHING,
                        dependencies: Vec::new(),
                        role: a.role.clone(),
                        role_quoted: a.role_quoted,
                        sel: false,
                        off: a.start,
                        explicit: true,
                    });
                    continue;
                }
            }
            let arg_ctx = Self::segment_arg_context(ctx);
            let (obj, sel) = match self.eval_obj(&a.obj, &arg_ctx) {
                Ok(value) => value,
                Err(Stop::Fail(diagnostic)) if keeps_input => {
                    // Keep evaluating independent inputs once. A failed source or definition
                    // does not invalidate a modifier's existing target (5.5, 6.6).
                    input_error.get_or_insert(Stop::Fail(diagnostic));
                    (self.new_obj(ObjData::Failed(diagnostic)), false)
                }
                Err(error) => return Err(error),
            };
            args.push(ArgV {
                obj,
                dependencies: arg_ctx.reference_dependencies.borrow().clone(),
                role: a.role.clone(),
                role_quoted: a.role_quoted,
                sel,
                off: a.start,
                explicit: matches!(a.obj, ObjExpr::Set(_)),
            });
        }
        let Some(call) = &seg.call else {
            if args.len() == 1 {
                ctx.depend_on(&args[0].dependencies);
                return Ok((args[0].obj, args[0].sel));
            }
            return Ok((NOTHING, false));
        };
        let kw = self.kw(&call.kw, ctx.text);
        let call_ctx = self.prepare_segment_call(&kw, &mut args, seg, call, ctx)?;
        if kw == "USE-PACKAGE" {
            return Ok((NOTHING, false));
        }
        if keeps_input {
            self.keyword_with_recovery(&kw, args, seg, &call_ctx, member, input_error)
        } else {
            self.keyword(&kw, args, seg, &call_ctx, member)
        }
    }

    #[inline(never)]
    fn prepare_segment_call(
        &mut self,
        kw: &str,
        args: &mut [ArgV],
        seg: &Segment,
        call: &crate::syntax::Call,
        ctx: &Ctx,
    ) -> R<Box<Ctx>> {
        if !matches!(kw, "AS" | "ATTACH" | "WIRE") {
            for arg in args.iter() {
                if matches!(self.o(arg.obj), ObjData::EmptyNode { direct: true }) {
                    self.warn(
                        ctx,
                        codes::EMPTY_NODE_IGNORED,
                        "the empty node written directly counts as an empty set here (6.3)",
                        arg.off,
                    );
                }
            }
        }
        let call_ctx = self.language_call_context(ctx, args);
        let ctx = &call_ctx;
        if !ctx.in_symbol()
            && !matches!(
                kw,
                "ADD-TO" | "REMOVE-FROM" | "DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE" | "USE-PACKAGE"
            )
        {
            // A later selection edit turns a plain set into a rule input (10.4).
            // Settle those edits before choosing between immediate and deferred execution.
            for (index, arg) in args.iter_mut().enumerate() {
                if self.is_set(arg.obj) && !self.is_lazy(arg.obj) {
                    if matches!(kw, "ROUTE-NET" | "UNROUTE-NET") && !ctx.frame_generated() {
                        self.routing_input(arg.obj, seg.start, index, ctx)?;
                    } else if self.record_languages(ctx) != crate::host::language::Languages::ALL {
                        // Language reach depends on all final members, not only selection edits (2.8).
                        self.constraint_input(arg.obj, seg.start, index, ctx)?;
                    } else {
                        self.rule_input(arg.obj, seg.start, index, ctx)?;
                    }
                    arg.sel |= self.is_lazy(arg.obj);
                }
            }
        }
        if !kw.starts_with("SELECT-")
            && !matches!(
                kw,
                "UNION" | "ADD-TO" | "REMOVE-FROM" | "DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE" | "USE-PACKAGE"
            )
            && !self.rule_reaches(ctx, args.iter().map(|a| a.obj))
        {
            return Err(Stop::OwnLevel);
        }
        if args.iter().any(|arg| !self.language_reaches_object(arg.obj, ctx)) {
            return Err(Stop::Language);
        }
        if args.iter().all(|arg| !self.is_lazy(arg.obj))
            && !self.language_inputs_reach(ctx, ctx.scene.map_or(3, |scene| self.scenes[scene].phase))
        {
            return Err(Stop::Language);
        }
        let independent_args = words().keyword(kw).is_some_and(|signature| {
            matches!(&signature.positions, crate::words::Positions::List(slots) if slots.len() == 1 && matches!(slots[0].takes, Takes::One | Takes::Shape))
        });
        if args.len() == 1 || !independent_args {
            for arg in args.iter() {
                ctx.depend_on(&arg.dependencies);
            }
        }
        self.check_segment_keyword(kw, call, ctx)?;
        Ok(call_ctx)
    }

    #[inline(never)]
    fn segment_context(ctx: &Ctx, k: usize) -> Box<Ctx> {
        Box::new(ctx.in_segment(k))
    }

    #[inline(never)]
    fn segment_arg_context(ctx: &Ctx) -> Box<Ctx> {
        Box::new(ctx.with_dependencies(&[]))
    }

    // Keep the additional context off the recursive symbol-expansion stack. This also
    // snapshots inputs of unqualified records, which can depend on qualified ones.
    #[inline(never)]
    fn language_call_context(&self, ctx: &Ctx, args: &[ArgV]) -> Box<Ctx> {
        let mut call_ctx = Box::new(ctx.clone());
        call_ctx.language_inputs = args.iter().map(|arg| arg.obj).collect();
        call_ctx
    }

    /// Only static errors from this exact ordinary-definition node are shared across uses.
    pub(crate) fn reported_body_error<T>(&self, node: &T, ctx: &Ctx) -> Option<DiagId> {
        if ctx.frame_kind() == Some(FrameKind::Definition) {
            self.body_errors.get(&ptr(node)).copied()
        } else {
            None
        }
    }

    // Keep diagnostic formatting out of the recursive evaluation frame.
    #[inline(never)]
    pub(super) fn check_segment_keyword(&mut self, kw: &str, call: &crate::syntax::Call, ctx: &Ctx) -> R<()> {
        // a keyword is one of the version of the file it is written in (16.1)
        let version = self.version_of(Some(self.source_unit(ctx)));
        if !words().is_keyword_in(kw, &version) {
            if let Some(diagnostic) = self.reported_body_error(call, ctx) {
                return Err(Stop::Fail(Some(diagnostic)));
            }
            let written = call.kw.clone();
            let fu = self.file_unit(ctx.text);
            let mut known: Vec<String> = words().keywords_in(&version).map(|k| k.name.clone()).collect();
            if let Some(f) = fu {
                known.extend(self.units[f].aliases.keys().filter_map(|a| a.strip_prefix('@').map(String::from)));
            }
            if let Some(f) = fu {
                if let Some(src) = self.units[f].alias_rejected.get(&format!("@{written}")).cloned() {
                    return self.fail(
                        ctx,
                        codes::KEYWORD_ALIAS_ORIGINAL_NOT_STANDARD, format!("unknown keyword @{written}: the original of this alias in alias package {src} is not a standard keyword, so it is not used (16.5)"),
                        call.start,
                    );
                }
            }
            // a keyword that a later version adds
            if let Some(since) = words().keyword(kw).and_then(|k| k.since.clone()) {
                if crate::interp::unit::version_key(&since) > crate::interp::unit::version_key(&version) {
                    let msg = format!("unknown keyword @{written}: the language {since} adds it, and this file is of {version} (16.1)");
                    return self.fail(ctx, codes::KEYWORD_UNKNOWN, msg, call.start);
                }
            }
            let pre = known
                .iter()
                .filter(|k| written.starts_with(k.as_str()) && written.len() > k.len())
                .max_by_key(|k| k.len())
                .cloned();
            if let Some(pre) = pre {
                return self.fail(
                    ctx,
                    codes::KEYWORD_UNKNOWN_MISSING_SPACE,
                    format!("unknown keyword @{written}: is a space missing after `@{pre}`? (16.5)"),
                    call.start,
                );
            }
            let close = closest(kw, words().keywords_in(&version).map(|k| k.name.as_str()));
            let mut msg = format!("unknown keyword @{written}");
            if let Some(r) = words().removed_in(kw, &version).next() {
                let msg = format!("unknown keyword @{written}: a file of {version} no longer has it, the last version with it is {} ({})", r.until, r.see);
                return self.fail(ctx, codes::KEYWORD_UNKNOWN, msg, call.start);
            }
            if let Some(c) = close {
                msg.push_str(&format!(", did you mean @{c}?"));
            }
            if !written.is_ascii() {
                msg.push_str(" Is an alias package not loaded?");
            }
            msg.push_str(" (16.4)");
            return self.fail(ctx, codes::KEYWORD_UNKNOWN, msg, call.start);
        }
        if matches!(kw, "VERSION" | "PACKAGE" | "ALIAS" | "DEVICE" | "USE-ALIASES" | "USE-PACKAGE") {
            if kw == "USE-PACKAGE" {
                return Ok(()); // handled when reading (16.2)
            }
            if let Some(diagnostic) = self.reported_body_error(call, ctx) {
                return Err(Stop::Fail(Some(diagnostic)));
            }
            return self.fail(
                ctx,
                codes::KEYWORD_HEADER_ONLY,
                format!("@{kw} is written only in the header record (2.8)"),
                call.start,
            );
        }
        Ok(())
    }

    // ------------------------------------------------------------------ objects (5.1, 6.x)

    pub(crate) fn eval_obj(&mut self, e: &ObjExpr, ctx: &Ctx) -> R<(ObjId, bool)> {
        match e {
            ObjExpr::Point(p) => Ok((self.make_point(p, ctx)?, false)),
            ObjExpr::Set(s) => self.make_set(s, ctx),
            ObjExpr::Ref(r) => self.resolve_ref(r, ctx),
        }
    }

    fn make_point(&mut self, e: &Point, ctx: &Ctx) -> R<ObjId> {
        let x = self.coord(&e.x, ctx, e.start)?;
        let y = self.coord(&e.y, ctx, e.start)?;
        let local = ctx.in_symbol();
        if local && (x.is_none() || y.is_none()) {
            return self.fail(
                ctx,
                codes::POINT_IN_SYMBOL_FREE_COORDINATE,
                "a point in a symbol body has numbers on both axes (9.2.1)",
                e.start,
            );
        }
        let n = usize::from(x.is_some()) + usize::from(y.is_some());
        if ctx.scene.is_some() && !local && self.facts_over(n) {
            return Err(Stop::Fail(Some(self.facts_error(ctx, e.start, n))));
        }
        let p = self.new_obj(ObjData::Point { x, y, local });
        if let (Some(s), false) = (ctx.scene, local) {
            self.scene_add_point(s, p, ctx.pos.clone(), ctx);
            self.note_birth(s, p, ctx, e.start, None);
        }
        Ok(p)
    }

    pub(super) fn coord(&mut self, v: &Coord, ctx: &Ctx, off: usize) -> R<Option<f64>> {
        match v {
            Coord::Free => Ok(None),
            Coord::Num(x) => self.coordinate_within(*x, ctx, off).map(Some),
            Coord::Hole(name) => match self.hole_value(name, ctx, off)? {
                None => Ok(None),
                Some(Lit::Num(x)) => self.coordinate_within(x, ctx, off).map(Some),
                Some(_) => self.fail(
                    ctx,
                    codes::PARAM_HOLE_NOT_NUMBER,
                    format!("?{name} is not a number and cannot be a coordinate"),
                    off,
                ),
            },
        }
    }

    /// A coordinate written in a point or in PLACE, or an error at `off` when it lies past
    /// [`MOST_COORDINATE`] (1.6).
    pub(super) fn coordinate_within(&mut self, x: f64, ctx: &Ctx, off: usize) -> R<f64> {
        if x.abs() <= MOST_COORDINATE {
            return Ok(x);
        }
        self.fail(
            ctx,
            codes::COORDINATE_TOO_LARGE,
            format!("the coordinate {x} lies past this implementation's limit of {MOST_COORDINATE_TEXT} units from 0, and the statement fails (1.6)"),
            off,
        )
    }

    /// A length written in a statement, such as a bound of DISTANCE, or an error at `off` when it
    /// is longer than [`MOST_COORDINATE`] (1.6). `what` names it, as `min=2000000 of DISTANCE`.
    pub(super) fn length_within(&mut self, what: &str, x: f64, ctx: &Ctx, off: usize) -> R<f64> {
        if x.abs() <= MOST_COORDINATE {
            return Ok(x);
        }
        self.fail(
            ctx,
            codes::LENGTH_TOO_LARGE,
            format!("{what} is longer than this implementation's limit of {MOST_COORDINATE_TEXT} units, and the statement fails (1.6)"),
            off,
        )
    }

    fn hole_value(&mut self, name: &str, ctx: &Ctx, off: usize) -> R<Option<Lit>> {
        let fr = match &ctx.frame {
            Some(f) if f.borrow().kind == FrameKind::Definition => f.clone(),
            _ => {
                return self.fail(
                    ctx,
                    codes::REF_HOLE_OUTSIDE_DEFINITION,
                    format!("?{name} is written only in the body of an ordinary definition (6.10)"),
                    off,
                )
            }
        };
        let v = fr.borrow().param(name).cloned();
        if v.is_none() {
            if let Some(definition) = fr.borrow().definition {
                if let Some(diagnostic) = self.body_parameter_errors.get(&(definition, name.to_string())) {
                    return Err(Stop::Fail(Some(*diagnostic)));
                }
            }
        }
        match v {
            Some(v) => Ok(v),
            None => {
                self.fail(ctx, codes::REF_HOLE_NOT_A_PARAM, format!("?{name} is not in the parameter list (6.10)"), off)
            }
        }
    }

    #[inline(never)]
    fn set_member_context(ctx: &Ctx, nested: &super::ctx::NestedRef, start: usize, k: usize) -> Box<Ctx> {
        let mut sub = Box::new(ctx.clone());
        sub.reference_dependencies = Default::default();
        sub.nested = Some(nested.clone());
        sub.pos = {
            let mut p = ctx.pos.clone();
            p.push(PosElem::Tag("s"));
            p.push(PosElem::Int(start as i64));
            p.push(PosElem::Int(k as i64));
            p
        };
        sub
    }

    pub(crate) fn make_set(&mut self, e: &Rc<SetExpr>, ctx: &Ctx) -> R<(ObjId, bool)> {
        let mut items: Vec<(ObjId, bool)> = Vec::new();
        let mut item_dependencies = Vec::new();
        let nested: super::ctx::NestedRef = Rc::new(RefCell::new(super::ctx::NestedNames::within(ctx.nested.as_ref())));
        let mut lazy = false;
        // names bound inside a nested set are local to it (D4)
        for (k, m) in e.members.iter().enumerate() {
            for b in &m.binds {
                nested
                    .borrow_mut()
                    .insert((b.prefix, b.name.clone()), Nested::Member(MemberRef { rec: ctx.rec, m: m.clone() }, k));
            }
        }
        self.register_place_nested(e, ctx, &nested);
        for (k, m) in e.members.iter().enumerate() {
            if ctx.frame_kind() == Some(FrameKind::Definition) {
                if let Some(&diagnostic) = self.body_member_errors.get(&ptr(&**m)) {
                    self.note_failed(ctx.rec, m.start, m.end, false);
                    let failed = self.new_obj(ObjData::Failed(Some(diagnostic)));
                    items.push((failed, false));
                    item_dependencies.push(Vec::new());
                    continue;
                }
            }
            if let Some(err) = &m.error {
                self.err(ctx, err.code, err.message.clone(), m.error_pos);
                self.note_failed(ctx.rec, m.start, m.end, false);
                let f = self.new_obj(ObjData::Failed(None));
                items.push((f, false));
                item_dependencies.push(Vec::new());
                continue;
            }
            let sub = Self::set_member_context(ctx, &nested, e.start, k);
            if m.segments.len() == 1 && m.segments[0].call.is_none() && m.bind().is_none() {
                for a in &m.segments[0].args {
                    let arg_ctx = Self::segment_arg_context(&sub);
                    let (obj, _sel) = match self.eval_obj(&a.obj, &arg_ctx) {
                        Ok(v) => v,
                        Err(Stop::Fail(d)) => (self.new_obj(ObjData::Failed(d)), false),
                        Err(Stop::LocalRef) if ctx.body_scene.is_some() => continue,
                        Err(o) => return Err(o),
                    };
                    if self.is_empty_node(obj) {
                        if matches!(self.o(obj), ObjData::EmptyNode { direct: true }) {
                            self.warn(
                                ctx,
                                codes::EMPTY_NODE_IGNORED,
                                "the empty node written directly is not a set member (6.3)",
                                a.start,
                            );
                        }
                        continue;
                    }
                    lazy = lazy || self.is_lazy(obj);
                    items.push((obj, !matches!(a.obj, ObjExpr::Set(_))));
                    item_dependencies.push(arg_ctx.reference_dependencies.borrow().clone());
                }
                continue;
            }
            let obj = match self.nested_member(m, &sub, &nested) {
                Ok(v) => v,
                Err(Stop::Fail(d)) => self.new_obj(ObjData::Failed(d)),
                Err(Stop::OwnLevel) if ctx.body_scene.is_some() => continue,
                Err(o) => return Err(o),
            };
            if self.is_empty_node(obj) {
                continue;
            }
            lazy = lazy || self.is_lazy(obj);
            items.push((obj, false));
            item_dependencies.push(sub.reference_dependencies.borrow().clone());
        }
        self.check_closing(ctx, e.start)?;
        // sets nested through names count as written ones do (1.6)
        let most = crate::syntax::NESTING_LIMIT;
        if self.deepest_set(&items) as usize >= most {
            return self.fail(
                ctx,
                codes::NESTING_TOO_DEEP,
                format!("sets and arrays nest more than {most} deep, a limit of this implementation; the member fails (1.6)"),
                e.start,
            );
        }
        let mut sd = SetData::plain(items, true);
        sd.reach_site = Some(Rc::new(ctx.clone()));
        sd.item_dependencies = item_dependencies;
        if ctx.scene.is_some() && ctx.frame.is_none() {
            sd.writer = Some(ctx.unit);
        }
        let s = self.new_obj(ObjData::Set(Box::new(sd)));
        self.note_made(s, ctx, e.start);
        Ok((s, lazy))
    }

    pub(crate) fn nested_member(&mut self, m: &Rc<Member>, ctx: &Ctx, nested: &super::ctx::NestedRef) -> R<ObjId> {
        let fkey = ctx.frame.as_ref().map(|f| Rc::as_ptr(f) as usize).unwrap_or(0);
        let key = (ptr(&**m), fkey, ctx.scene);
        if let Some((v, dependencies)) = self.nested_memo.get(&key) {
            ctx.depend_on(dependencies);
            return v.clone();
        }
        let (r, bound) = self.eval_member(m, ctx);
        for ((p, n), v, dependencies) in bound {
            nested.borrow_mut().insert((p, n), Nested::Val(v, dependencies));
        }
        let r = match r {
            Err(Stop::LocalRef) | Err(Stop::OwnLevel) | Err(Stop::NoCircuit) | Err(Stop::Language) => return r,
            other => other,
        };
        self.nested_memo.insert(key, (r.clone(), ctx.reference_dependencies.borrow().clone()));
        r
    }

    #[inline(never)]
    pub(super) fn missing_reference<T>(&mut self, e: &Ref, ctx: &Ctx) -> R<T> {
        let name = e.name.clone().unwrap_or_default();
        let u = self.name_unit(ctx);
        if e.prefix == '$' {
            self.hint_standard_name(&name, ctx, e.start);
        }
        if let Some(gone) = (e.prefix == '$').then(|| self.missing_from_reference(&name, u)).flatten() {
            return self.fail_not_found(
                ctx,
                codes::REF_MISSING_FROM_PACKAGE, format!("${name} cannot be found: it is in package {gone}, and the {gone} in effect here does not have it (dropped, replaced, or its reference failed); this statement fails (16.2)"),
                e.start,
                &e.text(),
            );
        }
        let close = {
            let mut names: Vec<String> =
                self.units[ctx.unit].names.keys().filter(|(p, _)| *p == e.prefix).map(|(_, n)| n.clone()).collect();
            // in name order, not the map's: of names equally close the first is named
            names.sort_unstable();
            closest(&name, names.iter().map(String::as_str))
        };
        let hint = close.map(|c| format!(", did you mean {}{c}?", e.prefix)).unwrap_or_default();
        let msg = format!("{}{name} cannot be found{hint} (6.6)", e.prefix);
        self.fail_not_found(ctx, codes::REF_NOT_FOUND, msg, e.start, &e.text())
    }

    pub(crate) fn resolve_ref(&mut self, e: &Ref, ctx: &Ctx) -> R<(ObjId, bool)> {
        if let Some(diagnostic) = self.reported_body_error(e, ctx) {
            return Err(Stop::Fail(Some(diagnostic)));
        }
        let mut sel = false;
        let mut obj;
        if e.prefix == '?' {
            obj = self.resolve_hole(e, ctx)?;
            if self.is_empty_node(obj) {
                obj = self.new_obj(ObjData::EmptyNode { direct: false });
            }
            sel = ctx.frame.as_ref().is_some_and(|f| f.borrow().selected);
        } else if e.prefix == '#' || e.prefix == '&' {
            obj = self.resolve_host(e, ctx)?;
        } else if let Some(n) = e.number {
            obj = self.resolve_number(n, e, ctx)?;
        } else {
            let name = e.name.clone().unwrap_or_default();
            let found = self.lookup(e.prefix, &name, ctx);
            let external = matches!(&found, Some(Found::Binding(_)));
            match found {
                Some(Found::NoOuter) => {
                    // in an ordinary definition's body this was reported once at the definition; each
                    // expansion just leaves the statement out (6.9, M5)
                    let d = self.body_errors.get(&(ptr(e))).copied();
                    let d = match d {
                        Some(d) => d,
                        None => {
                            let (code, msg) = no_outer_message(e);
                            self.err(ctx, code, msg, e.start)
                        }
                    };
                    return Err(Stop::Fail(Some(d)));
                }
                None => return self.missing_reference(e, ctx),
                Some(Found::Nested(Nested::Member(m, k))) => {
                    let nested = ctx.nested.clone().unwrap();
                    let last = self.forced(e.start, ctx, |s| s.nested_member(&m.m, ctx, &nested))?;
                    let _ = k;
                    let hit = nested.borrow().get(&(e.prefix, name.clone()));
                    obj = match hit {
                        Some(Nested::Val(v, dependencies)) => {
                            ctx.depend_on(&dependencies);
                            v
                        }
                        _ => last,
                    };
                }
                Some(Found::Nested(Nested::Val(v, dependencies))) => {
                    ctx.depend_on(&dependencies);
                    obj = v;
                }
                Some(f) => obj = self.binding_value(&f, ctx)?,
            }
            if obj == NOTHING {
                return self.fail(ctx, codes::REF_NO_OBJECT, format!("{}{name} produces no object", e.prefix), e.start);
            }
            if let Some(d) = self.failed_obj(obj) {
                let msg = format!("{}{name} failed", e.prefix);
                let id = self.err_cause(ctx, codes::REF_FAILED, msg, e.start, d);
                return Err(Stop::Fail(Some(id)));
            }
            if external && ctx.in_symbol() && self.forbidden_body_scene_value(e.prefix, obj) {
                return self.fail(ctx, codes::DEFINE_BODY_SCENE_REF,
                    format!("{} refers to an object of the drawing level; scene objects enter a definition body through roles (6.9)",e.text()), e.start);
            }
            sel = self.is_lazy(obj);
        }
        if !self.language_reaches_object(obj, ctx) {
            return Err(Stop::Language);
        }
        if self.foreign_body_object(obj, ctx) {
            return Err(Stop::LocalRef);
        }
        if let Some(places) = &e.places {
            obj = self.member_places(obj, places, e.start, ctx)?;
            sel = false;
        }
        for p in &e.path {
            obj = self.subobject(obj, p, ctx, e)?;
            if !self.language_reaches_object(obj, ctx) {
                return Err(Stop::Language);
            }
        }
        if e.prefix == '#' && e.path.first().is_some_and(|p| p.sep == Sep::Term) {
            self.note_terminal_ref(ctx, e, obj);
        }
        Ok((obj, sel))
    }

    #[inline(never)]
    fn resolve_hole(&mut self, e: &Ref, ctx: &Ctx) -> R<ObjId> {
        let fk = ctx.frame_kind();
        let Some(name) = &e.name else {
            if fk == Some(FrameKind::Definition) {
                if let Some(usage) = ctx.frame_usage() {
                    return Ok(usage);
                }
            }
            if fk != Some(FrameKind::Symbol) {
                return self.fail(
                    ctx,
                    codes::REF_BARE_HOLE_OUTSIDE_SYMBOL,
                    "a bare `?` is written only in a general definition body or a symbol body (9.4, 13.3)",
                    e.start,
                );
            }
            return Ok(OWNER);
        };
        if fk != Some(FrameKind::Definition) {
            return self.fail(
                ctx,
                codes::REF_HOLE_OUTSIDE_DEFINITION,
                format!("?{name} is written only in the body of an ordinary definition (6.10)"),
                e.start,
            );
        }
        let fr = ctx.frame.clone().unwrap();
        let (role, is_param) = {
            let f = fr.borrow();
            (f.role(name), f.param(name).is_some())
        };
        if let Some(r) = role {
            return Ok(r);
        }
        if is_param {
            return self.fail(
                ctx,
                codes::REF_HOLE_PARAM_AS_OBJECT,
                format!("?{name} is a parameter and is written only where a literal goes (6.10)"),
                e.start,
            );
        }
        self.fail(
            ctx,
            codes::REF_HOLE_UNKNOWN,
            format!("?{name} is not in the role list or the parameter list (6.10)"),
            e.start,
        )
    }

    #[inline(never)]
    fn resolve_host(&mut self, e: &Ref, ctx: &Ctx) -> R<ObjId> {
        if e.prefix == '&' && e.name.is_none() {
            return Ok(self.new_obj(ObjData::EmptyNode { direct: true }));
        }
        if ctx.frame_kind() == Some(FrameKind::Definition) && e.is_bare_level() {
            return Ok(LEVEL);
        }
        if matches!(ctx.frame_kind(), Some(FrameKind::Definition) | Some(FrameKind::Symbol)) {
            return self.fail(
                ctx,
                codes::REF_HOST_IN_BODY,
                "a definition body cannot reference host objects; they come in through roles (6.9)",
                e.start,
            );
        }
        if e.is_bare_level() {
            return Ok(LEVEL);
        }
        let Some(scene) = ctx.scene else {
            // only a package reads statements without a scene: an included file's records are read in
            // the level that includes it (6.1)
            debug_assert_eq!(self.units[ctx.unit].kind, UnitKind::Package);
            return self.fail(
                ctx,
                codes::REF_HOST_IN_PACKAGE,
                "a package has no circuit of its own: statements that name host objects fail (16.2)",
                e.start,
            );
        };
        if self.units[ctx.unit].level != Some(self.scenes[scene].level) && !ctx.scope_in {
            return Err(Stop::LocalRef);
        }
        // the names one at a time, so that the first that names nothing ends the reference before
        // the rest of a range are made (6.11)
        let mut names: Box<dyn Iterator<Item = Option<String>> + '_> = Box::new(std::iter::once(e.name.clone()));
        let mut group = false;
        if let (Some(sub), Some(n)) = (&e.sub, &e.name) {
            match sub.single() {
                None => {
                    names = Box::new(sub.iter().map(move |k| Some(format!("{n}{}", sub.text(k)))));
                    group = true;
                }
                Some(k) => names = Box::new(std::iter::once(Some(format!("{n}{}", sub.text(k))))),
            }
        }
        let mut objs = Vec::new();
        for nm in names {
            let o = if e.prefix == '#' {
                match &nm {
                    None => self.scenes[scene].levelobj,
                    Some(n) => match self.scene_inst(scene, n) {
                        Some(o) => o,
                        None => {
                            return self.fail_not_found(
                                ctx,
                                codes::REF_NO_INSTANCE,
                                format!("this level has no instance {n} (6.3)"),
                                e.start,
                                &e.text(),
                            )
                        }
                    },
                }
            } else {
                let n = nm.unwrap_or_default();
                match self.scene_net(scene, &n) {
                    Some(o) => o,
                    None => {
                        return self.fail_not_found(
                            ctx,
                            codes::REF_NO_NET,
                            format!("this level has no net {n} (6.3)"),
                            e.start,
                            &e.text(),
                        )
                    }
                }
            };
            objs.push(o);
        }
        self.note_ref(ctx, e, scene, &objs);
        if group {
            let sd = SetData::plain(objs.into_iter().map(|o| (o, true)).collect(), false);
            return Ok(self.new_obj(ObjData::Set(Box::new(sd))));
        }
        Ok(objs[0])
    }

    /// Note a resolved host reference for tools (`HostRef`): where its name is written and the
    /// instances or nets it reaches.
    fn note_ref(&mut self, ctx: &Ctx, e: &Ref, scene: SceneId, objs: &[ObjId]) {
        let Some(rec) = ctx.rec else { return };
        let Some(loc) = self.rec_loc(Some(rec), e.start) else { return };
        // the prefix and the name, up to the `:` of a path outside quotes
        let mut len = 0u32;
        let mut quoted = false;
        for &c in char_span(&self.record_chars(rec), e.start, e.end) {
            if c == '"' {
                quoted = !quoted;
            }
            if c == ':' && !quoted && len > 0 {
                break;
            }
            len += 1;
        }
        let level = self.scenes[scene].level;
        for &o in objs {
            let target = match self.o(o) {
                ObjData::Inst { idx, .. } => RefTarget::Instance(*idx),
                ObjData::Net { key, .. } => RefTarget::Net(key.clone()),
                _ => continue,
            };
            let r = HostRef { loc: loc.clone(), len, level, target };
            if self.refs_seen.insert(r.clone()) {
                self.refs.push(r);
            }
        }
    }

    /// Note that the text `start..end` of a record does not take effect (`FailedSpan`): it failed,
    /// or with `conflict` it lost a conflict (8.5). Surrounding blanks are left out.
    pub(crate) fn note_failed(&mut self, rec: Option<RecId>, start: usize, end: usize, conflict: bool) {
        let Some(rec) = rec else { return };
        let text = self.record_chars(rec);
        let (mut a, mut b) = (start.min(text.len()), end.min(text.len()));
        while a < b && text[a].is_whitespace() {
            a += 1;
        }
        while b > a && text[b - 1].is_whitespace() {
            b -= 1;
        }
        if a == b {
            return;
        }
        let f = FailedSpan { start: self.recs[rec].loc(a), end: self.recs[rec].loc(b - 1), conflict };
        if self.failed_seen.insert(f.clone()) {
            self.failed_spans.push(f);
        }
    }

    /// Note that the statement written at `off` does not take effect: the innermost segment of the
    /// record around it, or the statement when the place is outside its segments.
    pub(crate) fn note_failed_at(&mut self, rec: Option<RecId>, off: usize, conflict: bool) {
        let Some(r) = rec else { return };
        let ast = self.parse(r);
        let found = ast.body.as_ref().and_then(|b| innermost(b, off));
        if let Some((a, b)) = found {
            self.note_failed(rec, a, b, conflict);
        }
    }

    /// Note the nets a terminal reference such as `#M1:d` reaches, for tools (`HostRef`). The place
    /// runs from the `#` to the end of the terminal, so it covers the instance's name as well.
    fn note_terminal_ref(&mut self, ctx: &Ctx, e: &Ref, obj: ObjId) {
        let (Some(rec), Some(scene)) = (ctx.rec, ctx.scene) else { return };
        let Some(loc) = self.rec_loc(Some(rec), e.start) else { return };
        // up to the `::` of a further path, outside quotes
        let mut len = 0u32;
        let mut quoted = false;
        let mut colons = 0;
        for &c in char_span(&self.record_chars(rec), e.start, e.end) {
            if c == '"' {
                quoted = !quoted;
            }
            if c == ':' && !quoted {
                colons += 1;
                if colons == 2 {
                    break;
                }
            }
            len += 1;
        }
        let reached: Vec<ObjId> = match self.o(obj) {
            ObjData::Set(s) => s.items.iter().map(|(o, _)| *o).collect(),
            _ => vec![obj],
        };
        let mut nets = Vec::new();
        for o in reached {
            match self.o(o) {
                ObjData::Term { .. } => nets.extend(self.term_nets(scene, o)),
                ObjData::Net { .. } => nets.push(o),
                _ => {}
            }
        }
        let level = self.scenes[scene].level;
        for n in nets {
            let ObjData::Net { key, .. } = self.o(n) else { continue };
            let r = HostRef { loc: loc.clone(), len, level, target: RefTarget::Net(key.clone()) };
            if self.refs_seen.insert(r.clone()) {
                self.refs.push(r);
            }
        }
    }

    fn subobject(&mut self, obj: ObjId, p: &PathItem, ctx: &Ctx, e: &Ref) -> R<ObjId> {
        if let Some(cause) = self.failed_obj(obj) {
            let diagnostic =
                self.err_cause(ctx, codes::REF_FAILED, format!("{} failed", self.label(obj)), e.start, cause);
            return Err(Stop::Fail(Some(diagnostic)));
        }
        if matches!(self.o(obj), ObjData::Usage(_) | ObjData::NamedSubobject { .. }) {
            ctx.depend_on(&[obj]);
        }
        if self.is_set(obj)
            && p.sep == Sep::Sub
            && e.sub.is_none()
            && e.path.iter().all(|part| part.sub.is_none())
            && self.subobject_name(obj, &p.name, ctx) == "position"
        {
            return self.set_positions(obj, ctx, e.start);
        }
        if let ObjData::Set(s) = self.o(obj) {
            if !self.is_lazy(obj) && !s.explicit {
                // an expanded group: take the sub-object of each member (6.11)
                let members: Vec<ObjId> = s.items.iter().map(|(o, _)| *o).collect();
                let mut items = Vec::new();
                for o in members {
                    items.push((self.subobject(o, p, ctx, e)?, true));
                }
                return Ok(self.new_obj(ObjData::Set(Box::new(SetData::plain(items, false)))));
            }
        }
        if p.sep == Sep::Term {
            return self.terminal(obj, p, ctx, e);
        }
        let name = self.subobject_name(obj, &p.name, ctx);
        if name == "position" {
            return self.position_subobject(obj, ctx, e.start);
        }
        if name == "net" {
            if matches!(self.o(obj), ObjData::Term { .. }) {
                let Some(s) = ctx.scene else {
                    return self.fail(ctx, codes::REF_NO_CIRCUIT, "there is no circuit here", e.start);
                };
                return self.term_net(s, obj, ctx, e.start);
            }
            if matches!(self.o(obj), ObjData::NamedSubobject { .. } | ObjData::ScenePin { .. }) {
                let Some(scene) = ctx.scene else {
                    return self.fail(ctx, codes::REF_NO_CIRCUIT, "there is no circuit here", e.start);
                };
                return Ok(self.scene_named_subobject(scene, obj, &name, ctx, e.start));
            }
            let written = if p.name == "net" { "net".to_string() } else { format!("{} (net)", p.name) };
            let l = self.label(obj);
            let msg = format!("{l} has no sub-object {written} (6.5)");
            return self.fail_not_found(ctx, codes::REF_NO_SUBOBJECT, msg, e.start, &e.text());
        }
        if let ObjData::Usage(u) = self.o(obj) {
            if let Some(r) = u.role(&name) {
                return Ok(r);
            }
            if let Some(l) = u.local(&name) {
                if let Some(frame) = &u.frame {
                    if let Some(dependencies) = frame.borrow().local_dependencies.get(&name) {
                        ctx.depend_on(dependencies);
                    }
                }
                return Ok(l);
            }
        }
        let keyable = matches!(
            self.o(obj),
            ObjData::Inst { .. }
                | ObjData::Usage(_)
                | ObjData::Bundle { .. }
                | ObjData::Term { .. }
                | ObjData::ScenePin { .. }
                | ObjData::NamedSubobject { .. }
                | ObjData::Wire { .. }
                | ObjData::Prim { .. }
                | ObjData::Net { .. }
        );
        if keyable {
            let Some(s) = ctx.scene else {
                return self.fail(ctx, codes::REF_NO_CIRCUIT, "there is no circuit here", e.start);
            };
            if matches!(
                self.o(obj),
                ObjData::Inst { .. }
                    | ObjData::Usage(_)
                    | ObjData::Bundle { .. }
                    | ObjData::ScenePin { .. }
                    | ObjData::NamedSubobject { .. }
            ) {
                return Ok(self.scene_named_subobject(s, obj, &name, ctx, e.start));
            }
            return Ok(self.scene_keytext(s, obj, &name));
        }
        if obj == OWNER {
            return self.fail(
                ctx,
                codes::REF_OWNER_SUBOBJECT,
                "the `?` of a symbol is only an object of TEXT (13.3)",
                e.start,
            );
        }
        let written = if p.name == name { name.clone() } else { format!("{} ({name})", p.name) };
        let l = self.label(obj);
        let msg = format!("{l} has no sub-object {written} (6.5)");
        self.fail_not_found(ctx, codes::REF_NO_SUBOBJECT, msg, e.start, &e.text())
    }

    /// The name after `::`, read through the aliases of the file that writes it (6.5, 16.5): the
    /// standard names as written; on a usage its own role and local names, then the aliases scoped
    /// to its definition; then an alias of a standard sub-object name; otherwise the name itself.
    pub(crate) fn subobject_name(&mut self, obj: ObjId, name: &str, ctx: &Ctx) -> String {
        if words().is_subobject(name) {
            return name.to_string();
        }
        if matches!(self.o(obj), ObjData::Usage(_)) {
            let (own, scoped) = self.usage_subnames(obj, ctx.unit);
            if own.iter().any(|(n, _)| n == name) {
                return name.to_string();
            }
            if let Some((_, o)) = scoped.iter().find(|(a, _)| a == name) {
                return o.clone();
            }
        }
        let std = self.word(name, ctx.text);
        if words().is_subobject(&std) {
            std
        } else {
            name.to_string()
        }
    }

    /// What `::` reaches on a usage before its text keys (6.5, 16.5): its role and local names
    /// ("role name" or "local name"), and the aliases scoped to its definition of those names.
    pub(crate) fn usage_subnames(&mut self, obj: ObjId, u: UnitId) -> (Vec<(String, &'static str)>, Aliases) {
        let ud = self.usage(obj).clone();
        let dfn = ud.definition;
        let d = self.def(dfn).clone();
        let mut own: Vec<(String, &'static str)> = Vec::new();
        for n in ud.locals.iter().map(|(n, _)| n.clone()).chain(d.local_names()) {
            if !own.iter().any(|(x, _)| *x == n) {
                own.push((n, "local name"));
            }
        }
        for n in ud.roles.iter().map(|(n, _)| n.clone()).chain(d.roles.iter().map(|r| r.name.clone())) {
            if let Some(e) = own.iter_mut().find(|(x, _)| *x == n) {
                e.1 = "role name";
            } else {
                own.push((n, "role name"));
            }
        }
        let scoped: Vec<(String, String)> =
            self.scoped_for(u, dfn).into_iter().filter(|(_, o)| own.iter().any(|(n, _)| n == o)).collect();
        (own, scoped)
    }

    /// Why a text key cannot be used, or None (6.5, 13.3): it may not be spelled like a name that
    /// `::` finds before the text keys.
    pub(crate) fn key_clash(&mut self, key: &str, unit: UnitId, owner: Option<ObjId>) -> Option<(Code, String)> {
        if words().is_subobject(key) {
            return Some((
                codes::TEXT_KEY_STANDARD_SUBOBJECT,
                format!("a text key cannot be the standard sub-object name {key} (13.3)"),
            ));
        }
        if let Some(o) = owner {
            if matches!(self.o(o), ObjData::Usage(_)) {
                let (own, scoped) = self.usage_subnames(o, unit);
                let l = self.label(o);
                if let Some((_, what)) = own.iter().find(|(n, _)| n == key) {
                    return Some((codes::TEXT_KEY_LIKE_USAGE_NAME, format!("the text key {key} is spelled like a {what} of the usage {l}: `::` takes the {what} first and cannot reach this text (6.5, 13.3)")));
                }
                if let Some((_, orig)) = scoped.iter().find(|(a, _)| a == key) {
                    let what = own.iter().find(|(n, _)| n == orig).map(|(_, w)| *w).unwrap_or("name");
                    return Some((codes::TEXT_KEY_ALIAS_OF_USAGE_NAME, format!("the text key {key} is an alias of the {what} {orig} of the usage {l}: `::` takes the alias first and cannot reach this text (13.3, 16.5)")));
                }
            }
        }
        let std = self.word(key, unit);
        if std != key && words().is_subobject(&std) {
            return Some((codes::TEXT_KEY_ALIAS_OF_STANDARD_SUBOBJECT, format!("the text key {key} is an alias of the standard sub-object name {std}: `::` takes the alias first and cannot reach this text (13.3, 16.5)")));
        }
        None
    }

    fn terminal(&mut self, obj: ObjId, p: &PathItem, ctx: &Ctx, e: &Ref) -> R<ObjId> {
        let mut obj = obj;
        if obj == LEVEL {
            match ctx.scene {
                Some(s) => obj = self.scenes[s].levelobj,
                None => return self.fail(ctx, codes::REF_NO_CIRCUIT, "there is no circuit here", e.start),
            }
        }
        // the names one at a time, so that the first that names nothing ends the reference before
        // the rest of a range are made (6.11)
        let names: Box<dyn Iterator<Item = String> + '_> = match &p.sub {
            Some(sub) if sub.single().is_none() => {
                Box::new(sub.iter().map(move |k| format!("{}{}", p.name, sub.text(k))))
            }
            Some(sub) => Box::new(std::iter::once(format!("{}{}", p.name, sub.text(sub.single().unwrap())))),
            None => Box::new(std::iter::once(p.name.clone())),
        };
        let ok_owner = matches!(
            self.o(obj),
            ObjData::Usage(_) | ObjData::Inst { .. } | ObjData::Bundle { .. } | ObjData::LevelObj { .. }
        );
        if !ok_owner {
            let l = self.label(obj);
            return self.fail(ctx, codes::REF_NO_TERMINALS, format!("{l} has no terminals (6.4)"), e.start);
        }
        // a quoted terminal made only of digits is a number too, as an unquoted one is (6.4)
        let number = p.number.or_else(|| {
            let digits =
                p.quoted && p.sub.is_none() && !p.name.is_empty() && p.name.bytes().all(|b| b.is_ascii_digit());
            if digits {
                p.name.parse::<u32>().ok().filter(|n| *n > 0)
            } else {
                None
            }
        });
        // a number reaches a terminal by its place only, also a port named with digits, as in
        // `.subckt amp 3 1 2`, where `#X1:1` is the port named 3 (6.4)
        let by_place = number.is_some();
        let mut out = Vec::new();
        for nm in names {
            let t = match ctx.scene {
                Some(s) => self.scene_term(s, obj, (!by_place).then_some(nm.as_str()), number),
                None => None,
            };
            match t {
                Some(t) => out.push(t),
                None => {
                    let l = self.label(obj);
                    return self.fail_not_found(
                        ctx,
                        codes::REF_NO_TERMINAL,
                        format!("{l} has no terminal {nm} (6.4, 6.12)"),
                        e.start,
                        &e.text(),
                    );
                }
            }
        }
        if out.len() == 1 && p.sub.as_ref().is_none_or(|s| s.single().is_some()) {
            return Ok(out[0]);
        }
        let sd = SetData::plain(out.into_iter().map(|t| (t, true)).collect(), false);
        Ok(self.new_obj(ObjData::Set(Box::new(sd))))
    }

    fn local_member(&mut self, name: &str, ctx: &Ctx) -> R<ObjId> {
        let fr = ctx.frame.clone().unwrap();
        let members: Vec<_> =
            fr.borrow().local_members.iter().filter(|(n, _, _)| n == name).map(|(_, m, k)| (m.clone(), *k)).collect();
        let mut last = NOTHING;
        let mut seen = HashSet::new();
        for (member, k) in members {
            if !seen.insert(k) {
                continue;
            }
            last = self.forced(member.m.text_start(), ctx, |s| s.definition_member(&member.m, k, ctx))?;
            let frame = fr.borrow();
            if frame.local_bindings.get(name).is_some_and(|(first, _, valid)| *valid && *first <= k) {
                return Ok(frame.local(name).unwrap_or(last));
            }
        }
        let local = fr.borrow().local(name);
        Ok(local.unwrap_or(last))
    }

    // ------------------------------------------------------------------ objects to positions (5.2.1)

    /// Map written objects to signature positions: position name -> argument.
    pub(crate) fn map_args(
        &mut self,
        kw: &str,
        args: &[ArgV],
        seg: &Segment,
        ctx: &Ctx,
        positions: &[crate::words::PositionSpec],
    ) -> R<HashMap<String, ArgV>> {
        let mapped = self.map_args_inner(kw, args, seg, ctx, positions)?;
        self.remember_modifier_input(kw, &mapped, ctx);
        Ok(mapped)
    }

    fn map_args_inner(
        &mut self,
        kw: &str,
        args: &[ArgV],
        seg: &Segment,
        ctx: &Ctx,
        positions: &[crate::words::PositionSpec],
    ) -> R<HashMap<String, ArgV>> {
        let mut defs: Vec<&crate::words::PositionSpec> =
            positions.iter().filter(|p| matches!(p.takes, Takes::Def(_))).collect();
        let mut objs: Vec<ArgV> = args.to_vec();
        let mut mapped: HashMap<String, ArgV> = HashMap::new();
        if let Some(d0) = defs.first() {
            if d0.optional {
                let last_is_def = objs.last().is_some_and(|a| {
                    a.role.is_none() && {
                        let x = self.anon_def(a.obj);
                        matches!(self.o(x), ObjData::Definition(_) | ObjData::Symbol(_) | ObjData::Style(_))
                    }
                });
                if !last_is_def {
                    defs.clear(); // SELECT-USAGE may leave out its definition (10.1, TR3)
                }
            }
        }
        if let Some(d0) = defs.first() {
            if objs.is_empty() {
                return self.fail(
                    ctx,
                    codes::KEYWORD_DEFINITION_MISSING,
                    format!("the definition of @{kw} is written last (5.6)"),
                    seg.start,
                );
            }
            if seg.piped && objs.len() == 1 {
                return self.fail(
                    ctx,
                    codes::KEYWORD_DEFINITION_PIPED, format!("a definition cannot come down a pipe: the piped object fills the first position, and the definition of @{kw} is written after it (5.6)"),
                    seg.start,
                );
            }
            let last = objs.pop().unwrap();
            if last.role.is_some() {
                return self.fail(
                    ctx,
                    codes::KEYWORD_DEFINITION_HAS_ROLE,
                    "a definition is written last and carries no role (4.2 rule 7)",
                    last.off,
                );
            }
            mapped.insert(d0.name.clone(), last);
        }
        let rest: Vec<&crate::words::PositionSpec> =
            positions.iter().filter(|p| !matches!(p.takes, Takes::Def(_))).collect();
        let labeled = objs.iter().filter(|a| a.role.is_some()).count();
        if labeled > 0 && labeled != objs.len() {
            return self.fail(
                ctx,
                codes::ROLE_LABELS_MIXED,
                "label the roles of all objects or of none (4.2 rule 6)",
                seg.start,
            );
        }
        if labeled > 0 {
            for a in &objs {
                let r = a.role.clone().unwrap();
                // a quoted role is the name itself; an unquoted one may be an alias of the slot name (16.5)
                let role = if a.role_quoted { r.clone() } else { self.word(&r, ctx.text) };
                if !rest.iter().any(|p| p.name == role) {
                    let more = if !a.role_quoted && !r.is_ascii() { "; is an alias package not loaded?" } else { "" };
                    return self.fail(
                        ctx,
                        codes::KEYWORD_UNKNOWN_POSITION,
                        format!("@{kw} has no position {r}{more} (5.3)"),
                        a.off,
                    );
                }
                if mapped.contains_key(&role) {
                    return self.fail(
                        ctx,
                        codes::KEYWORD_POSITION_LABELLED_TWICE,
                        format!("role {role} is labelled more than once (4.2 rule 6)"),
                        a.off,
                    );
                }
                mapped.insert(role, a.clone());
            }
            for p in &rest {
                if !mapped.contains_key(&p.name) && !p.optional {
                    return self.fail(
                        ctx,
                        codes::KEYWORD_POSITION_NOT_FILLED,
                        format!("the {} of @{kw} is not filled (5.3)", p.name),
                        seg.start,
                    );
                }
            }
            return Ok(mapped);
        }
        // 5.2.1 rule 2: a single set object is unpacked one level
        let mut unpacked_from: Option<ArgV> = None;
        let total = objs.len() + usize::from(!defs.is_empty());
        let constraint_items = ConstraintKind::parse(kw).is_some();
        let phase = ctx.scene.map_or(3, |s| self.scenes[s].phase.max(3));
        if total == 1
            && kw != "TABLE"
            && objs.len() == 1
            && self.is_set(objs[0].obj)
            && (!self.is_lazy(objs[0].obj) || (constraint_items && phase >= 7))
        {
            let a = objs[0].clone();
            let items: Vec<(InputMember, bool)> = if constraint_items {
                self.written_input_items(ctx.scene.unwrap(), a.obj, phase, ctx)
                    .into_iter()
                    .map(|m| (m, false))
                    .collect()
            } else if matches!(self.set(a.obj).kind, SetKind::Constraints { .. }) {
                self.written_inputs(a.obj, ctx.scene, &mut HashSet::new()).into_iter().map(|m| (m, false)).collect()
            } else {
                let data = self.set(a.obj);
                data.items
                    .iter()
                    .enumerate()
                    .map(|(index, &(object, spread))| {
                        (
                            InputMember {
                                object,
                                dependencies: data.item_dependencies.get(index).cloned().unwrap_or_default(),
                            },
                            spread,
                        )
                    })
                    .collect()
            };
            objs = items
                .into_iter()
                .map(|(member, spread)| ArgV {
                    obj: member.object,
                    dependencies: member.dependencies,
                    role: None,
                    role_quoted: false,
                    sel: a.sel,
                    off: a.off,
                    explicit: !spread,
                })
                .collect();
            unpacked_from = Some(a);
        }
        if rest.len() > 1 {
            for arg in &objs {
                ctx.depend_on(&arg.dependencies);
            }
        }
        if rest.len() == 1 {
            let p = rest[0];
            if objs.is_empty() {
                if let Some(a) = unpacked_from {
                    mapped.insert(p.name.clone(), a);
                    return Ok(mapped);
                }
                if p.optional {
                    return Ok(mapped);
                }
                return self.fail(
                    ctx,
                    codes::KEYWORD_NO_OBJECT,
                    format!("@{kw} has no object: the signature does not match (5.2.1)"),
                    seg.start,
                );
            }
            if objs.len() == 1 && unpacked_from.is_none() {
                mapped.insert(p.name.clone(), objs[0].clone());
            } else if let Some(a) = unpacked_from {
                mapped.insert(p.name.clone(), a);
            } else if let Some(d0) = defs.first() {
                // a definition takes a slot too (5.2.1 item 3): `#M1 #M2 @SET-SYMBOL $X` is three
                // objects for two slots; the objects of one slot are written in `{…}`
                let these: Vec<String> = objs.iter().map(|a| self.label(a.obj)).collect();
                let def = self.label(mapped[&d0.name].obj);
                let msg = format!(
                    "@{kw} has 2 slots, and {} objects are written (5.2.1); for several objects, write {{{}}} @{kw} {def}",
                    objs.len() + 1,
                    these.join(" ")
                );
                return self.fail(ctx, codes::KEYWORD_SLOT_COUNT_WITH_DEFINITION, msg, seg.start);
            } else {
                let items: Vec<(ObjId, bool)> = objs.iter().map(|a| (a.obj, !a.explicit)).collect();
                let sel = objs.iter().any(|a| a.sel);
                self.check_closing(ctx, seg.start)?;
                let mut data = SetData::plain(items, false);
                data.item_dependencies = objs.iter().map(|arg| arg.dependencies.clone()).collect();
                let s = self.new_obj(ObjData::Set(Box::new(data)));
                self.note_made(s, ctx, seg.start);
                mapped.insert(
                    p.name.clone(),
                    ArgV {
                        obj: s,
                        dependencies: Vec::new(),
                        role: None,
                        role_quoted: false,
                        sel,
                        off: objs[0].off,
                        explicit: false,
                    },
                );
            }
            return Ok(mapped);
        }
        if objs.len() != rest.len() {
            // a definition takes a slot too (5.2.1 item 3)
            let def = usize::from(!defs.is_empty());
            let (slots, written) = (rest.len() + def, objs.len() + def);
            let objects = if written == 1 { "1 object is".to_string() } else { format!("{written} objects are") };
            let hint = if written > slots { "; the objects of one slot are written in {…}" } else { "" };
            return self.fail(
                ctx,
                codes::KEYWORD_SLOT_COUNT,
                format!("@{kw} has {slots} slots, and {objects} written (5.2.1){hint}"),
                seg.start,
            );
        }
        for (p, a) in rest.iter().zip(objs) {
            mapped.insert(p.name.clone(), a);
        }
        Ok(mapped)
    }

    /// A nested anonymous definition `{ @DEFINE-SYMBOL {…}}` in the definition position is that
    /// definition (5.6).
    pub(crate) fn anon_def(&self, obj: ObjId) -> ObjId {
        if obj == NOTHING || obj == LEVEL || obj == OWNER {
            return obj;
        }
        if let ObjData::Set(s) = self.o(obj) {
            if matches!(s.kind, SetKind::Plain) && s.items.len() == 1 {
                let inner = s.items[0].0;
                if matches!(self.o(inner), ObjData::Definition(_) | ObjData::Symbol(_) | ObjData::Style(_)) {
                    return inner;
                }
            }
        }
        obj
    }

    // ------------------------------------------------------------------ parameters (5.3)

    /// Evaluate and check parameters against the signature (5.3, 4.2 rule 9). `resolve` reads a
    /// written name; by default an unquoted name may be an alias of a standard word (16.5).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn params(
        &mut self,
        kw: &str,
        seg: &Segment,
        ctx: &Ctx,
        spec: &[ParamSpec],
        positional: Option<&[String]>,
        open_style: bool,
        resolve: Option<NameReader<'_, 'p>>,
    ) -> R<Vec<(String, Lit)>> {
        self.params_mode(kw, seg, ctx, spec, positional, open_style, resolve, false)
    }

    /// Check structure and known values without treating a parameter's default as its actual value.
    pub(super) fn params_at_definition(
        &mut self,
        kw: &str,
        seg: &Segment,
        ctx: &Ctx,
        spec: &[ParamSpec],
        open_style: bool,
    ) -> R<Vec<(String, Lit)>> {
        self.params_mode(kw, seg, ctx, spec, None, open_style, None, true)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn params_mode(
        &mut self,
        kw: &str,
        seg: &Segment,
        ctx: &Ctx,
        spec: &[ParamSpec],
        positional: Option<&[String]>,
        open_style: bool,
        resolve: Option<NameReader<'_, 'p>>,
        static_check: bool,
    ) -> R<Vec<(String, Lit)>> {
        fn has_parameter(value: &Value) -> bool {
            match value {
                Value::Hole(_) => true,
                Value::Arr(values) => values.iter().any(has_parameter),
                _ => false,
            }
        }
        #[allow(clippy::too_many_arguments)]
        fn check_known_value_parts(
            interp: &mut Interp<'_>,
            kw: &str,
            name: &str,
            value: &Value,
            parameter: Option<&ParamSpec>,
            ctx: &Ctx,
            off: usize,
        ) -> R<()> {
            if !has_parameter(value) {
                if let Some(value) = interp.value(value, ctx, off)? {
                    interp.check_value(kw, name, value, parameter, ctx, off)?;
                }
                return Ok(());
            }
            let Value::Arr(items) = value else { return Ok(()) };
            if let Some(parameter) = parameter {
                if parameter.list {
                    let single = ParamSpec { list: false, ..parameter.clone() };
                    for item in items {
                        check_known_value_parts(interp, kw, name, item, Some(&single), ctx, off)?;
                    }
                    return Ok(());
                }
                // An array remains an array for every substitution of its elements.
                // Preserve unknown elements instead of guessing from parameter defaults.
                if let ParamType::Enum(allowed) = &parameter.ty {
                    let choices: Vec<String> = allowed
                        .iter()
                        .map(|value| match value {
                            crate::words::Literal::Str(value) => format!("{value:?}"),
                            crate::words::Literal::Num(value) => crate::geom::fmt_num(*value),
                        })
                        .collect();
                    return interp.fail(
                        ctx,
                        codes::PARAM_BAD_ENUM,
                        format!("the {name} of @{kw} cannot be an array; one of {} (16.4)", choices.join(", ")),
                        off,
                    );
                }
                if !matches!(parameter.ty, ParamType::Array | ParamType::Any)
                    && !(parameter.ty == ParamType::Term && kw == "PIN")
                {
                    return interp.fail(
                        ctx,
                        codes::PARAM_WRONG_TYPE,
                        super::unit::parameter_type_message(kw, name, &parameter.ty),
                        off,
                    );
                }
            }
            // Even in an untyped array, known literals must be valid literals.
            for item in items {
                check_known_value_parts(interp, kw, name, item, None, ctx, off)?;
            }
            Ok(())
        }
        let call = seg.call.as_ref().unwrap();
        let mut out: Vec<(String, Option<Lit>)> = Vec::new();
        let mut deferred = Vec::new();
        let Some(p) = &call.params else {
            self.require(kw, spec, &[], seg, ctx)?;
            return Ok(Vec::new());
        };
        // the positional parameters of the file's version: not one that the version does not have
        let version = self.version_of(Some(self.source_unit(ctx)));
        let default_order = words()
            .keyword(kw)
            .map(|s| {
                let has = |n: &String| {
                    let mut of = s.param_list().iter().filter(|p| &p.name == n).peekable();
                    of.peek().is_none() || of.any(|p| p.in_version(&version))
                };
                s.positional.iter().filter(|n| has(n)).cloned().collect()
            })
            .unwrap_or_default();
        let order: Vec<String> = positional.map(|p| p.to_vec()).unwrap_or(default_order);
        if !p.positional.is_empty() {
            if order.is_empty() {
                let (code, message) =
                    crate::parameter_errors::positional(kw, crate::parameter_errors::Site::Body, true);
                return self.fail(ctx, code, message, p.start);
            }
            if p.positional.len() > order.len() {
                let (code, message) = crate::parameter_errors::too_many(kw, &order, p.positional.len());
                return self.fail(ctx, code, message, p.start);
            }
            for (name, v) in order.iter().zip(&p.positional) {
                if static_check && has_parameter(v) {
                    check_known_value_parts(self, kw, name, v, spec.iter().find(|p| &p.name == name), ctx, p.start)?;
                    deferred.push(name.clone());
                    out.push((name.clone(), None));
                    continue;
                }
                let val = self.value(v, ctx, p.start)?;
                if val.is_none() {
                    // a named parameter left without a value counts as not written; a positional one has no
                    // definite meaning (9.4)
                    let hole = if let Value::Hole(h) = v { h.clone() } else { String::new() };
                    return self.fail(
                        ctx,
                        codes::PARAM_HOLE_UNSET_POSITIONAL, format!("?{hole} has no value passed and no default: in a positional parameter it has no definite meaning, so the statement fails (9.4)"),
                        p.start,
                    );
                }
                out.push((name.clone(), val));
            }
        }
        for n in &p.named {
            let std = match resolve {
                Some(f) => f(self, &n.name, n.quoted, n.off)?,
                None => {
                    if n.quoted {
                        n.name.clone()
                    } else {
                        self.word(&n.name, ctx.text)
                    }
                }
            };
            let known = spec.iter().any(|s| s.name == std)
                || (open_style && words().style_prop(&std).is_some_and(|p| p.in_version(&version)));
            if !known {
                let mut opts: Vec<&str> = spec.iter().map(|s| s.name.as_str()).collect();
                if open_style {
                    opts.extend(words().style_props.iter().filter(|s| s.in_version(&version)).map(|s| s.name.as_str()));
                }
                let (code, message) =
                    crate::parameter_errors::unknown(kw, n, &std, &opts, crate::parameter_errors::Site::Body, true);
                return self.fail(ctx, code, message, n.off);
            }
            if out.iter().any(|(k, _)| *k == std) {
                let (code, message) = crate::parameter_errors::twice(kw, &std);
                return self.fail(ctx, code, message, n.off);
            }
            if static_check && has_parameter(&n.value) {
                let parameter = spec
                    .iter()
                    .find(|p| p.name == std)
                    .cloned()
                    .or_else(|| words().style_prop(&std).map(|p| ParamSpec::new(p.name.clone(), p.ty.clone())));
                check_known_value_parts(self, kw, &std, &n.value, parameter.as_ref(), ctx, n.off)?;
                deferred.push(std.clone());
                out.push((std, None));
                continue;
            }
            let v = self.value(&n.value, ctx, n.off)?;
            out.push((std, v));
        }
        let mut done = Vec::new();
        for (name, val) in out {
            let Some(val) = val else { continue };
            let sp = spec
                .iter()
                .find(|s| s.name == name)
                .cloned()
                .or_else(|| words().style_prop(&name).map(|s| ParamSpec::new(s.name.clone(), s.ty.clone())));
            let v = self.check_value(kw, &name, val, sp.as_ref(), ctx, p.start)?;
            done.push((name, v));
        }
        let mut names: Vec<String> = done.iter().map(|(n, _)| n.clone()).collect();
        names.extend(deferred);
        self.require(kw, spec, &names, seg, ctx)?;
        Ok(done)
    }

    /// The parameters marked required in the word list must be there (5.3).
    fn require(&mut self, kw: &str, spec: &[ParamSpec], have: &[String], seg: &Segment, ctx: &Ctx) -> R<()> {
        for sp in spec {
            if sp.required && !have.contains(&sp.name) {
                let at = seg.call.as_ref().map(|c| c.start).unwrap_or(seg.start);
                return self.fail(
                    ctx,
                    codes::PARAM_MISSING_REQUIRED,
                    format!("@{kw} lacks the parameter {} (5.3)", sp.name),
                    at,
                );
            }
        }
        Ok(())
    }

    fn check_value(&mut self, kw: &str, name: &str, val: Lit, sp: Option<&ParamSpec>, ctx: &Ctx, off: usize) -> R<Lit> {
        let Some(sp) = sp else { return Ok(val) };
        // a list of values where the version takes one, such as ORIENT's codes (11.2): each checked,
        // at least one; a list of one is that value
        if let (true, Lit::Arr(items)) = (sp.list, &val) {
            if items.is_empty() {
                return self.fail(
                    ctx,
                    codes::PARAM_EMPTY_LIST,
                    format!("the {name} of @{kw} is a list of at least one value, not [] (5.3)"),
                    off,
                );
            }
            let one = ParamSpec { list: false, ..sp.clone() };
            let mut out = Vec::new();
            for item in items.clone() {
                out.push(self.check_value(kw, name, item, Some(&one), ctx, off)?);
            }
            return Ok(if out.len() == 1 { out.remove(0) } else { Lit::Arr(out) });
        }
        if let ParamType::Enum(vals) = &sp.ty {
            let v = match &val {
                // a value passed into a definition is read with the aliases of the file that wrote it (16.5)
                Lit::Str(s) => Lit::Str(WStr::new(&self.word(s.as_str(), s.unit.unwrap_or(ctx.text)), s.unit)),
                other => other.clone(),
            };
            let ok = vals.iter().any(|x| match (x, &v) {
                (crate::words::Literal::Str(a), Lit::Str(b)) => a == b.as_str(),
                (crate::words::Literal::Num(a), Lit::Num(b)) => a == b,
                _ => false,
            });
            if !ok {
                let shown: Vec<String> = vals
                    .iter()
                    .map(|x| match x {
                        crate::words::Literal::Str(s) => format!("{s:?}"),
                        crate::words::Literal::Num(n) => crate::geom::fmt_num(*n),
                    })
                    .collect();
                return self.fail(
                    ctx,
                    codes::PARAM_BAD_ENUM,
                    format!("the {name} of @{kw} cannot be {}; one of {} (16.4)", val.show(), shown.join(", ")),
                    off,
                );
            }
            return Ok(v);
        }
        let ok = match sp.ty {
            ParamType::Number => matches!(val, Lit::Num(_)),
            ParamType::String => matches!(val, Lit::Str(_)),
            ParamType::Color => {
                if let Lit::Str(s) = &val {
                    if !is_color(s.as_str()) {
                        return self.fail(
                            ctx,
                            codes::PARAM_BAD_COLOUR,
                            format!("a colour is written like \"#RRGGBB\" (9.3), not {:?}", s.as_str()),
                            off,
                        );
                    }
                    true
                } else {
                    false
                }
            }
            ParamType::Bool => matches!(val, Lit::Bool(_)),
            ParamType::Array => matches!(val, Lit::Arr(_)),
            ParamType::Term => {
                let terminal = |v: &Lit| match v {
                    Lit::Str(_) => true,
                    Lit::Num(n) => *n >= 1.0 && *n <= u32::MAX as f64 && n.fract() == 0.0,
                    _ => false,
                };
                match &val {
                    Lit::Arr(items) if kw == "PIN" => items.iter().all(terminal),
                    other => terminal(other),
                }
            }
            _ => true,
        };
        if !ok {
            return self.fail(ctx, codes::PARAM_WRONG_TYPE, super::unit::parameter_type_message(kw, name, &sp.ty), off);
        }
        Ok(val)
    }

    /// A literal; None for a definition parameter neither passed nor given a default (9.4).
    pub(crate) fn value(&mut self, v: &Value, ctx: &Ctx, off: usize) -> R<Option<Lit>> {
        match v {
            Value::Num { value, .. } => Ok(Some(Lit::Num(*value))),
            Value::Str(s) => Ok(Some(Lit::Str(WStr::new(s, None)))),
            Value::Bool(b) => Ok(Some(Lit::Bool(*b))),
            Value::Arr(items) => {
                let mut out = Vec::new();
                for x in items {
                    match self.value(x, ctx, off)? {
                        Some(v) => out.push(v),
                        None => {
                            let hole = if let Value::Hole(h) = x { h.clone() } else { String::new() };
                            return self.fail(
                                ctx,
                                codes::PARAM_HOLE_UNSET_ARRAY_ELEMENT, format!("?{hole} has no value passed and no default: as an array element it has no definite meaning, so the statement fails (9.4)"),
                                off,
                            );
                        }
                    }
                }
                Ok(Some(Lit::Arr(out)))
            }
            Value::Hole(name) => {
                let fr = match &ctx.frame {
                    Some(f) if f.borrow().kind == FrameKind::Definition => f.clone(),
                    _ => {
                        return self.fail(
                            ctx,
                            codes::REF_HOLE_OUTSIDE_DEFINITION,
                            format!("?{name} is written only in the body of an ordinary definition (6.10)"),
                            off,
                        )
                    }
                };
                let param = fr.borrow().param(name).cloned();
                if let Some(v) = param {
                    return Ok(v);
                }
                if let Some(definition) = fr.borrow().definition {
                    if let Some(diagnostic) = self.body_parameter_errors.get(&(definition, name.to_string())) {
                        return Err(Stop::Fail(Some(*diagnostic)));
                    }
                }
                self.fail(ctx, codes::REF_HOLE_NOT_A_PARAM, format!("?{name} is not in the parameter list (6.10)"), off)
            }
            Value::Word(w) => {
                let std = self.word(w, ctx.text);
                match std.as_str() {
                    "true" => Ok(Some(Lit::Bool(true))),
                    "false" => Ok(Some(Lit::Bool(false))),
                    _ => self.fail(
                        ctx,
                        codes::PARAM_BARE_WORD,
                        format!("`{w}` is written as a string: enumerations are in quotes (3.7)"),
                        off,
                    ),
                }
            }
        }
    }

    /// A statement that only draws a scene object, written where there is no circuit: in a package,
    /// the only unit read without a scene (6.1, 16.2).
    pub(crate) fn scene_only<T>(&mut self, ctx: &Ctx, off: usize) -> R<T> {
        debug_assert_eq!(self.units[ctx.unit].kind, UnitKind::Package);
        self.fail(
            ctx,
            codes::KEYWORD_SCENE_ONLY_IN_PACKAGE,
            "a statement that only draws a scene object has no level to draw in, in a package (16.2)",
            off,
        )
    }

    /// A statement whose input is a selection: evaluated at its phase (8.2, 10.4).
    pub(crate) fn defer(&mut self, ctx: &Ctx, phase: usize, task: super::scene::Task) -> R<()> {
        self.note_rule(ctx);
        if ctx.frame_generated() {
            return self.fail(
                ctx,
                codes::USAGE_GENERATED_RULE,
                "generation does not recurse: a rule in what a generation expands fails (10.5)",
                0,
            );
        }
        if let Some(s) = ctx.scene {
            self.queue_task(s, phase, ctx, task);
        }
        Ok(())
    }

    /// The names a definition keyword's body cannot see (6.9): those bound to this segment's result,
    /// added to the ones of the bodies it is written in.
    pub(crate) fn defining_for(&self, ctx: &Ctx, seg: &Segment, member: &Rc<Member>) -> Rc<Defining> {
        let mut out: Defining = ctx.defining.as_ref().map(|d| (**d).clone()).unwrap_or_default();
        let k = member.segments.iter().position(|s| std::ptr::eq(s, seg));
        let unit = self.name_unit(ctx);
        if let Some(k) = k {
            for b in member.binds.iter().filter(|b| b.after == k) {
                out.insert((b.prefix, b.name.clone()), (MemberRef { rec: ctx.rec, m: member.clone() }, unit));
            }
        }
        Rc::new(out)
    }
}

pub fn no_outer_message(e: &Ref) -> (Code, String) {
    let name = format!("{}{}", e.prefix, e.name.clone().unwrap_or_default());
    let written = e.written.clone().unwrap_or_else(|| name.clone());
    let shown = if written == name { name.clone() } else { format!("{written} ({name})") };
    if e.prefix == '$' {
        (codes::REF_DEFINE_SELF_NO_OUTER, format!("a definition body does not see the name it defines: {shown} in the body means the outer definition of that name (above or in a package), and there is none (6.9)"))
    } else {
        (codes::REF_DEFINE_SELF_NO_OUTER_LOCAL, format!("a definition body does not see the name it defines: {shown} in the body means the outer definition of that name; `%` names are not inherited, and there is none (6.8, 6.9)"))
    }
}

pub fn is_color(s: &str) -> bool {
    let Some(h) = s.strip_prefix('#') else { return false };
    matches!(h.len(), 3 | 4 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit())
}

pub fn pos_of_ints(items: &[i64]) -> Pos {
    items.iter().map(|&k| PosElem::Int(k)).collect()
}

/// Parameters of a statement as a lookup table.
pub fn get<'a>(p: &'a [(String, Lit)], name: &str) -> Option<&'a Lit> {
    p.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// The parameters of an `@RNL(…)` header or a call, as written.
pub fn named_value<'a>(p: &'a Params, name: &str) -> Option<&'a Value> {
    p.get(name)
}

/// The characters `start..end` of a text, as far as it goes.
fn char_span(chars: &[char], start: usize, end: usize) -> &[char] {
    let a = start.min(chars.len());
    &chars[a..end.min(chars.len()).max(a)]
}

/// The innermost segment around a record offset, or the statement when it is outside its segments.
fn innermost(set: &SetExpr, off: usize) -> Option<(usize, usize)> {
    // the members follow one another without overlapping: only the last that starts at or before
    // the offset can hold it
    let m = &set.members[set.members.partition_point(|m| m.start <= off).checked_sub(1)?];
    if off >= m.end.max(m.start + 1) {
        return None;
    }
    for seg in &m.segments {
        if off < seg.start || off >= seg.end {
            continue;
        }
        for a in &seg.args {
            if let ObjExpr::Set(s) = &a.obj {
                if off >= s.start && off < s.end {
                    if let Some(x) = innermost(s, off) {
                        return Some(x);
                    }
                }
            }
        }
        return Some((seg.start, seg.end));
    }
    Some((m.start, m.end))
}
