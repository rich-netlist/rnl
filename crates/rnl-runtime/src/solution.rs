//! A solver's result written back as RNL (standard 5.9, 10.5, 13.1, 13.3, 13.7, 14.8, 17).
//!
//! A solver gives its result for one level as a [`Solution`]: the position and orientation of the
//! objects of its [`LevelProblem`], the routes it chose for the `"auto"` wires written in RNL, and
//! the wires it routed for ROUTE. [`write_record`] turns it into the one record the solver writes
//! at the end of the level's own text, `@RNL(type="generated", priority="high", author="…",
//! hash="…") {…}`, in standard form. [`finish_record`] then
//! puts `numbering`, the check of its numbers, in its head when it uses a number (5.9).
//! [`crate::writeback::replace_generated`] puts the record in place of the level's previous one.
//!
//! - **The interface is RNL** (14.8): a [`Solution`] holds only what a record of the
//!   solver can hold, positions (PLACE), orientations (ORIENT), paths through the points of the
//!   problem and coordinates (WIRE), branch points (named points) and junctions (`$JUNCTION`), so
//!   any solution that a solver passes to another tool can be saved as one record.
//! - **Every decision is written back** (14.8): by name or key for the objects that
//!   have one, by number for the others, with WIRE given the wire for the route of a wire, through
//!   explicit statements for what rules make. What the record of the level cannot hold is listed
//!   in [`Written::unsolved`] with the reason, never left out silently. Such a decision is not a
//!   result: the object stays free, as if the level were not solved, and a viewer that does not
//!   solve shows it so.
//! - Objects made by rules have no handle of their own (5.7, 10.5): their generating usage is
//!   written out first as an explicit statement with a name [`generated_names`] gives, and the
//!   objects are reached through it, as in `%gnd_stub_M1_s = $GND_STUB @ATTACH(…) #M1:s;
//!   %gnd_stub_M1_s::g @PLACE(0, -4)`, or, without a name in its body, by the number they take
//!   among the record's own objects ([`Reference::GeneratedNumber`]). The explicit usage then
//!   takes the place of the generated one when the file is read again.
//! - The route of a wire is WIRE given the wire, with `mode="straight"`, through the wire's own
//!   points and the bends between them (13.1). A wire routed for a ROUTE is a new WIRE
//!   with `mode="straight"` and the style of its ROUTE; the points where wires branch are named
//!   points, with `$JUNCTION` where the solver wants a dot (13.2, 13.7).
//! - Coordinates are written by [`fmt_num`], which reads back as the same value (11.7).
//! - A text that the file places on an axis by what it is attached to, by an offset (`dx`, `dy`)
//!   or as its owner's symbol does, keeps that where the solution has it there: the record writes
//!   its position on the other axis only, `@PLACE(x=…)` or `@PLACE(y=…)`, or none, since a PLACE
//!   written after would replace it and the text would no longer follow what it is attached to
//!   (13.3). Where the solution has it elsewhere, as when the solver discarded the offset (8.5),
//!   the record writes the PLACE on that axis, which replaces the offset there (13.3).
//! - What the file fixes, where the solution has it, is no decision lost: a position or an
//!   orientation that the record cannot hold is not unsolved when it is what the facts of the file give the object (11.1, 11.2), since
//!   a viewer that does not solve draws it there all the same. An object that the record reaches
//!   has them written all the same, with the record's priority (14.8).

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;

use crate::diag::{codes, Code};
use crate::geom::{fmt_num, Orient, Pt, TOL};
use crate::host::{HostDocument, Record, Seg};
use crate::interp::{interpret_numbering, AuthoredCounts};
use crate::numbering::level_check;
use crate::problem::*;
use crate::source::Provider;
use crate::syntax::{parse_record_features, uses_number};
use crate::writeback::record_type;
use crate::Options;

/// Where the solver puts one object of the problem.
#[derive(Clone, Debug, PartialEq)]
pub struct Placement {
    /// The object, by its index in [`LevelProblem::objects`].
    pub object: usize,
    /// Its coordinate on each axis that the solver decides: both, one alone, which the record
    /// writes as `@PLACE(x=…)` or `@PLACE(y=…)` (11.1), or none, for a virtual part drawn at the
    /// point of its main object, which has no position of its own (12.1), or when only the
    /// orientation is given. An axis not given is no decision of the solver's: it stays as the
    /// file leaves it, and is not unsolved.
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Its orientation, for the objects that have one: not points and texts (11.2).
    pub orient: Option<Orient>,
}

impl Placement {
    /// Its position, when both coordinates are given.
    pub fn at(&self) -> Option<Pt> {
        self.x.zip(self.y)
    }

    /// Its coordinate on an axis, when given.
    pub fn on(&self, axis: Axis) -> Option<f64> {
        match axis {
            Axis::X => self.x,
            Axis::Y => self.y,
        }
    }
}

/// A point where wires routed for ROUTE branch (13.7).
#[derive(Clone, Debug, PartialEq)]
pub struct Branch {
    pub at: Pt,
    /// Draw a dot there (13.2).
    pub junction: bool,
}

/// A point a wire of the solution passes.
#[derive(Clone, Debug, PartialEq)]
pub enum WirePoint {
    /// A pin, or the origin of an object of the problem: a point itself, any other object by its
    /// `::position` (6.5).
    Anchor(PointRef),
    /// A branch point of the solution, by its index in [`Solution::branches`].
    Branch(usize),
    /// A bend, written as coordinates: a point object of the record's own (5.9).
    Bend(Pt),
}

/// A wire routed for a ROUTE (13.7): a new wire.
#[derive(Clone, Debug, PartialEq)]
pub struct RoutedWire {
    /// The ROUTE, by its index in [`LevelProblem::routes`]: the net and the style.
    pub route: usize,
    pub points: Vec<WirePoint>,
}

/// The route the solver chose for an `"auto"` wire written in RNL (13.1): written
/// back as WIRE given the wire, which rewrites it. An authored wire on a net covered
/// by a routing tree may also be split by inserting named branch points. A strict mode must
/// retain its complete geometric path, including its computed bends (13.1).
#[derive(Clone, Debug, PartialEq)]
pub struct WireRoute {
    /// The wire, by its index in [`LevelProblem::wires`].
    pub wire: usize,
    /// The path from one end to the other. The solver should keep the points of the wire
    /// ([`ProblemWire::anchors`]) in order and add only bends between them: it decides the
    /// geometry, and the connections stay as their author wrote them. The writer notes a path that
    /// does not ([`Written::notes`]), and writes it all the same.
    pub points: Vec<WirePoint>,
}

/// A solver's result for one level. It holds only what a record of the solver can hold (14.8), so
/// that it can always be saved as one: what the record of a particular level cannot hold, the
/// writer lists as unsolved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Solution {
    pub placements: Vec<Placement>,
    pub branches: Vec<Branch>,
    /// Additional dots on existing point references (13.2). These do not create
    /// branch points or connect wires. The configured junction definition supplies the dot.
    pub junctions: Vec<PointRef>,
    /// The wires routed for ROUTE (13.7).
    pub wires: Vec<RoutedWire>,
    /// The routes of the `"auto"` wires written in RNL (13.1).
    pub wire_routes: Vec<WireRoute>,
}

/// One decision of a [`Solution`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    /// The position of an object, by its index in [`LevelProblem::objects`], on one axis, or on
    /// both when `axis` is None.
    Position { object: usize, axis: Option<Axis> },
    /// The orientation of an object, by its index in [`LevelProblem::objects`].
    Orientation { object: usize },
    /// The route of a wire, by its index in [`LevelProblem::wires`].
    WireRoute { wire: usize },
    /// A wire routed for a ROUTE, by its index in [`Solution::wires`].
    RoutedWire { index: usize },
    /// A branch point, by its index in [`Solution::branches`].
    Branch { index: usize },
    /// A dot on an existing point, by its index in [`Solution::junctions`].
    Junction { index: usize },
}

