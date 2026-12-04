//! Candidates and the relations of the solver's own (plan 5.5).
//!
//! A **candidate** ([`Candidate`]) is a set of discrete decisions: the orientation of every free
//! orientation class, the side taken of each authored alternative, and the rows of the elements, the
//! top first, each left to right. The line layout (`crate::lines`) and the group tree
//! (`crate::tree`) each make one; the orientations of a candidate are those of its classes
//! ([`orientations_with`]), the values of a class ranked by the pins it turns towards what they
//! connect to ([`ranked_values`]).
//!
//! The layouts keep their decisions by **relations** ([`Relation`], [`Tagged`]): an orientation, a
//! side of an alternative, a bound, extents apart on an axis, or one of several lists of bounds.
//! Each relation is a unit of the solver's own, ranked after every fact (8.5): the resolution takes
//! it in after the facts kept ([`with_relations`]), and one that does not fit with them is dropped,
//! never a fact.
//!
//! The module also has what the layouts share to place a port or a free supply or ground symbol
//! beside the pin it connects to ([`attachments`]), the boxes of the objects with what hangs on them
//! ([`effective_box`]), the gaps between them, and the domain of a free class ([`domain`]).

use std::collections::{BTreeMap, BTreeSet};

use num_traits::Zero;
use rnl_runtime::geom::Orient;

use crate::model::{Bound, Choice, ChoiceKind, LitKey, Model, OrientEffect, PointId, Unit, VarKind};
use crate::orient::inverse;
use crate::rational::{from_f64, int, Q};
use crate::resolve::{Limits, Outcome, Resolver};
use crate::simplex::LinExpr;
use crate::structure::{FreeClass, PinKey, PortKind, Role, Source, Structure};
use crate::{SolverOptions, Work};

/// The gap between neighbours in a row, and between blocks, in units.
pub(crate) const HGAP: i64 = 2;
/// The gap between neighbouring rows.
pub(crate) const VGAP: i64 = 2;
/// How far a port is from the box of what it connects to, and a supply or ground symbol from its
/// pin.
pub(crate) const ATTACH_GAP: i64 = 2;

/// Where a port or a free supply or ground symbol goes: beside a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Right,
    Below,
    Above,
}

/// A port or a supply or ground symbol that no fact places, put beside the pin it connects to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Attach {
    pub aside: i64,
    pub host: PinKey,
    pub side: Side,
    /// For a port that the router joins to a pin that leaves up or down: the pin on its net, in
    /// the next row that way, that leaves back towards the host's. The port hangs in the gap
    /// between the two rows, beside the wire that joins those pins, and that pin is kept beyond
    /// it, so that the port's wire meets that one in its middle (quality review SE-13).
    pub facing: Option<PinKey>,
}

/// A candidate: the discrete decisions of a layout (see the module).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Candidate {
    pub ways: Vec<usize>,
    /// The orientation of each free class, by its index in `Open::classes`: the orientation of its
    /// root.
    pub values: Vec<Orient>,
    /// The rows, the top first, each left to right.
    pub rows: Vec<Vec<usize>>,
    /// Where it comes from: "lines", "tree" or "previous".
    pub origin: &'static str,
}

impl Candidate {
    /// The orientation of every object: the free classes as the candidate says, the others as the
    /// witness of the resolution has them.
    pub(crate) fn orientations(&self, s: &Structure) -> Vec<Orient> {
        orientations_with(s, &self.values, &self.ways)
    }
}

/// The orientation of every object given the values of the free classes.
pub(crate) fn orientations(s: &Structure, values: &[Orient]) -> Vec<Orient> {
    let mut ori = s.witness.orient.clone();
    for (class, value) in s.open.classes.iter().zip(values) {
        let value = fitting(s, class.root, *value);
        for (m, label) in &class.members {
            ori[*m] = value.then(*label);
        }
    }
    if s.language04 {
        crate::beside::face(s, &mut ori);
    }
    ori
}

/// Orientations suggested by a layout, including coordinated changes to a relation list.
pub(crate) fn orientations_with(s: &Structure, values: &[Orient], ways: &[usize]) -> Vec<Orient> {
    oriented(s, values, ways, true)
}

/// Enumerate all legal directions before the line search ranks current preferences.
pub(crate) fn orientations_given(s: &Structure, values: &[Orient], ways: &[usize]) -> Vec<Orient> {
    oriented(s, values, ways, false)
}

fn oriented(s: &Structure, values: &[Orient], ways: &[usize], fit: bool) -> Vec<Orient> {
    if !s.open.search_classes {
        if fit {
            return orientations(s, values);
        }
        let mut ori = s.witness.orient.clone();
        for (class, value) in s.open.classes.iter().zip(values) {
            let value = class.allowed_or(*value);
            for (m, label) in &class.members {
                ori[*m] = value.then(*label);
            }
        }
        if s.language04 {
            crate::beside::face(s, &mut ori);
        }
        return ori;
    }
    let Some(classes) = crate::search_choices::classes(s, &s.open.ways, ways) else { return orientations(s, values) };
    let mut ori = s.witness.orient.clone();
    for (class, value) in s.open.classes.iter().zip(values) {
        let value = if fit { fitting(s, class.root, *value) } else { class.allowed_or(*value) };
        for (m, _) in &class.members {
            let (_, label) = classes.find(*m);
            ori[*m] = value.then(label);
        }
    }
    for (m, value) in ori.iter_mut().enumerate() {
        let (root, label) = classes.find(m);
        if let Some(fixed) = classes.fixed(root) {
            *value = fixed.value.then(label);
        }
    }
    crate::beside::face(s, &mut ori);
    ori
}

