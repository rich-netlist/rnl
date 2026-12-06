//! Run-time objects (standard 5.1, 5.2, 6.5): handles and what they carry.
//!
//! Every statement with a keyword and every `{…}` makes a new object; references only fetch
//! existing handles. Objects live in one arena and are referred to by [`ObjId`]. Host objects
//! (the level, instances, nets, terminals) are unique per drawing level.

use std::cell::Cell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::diag::DiagId;
use crate::geom::Orient;
use crate::syntax::{Member, SetExpr};

use super::ctx::Ctx;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ObjId(pub u32);

pub type SceneId = usize;
pub type UnitId = usize;
pub type RecId = usize;

/// The bare `#` before the level it is evaluated in is known (6.3).
pub const LEVEL: ObjId = ObjId(0);
/// The bare `?` in a symbol body: the object the symbol draws (13.3).
pub const OWNER: ObjId = ObjId(1);
/// No object: what a statement without a result gives.
pub const NOTHING: ObjId = ObjId(2);

/// A string with the unit whose text it is written in: a string passed into a definition is
/// read with the aliases of the file that wrote it (16.5).
#[derive(Clone, Debug, PartialEq)]
pub struct WStr {
    // Literals also live in the exported drawing model. Atomic ownership lets a completed
    // model move from a background compiler to a viewer without sharing interpreter state.
    pub s: Arc<str>,
    pub unit: Option<UnitId>,
}

impl WStr {
    pub fn new(s: &str, unit: Option<UnitId>) -> WStr {
        WStr { s: Arc::from(s), unit }
    }

    pub fn as_str(&self) -> &str {
        &self.s
    }
}

/// A literal value of a parameter (3.7).
#[derive(Clone, Debug, PartialEq)]
pub enum Lit {
    Num(f64),
    Str(WStr),
    Bool(bool),
    Arr(Vec<Lit>),
}

impl Lit {
    pub fn num(&self) -> Option<f64> {
        match self {
            Lit::Num(v) => Some(*v),
            _ => None,
        }
    }