/// A decision that the record of the level cannot hold. It is not a result (14.8):
/// the object stays free, as if the level were not solved.
#[derive(Clone, Debug, PartialEq)]
pub struct Unsolved {
    pub decision: Decision,
    /// The object, the wire, the ROUTE or the branch point, as diagnostics show it.
    pub label: String,
    /// The kind of the reason ([`codes`]).
    pub code: Code,
    /// Why the record cannot hold it, with the section of the standard.
    pub reason: String,
}

impl Unsolved {
    /// A dot that a tool leaves out of the record, as no place for it keeps the facts of the
    /// level as they are drawn: the rest of the record is written without it.
    pub fn junction_unplaced(junction: &JunctionWrite) -> Unsolved {
        Unsolved {
            decision: junction.decision,
            label: junction.target.clone(),
            code: codes::UNSOLVED_JUNCTION_UNPLACED,
            reason: "its dot is not written: no place for it keeps the facts of the level as they are drawn (13.2)"
                .into(),
        }
    }
}

impl fmt::Display for Unsolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let what = match self.decision {
            Decision::Position { axis: None, .. } => "the position of ",
            Decision::Position { axis: Some(Axis::X), .. } => "the x of ",
            Decision::Position { axis: Some(Axis::Y), .. } => "the y of ",
            Decision::Orientation { .. } => "the orientation of ",
            Decision::WireRoute { .. } => "the route of ",
            Decision::Junction { .. } => "the junction at ",
            Decision::RoutedWire { .. } | Decision::Branch { .. } => "",
        };
        write!(f, "{what}{}: {}", self.label, self.reason)
    }
}

/// A record written from a solution.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    /// Junction ATTACH statements by zero-based statement ordinal and target expression.
    pub junctions: Vec<JunctionWrite>,
    /// Located warnings from settings consumed while writing, separate from ordinary reading.
    pub warnings: Vec<crate::diag::Diag>,
    /// The whole record, from `@RNL` to the closing brace, lines joined by `\n` without the
    /// comment marker of the host, and without `numbering`: what [`finish_record`] takes, and then
    /// [`crate::writeback::replace_generated`].
    pub record: String,
    /// Every decision of the solution that the record does not hold, with the reason. Every other
    /// decision is in the record, but the position of the point of a usage that only helps the
    /// solve ([`auxiliary_points`]), which is in neither.
    pub unsolved: Vec<Unsolved>,
    /// What is written although the standard says that a solver should not do it, such as a route
    /// that does not keep the points of its wire (13.1). A tool that writes the record into its
    /// file adds why it does not, when it does not, such as `rnl solve` for a level in a region
    /// written to be encrypted (2.2).
    pub notes: Vec<String>,
}

/// One generated junction statement, without changing its record-local naming or numbering.
#[derive(Clone, Debug, PartialEq)]
pub struct JunctionWrite {
    pub statement: usize,
    /// UTF-8 byte range of the full ATTACH statement in the unnumbered record.
    pub span: std::ops::Range<usize>,
    pub target: String,
    /// Original physical point identity for a junction on an existing point.
    pub original: Option<PointRef>,
    /// The decision of the solution that the dot is: a branch point's or a dot on an existing point.
    pub decision: Decision,
}

/// Why a decision is unsolved: its kind and the reason given.
type Why = (Code, &'static str);

const NOT_IN_PROBLEM: Why = (codes::UNSOLVED_NOT_IN_PROBLEM, "it is not in the problem");
const AT_POINT: Why =
    (codes::UNSOLVED_AT_POINT, "it is drawn at the point of its main object and has no position of its own (12.1)");
const NO_ORIENTATION: Why = (codes::UNSOLVED_NO_ORIENTATION, "it has no orientation (11.2)");
const ANONYMOUS: Why = (codes::UNSOLVED_ANONYMOUS, "it cannot be referred to (5.7)");
const RULE_TEXT: Why = (codes::UNSOLVED_RULE_TEXT, "a text without a key that a rule makes cannot be referred to: the solver does not decide its position, the viewer places it (13.3, 14.8)");
const NOT_WRITTEN_OUT: Why =
    (codes::UNSOLVED_NOT_WRITTEN_OUT, "the usage made by a rule that it belongs to cannot be written out (10.5)");
const OLD_RECORD: Why = (codes::UNSOLVED_OLD_RECORD, "it is an object of a record of the solver, which this record replaces: a solver reads the level without them (2.8)");
const TWO_POINTS: Why = (codes::UNSOLVED_TWO_POINTS, "a wire has at least two points (13.1)");
const NOT_A_NUMBER: Why =
    (codes::UNSOLVED_NOT_A_NUMBER, "a coordinate is not a number of RNL, which has no NaN and no Infinity (3.7)");

/// A name for RNL made of any text: ASCII letters, digits and `_`, without runs of `_`.
fn slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '_' };
        if c == '_' && (out.is_empty() || out.ends_with('_')) {
            continue;
        }
        out.push(c);
    }
    out.trim_end_matches('_').to_string()
}

/// The names that the usages made by rules take when they are written out (10.5), by usage
/// index: the definition and what fills the first role, such as `gnd_stub_M1_s` for
/// `$GND_STUB @ATTACH #M1:s`, made unique within the level. The same problem gives the same
/// names, so the names stay as they were from one solve to the next while the netlist stays.
/// None for the other usages, and for those that cannot be written: a role that cannot be
/// referred to, or a definition without a `$` name.
pub fn generated_names(p: &LevelProblem) -> Vec<Option<String>> {
    let mut taken: Vec<String> = p.names.clone();
    let mut out = Vec::new();
    for u in &p.usages {
        let writable = u.rule_made && u.definition.starts_with('$') && u.roles.iter().all(|r| r.written.is_some());
        if !writable {
            out.push(None);
            continue;
        }
        let def = slug(&u.definition[1..].to_ascii_lowercase());
        let first = u.roles.first().and_then(|r| r.written.as_deref()).map(slug).unwrap_or_default();
        let base = if first.is_empty() { def } else { format!("{def}_{first}") };
        let mut name = base.clone();
        let mut n = 2;
        while taken.contains(&name) {
            name = format!("{base}_{n}");
            n += 1;
        }
        taken.push(name.clone());
        out.push(Some(name));
    }
    out
}

/// By object index: whether the object is the own point of a usage that only helps the solve.
/// Such a usage is made by a rule, cannot be written out ([`generated_names`]) and draws nothing:
/// its own object has no symbol and no text, and no other object, wire or offset of the level is
/// placed by it. The solver places its point for the facts that use it, but the record does not
/// write that point and does not count it unsolved: what it holds in place is written with the
/// objects it holds (10.5, 14.8). The column in which the fill of the standard package stands the
/// port tags of a level is one; once the tags are written, the fill makes the column no more.
pub fn auxiliary_points(p: &LevelProblem) -> Vec<bool> {
    // the objects that something of the level is placed by, in one pass
    let mut holds = vec![false; p.objects.len()];
    let mut hold = |at: &PointRef| {
        point_objects(at, &mut |k| {
            if let Some(h) = holds.get_mut(k) {
                *h = true;
            }
        })
    };
    for o in &p.objects {
        match &o.position {
            Position::InSymbol { owner, .. } => hold(&PointRef::Origin(*owner)),
            Position::At(at) => hold(at),
            Position::Own { .. } => {}
        }
    }
    for w in &p.wires {
        w.anchors.iter().for_each(&mut hold);
    }
    for f in &p.facts {
        if let FactKind::Offset { from, .. } = &f.kind {
            hold(from);
        }
    }
    let names = generated_names(p);
    let mut out = vec![false; p.objects.len()];
    for (u, name) in p.usages.iter().zip(&names) {
        let Some(k) = u.object else { continue };
        let Some(o) = p.objects.get(k) else { continue };
        if u.rule_made && name.is_none() && o.symbol.is_none() && o.text.is_none() && !holds[k] {
            out[k] = true;
        }
    }
    out
}