/// Use a feasible current-directed orientation when a candidate proposes one outside that set.
fn fitting(s: &Structure, root: usize, value: Orient) -> Orient {
    let class = s.open.classes.iter().find(|c| c.root == root);
    let allows = |v: Orient| class.is_none_or(|c| c.allows(v));
    match s.fitting.get(&root) {
        Some(values) if !values.contains(&value) || !allows(value) => values
            .iter()
            .copied()
            .find(|v| allows(*v))
            .unwrap_or_else(|| class.map_or(values[0], |c| c.allowed_or(value))),
        _ => class.map_or(value, |c| c.allowed_or(value)),
    }
}

/// What a relation is for, to say which were dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RelKind {
    Orientation,
    Separation,
    /// A symbol clear of a free text it was put on (`crate::coords`).
    FreeText,
    Attachment,
    Row,
    Gap,
    Column,
}

impl RelKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            RelKind::Orientation => "orientation",
            RelKind::Separation => "separation of overlapping symbols",
            RelKind::FreeText => "symbol clear of a free text",
            RelKind::Attachment => "port or symbol beside its pin",
            RelKind::Row => "row alignment",
            RelKind::Gap => "gap between neighbours in a row",
            RelKind::Column => "column",
        }
    }
}

/// A term of a relation: a point of the model with a coefficient.
pub(crate) type Term = (PointId, Q);

/// A relation of the solver's own, one unit of the resolution (8.5).
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Relation {
    /// An orientation class takes a value: the orientation of its root (11.2).
    Orient { root: usize, value: Orient },
    /// An authored alternative, as a preference below all kept facts.
    Way { fact: usize, value: usize },
    /// `lo ≤ Σ aᵢ pᵢ ≤ hi` on an axis.
    Linear { axis: usize, terms: Vec<Term>, lo: Option<Q>, hi: Option<Q> },
    /// Every point of `low` plus its offset is at most some `t`, and every point of `high` plus
    /// its offset at least `t + gap`: the extents apart on an axis.
    Apart { axis: usize, low: Vec<Term>, high: Vec<Term>, gap: Q },
    /// One of several lists of lower bounds `Σ aᵢ pᵢ ≥ c` on an axis, the first preferred.
    OneOf(Vec<Vec<(usize, Vec<Term>, Q)>>),
}

/// A relation and what it is for.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tagged {
    pub kind: RelKind,
    pub rel: Relation,
}

impl Relation {
    /// The relation as the unit `index` of a model, its separator made in the model.
    pub(crate) fn unit(&self, model: &mut Model, index: usize) -> Unit {
        let mut fixed = Vec::new();
        let mut choices = Vec::new();
        let mut orient = OrientEffect::None;
        let mut touched: [BTreeSet<PointId>; 2] = [BTreeSet::new(), BTreeSet::new()];
        let expr = |model: &Model, terms: &[Term]| {
            LinExpr::from_terms(terms.iter().map(|(p, a)| (model.var(*p), a.clone())), Q::zero())
        };
        match self {
            Relation::Orient { root, value } => orient = OrientEffect::Fix { object: *root, code: *value },
            Relation::Way { fact, value } => orient = crate::search_choices::effect(&model.units[*fact].orient, *value),
            Relation::Linear { axis, terms, lo, hi } => {
                touched[*axis].extend(terms.iter().map(|(p, _)| *p));
                fixed.push(Bound { axis: *axis, expr: expr(model, terms), lo: lo.clone(), hi: hi.clone() });
            }
            Relation::Apart { axis, low, high, gap } => {
                let a = *axis;
                touched[a].extend(low.iter().chain(high).map(|(p, _)| *p));
                if let ([(l, ol)], [(h, oh)]) = (low.as_slice(), high.as_slice()) {
                    // h + oh ≥ l + ol + gap
                    let e = LinExpr::diff(model.var(*h), model.var(*l));
                    fixed.push(Bound::at_least(a, e, gap + ol - oh));
                } else {
                    let before: Vec<PointId> = low.iter().map(|(p, _)| *p).collect();
                    let t = model.new_var(VarKind::Separator { unit: index, gap: 0, before });
                    for (p, o) in low {
                        fixed.push(Bound::at_most(a, LinExpr::diff(model.var(*p), t), -o));
                    }
                    for (p, o) in high {
                        fixed.push(Bound::at_least(a, LinExpr::diff(model.var(*p), t), gap - o));
                    }
                }
            }
            Relation::OneOf(alternatives) => {
                let values: Vec<Vec<Bound>> = alternatives
                    .iter()
                    .map(|bounds| {
                        bounds
                            .iter()
                            .map(|(axis, terms, c)| {
                                touched[*axis].extend(terms.iter().map(|(p, _)| *p));
                                Bound::at_least(*axis, expr(model, terms), c.clone())
                            })
                            .collect()
                    })
                    .collect();
                choices.push(Choice { key: LitKey::Side(index), kind: ChoiceKind::Ranked, values });
            }
        }
        let [x, y] = touched;
        Unit {
            fixed,
            choices,
            orient,
            touched: [x.into_iter().collect(), y.into_iter().collect()],
            centres: [Vec::new(), Vec::new()],
        }
    }
}