    pub fn str(&self) -> Option<&str> {
        match self {
            Lit::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn boolean(&self) -> Option<bool> {
        match self {
            Lit::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn show(&self) -> String {
        match self {
            Lit::Num(v) => crate::geom::fmt_num(*v),
            Lit::Str(s) => format!("{:?}", s.as_str()),
            Lit::Bool(b) => b.to_string(),
            Lit::Arr(items) => format!("[{}]", items.iter().map(Lit::show).collect::<Vec<_>>().join(", ")),
        }
    }
}

/// Style properties and their values (9.3).
pub type StyleMap = BTreeMap<String, Lit>;

/// Ordering data: the position of a statement (8.3, 8.5, 11.6). Lexicographic.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PosElem {
    Int(i64),
    Tag(&'static str),
}

pub type Pos = Vec<PosElem>;

pub fn pos(items: &[i64]) -> Pos {
    items.iter().map(|&k| PosElem::Int(k)).collect()
}

pub fn pos_plus(p: &Pos, tag: &'static str, k: i64) -> Pos {
    let mut out = p.clone();
    out.push(PosElem::Tag(tag));
    out.push(PosElem::Int(k));
    out
}

/// The segments of the pipes that something is written in, outermost first: for each pipe, the
/// length of the position of its statement and the index of the segment.
pub type Segments = Rc<[(usize, usize)]>;

/// A position in the order of resolution (8.5): `pos`, of what is written in `segments`, with the
/// index of each segment after the position of its pipe's statement. So of the segments of one
/// pipe the later is later, whatever the position adds within a segment: the members a statement
/// works on, an expansion, a nested statement, the axis of a PLACE.
pub fn order_pos(pos: &Pos, segments: &[(usize, usize)]) -> Pos {
    let mut out = Pos::with_capacity(pos.len() + segments.len());
    let mut from = 0;
    for &(len, k) in segments {
        if len < from || len > pos.len() {
            break;
        }
        out.extend_from_slice(&pos[from..len]);
        out.push(PosElem::Int(k as i64));
        from = len;
    }
    out.extend_from_slice(&pos[from..]);
    out
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    Disabled,
    Low,
    Normal,
    High,
}

impl Priority {
    pub fn parse(s: &str) -> Option<Priority> {
        Some(match s {
            "disabled" => Priority::Disabled,
            "low" => Priority::Low,
            "normal" => Priority::Normal,
            "high" => Priority::High,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Priority::Disabled => "disabled",
            Priority::Low => "low",
            Priority::Normal => "normal",
            Priority::High => "high",
        }
    }
}

/// The parts of a TEXT other than its style (13.3): each is an item that a later TEXT with the
/// same key replaces one by one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextItems {
    /// A 0.4 statement contributed to this keyed text.
    pub modern_text: bool,
    pub text: Option<WStr>,
    pub halign: Option<String>,
    pub valign: Option<String>,
    pub rotate: Option<f64>,
    pub fix_rotate: Option<bool>,
    /// Whether the characters are kept readable after the owner transform (0.4).
    pub upright: Option<bool>,
    pub dx: Option<f64>,
    pub dy: Option<f64>,
}

impl TextItems {
    pub fn update(&mut self, o: &TextItems) {
        self.modern_text |= o.modern_text;
        if o.text.is_some() {
            self.text = o.text.clone();
        }
        if o.halign.is_some() {
            self.halign = o.halign.clone();
        }
        if o.valign.is_some() {
            self.valign = o.valign.clone();
        }
        if o.rotate.is_some() {
            self.rotate = o.rotate;
        }
        if o.fix_rotate.is_some() {
            self.fix_rotate = o.fix_rotate;
        }
        if o.upright.is_some() {
            self.upright = o.upright;
        }
        if o.dx.is_some() {
            self.dx = o.dx;
        }
        if o.dy.is_some() {
            self.dy = o.dy;
        }
    }
}

/// A pin of a symbol (9.2.4).
#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    /// Local names bound to this pin, in binding order (6.5, 9.2.4).
    pub names: Vec<String>,
    /// Terminals: numbers or names; several for a bus pin.
    pub terms: Vec<TermKey>,
    /// An array binding in 0.4 stays a bus even when it has just one element.
    pub bus: bool,
    pub pos: (f64, f64),
    pub label: Option<String>,
    /// The label was written in a file that reads the name formats of 0.4 (13.6).
    pub label_name_formats: bool,
    /// Exit direction in degrees: 0 right, 90 up, 180 left, 270 down.
    pub dir: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TermKey {
    Num(u32),
    Name(String),
}

impl TermKey {
    pub fn same(&self, o: &TermKey, case_sensitive: bool) -> bool {
        match (self, o) {
            (TermKey::Name(a), TermKey::Name(b)) => {
                if case_sensitive {
                    a == b
                } else {
                    a.eq_ignore_ascii_case(b)
                }
            }
            (TermKey::Num(a), TermKey::Num(b)) => a == b,
            _ => false,
        }
    }
}

/// A graphic of a symbol, in local coordinates (9.2.5).
#[derive(Clone, Debug, PartialEq)]
pub struct SymPrim {
    pub shape: Shape,
    pub points: Vec<(f64, f64)>,
    pub params: PrimParams,
    pub style: StyleMap,
    /// For TEXT: what it says and how it is placed.
    pub text: Option<TextItems>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Line,
    Rectangle,
    Circle,
    Ellipse,
    Arc,
    Bezier,
    Text,
}

impl Shape {
    pub fn parse(kw: &str) -> Option<Shape> {
        Some(match kw {
            "LINE" => Shape::Line,
            "RECTANGLE" => Shape::Rectangle,
            "CIRCLE" => Shape::Circle,
            "ELLIPSE" => Shape::Ellipse,
            "ARC" => Shape::Arc,
            "BEZIER" => Shape::Bezier,
            "TEXT" => Shape::Text,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Shape::Line => "LINE",
            Shape::Rectangle => "RECTANGLE",
            Shape::Circle => "CIRCLE",
            Shape::Ellipse => "ELLIPSE",
            Shape::Arc => "ARC",
            Shape::Bezier => "BEZIER",
            Shape::Text => "TEXT",
        }
    }
}

/// The non-style parameters of a graphic.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrimParams {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub radius: Option<f64>,
    pub fill: Option<String>,
    pub arrow: Option<String>,
}

/// The source of a compound ANNOTATION (13.5). A definition is inspected as a template;
/// it is never applied merely to draw an annotation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationSource {
    Symbol(ObjId),
    Definition(ObjId),
    Usage(ObjId),
}

/// An independently movable anchor, or the position of an object that the annotation follows.
/// `Independent` is a fresh point seeded from the written literal, not that literal's handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationAnchor {
    Independent(ObjId),
    Follow(ObjId),
}

/// One annotation and its eligible, ordered local graphics. The contents are filled only after
/// symbols have been assigned when its source is a usage. Pins, box and child usages are absent.
#[derive(Clone, Debug)]
pub struct AnnotationData {
    pub anchor: AnnotationAnchor,
    pub source: AnnotationSource,
    pub params: Vec<(String, Option<Lit>)>,
    pub rotate: f64,
    pub mirror: bool,
    pub style: StyleMap,
    pub prims: Vec<SymPrim>,
    pub labels: Vec<SymLabel>,
    /// Shared written order of eligible graphics and labels.
    pub drawing_order: Vec<AnnotationPart>,
    pub order: Pos,
    pub generated: bool,
    pub resolved: bool,
    pub failed: bool,
    pub site: Option<Rc<Ctx>>,
    pub off: usize,
}

/// An eligible symbol member in its original drawing order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationPart {
    Prim(usize),
    Label(usize),
}

/// A label written in a symbol body on the bare `?` (13.3).
#[derive(Clone, Debug)]
pub struct SymLabel {
    pub key: Option<String>,
    pub items: TextItems,
    /// Its local position (PLACE in the body), or the local offset (dx, dy).
    pub position: Option<(f64, f64)>,
    pub style: StyleMap,
    /// The unit the key is written in: its aliases decide what `::` finds first (16.5).
    pub unit: UnitId,
    pub site: Option<Rc<Ctx>>,
    pub off: usize,
}

#[derive(Clone, Debug, Default)]
pub struct SymbolDef {
    /// Every PIN keeps its identity in a symbol defined in 0.4 (9.2.4).
    pub independent_pins: bool,
    /// The unit executing DEFINE-SYMBOL, not a later binding that aliases its value.
    pub unit: Option<UnitId>,
    /// The defining member, in original source coordinates.
    pub source: Option<(crate::diag::Loc, crate::diag::Loc)>,
    /// Original definition of a host-specific pin view; absent on reusable definitions.
    pub original: Option<ObjId>,
    pub pins: Vec<Pin>,
    pub prims: Vec<SymPrim>,
    /// Declaration positions shared by primitives and nested usages.
    pub prim_order: Vec<usize>,
    pub usage_order: Vec<usize>,
    pub labels: Vec<SymLabel>,
    /// Order for ANNOTATION; the existing symbol rendering order remains unchanged.
    pub annotation_order: Vec<AnnotationPart>,
    /// Usages drawn in the symbol (9.2.7).
    pub usages: Vec<ObjId>,
    pub bbox: Option<[f64; 4]>,
    /// The renderer's own default for objects without a symbol (9.2.6).
    pub default: bool,
}

impl SymbolDef {
    pub fn push_prim(&mut self, prim: SymPrim) {
        self.prim_order.push(self.prims.len() + self.usages.len());
        self.annotation_order.push(AnnotationPart::Prim(self.prims.len()));
        self.prims.push(prim);
    }