/// Each object that a point of the problem is on: its origin, one of its pins, or those of the
/// points it is the centre of.
pub fn point_objects(at: &PointRef, f: &mut impl FnMut(usize)) {
    match at {
        PointRef::Origin(o) => f(*o),
        PointRef::Pin { object, .. } | PointRef::SymbolPin { object, .. } | PointRef::PinPosition { object, .. } => {
            f(*object)
        }
        PointRef::Centre(points) => points.iter().for_each(|p| point_objects(p, f)),
    }
}

/// Whether a point of the problem is on an object that `objects` marks, by object index.
pub fn point_touches(at: &PointRef, objects: &[bool]) -> bool {
    let mut found = false;
    point_objects(at, &mut |k| found |= objects.get(k).copied().unwrap_or(false));
    found
}

/// Coordinates as RNL writes them, or why it cannot.
fn coords((x, y): Pt) -> Result<String, String> {
    if x.is_finite() && y.is_finite() {
        Ok(format!("({}, {})", fmt_num(x), fmt_num(y)))
    } else {
        Err(NOT_A_NUMBER.1.into())
    }
}

/// A piece of a statement: a reference, written once the usages that the record writes out are
/// known, or text.
enum Piece {
    Ref(Reference),
    Text(String),
}

/// How the record of the solver of a level refers to objects.
struct Refs<'a> {
    p: &'a LevelProblem,
    /// The names of the usages made by rules, written out ([`generated_names`]).
    names: Vec<Option<String>>,
    /// For each usage written out: the number before those of the objects its statement makes.
    offsets: Vec<Option<usize>>,
}

impl Refs<'_> {
    /// Whether the record can write a reference, and the usage made by a rule that it goes
    /// through, which is then written out.
    fn reach(&self, r: &Reference) -> Result<Option<usize>, Why> {
        match r {
            Reference::Name(_) => Ok(None),
            // in a problem read with the records of the solver, their own objects come after the
            // authored ones: this record replaces them, and its numbers would name others (5.9)
            Reference::Number { number, .. } if *number > self.p.authored_numbers => Err(OLD_RECORD),
            Reference::Number { .. } => Ok(None),
            Reference::Generated { usage, .. } | Reference::GeneratedNumber { usage, .. } => {
                match self.names.get(*usage) {
                    Some(Some(_)) => Ok(Some(*usage)),
                    _ => Err(NOT_WRITTEN_OUT),
                }
            }
            Reference::Anonymous => Err(ANONYMOUS),
        }
    }

    /// How the record writes a reference it can reach, once [`Refs::offsets`] are known.
    fn text(&self, r: &Reference) -> String {
        match r {
            Reference::Name(n) => n.clone(),
            Reference::Generated { usage, path } => {
                format!("%{}{}", written_name(self.names[*usage].as_deref().unwrap_or_default()), path.concat())
            }
            Reference::Number { number, path } => format!("%#{number}{}", path.concat()),
            Reference::GeneratedNumber { usage, index, path } => {
                format!("%#{}{}", self.offsets[*usage].unwrap_or_default() + index, path.concat())
            }
            Reference::Anonymous => String::new(),
        }
    }

    fn piece(&self, q: &Piece) -> String {
        match q {
            Piece::Ref(r) => self.text(r),
            Piece::Text(t) => t.clone(),
        }
    }

    /// Reach a dot's existing point without manufacturing a coincident point or a wire.
    fn junction(&self, point: &PointRef) -> Result<(Reference, Option<usize>), Why> {
        let reference = match point {
            PointRef::Origin(object) => {
                let object = self.p.objects.get(*object).ok_or(NOT_IN_PROBLEM)?;
                match object.kind {
                    ObjectKind::Point => object.reference.clone(),
                    _ => object.reference.then("::position"),
                }
            }
            PointRef::Pin { object, pin, .. }
            | PointRef::SymbolPin { object, pin, reference: _ }
            | PointRef::PinPosition { object, pin, reference: _ } => {
                let object = self.p.objects.get(*object).ok_or(NOT_IN_PROBLEM)?;
                let symbol = object.symbol.and_then(|s| self.p.symbols.get(s)).ok_or(NOT_IN_PROBLEM)?;
                symbol.pins.get(*pin).ok_or(NOT_IN_PROBLEM)?;
                match point {
                    PointRef::Pin { terminal, .. } => object.reference.then(&format!(":{}", written_name(terminal))),
                    PointRef::SymbolPin { reference, .. } | PointRef::PinPosition { reference, .. } => {
                        reference.clone()
                    }
                    _ => unreachable!(),
                }
            }
            PointRef::Centre(_) => {
                return Err((
                    codes::UNSOLVED_JUNCTION_CENTRE,
                    "the centre of a set has no writable point reference (6.5, 13.2)",
                ))
            }
        };
        let root = self.reach(&reference)?;
        Ok((reference, root))
    }

    /// The points of a wire of the solution as the record writes them, with the usages made by
    /// rules they go through; or why the wire cannot be written.
    fn wire(
        &self,
        points: &[WirePoint],
        branches: &[Option<String>],
    ) -> Result<(Vec<Piece>, Vec<usize>), (Code, String)> {
        if points.len() < 2 {
            return Err((TWO_POINTS.0, TWO_POINTS.1.into()));
        }
        let missing = || (codes::UNSOLVED_WIRE_POINT_MISSING, "a point of it is not in the problem".to_string());
        let mut pieces = Vec::new();
        let mut roots = Vec::new();
        for q in points {
            let (piece, label) = match q {
                WirePoint::Anchor(
                    r @ (PointRef::SymbolPin { object, reference, .. }
                    | PointRef::PinPosition { object, reference, .. }),
                ) => {
                    self.p.objects.get(*object).ok_or_else(missing)?;
                    (Piece::Ref(reference.clone()), crate::problem::point_name(self.p, r))
                }
                WirePoint::Anchor(PointRef::Pin { object, terminal, .. }) => {
                    let o = self.p.objects.get(*object).ok_or_else(missing)?;
                    let r = o.reference.then(&format!(":{}", written_name(terminal)));
                    (Piece::Ref(r), format!("{}:{terminal}", o.label))
                }
                WirePoint::Anchor(PointRef::Origin(k)) => {
                    let o = self.p.objects.get(*k).ok_or_else(missing)?;
                    let r = match o.kind {
                        ObjectKind::Point => o.reference.clone(),
                        _ => o.reference.then("::position"),
                    };
                    (Piece::Ref(r), o.label.clone())
                }
                WirePoint::Anchor(PointRef::Centre(_)) => {
                    let why = "a point of it is the centre of a set, which this writer does not write (6.5)";
                    return Err((codes::UNSOLVED_WIRE_THROUGH_CENTRE, why.into()));
                }
                WirePoint::Branch(i) => match branches.get(*i) {
                    Some(Some(name)) => (Piece::Text(format!("%{name}")), String::new()),
                    Some(None) => {
                        return Err((
                            codes::UNSOLVED_BRANCH_NOT_A_NUMBER,
                            format!("its branch point {i}: {}", NOT_A_NUMBER.1),
                        ))
                    }
                    None => {
                        return Err((
                            codes::UNSOLVED_BRANCH_MISSING,
                            format!("its branch point {i} is not in the solution"),
                        ))
                    }
                },
                WirePoint::Bend(at) => {
                    let at = coords(*at)
                        .map_err(|why| (codes::UNSOLVED_BEND_NOT_A_NUMBER, format!("a bend of it: {why}")))?;
                    (Piece::Text(at), String::new())
                }
            };
            if let Piece::Ref(r) = &piece {
                let unreachable =
                    |(_, why): Why| (codes::UNSOLVED_WIRE_POINT_UNREACHABLE, format!("its point {label}: {why}"));
                roots.extend(self.reach(r).map_err(unreachable)?);
            }
            pieces.push(piece);
        }
        Ok((pieces, roots))
    }
}