/// What became of the relations that [`with_relations`] takes in.
pub(crate) struct Taken {
    /// Whether each was kept.
    pub kept: Vec<bool>,
    /// Whether a cap of work ran out deciding any of them (`Outcome::Undecided`, `Structure::caps`):
    /// those were dropped without a conflict.
    pub undecided: bool,
}

/// The facts kept and then the relations, taken in by a resolution that starts from the witness
/// (8.5): `f` is given the resolution, its model, and what became of the relations. The solver's
/// own use of the resolution: bounded by the caps of work of the structure, not by the time limit
/// of 8.5, so that the candidates do not depend on the machine.
pub(crate) fn with_relations<R>(
    s: &Structure,
    relations: &[Tagged],
    work: &mut Work,
    f: impl FnOnce(&mut Resolver, &Model, &Taken) -> R,
) -> R {
    let mut model = s.model.clone();
    let base = model.units.len();
    let units: Vec<Unit> = relations.iter().enumerate().map(|(i, r)| r.rel.unit(&mut model, base + i)).collect();
    model.units.extend(units);
    let ways: Vec<usize> =
        relations.iter().enumerate().filter_map(|(i, r)| matches!(r.rel, Relation::Way { .. }).then_some(i)).collect();
    let mut way_undecided = false;
    if !ways.is_empty() {
        // Alternatives are one trial: if any conflicts, restore the whole batch. Kept
        // predicates are replayed unchanged, including when the budget has expired.
        let mut trial = Resolver::new(&model, s.objects.len(), Limits::Caps(s.caps));
        trial.seed(s.witness.clone());
        crate::budget::without(|| {
            for &f in &s.kept {
                let kept = trial.add_at_witness(f);
                debug_assert_eq!(kept, Outcome::Kept);
            }
        });
        let fit = ways.iter().all(|i| {
            let outcome = trial.add(base + i);
            way_undecided |= outcome == Outcome::Undecided;
            outcome == Outcome::Kept
        });
        work.resolve_nodes += trial.nodes;
        work.pivots += trial.pivots();
        drop(trial);
        if !fit {
            for i in ways {
                model.units[base + i].orient = OrientEffect::None;
            }
            // The roots still express the candidate's turns, but member labels revert to
            // the original search view when its selected alternatives were rejected.
            for class in &s.open.classes {
                let root_value = relations.iter().find_map(|r| match r.rel {
                    Relation::Orient { root, value } if root == class.root => Some(value),
                    _ => None,
                });
                let Some(value) = root_value else { continue };
                for (i, r) in relations.iter().enumerate() {
                    let Relation::Orient { root, .. } = r.rel else { continue };
                    if let Some((_, label)) = class.members.iter().find(|(m, _)| *m == root) {
                        model.units[base + i].orient = OrientEffect::Fix { object: root, code: value.then(*label) };
                    }
                }
            }
        }
    }
    let mut r = Resolver::new(&model, s.objects.len(), Limits::Caps(s.caps));
    r.seed(s.witness.clone());
    crate::budget::without(|| {
        for &f in &s.kept {
            let kept = r.add_at_witness(f);
            debug_assert_eq!(kept, Outcome::Kept, "the facts kept hold at the witness");
        }
    });
    let outcomes: Vec<Outcome> = (0..relations.len()).map(|i| r.add(base + i)).collect();
    let taken = Taken {
        kept: outcomes.iter().map(|o| *o == Outcome::Kept).collect(),
        undecided: way_undecided || outcomes.contains(&Outcome::Undecided),
    };
    let out = f(&mut r, &model, &taken);
    work.resolve_nodes += r.nodes;
    work.pivots += r.pivots();
    out
}

/// The point that is an object's origin in the model: its own, or the point it is drawn at.
fn origin(s: &Structure, k: usize) -> Option<PointId> {
    s.model.origin_point.get(k).copied().flatten()
}

/// A box with nothing in it, at the origin.
pub(crate) fn empty_box() -> [Q; 4] {
    [Q::zero(), Q::zero(), Q::zero(), Q::zero()]
}

pub(crate) fn union(a: &mut [Q; 4], b: &[Q; 4]) {
    for i in 0..2 {
        if b[i] < a[i] {
            a[i] = b[i].clone();
        }
        if b[i + 2] > a[i + 2] {
            a[i + 2] = b[i + 2].clone();
        }
    }
}

fn shifted(b: &[Q; 4], d: &[Q; 2]) -> [Q; 4] {
    [&b[0] + &d[0], &b[1] + &d[1], &b[2] + &d[0], &b[3] + &d[1]]
}

/// A constant of a relation rounded up to the grid, so that the coordinates the LP gives stay on
/// it: an inequality between origins on the grid with a constant on it has its optimum on it.
pub(crate) fn up(c: Q, grid: &Option<Q>) -> Q {
    match grid {
        Some(g) if g.is_positive() => (c / g).ceil() * g,
        _ => c,
    }
}

pub(crate) fn grid_of(options: &SolverOptions) -> Option<Q> {
    options.grid.and_then(from_f64).filter(|g| g.is_positive())
}