    pub fn push_label(&mut self, label: SymLabel) -> usize {
        let index = self.labels.len();
        self.annotation_order.push(AnnotationPart::Label(index));
        self.labels.push(label);
        index
    }

    pub fn push_usage(&mut self, usage: ObjId) {
        self.usage_order.push(self.prims.len() + self.usages.len());
        self.usages.push(usage);
    }
}

#[derive(Clone, Debug)]
pub struct Role {
    pub name: String,
    pub kinds: Option<Vec<String>>,
    pub is_set: bool,
    /// As `roles=` writes it (9.4): a name, `"{name}"` for a set role, or `[name, kinds]`.
    pub written: Lit,
}

#[derive(Clone, Debug)]
pub struct DefData {
    pub roles: Vec<Role>,
    pub params: Vec<(String, Option<Lit>)>,
    pub body: Option<Rc<SetExpr>>,
    pub def_unit: UnitId,
    pub header: Rc<super::unit::Header>,
    pub rec: Option<RecId>,
    pub off: usize,
    /// The names its body cannot see (6.9).
    pub defining: Rc<super::ctx::Defining>,
}

impl DefData {
    pub fn local_names(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(b) = &self.body {
            for m in &b.members {
                for bd in &m.binds {
                    if bd.prefix == '%' && !out.contains(&bd.name) {
                        out.push(bd.name.clone());
                    }
                }
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
pub struct UsageData {
    pub definition: ObjId,
    /// Role name -> the object (single role) or the set (set role).
    pub roles: Vec<(String, ObjId)>,
    pub role_sets: Vec<String>,
    pub params: Vec<(String, Option<Lit>)>,
    /// The parameters written at the statement that applies it, in the order of the definition,
    /// without the defaults of the definition (9.3).
    pub given: Vec<(String, Lit)>,
    pub locals: Vec<(String, ObjId)>,
    /// The usage whose expansion made this one (14.8).
    pub parent: Option<ObjId>,
    pub generated: bool,
    pub priority: Option<Priority>,
    pub in_symbol: bool,
    pub sym_symbol: Option<ObjId>,
    pub sym_orient: Orient,
    pub own_of: Option<ObjId>,
    pub site: Option<Rc<Ctx>>,
    pub off: usize,
    pub frame: Option<super::ctx::FrameRef>,
    pub ctx_origin: Rc<str>,
}

impl UsageData {
    pub fn role(&self, name: &str) -> Option<ObjId> {
        self.roles.iter().find(|(n, _)| n == name).map(|(_, o)| *o)
    }

    pub fn local(&self, name: &str) -> Option<ObjId> {
        self.locals.iter().find(|(n, _)| n == name).map(|(_, o)| *o)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConstraintKind {
    Align,
    Order,
    Distribute,
    Distance,
    OrientRelation,
    Table,
}

impl ConstraintKind {
    pub fn parse(kw: &str) -> Option<ConstraintKind> {
        Some(match kw {
            "TABLE" => ConstraintKind::Table,
            "ALIGN" => ConstraintKind::Align,
            "ORDER" => ConstraintKind::Order,
            "DISTRIBUTE" => ConstraintKind::Distribute,
            "DISTANCE" => ConstraintKind::Distance,
            "ORIENT-RELATION" => ConstraintKind::OrientRelation,
            _ => return None,
        })
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ConstraintKind::Table => "TABLE",
            ConstraintKind::Align => "ALIGN",
            ConstraintKind::Order => "ORDER",
            ConstraintKind::Distribute => "DISTRIBUTE",
            ConstraintKind::Distance => "DISTANCE",
            ConstraintKind::OrientRelation => "ORIENT-RELATION",
        }
    }
}

/// How far a constraint is from its parameters: "x"/"y" and the sense along it (14.3, 14.5).
#[derive(Clone, Debug)]
pub struct ConstraintParams {
    pub axis: Option<char>,
    /// "increasing", "decreasing" or "either".
    pub sense: Option<&'static str>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    /// The relation of ORIENT-RELATION, the first of its list (14.9).
    pub relation: Option<Orient>,
    /// Every relation of a list written in a file of 0.4, two or more, of which one is to hold
    /// (14.9); empty for one relation.
    pub relations: Vec<Orient>,
}

impl ConstraintParams {
    /// The relations of ORIENT-RELATION of which one is to hold (14.9).
    pub fn relations(&self) -> Vec<Orient> {
        if self.relations.is_empty() {
            self.relation.into_iter().collect()
        } else {
            self.relations.clone()
        }
    }
}

#[derive(Clone, Debug)]
pub struct ConstraintData {
    pub kind: ConstraintKind,
    pub args: Vec<ObjId>,
    pub params: ConstraintParams,
    pub table: Option<crate::problem::TableCell<ObjId>>,
    pub priority_param: Option<Priority>,
    pub chain: Vec<ObjId>,
    pub status: Option<&'static str>,
    pub eff: Option<Priority>,
    pub failed: bool,
    pub site: Option<Rc<Ctx>>,
    pub off: usize,
    /// The collection whose name the expanded constraints inherit (14.1).
    pub name_owner: Option<ObjId>,
}

/// One ADD-TO or REMOVE-FROM on a set (5.2.2).
#[derive(Clone, Debug)]
pub struct SetMod {
    pub pos: Pos,
    pub add: bool,
    pub source: ObjId,
    pub ctx: Rc<Ctx>,
    /// Where the statement is written in its record.
    pub off: usize,
}

#[derive(Clone, Debug)]
pub enum SetKind {
    Plain,
    /// Expanded constraints. `items` holds their inputs
    /// for dependency checks; the resulting constraints are the members (14.1).
    Constraints {
        members: Vec<ObjId>,
        selected: bool,
    },
    /// A selection (10.1): evaluated where and when it is used.
    Select {
        keyword: String,
        scope: ObjId,
        params: BTreeMap<String, Lit>,
        writer: UnitId,
        definition: Option<ObjId>,
        site: Option<Rc<Ctx>>,
        off: usize,
    },
    /// A generated set (10.5): filled per drawing level in the generation phase.
    Gen {
        by_scene: HashMap<SceneId, Vec<ObjId>>,
    },
    Union {
        source: ObjId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputMember {
    pub object: ObjId,
    /// Failure dependencies of this occurrence, not of the shared object it names.
    pub dependencies: Vec<ObjId>,
}

impl InputMember {
    pub fn plain(object: ObjId) -> Self {
        Self { object, dependencies: Vec::new() }
    }

    pub fn depend_on(&mut self, dependencies: &[ObjId]) {
        for &dependency in dependencies {
            if !self.dependencies.contains(&dependency) {
                self.dependencies.push(dependency);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct SetData {
    /// Members with "spread": a reference to a set is spread one level (5.2).
    pub items: Vec<(ObjId, bool)>,
    pub item_dependencies: Vec<Vec<ObjId>>,
    /// A written `{…}` stays a member inside another set.
    pub explicit: bool,
    pub mods: Vec<SetMod>,
    /// The sources of `mods`, each once, in the order of their first edit; `add_mod` keeps it. A
    /// set edited in every scene, such as one a package rule adds to, has an edit per scene and
    /// few sources.
    pub mod_sources: Vec<ObjId>,
    /// The same sources as a set, to tell a new one at once, once there are many of them
    /// ([`SetData::MANY_SOURCES`]); none before.
    pub mod_source_set: Option<Box<HashSet<ObjId>>>,
    /// The indexes in `mods` of the edits made in each scene, in order, and under `None` those read
    /// before any scene, when the statements without a circuit are classified; `add_mod` keeps it.
    pub mods_by_scene: HashMap<Option<SceneId>, Vec<usize>>,
    /// The sources in `mods` that are lazy or can become so (10.3), in order, while the set itself
    /// can be lazy; `add_mod` keeps it, and ADD-TO and REMOVE-FROM let go of the last ones once they
    /// stay not lazy.
    pub lazy_sources: Vec<ObjId>,
    /// Whether `is_lazy` is going through `lazy_sources`.
    pub lazy_busy: Cell<bool>,
    /// A plain set that is not lazy now and never will be (10.3): none of its members can be lazy
    /// (`new_obj` sets it), or the source of one of `mods` is lazy for good (`add_mod` sets it).
    pub not_lazy: bool,
    /// The host level unit that wrote it.
    pub writer: Option<UnitId>,
    pub kind: SetKind,
    /// Where the set was written, for draft rule reach.
    pub reach_site: Option<Rc<Ctx>>,
    /// Inputs of a generation rule, retained only for its reach.
    pub reach_sources: Vec<ObjId>,
    /// How many sets deep it is: one more than the deepest set among its items (5.2); `new_obj`
    /// sets it, and a set written in a statement deeper than [`crate::syntax::NESTING_LIMIT`]
    /// fails (1.6).
    pub depth: u32,
}

impl SetData {
    /// How many sources of edits a set looks through one by one before it keeps them in a hash set.
    const MANY_SOURCES: usize = 16;

    pub fn plain(items: Vec<(ObjId, bool)>, explicit: bool) -> SetData {
        SetData {
            items,
            item_dependencies: Vec::new(),
            explicit,
            mods: Vec::new(),
            mod_sources: Vec::new(),
            mod_source_set: None,
            mods_by_scene: HashMap::new(),
            lazy_sources: Vec::new(),
            lazy_busy: Cell::new(false),
            not_lazy: false,
            writer: None,
            kind: SetKind::Plain,
            reach_site: None,
            reach_sources: Vec::new(),
            depth: 0,
        }
    }

    /// Add an ADD-TO or REMOVE-FROM (5.2.2), given whether its source is lazy or can become so, and
    /// whether it is lazy for good, such as a selection.
    pub fn add_mod(&mut self, m: SetMod, lazy: bool, lazy_for_good: bool) {
        self.mods_by_scene.entry(m.ctx.scene).or_default().push(self.mods.len());
        if lazy_for_good && matches!(self.kind, SetKind::Plain) {
            self.not_lazy = true;
            self.lazy_sources = Vec::new();
        } else if lazy && !self.not_lazy {
            self.lazy_sources.push(m.source);
        }
        let new = if self.mod_sources.len() < Self::MANY_SOURCES {
            !self.mod_sources.contains(&m.source)
        } else {
            self.mod_source_set
                .get_or_insert_with(|| Box::new(self.mod_sources.iter().copied().collect()))
                .insert(m.source)
        };
        if new {
            self.mod_sources.push(m.source);
        }
        self.mods.push(m);
    }

    /// The objects written in the statement that makes it, among which are the sets it depends on
    /// (5.2.2): its members, the sets of a UNION, the scope of a selection. A generated set is made
    /// of usages and depends on no set.
    pub fn made_of(&self) -> impl DoubleEndedIterator<Item = ObjId> + '_ {
        let (items, other) = match &self.kind {
            SetKind::Plain | SetKind::Constraints { .. } => (&self.items[..], None),
            SetKind::Union { source } => (&[][..], Some(*source)),
            SetKind::Select { scope, .. } => (&[][..], Some(*scope)),
            SetKind::Gen { .. } => (&[][..], None),
        };
        items.iter().map(|(o, _)| *o).chain(other)
    }
}

#[derive(Clone, Debug)]
pub enum ObjData {
    Failed(Option<DiagId>),
    Marker,
    /// An internal no-network value, never exported as an object or admitted to a set.
    EmptyNode {
        direct: bool,
    },
    LevelObj {
        scene: SceneId,
    },
    Inst {
        scene: SceneId,
        idx: usize,
        bundle: Option<ObjId>,
    },
    Net {
        scene: SceneId,
        key: String,
        display: String,
    },
    Term {
        owner: ObjId,
        index: u32,
        name: Option<String>,
    },
    Point {
        x: Option<f64>,
        y: Option<f64>,
        local: bool,
    },
    /// A PIN result inside a symbol body, distinct from its input point (9.2.4).
    SymbolPin {
        symbol: ObjId,
        index: usize,
    },
    /// The written handle stays (parent, name), independently of its resolved value (6.5).
    NamedSubobject {
        parent: ObjId,
        name: String,
        resolved: Option<ObjId>,
        site: Rc<Ctx>,
        off: usize,
    },
    /// A physical pin of an assigned scene symbol, shared by all names for that pin.
    ScenePin {
        owner: ObjId,
        index: usize,
    },
    /// `X::position` (6.5).
    Pos {
        parent: ObjId,
    },
    Wire {
        nets: Vec<ObjId>,
        bus: bool,
        points: Vec<ObjId>,
        mode: String,
        style: StyleMap,
        generated: bool,
        failed: bool,
        site: Option<Rc<Ctx>>,
        off: usize,
    },
    Route {
        net: ObjId,
        mode: String,
        style: StyleMap,
        site: Option<Rc<Ctx>>,
    },
    /// One non-electrical compound annotation, independent of its graphics count.
    Annotation(Box<AnnotationData>),
    Prim {
        shape: Shape,
        points: Vec<ObjId>,
        params: PrimParams,
        style: StyleMap,
        site: Option<Rc<Ctx>>,
        off: usize,
    },
    Text {
        attach: ObjId,
        items: TextItems,
        style: StyleMap,
        from_symbol: bool,
        sym_pos: Option<(f64, f64)>,
        generated: bool,
        failed: bool,
        site: Option<Rc<Ctx>>,
        off: usize,
    },
    KeyText {
        attach: ObjId,
        key: String,
        layers: Vec<(Pos, TextItems, StyleMap)>,
        from_symbol: bool,
        sym_pos: Option<(f64, f64)>,
        generated: bool,
        failed: bool,
        site: Option<Rc<Ctx>>,
        off: usize,
        /// The last TEXT that gave it a layer written for its object itself, not for what a
        /// selection reached (10.4), and where; none when only rules gave it layers.
        direct: Option<(Rc<Ctx>, usize)>,
    },
    Usage(Box<UsageData>),
    Bundle {
        members: Vec<ObjId>,
        empty: bool,
        site: Option<Rc<Ctx>>,
    },
    Constraint(Box<ConstraintData>),
    Set(Box<SetData>),
    Symbol(Box<SymbolDef>),
    Style(StyleMap),
    Definition(Box<DefData>),
    /// A label in a symbol body that a PLACE in the body positions.
    SymLabel {
        symbol: ObjId,
        index: usize,
    },
}

#[derive(Clone, Debug)]
pub struct Obj {
    pub data: ObjData,
    /// The name it was first bound to: "g0" for `%g0`, "$X" for `$X`; empty when anonymous.
    pub name: String,
}

/// A member key for memoisation: a top-level member of a unit's records, among them those of the
/// records written into a subcircuit with scope=, which are members of its unit (2.6).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MemberKey {
    None,
    M { unit: UnitId, rec: RecId, k: usize, embedded: bool },
}

/// The members found to be rules, evaluated again in every level below (10.3), with how many
/// each unit has.
#[derive(Default)]
pub struct Rules {
    keys: HashSet<MemberKey>,
    per_unit: HashMap<UnitId, usize>,
}

impl Rules {
    pub fn insert(&mut self, key: MemberKey) {
        let unit = match key {
            MemberKey::M { unit, .. } => Some(unit),
            _ => None,
        };
        if self.keys.insert(key) {
            if let Some(u) = unit {
                *self.per_unit.entry(u).or_default() += 1;
            }
        }
    }

    pub fn contains(&self, key: &MemberKey) -> bool {
        self.keys.contains(key)
    }

    /// The number of rules among the members of a unit.
    pub fn count(&self, u: UnitId) -> usize {
        self.per_unit.get(&u).copied().unwrap_or(0)
    }
}

/// A shared member of a record's syntax tree, with the record it is in.
#[derive(Clone, Debug)]
pub struct MemberRef {
    pub rec: Option<RecId>,
    pub m: Rc<Member>,
}

impl MemberRef {
    pub fn same(&self, o: &MemberRef) -> bool {
        self.rec == o.rec && Rc::ptr_eq(&self.m, &o.m)
    }
}