/// Does a route keep the points of its wire in order, with bends only between them (13.1)?
fn keeps_points(wire: &ProblemWire, points: &[WirePoint], splitting: bool) -> bool {
    let bend = |q: Option<&WirePoint>| !matches!(q, Some(WirePoint::Anchor(_)));
    if bend(points.first()) || bend(points.last()) {
        return false;
    }
    let kept: Vec<Option<&PointRef>> = points
        .iter()
        .filter_map(|q| match q {
            WirePoint::Bend(_) => None,
            WirePoint::Anchor(r) => Some(Some(r)),
            WirePoint::Branch(_) if splitting => None,
            WirePoint::Branch(_) => Some(None),
        })
        .collect();
    kept.len() == wire.anchors.len() && kept.iter().zip(&wire.anchors).all(|(a, b)| *a == Some(b))
}

/// Remove redundant collinear vertices without removing a reversal of direction.
fn shape(points: &[Pt]) -> Option<Vec<Pt>> {
    let mut path: Vec<Pt> = Vec::new();
    for &(x, y) in points {
        if !x.is_finite() || !y.is_finite() {
            return None;
        }
        if path.last().is_some_and(|&(a, b)| (x - a).hypot(y - b) <= TOL) {
            continue;
        }
        while path.len() >= 2 {
            let a = path[path.len() - 2];
            let b = path[path.len() - 1];
            let d = (x - a.0, y - a.1);
            let length = d.0.hypot(d.1);
            if !length.is_finite() {
                return None;
            }
            if length <= TOL {
                break;
            }
            let v = (b.0 - a.0, b.1 - a.1);
            let unit = (d.0 / length, d.1 / length);
            let along = v.0 * unit.0 + v.1 * unit.1;
            let across = (v.0 * unit.1 - v.1 * unit.0).abs();
            if !along.is_finite() || !across.is_finite() {
                return None;
            }
            if across > TOL || along < -TOL || along > length + TOL {
                break;
            }
            path.pop();
        }
        path.push((x, y));
    }
    Some(path)
}