/// Where each port and free supply or ground symbol goes (see the module): a port beside the pin
/// it connects to, on the side the pin leaves when it leaves sideways, otherwise beside the pin
/// of the topmost element on its net, on the right for an output and on the left otherwise, with
/// the pin that faces that one from the next row, if any, when the router joins them
/// ([`Attach::facing`]); a supply above and a ground below the first pin on their net. Objects
/// that a fact kept reaches are left where the facts put them. One on no net with a pin of an
/// element that the problem shows has no pin to go beside ([`Structure::attach_pins`]); without
/// a name, the solution leaves it free (`crate::structure::ObjectInfo::left_free`).
pub(crate) fn attachments(s: &Structure, rows: &[Vec<usize>], ori: &[Orient]) -> BTreeMap<usize, Attach> {
    let row_of: BTreeMap<usize, usize> =
        rows.iter().enumerate().flat_map(|(r, row)| row.iter().map(move |&k| (k, r))).collect();
    let mut out = BTreeMap::new();
    for (k, info) in s.objects.iter().enumerate() {
        if !info.own || info.fact_touched || info.stub.is_some() || origin(s, k).is_none() || s.pins(k).is_empty() {
            continue;
        }
        match info.role {
            Role::Port => {
                let pins = s.attach_pins(k);
                let sideways = pins.iter().find_map(|&p| match s.exit(p.0, p.1, ori[p.0]) {
                    Some((-1, 0)) => Some((p, Side::Left)),
                    Some((1, 0)) => Some((p, Side::Right)),
                    _ => None,
                });
                let attach = sideways.or_else(|| {
                    let kind = s.ports.iter().find(|p| p.object == k).map_or(PortKind::Unknown, |p| p.kind);
                    let side = if kind == PortKind::Output { Side::Right } else { Side::Left };
                    pins.iter()
                        .min_by_key(|p| (row_of.get(&p.0).copied().unwrap_or(usize::MAX), **p))
                        .map(|&p| (p, side))
                });
                if let Some((host, side)) = attach {
                    // only the router leaves a pin by its lead: a port that its net's wires
                    // written, or nothing, join to the host stays at the host's pin
                    let facing = if s.connections.routed((k, 0), host) {
                        facing_pin(s, &row_of, &pins, host, ori)
                    } else {
                        None
                    };
                    out.insert(k, Attach { host, side, facing, aside: 0 });
                }
            }
            Role::Supply | Role::Ground => {
                if let Some(&host) = s.attach_pins(k).first() {
                    let side = if info.role == Role::Supply { Side::Above } else { Side::Below };
                    out.insert(k, Attach { host, side, facing: None, aside: 0 });
                }
            }
            _ => {}
        }
    }
    out
}

/// The pin on a port's net that faces its host's pin across the gap between two rows (see
/// [`Attach::facing`]): when the host's pin leaves up or down, the first pin of the net, in the
/// next row that way, that leaves the other way.
fn facing_pin(
    s: &Structure,
    row_of: &BTreeMap<usize, usize>,
    pins: &[PinKey],
    host: PinKey,
    ori: &[Orient],
) -> Option<PinKey> {
    let (0, ey) = s.exit(host.0, host.1, ori[host.0])? else { return None };
    let row = *row_of.get(&host.0)?;
    // the rows are listed from the top down
    let next = if ey < 0 { row.checked_add(1)? } else { row.checked_sub(1)? };
    pins.iter().copied().find(|&f| row_of.get(&f.0) == Some(&next) && s.exit(f.0, f.1, ori[f.0]) == Some((0, -ey)))
}

/// Where an attached object's origin is from its host's origin, tight against its gap. A port
/// that the router joins to a pin that leaves up or down goes `ATTACH_GAP` beyond the pin that
/// way, not at its height, which the router reaches only by a jog, as it leaves the pin by its
/// lead (13.7): its wire is then an L to the pin's lead, or a T on the wire the pin leads to
/// (quality review SE-13). A port on a net that wires written draw, or that nothing draws, stays
/// at the pin's height: the wires written are drawn by their mode (13.1), not by the router.
pub(crate) fn attach_offset(s: &Structure, k: usize, a: &Attach, ori: &[Orient]) -> Option<[Q; 2]> {
    let (h, hp) = a.host;
    let hpin = s.pin_offset(h, hp, ori[h])?;
    let ppin = s.pin_offset(k, 0, ori[k])?;
    let gap = int(ATTACH_GAP);
    Some(match a.side {
        Side::Left | Side::Right => {
            // clear of the host's texts too
            let mut hb = dressed_box(s, h, ori[h]).unwrap_or_else(empty_box);
            for b in s.labels_on_pin(h, hp, ori[h]).into_iter().chain(crate::beside::held(s, a.host, ori)) {
                union(&mut hb, &b);
            }
            let pb = s.box_offset(k, ori[k]).unwrap_or_else(empty_box);
            let x = if a.side == Side::Left { &hb[0] - &gap - &pb[2] } else { &hb[2] + &gap - &pb[0] };
            let rise = match s.exit(h, hp, ori[h]) {
                Some((0, ey)) if ey != 0 && s.connections.routed((k, 0), a.host) => int(ATTACH_GAP * ey.signum()),
                _ => Q::zero(),
            };
            [x, &hpin[1] + rise - &ppin[1]]
        }
        Side::Below => [&hpin[0] - &ppin[0], &hpin[1] - &gap - &ppin[1]],
        Side::Above => [&hpin[0] - &ppin[0], &hpin[1] + &gap - &ppin[1]],
    })
    .map(|mut at| {
        let across = usize::from(matches!(a.side, Side::Left | Side::Right));
        at[across] += int(a.aside);
        at
    })
}