/// A strict wire may gain branch points, but its mode's complete geometric path stays (13.1).
fn keeps_shape(located: &Located, wire: &ProblemWire, points: &[WirePoint]) -> bool {
    let s = located.s;
    let at = |point: &PointRef| located.coordinate(point, Axis::X, 0).zip(located.coordinate(point, Axis::Y, 0));
    let Some(anchors) = wire.anchors.iter().map(at).collect::<Option<Vec<_>>>() else {
        return false;
    };
    let Some(actual) = points
        .iter()
        .map(|point| match point {
            WirePoint::Anchor(point) => at(point),
            WirePoint::Branch(index) => s.branches.get(*index).map(|b| b.at),
            WirePoint::Bend(point) => Some(*point),
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let expected = crate::geom::route(&anchors, &wire.mode);
    match (shape(&expected), shape(&actual)) {
        (Some(expected), Some(actual)) => {
            expected.len() == actual.len()
                && expected.iter().zip(actual).all(|(a, b)| (a.0 - b.0).hypot(a.1 - b.1) <= TOL)
        }
        _ => false,
    }
}

/// The statement that writes out a usage made by a rule (10.5): its definition, its roles in
/// order, its parameters and its priority as it has it (14.8): the one its rule writes on it, or
/// the `"disabled"` of the record its rule is written in. A usage without one is written without:
/// the record's `"high"` gives it none, so it keeps the priorities of the facts of its body, as the
/// one the rule made did.
fn usage_statement(u: &UsageEntry, name: &str) -> String {
    let mut params: Vec<String> = u.params.iter().map(|(k, v)| format!("{}={}", k, written_lit(v))).collect();
    if let Some(priority) = u.priority {
        params.push(format!("priority=\"{}\"", priority.as_str()));
    }
    let roles: Vec<&str> = u.roles.iter().filter_map(|r| r.written.as_deref()).collect();
    let params = if params.is_empty() { String::new() } else { format!("({})", params.join(", ")) };
    format!("%{} = ${} @ATTACH{params} {}", written_name(name), written_name(&u.definition[1..]), roles.join(" "))
}

// A dot already present needs no writable reference, but malformed indices must
// still be reported as unsolved rather than silently accepted by a malformed input.
fn junction_point_exists(p: &LevelProblem, point: &PointRef) -> bool {
    match point {
        PointRef::Origin(object) => p.objects.get(*object).is_some(),
        PointRef::Pin { object, pin, .. }
        | PointRef::SymbolPin { object, pin, .. }
        | PointRef::PinPosition { object, pin, .. } => p
            .objects
            .get(*object)
            .and_then(|o| o.symbol)
            .and_then(|symbol| p.symbols.get(symbol))
            .and_then(|symbol| symbol.pins.get(*pin))
            .is_some(),
        PointRef::Centre(_) => false,
    }
}

/// The solver's record for a level (14.8, 17): the usages made by rules that the result reaches,
/// written out; the branch points of routed wires; the positions and orientations; the wires
/// routed for ROUTE; the routes of the wires written in RNL; the junctions. `p` is the problem the
/// solver read, without the records of the solver ([`crate::Options::solver`]). `author` and
/// `hash` go in the record head, the hash being what [`crate::problem::sig2`] gives for the problem and the
/// solver's options.
///
/// Every decision of the solution is in the record, or in [`Written::unsolved`] with the reason
/// the record cannot hold it, but what the file fixes (below). The record cannot hold the position
/// of a text without a key that a rule makes, which nothing can refer to, so the solver does not
/// decide it (13.3, 14.8); the point of a usage that only helps the solve ([`auxiliary_points`]),
/// which the record does not write; an object reached only through a usage that a rule makes and
/// that cannot be written out (10.5), or through nothing (5.7); in a problem read with the records
/// of the solver, an object that one of them makes, which this record replaces; a position given
/// to an object drawn at the point of its main object (12.1), an orientation given to a point or a
/// text (11.2); a wire with fewer than two points (13.1), or through the centre of a set; a
/// coordinate that is NaN or infinite (3.7); an index that is not in the problem or the solution.
///
/// A text keeps the axes on which the file places it by what it is attached to, where the solution
/// has it there: by an offset (13.3), or by its owner's symbol on an axis that the scene does not
/// replace (9.2.5, 13.3). Its position is written on its other axes only, or not at all. On such an
/// axis where the solution has it elsewhere, as when the solver discarded the offset (8.5), the
/// PLACE is written, and replaces the offset there (13.3).
///
/// A position or an orientation that the record cannot hold is not unsolved when it is what the
/// file fixes, the coordinates that the facts of the file give (11.1) and the orientation that an
/// ORIENT gives (11.2), within [`TOL`]: a viewer that does not solve draws the object so all the
/// same. A record that reaches the object writes them, so that they rank with its priority (14.8).
///
/// The record holds what the solution gives, and a viewer checks it with its own tolerance (11.7),
/// such as [`TOL`]. Facts that hold together only within a larger tolerance of the solver do not
/// all hold so, whatever the record writes: a solver then keeps the constants of the facts that
/// rank first as written, as rnl-solver does, so that a viewer drops the later ones, in the order
/// of 8.5.
///
/// The record is not finished: when it uses a number, [`finish_record`] gives it the check of its
/// numbers. Its head has no `circuit`; [`write_record_for`] writes one.
pub fn write_record(p: &LevelProblem, solution: &Solution, author: &str, hash: &str) -> Written {
    write_record_for(p, solution, author, hash, None)
}

/// [`write_record`] with `circuit`, the check of the circuit of the level as the solver read it
/// ([`crate::circuit::check`], 17), after `hash` in the head when it is given. A solve writes it,
/// so that a reading of the level once its circuit has changed tells that the record is out of
/// date.
pub fn write_record_for(
    p: &LevelProblem,
    solution: &Solution,
    author: &str,
    hash: &str,
    circuit: Option<&str>,
) -> Written {
    let mut refs = Refs { p, names: generated_names(p), offsets: vec![None; p.usages.len()] };
    let mut unsolved = Vec::new();
    let mut notes = Vec::new();
    let mut needed = vec![false; p.usages.len()];
    let mut lost = |decision: Decision, label: &str, (code, reason): (Code, &str)| {
        unsolved.push(Unsolved { decision, label: label.to_string(), code, reason: reason.to_string() })
    };

    // the branch points, named so as not to clash with the level's names: `rtN`, the first N that
    // is free. Each name taken is the smallest free one, so the search for the next goes on from it
    let taken: std::collections::HashSet<&str> =
        p.names.iter().chain(refs.names.iter().flatten()).map(String::as_str).collect();
    let mut n = 0;
    let mut branch_names: Vec<Option<String>> = Vec::new();
    for (index, b) in solution.branches.iter().enumerate() {
        if coords(b.at).is_err() {
            lost(Decision::Branch { index }, &format!("branch point {index}"), NOT_A_NUMBER);
            branch_names.push(None);
            continue;
        }
        n += 1;
        while taken.contains(format!("rt{n}").as_str()) {
            n += 1;
        }
        branch_names.push(Some(format!("rt{n}")));
    }

    // positions and orientations, a text keeping the axes that the file places it on by what it is
    // attached to, where the solution has it there (13.3)
    let mut placements: Vec<(Reference, [Option<f64>; 2], Option<Orient>)> = Vec::new();
    let located = Located::new(p, solution);
    let mut sorted: Vec<&Placement> = solution.placements.iter().collect();
    sorted.sort_by_key(|pl| pl.object);
    let auxiliary = auxiliary_points(p);
    for pl in sorted {
        // the point of a usage that only helps the solve: the record writes what it holds in place
        if auxiliary.get(pl.object).copied().unwrap_or(false) {
            continue;
        }
        let orientation = Decision::Orientation { object: pl.object };
        // the position on the axes that `on` marks: one alone, or both
        let position = |on: [bool; 2]| Decision::Position {
            object: pl.object,
            axis: match on {
                [true, false] => Some(Axis::X),
                [false, true] => Some(Axis::Y),
                _ => None,
            },
        };
        let given = [pl.x, pl.y];
        let Some(o) = p.objects.get(pl.object) else {
            let label = format!("object {}", pl.object);
            if given.iter().any(Option::is_some) {
                lost(position(given.map(|v| v.is_some())), &label, NOT_IN_PROBLEM);
            }
            if pl.orient.is_some() {
                lost(orientation, &label, NOT_IN_PROBLEM);
            }
            continue;
        };
        let mut at = given;
        if matches!(o.position, Position::At(_)) && at.iter().any(Option::is_some) {
            lost(position(at.map(|v| v.is_some())), &o.label, AT_POINT);
            at = [None, None];
        }
        // a coordinate that is not a number, axis by axis
        let bad = at.map(|v| v.is_some_and(|v| !v.is_finite()));
        if bad.iter().any(|b| *b) {
            lost(position(bad), &o.label, NOT_A_NUMBER);
            at = [at[0].filter(|_| !bad[0]), at[1].filter(|_| !bad[1])];
        }
        let mut orient = pl.orient;
        if orient.is_some() && o.orient.is_none() {
            lost(orientation, &o.label, NO_ORIENTATION);
            orient = None;
        }
        let at = [(Axis::X, at[0]), (Axis::Y, at[1])]
            .map(|(axis, v)| v.filter(|&v| !located.follows(o, pl.object, axis, v)));
        let placed = at.iter().any(Option::is_some);
        if !placed && orient.is_none() {
            continue;
        }
        match refs.reach(&o.reference) {
            Ok(root) => {
                if let Some(u) = root {
                    needed[u] = true;
                }
                placements.push((o.reference.clone(), at, orient));
            }
            Err(why) => {
                let keyless = o.text.as_ref().is_some_and(|t| t.key.is_none());
                let why = if why == ANONYMOUS && o.generated && keyless { RULE_TEXT } else { why };
                // what the file fixes, where the solution has it, a viewer draws there all the same:
                // unsolved are the axes given that the file does not fix so
                let unfixed =
                    [(Axis::X, at[0]), (Axis::Y, at[1])].map(|(axis, v)| v.is_some_and(|v| !fixed_at(o, axis, v)));
                let fixed_orient =
                    orient.is_none_or(|c| matches!(o.orient, Some(OrientSlot::Fixed { code, .. }) if code == c));
                if unfixed.iter().any(|u| *u) {
                    lost(position(unfixed), &o.label, why);
                }
                if orient.is_some() && !fixed_orient {
                    lost(orientation, &o.label, why);
                }
            }
        }
    }

    // the wires routed for ROUTE: new wires
    let mut routed: Vec<(&RouteIntent, Vec<Piece>)> = Vec::new();
    for (index, rw) in solution.wires.iter().enumerate() {
        let decision = Decision::RoutedWire { index };
        let Some(route) = p.routes.get(rw.route) else {
            lost(decision, &format!("a wire of ROUTE {}", rw.route), NOT_IN_PROBLEM);
            continue;
        };
        let label = format!("a wire of the ROUTE of &{}", written_name(&route.net));
        match refs.wire(&rw.points, &branch_names) {
            Ok((pieces, roots)) => {
                for u in roots {
                    needed[u] = true;
                }
                routed.push((route, pieces));
            }
            Err((code, why)) => lost(decision, &label, (code, &why)),
        }
    }

    // the routes of the wires written in RNL: WIRE given the wire (13.1)
    let mut rewrites: Vec<(Reference, Vec<Piece>)> = Vec::new();
    let mut sorted: Vec<&WireRoute> = solution.wire_routes.iter().collect();
    sorted.sort_by_key(|r| r.wire);
    for wr in sorted {
        let decision = Decision::WireRoute { wire: wr.wire };
        let Some(wire) = p.wires.get(wr.wire) else {
            lost(decision, &format!("wire {}", wr.wire), NOT_IN_PROBLEM);
            continue;
        };
        let root = match refs.reach(&wire.reference) {
            Ok(root) => root,
            Err(why) => {
                lost(decision, &wire.label, why);
                continue;
            }
        };
        let (pieces, roots) = match refs.wire(&wr.points, &branch_names) {
            Ok(found) => found,
            Err((code, why)) => {
                lost(decision, &wire.label, (code, &why));
                continue;
            }
        };
        for u in root.into_iter().chain(roots) {
            needed[u] = true;
        }
        let splitting = !wire.generated
            && wr.points.iter().any(|p| matches!(p, WirePoint::Branch(_)))
            && p.routes.iter().any(|route| wire.nets.contains(&route.net));
        let ordered = keeps_points(wire, &wr.points, splitting);
        let strict_split = splitting && ordered && keeps_shape(&located, wire, &wr.points);
        if wire.mode != "auto" && !strict_split {
            notes.push(format!(
                "the route of {}: the wire is not \"auto\" but {}, so its route was not the solver's to choose (13.1); written as given",
                wire.label,
                written_string(&wire.mode)
            ));
        }
        if !ordered {
            notes.push(format!(
                "the route of {} does not keep the points of the wire in order with bends only between them, as a solver should (13.1); written as given",
                wire.label
            ));
        }
        rewrites.push((wire.reference.clone(), pieces));
    }

    let mut extra_junctions = Vec::new();
    let mut accepted_junctions: Vec<&PointRef> = Vec::new();
    if p.junction.effective().definition.is_some() {
        for (index, point) in solution.junctions.iter().enumerate() {
            // Existing dots need no writable reference: nothing is emitted for them.
            if junction_point_exists(p, point)
                && p.existing_junctions.iter().any(|existing| {
                    crate::problem::junction_point_identity(existing)
                        .is_some_and(|id| Some(id) == crate::problem::junction_point_identity(point))
                })
            {
                continue;
            }
            // An unreachable repeated request is still unsolved, so validate before
            // suppressing requests already emitted by this record.
            match refs.junction(point) {
                Ok((reference, root)) => {
                    if accepted_junctions.iter().any(|existing| {
                        crate::problem::junction_point_identity(existing)
                            .is_some_and(|id| Some(id) == crate::problem::junction_point_identity(point))
                    }) {
                        continue;
                    }
                    if let Some(root) = root {
                        needed[root] = true;
                    }
                    accepted_junctions.push(point);
                    extra_junctions.push((index, reference, point.clone()));
                }
                Err(why) => lost(Decision::Junction { index }, &crate::problem::point_name(p, point), why),
            }
        }
    }

    // the usages written out first, in order: the objects that each makes are numbered after those
    // of the authored records and of the usages before it (5.9)
    let mut next = p.authored_numbers;
    for (k, u) in p.usages.iter().enumerate() {
        if needed[k] && refs.names[k].is_some() {
            refs.offsets[k] = Some(next);
            next += u.written_numbers;
        }
    }

    let mut statements = Vec::new();
    for (k, u) in p.usages.iter().enumerate() {
        if let (true, Some(name)) = (needed[k], &refs.names[k]) {
            statements.push(usage_statement(u, name));
        }
    }
    for (b, name) in solution.branches.iter().zip(&branch_names) {
        if let (Some(name), Ok(xy)) = (name, coords(b.at)) {
            statements.push(format!("%{name} = {xy}"));
        }
    }
    for (r, at, orient) in &placements {
        let mut parts = Vec::new();
        match at {
            [Some(x), Some(y)] => parts.push(format!("@PLACE({}, {})", fmt_num(*x), fmt_num(*y))),
            [Some(x), None] => parts.push(format!("@PLACE(x={})", fmt_num(*x))),
            [None, Some(y)] => parts.push(format!("@PLACE(y={})", fmt_num(*y))),
            [None, None] => {}
        }
        if let Some(code) = orient {
            parts.push(format!("@ORIENT(\"{}\")", code.as_str()));
        }
        statements.push(format!("{} {}", refs.text(r), parts.join(" => ")));
    }
    let list = |pieces: &[Piece]| pieces.iter().map(|q| refs.piece(q)).collect::<Vec<_>>().join(" ");
    for (route, pieces) in &routed {
        let mut params = vec!["mode=\"straight\"".to_string()];
        params.extend(route.style.iter().map(|(k, v)| format!("{}={}", k, written_lit(v))));
        statements.push(format!("&{} @WIRE({}) {{{}}}", written_name(&route.net), params.join(", "), list(pieces)));
    }
    for (r, pieces) in &rewrites {
        statements.push(format!("{} @WIRE(mode=\"straight\") {{{}}}", refs.text(r), list(pieces)));
    }
    let junction = p.junction.effective().definition.as_deref();
    let warnings = p.junction.warning().into_iter().collect();
    let mut junctions = Vec::new();
    for (index, (b, name)) in solution.branches.iter().zip(&branch_names).enumerate() {
        if let (true, Some(name), Some(definition)) = (b.junction, name, junction) {
            junctions.push(JunctionWrite {
                statement: statements.len(),
                span: 0..0,
                target: format!("%{name}"),
                original: None,
                decision: Decision::Branch { index },
            });
            statements.push(format!("{definition} @ATTACH %{name}"));
        }
    }

    if let Some(definition) = junction {
        for (index, point, original) in extra_junctions {
            junctions.push(JunctionWrite {
                statement: statements.len(),
                span: 0..0,
                target: refs.text(&point),
                original: Some(original),
                decision: Decision::Junction { index },
            });
            statements.push(format!("{definition} @ATTACH {}", refs.text(&point)));
        }
    }

    let circuit = circuit.map(|c| format!(", circuit={}", written_string(c))).unwrap_or_default();
    let head = format!(
        "@RNL(type=\"generated\", priority=\"high\", author={}, hash={}{circuit})",
        written_string(author),
        written_string(hash)
    );
    let record = if statements.is_empty() {
        format!("{head} {{}}")
    } else {
        format!("{head} {{\n  {}\n}}", statements.join(";\n  "))
    };
    let mut offset = head.len() + 5; // " {\n  "
    for (index, statement) in statements.iter().enumerate() {
        if let Some(junction) = junctions.iter_mut().find(|junction| junction.statement == index) {
            junction.span = offset..offset + statement.len();
        }
        offset += statement.len() + 4; // ";\n  "
    }
    Written { record, unsolved, notes, warnings, junctions }
}

/// How deep the points that points are placed from are followed: as far as any problem has them
/// ([`crate::problem::MOST_POSITION_DEPTH`]).
const MAX_DEPTH: usize = crate::problem::MOST_POSITION_DEPTH;

/// A coordinate of a point on an axis.
fn along((x, y): Pt, axis: Axis) -> f64 {
    match axis {
        Axis::X => x,
        Axis::Y => y,
    }
}

/// The coordinate that a slot fixes (11.1).
fn fixed(slot: &Slot) -> Option<f64> {
    match slot {
        Slot::Fixed { value, .. } => Some(*value),
        Slot::Free => None,
    }
}

/// A solution with the problem it solves, its placements and the offsets of the problem's texts
/// found by object: the first placement of each object, and the first offset of each text on each
/// axis, as a search of them in order finds them.
struct Located<'a> {
    p: &'a LevelProblem,
    s: &'a Solution,
    placed: HashMap<usize, &'a Placement>,
    offsets: HashMap<(usize, Axis), (&'a PointRef, f64)>,
}

impl<'a> Located<'a> {
    fn new(p: &'a LevelProblem, s: &'a Solution) -> Located<'a> {
        let mut placed = HashMap::new();
        for pl in &s.placements {
            placed.entry(pl.object).or_insert(pl);
        }
        let mut offsets = HashMap::new();
        for f in &p.facts {
            if let FactKind::Offset { text, from, axis, value } = &f.kind {
                offsets.entry((*text, *axis)).or_insert((from, *value));
            }
        }
        Located { p, s, placed, offsets }
    }

    /// The orientation of an object once the record is read: the solution's, or the one an ORIENT
    /// of the file gives, or `"R0"` (11.2).
    fn orientation(&self, k: usize) -> Orient {
        let solved = self.placed.get(&k).and_then(|pl| pl.orient);
        let written = match self.p.objects.get(k).and_then(|o| o.orient.as_ref()) {
            Some(OrientSlot::Fixed { code, .. }) => Some(*code),
            _ => None,
        };
        solved.or(written).unwrap_or(Orient::R0)
    }

    /// Where a point of the problem is on an axis once the record is read (14.1): an object where
    /// the solution places it, or else where the facts of the file fix it, a text that its owner's
    /// symbol places with its owner (13.3), an object drawn at the point of its main object there
    /// (12.1); a pin turned with its object (9.2.4); the middle of the extent of a set (6.5). None
    /// for a point that neither the solution nor the file places.
    fn coordinate(&self, r: &PointRef, axis: Axis, depth: usize) -> Option<f64> {
        let p = self.p;
        debug_assert!(depth <= MAX_DEPTH, "a point follows more than {MAX_DEPTH} points");
        if depth > MAX_DEPTH {
            return None;
        }
        match r {
            PointRef::Origin(k) => {
                let o = p.objects.get(*k)?;
                if let Position::At(main) = &o.position {
                    return self.coordinate(main, axis, depth + 1);
                }
                if let Some(v) = self.placed.get(k).and_then(|pl| pl.on(axis)) {
                    return Some(v);
                }
                match &o.position {
                    Position::Own { x, y } => fixed(if axis == Axis::X { x } else { y }),
                    Position::InSymbol { replaced: Some((a, slot)), .. } if *a == axis => fixed(slot),
                    Position::InSymbol { owner, .. } => {
                        let base = self.coordinate(&PointRef::Origin(*owner), axis, depth + 1)?;
                        let turn = self.orientation(*owner);
                        Some(base + along(turn.apply(o.symbol_local(turn)?), axis))
                    }
                    Position::At(_) => None,
                }
            }
            PointRef::Pin { object, pin, .. }
            | PointRef::SymbolPin { object, pin, .. }
            | PointRef::PinPosition { object, pin, .. } => {
                let o = p.objects.get(*object)?;
                let pos = p.symbols.get(o.symbol?)?.pins.get(*pin)?.pos;
                let base = self.coordinate(&PointRef::Origin(*object), axis, depth + 1)?;
                Some(base + along(self.orientation(*object).apply(pos), axis))
            }
            PointRef::Centre(members) => {
                let mut values = members.iter().map(|m| self.coordinate(m, axis, depth + 1));
                let first = values.next()??;
                let (lo, hi) = values.try_fold((first, first), |(lo, hi), v| v.map(|v| (lo.min(v), hi.max(v))))?;
                Some((lo + hi) / 2.0)
            }
        }
    }

    /// Whether the solution has object `k`, `o`, at `v` on an axis on which the file places it by
    /// what it is attached to (13.3): a text by its offset on that axis, or by its owner's symbol on
    /// an axis that the scene does not replace (9.2.5), within [`TOL`]. The record then writes no
    /// PLACE there, which would replace it. A text attached to a point that neither the solution
    /// nor the file places follows it all the same.
    fn follows(&self, o: &ProblemObject, k: usize, axis: Axis, v: f64) -> bool {
        let offset = self.offsets.get(&(k, axis)).copied();
        let target = match (&o.position, offset) {
            (_, Some((from, value))) => self.coordinate(from, axis, 0).map(|c| c + value),
            (position @ Position::InSymbol { owner, .. }, None) if position.from_symbol(axis) => {
                let base = self.coordinate(&PointRef::Origin(*owner), axis, 0);
                let turn = self.orientation(*owner);
                base.zip(o.symbol_local(turn)).map(|(c, local)| c + along(turn.apply(local), axis))
            }
            _ => return false,
        };
        target.is_none_or(|t| (v - t).abs() <= TOL)
    }
}

/// Whether a fact of the file fixes the coordinate of an object on an axis at `v`, within [`TOL`]
/// (11.1): its own coordinate there, or that of a text on the axis that the scene gives it (13.3).
fn fixed_at(o: &ProblemObject, axis: Axis, v: f64) -> bool {
    let slot = match &o.position {
        Position::Own { x, y } => Some(if axis == Axis::X { x } else { y }),
        Position::InSymbol { replaced: Some((a, slot)), .. } if *a == axis => Some(slot),
        _ => None,
    };
    slot.and_then(fixed).is_some_and(|value| (value - v).abs() <= TOL)
}

/// The record of the solver of a level, finished: `record` is what [`write_record`] gives for the
/// problem `p`. When it uses a number, the record with `numbering` in its head, the check of its
/// numbers (5.9); otherwise the record as it is: a record that uses no number needs no
/// `numbering` (5.9).
///
/// The check covers the objects of the authored records of the level and the record's own: the
/// coordinates in its wires, the bodies of the usages it writes out, its junctions. So the document
/// is read again with the record in place of the level's records of the solver, and the check is
/// [`level_check`] of the level, the check of the text
/// as written. `doc` is the host document that the problem was read from, such as
/// [`crate::Interpretation::doc`]; `files` and `options` are what it was read with, packages
/// included (`rnl_view::finish_record` adds the bundled ones).
pub fn finish_record(
    doc: &HostDocument,
    files: &dyn Provider,
    options: &Options,
    p: &LevelProblem,
    record: &str,
) -> String {
    LevelFinisher::new(doc, options, p).finish(files, record)
}

/// [`finish_record`] for records of the solver of one level one after another, such as the trials
/// of the dots of a level (13.2). The document read again with each record in place of the level's
/// records of the solver counts the objects of the authored records first, reading the document
/// without its records of the solver (5.9); that reading is the same for every record of the
/// level, so it is made once, for the first record that uses a number. Every call is given the
/// same `files`.
///
/// When the document has levels in files other than the level's, it is read again for the level's
/// file alone ([`Options::only_file`]): its levels, the circuits above them and what they read of
/// the rest, each level built as the whole document builds it, so the check of the level's numbers
/// is the one a reading of the whole document gives (5.9), without reading the levels of the other
/// files. For a written record, [`Self::finish_read`] uses the scope requested at construction so
/// its caller can reuse the count when reading that record back. With [`Options::check_whole`], each
/// record is finished on the whole document as well, and the two checks are asserted to be the same.
pub struct LevelFinisher<'a> {
    doc: &'a HostDocument,
    options: Options,
    p: &'a LevelProblem,
    counts: RefCell<AuthoredCounts>,
    /// Scope of the reading that takes the count of a written record.
    written_scope: Option<String>,
}

impl<'a> LevelFinisher<'a> {
    /// The finisher of the records of the level of `p`, read from `doc` with `options`, as
    /// [`finish_record`] takes them.
    pub fn new(doc: &'a HostDocument, options: &Options, p: &'a LevelProblem) -> LevelFinisher<'a> {
        let written_scope = options.only_file.clone();
        let options = Options {
            generated: true,
            problems: false,
            only_file: level_file_scope(doc, p.level).or(options.only_file.clone()),
            ..options.clone()
        };
        LevelFinisher { doc, options, p, counts: RefCell::default(), written_scope }
    }

    /// The record with the check of the level's numbers that `read` gives, as it is when it has none.
    fn checked(&self, read: &crate::Interpretation, record: &str) -> String {
        match level_check(read, self.p.level) {
            Some(check) => with_numbering(record, check),
            None => record.to_string(),
        }
    }

    /// With [`Options::check_whole`], that a reading of the whole document `doc` gives the record
    /// `finished` as well: a level's numbers read of its file alone are those of the whole document.
    fn same_as_whole(&self, doc: HostDocument, files: &dyn Provider, record: &str, finished: &str) {
        let whole = Options { only_file: None, only_level: None, ..self.options.clone() };
        let read = interpret_numbering(doc, files, &whole, &mut AuthoredCounts::default(), false);
        assert_eq!(self.checked(&read, record), finished, "the level's numbers read of its file alone");
    }

    /// Whether a record finished is finished on the whole document as well: with
    /// [`Options::check_whole`], and in a debug build for a reading of one level ([`Options::only_level`]).
    fn checks_whole(&self) -> bool {
        self.options.check_whole || (cfg!(debug_assertions) && self.options.only_level.is_some())
    }

    /// The level of the records finished.
    pub fn level(&self) -> usize {
        self.p.level
    }

    /// The record finished, as [`finish_record`] gives it.
    pub fn finish(&self, files: &dyn Provider, record: &str) -> String {
        let p = self.p;
        if !record_uses_numbers(record) {
            return record.to_string();
        }
        let mut doc = self.doc.clone();
        let Some(level) = doc.levels.get_mut(p.level) else { return record.to_string() };
        let file = level.file.clone();
        level.records.retain(|r| r.file != file || record_type(r) != "generated");
        level.records.push(placed(record, &file, level.end_line.max(1)));
        let whole = self.checks_whole().then(|| doc.clone());
        let read = interpret_numbering(doc, files, &self.options, &mut self.counts.borrow_mut(), true);
        let finished = self.checked(&read, record);
        if let Some(whole) = whole {
            self.same_as_whole(whole, files, record, &finished);
        }
        finished
    }

    /// The bindings of the names of the readings it finishes ([`Options::bindings`]): a document
    /// read for [`Self::finish_read`] is read with them.
    pub fn bindings(&self) -> &[crate::host::Binding] {
        &self.options.bindings
    }

    /// The leaf subcircuit names of the readings it finishes ([`Options::leaves`]): a document
    /// read for [`Self::finish_read`] suppresses Auto Include for them.
    pub fn leaves(&self) -> &[String] {
        &self.options.leaves
    }

    /// A record that uses a number ([`record_uses_numbers`]) finished as [`Self::finish`] finishes
    /// it, the document read again being `doc`: the host document read from its files with
    /// `record` written into the level's file in place of its records of the solver, as the solve
    /// writes it, read with `files`. The objects of the authored records are taken from `counts`
    /// when it has them, and `counts` is given those this reading counts
    /// ([`crate::interpret_taking`] says what they have to be). [`Self::finish`] gives a record that
    /// uses no number as it is.
    pub fn finish_read(
        &self,
        doc: HostDocument,
        files: &dyn Provider,
        record: &str,
        counts: &mut AuthoredCounts,
    ) -> String {
        let whole = self.checks_whole().then(|| doc.clone());
        let options = Options { only_file: self.written_scope.clone(), ..self.options.clone() };
        let read = interpret_numbering(doc, files, &options, counts, false);
        let finished = self.checked(&read, record);
        if let Some(whole) = whole {
            self.same_as_whole(whole, files, record, &finished);
        }
        finished
    }
}