/// The box of a symbol with the texts it places.
pub(crate) fn dressed_box(s: &Structure, k: usize, o: Orient) -> Option<[Q; 4]> {
    let mut b = s.box_offset(k, o)?;
    if let Some(l) = s.label_offset(k, o) {
        union(&mut b, &l);
    }
    Some(b)
}

/// The parts of the box of an element with what hangs from it ([`effective_box`]), each about the
/// element's origin: its symbol's box, the box of its texts, each text that offsets place from its
/// origin (`Structure::offset_labels`), each of its stubs with its texts where their facts put
/// them, and each object attached to it with its texts; a port in the gap between two rows only as
/// wide as it is, and no higher than the parts before it.
fn parts(s: &Structure, k: usize, ori: &[Orient], attach: &BTreeMap<usize, Attach>) -> Vec<[Q; 4]> {
    let mut out: Vec<[Q; 4]> = match s.box_offset(k, ori[k]) {
        Some(body) => [Some(body), s.label_offset(k, ori[k])].into_iter().flatten().collect(),
        None => vec![empty_box()],
    };
    out.extend(s.offset_labels.get(&k).into_iter().flatten().cloned());
    if s.language04 {
        for pin in 0..s.pins(k).len() {
            out.extend(s.labels_on_pin(k, pin, ori[k]));
        }
    }
    for &j in s.hanging.get(&k).map_or(&[][..], |v| v) {
        let (Some(at), Some(sb)) = (s.stub_at(j, ori[k], ori[j]), dressed_box(s, j, ori[j])) else { continue };
        out.push(shifted(&sb, &at));
    }
    for (&j, a) in attach.iter().filter(|(_, a)| a.host.0 == k) {
        if let (Some(at), Some(sb)) = (attach_offset(s, j, a, ori), dressed_box(s, j, ori[j])) {
            let mut sb = shifted(&sb, &at);
            if a.facing.is_some() {
                // a port in the gap between two rows widens its host, and leaves its height alone
                let mut b = out[0].clone();
                for p in &out[1..] {
                    union(&mut b, p);
                }
                sb[1] = b[1].clone();
                sb[3] = b[3].clone();
            }
            out.push(sb);
        }
    }
    out
}

/// The box of an element with what hangs from it, the texts of each symbol included: its stubs
/// where their facts put them, and what is attached to it; the union of its [`parts`].
pub(crate) fn effective_box(s: &Structure, k: usize, ori: &[Orient], attach: &BTreeMap<usize, Attach>) -> [Q; 4] {
    let parts = parts(s, k, ori, attach);
    let mut b = parts[0].clone();
    for p in &parts[1..] {
        union(&mut b, p);
    }
    b
}

/// The orientations of a candidate's free classes as relations, one each.
pub(crate) fn orientation_relations(s: &Structure, c: &Candidate) -> Vec<Tagged> {
    if s.open.search_classes {
        let mut out: Vec<Tagged> = s
            .open
            .ways
            .iter()
            .enumerate()
            .map(|(i, w)| Tagged {
                kind: RelKind::Orientation,
                rel: Relation::Way { fact: w.fact, value: c.ways.get(i).copied().unwrap_or(w.taken) },
            })
            .collect();
        let ori = c.orientations(s);
        for class in &s.open.classes {
            for m in
                std::iter::once(class.root).chain(class.members.iter().map(|(m, _)| *m).filter(|m| *m != class.root))
            {
                out.push(Tagged { kind: RelKind::Orientation, rel: Relation::Orient { root: m, value: ori[m] } });
            }
        }
        return out;
    }
    let ori = c.orientations(s);
    s.open
        .classes
        .iter()
        .zip(&c.values)
        .map(|(class, value)| Tagged {
            kind: RelKind::Orientation,
            rel: Relation::Orient {
                root: class.root,
                value: if s.language04 && class.members.len() == 1 {
                    ori[class.members[0].0].then(inverse(class.members[0].1))
                } else {
                    fitting(s, class.root, *value)
                },
            },
        })
        .collect()
}

/// The orientations a free class may take: those that keep the stubs of its members off their
/// bodies, always; that turn the sources of its transistors towards the ground, hang its
/// two-terminal elements with an end on a supply or the ground towards it and lay those between
/// two signals across, and hang its grounds below their pins, as far as the sources in force ask:
/// the ground direction alone hangs an end on the ground down ([`grounded_end_down`]). All eight
/// when none satisfies them.
pub(crate) fn domain(s: &Structure, class: &FreeClass) -> Vec<Orient> {
    let values: Vec<Orient> = domain_of(s, class).into_iter().filter(|v| class.allows(*v)).collect();
    if values.is_empty() {
        class.allowed.clone()
    } else {
        values
    }
}