/// The file a reading for the level `level` of `doc` is of ([`Options::only_file`]): the level's own,
/// when the document has levels in other files; none when that file is the whole document, which is
/// then read as one. Each level a reading of one file builds is the one the whole document builds.
pub fn level_file_scope(doc: &HostDocument, level: usize) -> Option<String> {
    let file = doc.levels.get(level).map(|l| l.file.clone())?;
    doc.levels.iter().any(|l| l.file != file).then_some(file)
}

/// Whether a record of the solver uses a number (5.9): then it is finished with `numbering`.
pub fn record_uses_numbers(record: &str) -> bool {
    let ast = parse_record_features(record, true, true);
    ast.body.as_ref().is_some_and(|b| b.members.iter().any(|m| uses_number(m)))
}

/// Whether `text` is a record of the solver: its head has `type="generated"`.
pub fn is_solver_record(text: &str) -> bool {
    crate::interp::unit::is_generated_record(&crate::syntax::parse_record(text))
}

/// The lines of the record of the solver of `level` in the level's own file in `doc`, first and
/// last, when it has exactly one there.
pub fn solver_record_lines(doc: &HostDocument, level: usize) -> Option<(u32, u32)> {
    let lv = doc.levels.get(level)?;
    let mut found = lv.records.iter().filter(|r| r.file == lv.file && record_type(r) == "generated");
    let one = found.next()?;
    found.next().is_none().then_some(one.lines)
}

/// A record as a host adapter would cut it out of the lines from `line` of `file` on.
fn placed(text: &str, file: &str, line: u32) -> Record {
    let mut segs = Vec::new();
    let mut off = 0;
    for (k, l) in text.split('\n').enumerate() {
        segs.push(Seg { off, file: file.to_string(), line: line + k as u32, col: 0 });
        off += l.chars().count() + 1;
    }
    let last = line + segs.len().saturating_sub(1) as u32;
    Record { text: text.to_string(), segs, lines: (line, last), file: file.to_string() }
}

/// A record with `numbering="…"` added at the end of its head (2.8, 5.9).
fn with_numbering(record: &str, check: &str) -> String {
    let field = format!("numbering={}", written_string(check));
    let chars: Vec<char> = record.chars().collect();
    let head = "@RNL(".chars().count();
    if !record.starts_with("@RNL(") {
        let rest = record.strip_prefix("@RNL").unwrap_or(record);
        return format!("@RNL({field}){rest}");
    }
    // the bracket that closes the head, outside strings, where `""` is a quote (3.7)
    let mut k = head;
    let mut in_string = false;
    while k < chars.len() {
        match chars[k] {
            '"' if in_string && chars.get(k + 1) == Some(&'"') => k += 1,
            '"' => in_string = !in_string,
            ')' if !in_string => break,
            _ => {}
        }
        k += 1;
    }
    let before: String = chars[..k].iter().collect();
    let after: String = chars[k..].iter().collect();
    let sep = if before.trim_end().ends_with('(') { "" } else { ", " };
    format!("{}{sep}{field}{after}", before.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs() {
        assert_eq!(slug("#M1:s"), "M1_s");
        assert_eq!(slug("&\"D<3>\""), "D_3");
        assert_eq!(slug("gnd_stub"), "gnd_stub");
        assert_eq!(slug("{#M1 #M2}"), "M1_M2");
    }

    #[test]
    fn numbering_goes_at_the_end_of_the_head() {
        let check = "0123456789abcdef";
        assert_eq!(
            with_numbering("@RNL(type=\"generated\", author=\"a (b) \"\"c)\"\"\") {}", check),
            "@RNL(type=\"generated\", author=\"a (b) \"\"c)\"\"\", numbering=\"0123456789abcdef\") {}"
        );
        assert_eq!(with_numbering("@RNL() {\n  #R1\n}", check), "@RNL(numbering=\"0123456789abcdef\") {\n  #R1\n}");
        assert_eq!(with_numbering("@RNL {}", check), "@RNL(numbering=\"0123456789abcdef\") {}");
    }

    #[test]
    fn a_record_placed_maps_its_lines() {
        let r = placed("@RNL {\n  #R1 @PLACE(1, 2)\n}", "t.sp", 7);
        assert_eq!(r.lines, (7, 9));
        assert_eq!((r.loc(9).line, r.loc(9).col), (8, 3));
    }
}