fn domain_of(s: &Structure, class: &FreeClass) -> Vec<Orient> {
    if let Some(values) = s.fitting.get(&class.root) {
        return values.clone();
    }
    let ok = |v: Orient| {
        class.members.iter().all(|&(m, label)| {
            let o = v.then(label);
            let info = &s.objects[m];
            if stub_on_body(s, m, o) {
                return false;
            }
            if s.has(Source::SourcesDown)
                && ((!s.language04 && !two_terminal_ok(s, m, o)) || (s.language04 && s.against_current(m, o) > 0))
            {
                return false;
            }
            if s.has(Source::GroundsDown) && !grounded_end_down(s, m, o) {
                return false;
            }
            let down = match info.device.n_type() {
                Some(n) if !s.language04 && s.has(Source::SourcesDown) => match (s.drain(m), s.source(m)) {
                    (Some(d), Some(src)) => {
                        let (Some(d), Some(src)) = (s.pin_offset(m, d, o), s.pin_offset(m, src, o)) else {
                            return true;
                        };
                        if n {
                            src[1] < d[1]
                        } else {
                            src[1] > d[1]
                        }
                    }
                    _ => true,
                },
                _ => true,
            };
            let ground = if s.language04 {
                !s.has(Source::GroundsDown) || crate::tree_hang::hangs_upright(s, m, o)
            } else if info.role == Role::Ground && s.has(Source::GroundsDown) {
                match (s.pin_offset(m, 0, o), s.box_offset(m, o)) {
                    (Some(p), Some(b)) => p[1].clone() * int(2) > &b[1] + &b[3],
                    _ => true,
                }
            } else {
                true
            };
            down && ground
        })
    };
    let allowed: Vec<Orient> = Orient::ALL.into_iter().filter(|v| ok(*v)).collect();
    if allowed.is_empty() {
        Orient::ALL.to_vec()
    } else {
        allowed
    }
}

/// Whether a stub of an element, hung where its facts put it from a pin of the element turned by
/// `o`, lies on the element's body.
pub(crate) fn stub_on_body(s: &Structure, m: usize, o: Orient) -> bool {
    let Some(body) = s.box_offset(m, o) else { return false };
    s.hanging.get(&m).is_some_and(|stubs| {
        stubs.iter().any(|&j| {
            let so = s.witness.orient[j];
            let (Some(at), Some(sb)) = (s.stub_at(j, o, so), s.box_offset(j, so)) else { return false };
            let b = shifted(&sb, &at);
            b[0].clone().max(body[0].clone()) < b[2].clone().min(body[2].clone())
                && b[1].clone().max(body[1].clone()) < b[3].clone().min(body[3].clone())
        })
    })
}

/// Whether a two-terminal element turned by `o` hangs an end on a supply up and an end on the
/// ground down, or, with neither, lies across: its pins leave up or down for an end on a rail, left
/// or right between two signals. Other objects, and pins without a direction, are not judged.
fn two_terminal_ok(s: &Structure, m: usize, o: Orient) -> bool {
    let info = &s.objects[m];
    if info.role != Role::Element || info.device.n_type().is_some() || s.pins(m).len() != 2 {
        return true;
    }
    let rail = |j: usize| {
        if s.power.supply_pins.contains(&(m, j)) {
            Some((0, 1))
        } else if s.power.ground_pins.contains(&(m, j)) {
            Some((0, -1))
        } else {
            None
        }
    };
    let rails: Vec<(usize, (i64, i64))> = (0..2).filter_map(|j| rail(j).map(|d| (j, d))).collect();
    if rails.is_empty() {
        (0..2).all(|j| s.exit(m, j, o).is_none_or(|(_, y)| y == 0))
    } else {
        rails.iter().all(|&(j, d)| s.exit(m, j, o).is_none_or(|e| e == d))
    }
}

/// Whether a two-terminal element turned by `o` hangs each end it has on the ground down, towards
/// the ground: the ground direction asks it with or without the current direction, so that a
/// load to the ground stands up even where it would lie across with one turn less (quality review
/// SE-7, its first half). Other objects, and pins without a direction, are not judged.
pub(crate) fn grounded_end_down(s: &Structure, m: usize, o: Orient) -> bool {
    let info = &s.objects[m];
    if info.role != Role::Element || (!s.language04 && info.device.n_type().is_some()) || s.pins(m).len() != 2 {
        return true;
    }
    (0..2).filter(|&j| s.power.ground_pins.contains(&(m, j))).all(|j| s.exit(m, j, o).is_none_or(|e| e == (0, -1)))
        && (0..2).filter(|&j| s.power.supply_up.contains(&(m, j))).all(|j| s.exit(m, j, o).is_none_or(|e| e == (0, 1)))
}

/// The order in which equally good orientations are preferred: unturned, then mirrored, then
/// turned upside down, then a quarter turn.
pub(crate) fn preference(o: Orient) -> u8 {
    match o {
        Orient::R0 => 0,
        Orient::MY => 1,
        Orient::MX => 2,
        Orient::R180 => 3,
        Orient::R90 => 4,
        Orient::R270 => 5,
        Orient::MXR90 => 6,
        Orient::MYR90 => 7,
    }
}

/// How many pins of a class's members, at the class value `value`, leave towards what they are
/// drawn to: one for each pin and target on the side the pin leaves (9.2.4). A stub's pin is where
/// its facts put it from its pin; ports are left out, as they go where the pins leave.
fn facing(s: &Structure, at: &[[Q; 2]], ori: &[Orient], class: &FreeClass, value: Orient) -> i64 {
    let mut score = 0;
    for &(m, label) in &class.members {
        let o = value.then(label);
        for pin in 0..s.pins(m).len() {
            let (Some(e), Some(off)) = (s.exit(m, pin, o), s.pin_offset(m, pin, o)) else { continue };
            let p = [&at[m][0] + &off[0], &at[m][1] + &off[1]];
            for t in s.connections.targets_of((m, pin)) {
                let info = &s.objects[t.0];
                if info.role == Role::Port {
                    continue;
                }
                let v = match &info.stub {
                    Some(stub) if stub.host == (m, pin) => [s.stub_run(t.0, o), stub.rise.clone()],
                    _ => match s.pin_at(at, ori, t.0, t.1) {
                        Some(q) => [&q[0] - &p[0], &q[1] - &p[1]],
                        None => continue,
                    },
                };
                let dot = int(e.0) * &v[0] + int(e.1) * &v[1];
                score += i64::from(dot.is_positive());
            }
        }
    }
    score
}

/// How many pins of elements in the rows of a class's members, that the members' pins are drawn
/// to, lie on the side of their member that its texts are on, at the class value `value`: one for
/// each such pin, by its x on the sketch `at` against the member's origin and the middle of the
/// box of the member's texts (`Structure::label_offset`). A text between two neighbours drawn to
/// each other widens the gap that the wire between them crosses (quality review SE-8).
fn texts_inwards(
    s: &Structure,
    at: &[[Q; 2]],
    ori: &[Orient],
    rows: &[Vec<usize>],
    class: &FreeClass,
    value: Orient,
) -> i64 {
    let row_of = |k: usize| rows.iter().position(|r| r.contains(&k));
    let mut count = 0;
    for &(m, label) in &class.members {
        let Some(row) = row_of(m) else { continue };
        let o = value.then(label);
        let Some(l) = s.label_offset(m, o) else { continue };
        // twice the middle of the texts' box, from the origin
        let side = (&l[0] + &l[2]).signum();
        if side.is_zero() {
            continue;
        }
        for pin in 0..s.pins(m).len() {
            for t in s.connections.targets_of((m, pin)) {
                if s.objects[t.0].role != Role::Element || t.0 == m || row_of(t.0) != Some(row) {
                    continue;
                }
                let Some(q) = s.pin_at(at, ori, t.0, t.1) else { continue };
                count += i64::from((&q[0] - &at[m][0]).signum() == side);
            }
        }
    }
    count
}

/// Where a pin is about its object's origin and which way it leaves.
type PinPlace = (Option<[Q; 2]>, Option<(i64, i64)>);

/// Where the pins of a class's members are and which way they leave, at the class value `value`:
/// two values with the same differ only in where the members' texts go.
fn pin_places(s: &Structure, class: &FreeClass, value: Orient) -> Vec<PinPlace> {
    class
        .members
        .iter()
        .flat_map(|&(m, label)| {
            let o = value.then(label);
            (0..s.pins(m).len()).map(move |pin| (s.pin_offset(m, pin, o), s.exit(m, pin, o)))
        })
        .collect()
}

/// The values of a class best first: the most pins facing, then by [`preference`]; but of values
/// that put every pin of the members in the same place, leaving the same way, such as a source
/// upright and mirrored, the one with the fewest pins of neighbours on the side of the texts first
/// ([`texts_inwards`]), so that the texts go on the outer side (quality review SE-8). Between
/// values that move the pins, such as the gate of a transistor, the texts decide nothing.
pub(crate) fn ranked_values(
    s: &Structure,
    at: &[[Q; 2]],
    ori: &[Orient],
    rows: &[Vec<usize>],
    class: &FreeClass,
) -> Vec<Orient> {
    let domain = if s.language04 { varied_values(s, class) } else { domain(s, class) };
    let places: Vec<_> = domain.iter().map(|&v| pin_places(s, class, v)).collect();
    // each value by the most preferred of the values that put the pins where it does
    let first: Vec<u8> = places
        .iter()
        .map(|p| domain.iter().zip(&places).filter(|(_, q)| *q == p).map(|(v, _)| preference(*v)).min().unwrap_or(0))
        .collect();
    let mut values: Vec<(i64, u8, i64, u8, Orient)> = domain
        .iter()
        .zip(first)
        .map(|(&v, first)| {
            (-facing(s, at, ori, class, v), first, texts_inwards(s, at, ori, rows, class, v), preference(v), v)
        })
        .collect();
    values.sort_by_key(|(f, first, t, i, _)| (*f, *first, *t, *i));
    values.into_iter().map(|(_, _, _, _, v)| v).collect()
}

/// The values of a free class that the ranking varies over: its domain, but for a port alone in its
/// class, which keeps no value unless a fact touches it, and then those that turn its pin left and
/// right, the preferred first.
fn varied_values(s: &Structure, class: &FreeClass) -> Vec<Orient> {
    let (root, label) = match class.members.as_slice() {
        [(m, label)] if s.objects[*m].role == Role::Port => (*m, *label),
        _ => return domain(s, class),
    };
    if !s.objects[root].fact_touched {
        return Vec::new();
    }
    let mut values = domain(s, class);
    values.sort_by_key(|v| preference(*v));
    let mut out: Vec<Orient> = Vec::new();
    for way in [(1, 0), (-1, 0)] {
        out.extend(values.iter().copied().find(|v| s.exit(root, 0, v.then(label)) == Some(way)));
    }
    if out.is_empty() {
        values
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::{instance, problem_of};
    use num_traits::One;

    #[test]
    fn row_boxes_include_pin_text_at_the_main_geometry_anchor() {
        let mut p = problem_of(vec![instance()], Vec::new());
        p.version = "0.4".into();
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve(&p, &options);
        let mut s = crate::structure::analyse(&p, &resolved, &options, crate::options::CAPS, &mut Work::default());
        s.pin_texts.insert((0, 0), vec![[int(0), int(0), int(10), int(2)]]);
        assert_eq!(effective_box(&s, 0, &[Orient::R0], &BTreeMap::new())[2], int(7));
        assert_eq!(effective_box(&s, 0, &[Orient::MY], &BTreeMap::new())[2], int(13));
        s.language04 = false;
        assert!(effective_box(&s, 0, &[Orient::R0], &BTreeMap::new())[2] < int(7));
    }

    #[test]
    fn modern_row_orientation_choices_leave_free_ports_and_keep_touched_ports_horizontal() {
        let mut p = problem_of(vec![instance()], Vec::new());
        p.version = "0.4".into();
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve(&p, &options);
        let mut s = crate::structure::analyse(&p, &resolved, &options, crate::options::CAPS, &mut Work::default());
        s.objects[0].role = Role::Port;
        let class = &s.open.classes[0];
        let ranked = |s: &Structure| ranked_values(s, &s.origins(&p, &s.witness), &s.witness.orient, &[vec![0]], class);
        assert!(ranked(&s).is_empty());
        s.objects[0].fact_touched = true;
        let values = ranked(&s);
        assert_eq!(values.len(), 2);
        assert_eq!(values.iter().filter_map(|&o| s.exit(0, 0, o)).collect::<BTreeSet<_>>(), [(-1, 0), (1, 0)].into());
        s.language04 = false;
        assert!(ranked(&s).len() > 2, "the legacy orientation domain is unchanged");
    }

    #[test]
    fn modern_rows_keep_a_free_supply_upright_above_its_host() {
        let mut p = problem_of(vec![instance(), instance()], Vec::new());
        p.version = "0.4".into();
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve(&p, &options);
        let mut s = crate::structure::analyse(&p, &resolved, &options, crate::options::CAPS, &mut Work::default());
        s.objects[0].role = Role::Supply;
        s.objects[1].role = Role::Element;
        s.connections.written_targets.insert((0, 0), vec![(1, 0)]);
        s.power.supply_up.insert((1, 0));
        s.sources = vec![Source::GroundsDown];
        let class = s.open.classes.iter().find(|c| c.members.iter().any(|m| m.0 == 0)).unwrap();
        let values = domain(&s, class);
        assert!(!values.is_empty());
        assert!(values.iter().all(|&o| crate::tree_hang::hangs_upright(&s, 0, o)));
        s.language04 = false;
        assert!(domain(&s, class).iter().any(|&o| !crate::tree_hang::hangs_upright(&s, 0, o)));
    }

    #[test]
    fn a_relation_between_two_points_is_one_bound_and_between_sets_a_separator() {
        let p = problem_of(vec![instance(), instance(), instance()], Vec::new());
        let mut model = Model::new(&p, Q::zero());
        let o = PointId::Origin;
        let one = (Q::one(), Q::one());
        let rel = Relation::Apart {
            axis: 1,
            low: vec![(o(0), one.0.clone())],
            high: vec![(o(1), -one.1.clone())],
            gap: int(2),
        };
        let u = rel.unit(&mut model, 0);
        assert_eq!(u.fixed.len(), 1);
        // y1 − 1 ≥ y0 + 1 + 2
        assert_eq!(u.fixed[0].lo, Some(int(4)));
        assert_eq!(u.touched[1], vec![o(0), o(1)]);
        let vars = model.vars.len();
        let rel = Relation::Apart {
            axis: 0,
            low: vec![(o(0), int(1)), (o(1), int(1))],
            high: vec![(o(2), int(-3))],
            gap: int(2),
        };
        let u = rel.unit(&mut model, 1);
        assert_eq!(model.vars.len(), vars + 1);
        assert_eq!(u.fixed.len(), 3);
        let rel = Relation::OneOf(vec![
            vec![(0, vec![(o(1), int(1)), (o(0), int(-1))], int(3))],
            vec![(1, vec![(o(0), int(1))], int(0))],
        ]);
        let u = rel.unit(&mut model, 2);
        assert_eq!(u.choices.len(), 1);
        assert_eq!(u.choices[0].values.len(), 2);
        assert_eq!(u.choices[0].kind, ChoiceKind::Ranked);
        assert_eq!(u.touched, [vec![o(0), o(1)], vec![o(0)]]);
    }

    #[test]
    fn constants_go_up_to_the_grid() {
        let g = Some(int(1));
        assert_eq!(up(crate::rational::frac(16, 5), &g), int(4));
        assert_eq!(up(int(3), &g), int(3));
        assert_eq!(up(crate::rational::frac(-1, 2), &g), int(0));
        assert_eq!(up(crate::rational::frac(16, 5), &None), crate::rational::frac(16, 5));
        assert_eq!(up(crate::rational::frac(3, 4), &Some(crate::rational::frac(1, 2))), int(1));
    }
}
