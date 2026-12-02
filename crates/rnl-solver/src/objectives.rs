//! The table of objectives (plan 5.4; algorithm synthesis 5.3, 5.7): for each, its default
//! scope, the inputs it needs, whether it has a structural side, its estimate and its score.
//!
//! An objective is a preference of the solver's own, not a fact (14.8): the standard leaves the
//! kinds of objectives and their order to the solver, which keeps them in its options. They rank
//! after every fact (8.5), so they choose only among layouts that keep every fact kept.
//!
//! **Two faces.** An objective with a structural side is both a rule that makes candidates (the
//! sources of `crate::structure`) and a measure that ranks them; one without is only a measure.
//! An objective that is off has neither: it makes no candidate, ranks none and breaks no tie
//! (decided 2026-10-16).
//!
//! **Inert objectives.** An objective that is on but has nothing to work with, such as the
//! current direction in a level without a supply symbol, is treated as off, and the report says
//! so in one sentence ([`Active::inert`]). So are the three this version does not compute,
//! `terminal_wire_alignment`, `labels` and `bend_alignment`.
//!
//! **Values.** Every value is an exact rational ([`Q`]), so that candidates compare alike on
//! every platform. A layer's value is the weighted sum of its objectives; layers rank
//! lexicographically, the first first, a value within the layer's tolerance of the least counting
//! as equal to it ([`Active::rank`]).
//!
//! - [`estimate`] measures a sketch: the rough placement of a partial candidate in the search
//!   (`crate::search`), with the routing objectives measured on straight connections, since
//!   nothing is routed yet.
//! - [`score`] measures a candidate placed by the coordinate LP (`crate::coords`), and, once it
//!   is routed (stage S4), its wires. Without wires the routing objectives are measured as the
//!   estimate measures them.
//!
//! The counting objectives (distinct coordinates, kinds of gaps, crossings, turns) are not linear,
//! so they never enter the coordinate LP, which minimises linear stand-ins (plan 5.6); they rank
//! candidates once placed.

use std::collections::BTreeSet;

use num_traits::Zero;
use rnl_runtime::geom::Orient;

use crate::model::PointId;
use crate::rational::{frac, from_f64, int, Q};
use crate::route::CLEARANCE;
use crate::structure::{Role, Structure};
use crate::{Objectives, OBJECTIVES};

/// An objective, as [`OBJECTIVES`] names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Objective {
    CurrentDirection,
    GroundDirection,
    SignalFlow,
    ComponentAlignment,
    Distribution,
    Symmetry,
    Turns,
    Crossings,
    WireLength,
    Area,
    Aspect,
    TerminalWireAlignment,
    Labels,
    BendAlignment,
    Overlaps,
    Crowding,
    Misleading,
    WireOverSymbol,
}

/// Where an objective is measured by default (algorithm synthesis 3.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Within each group (11.5): a group is where symmetry and even spacing are judged. The
    /// components in no group are not a group, and nothing is judged among them (algorithm
    /// synthesis 9.3, decided 2026-10-17; quality review SE-3): the structural side of such an
    /// objective still makes its candidates, its measure is 0 where there is no group.
    Group,
    /// Over the whole level.
    Level,
}

/// What an objective needs from the level to have anything to measure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Need {
    /// A supply symbol: one attached to a net or a terminal that hangs above its pin, such as
    /// `$SUPPLY` and the one `$SUPPLY_STUB` makes (`crate::structure::hang`).
    Supply,
    /// A ground symbol: one attached to a net or a terminal that hangs below its pin, such as
    /// `$GROUND` and the one `$GROUND_STUB` makes (`crate::structure::hang`).
    Ground,
    /// A port whose kind, input or output, can be told from what it connects to.
    PortKinds,
    /// Something drawn as wires: a ROUTE (13.7) or a wire (13.1).
    Wires,
    /// Routing templates, which this version does not make.
    Templates,
}

/// One row of the table of objectives.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub objective: Objective,
    pub scope: Scope,
    pub needs: &'static [Need],
    /// Whether it makes candidates as well as ranking them (`crate::structure::Source`).
    pub structural: bool,
    /// Whether this version computes it; one it does not is inert when configured.
    pub implemented: bool,
}

/// The table, in the order of [`OBJECTIVES`].
pub(crate) const TABLE: [Entry; 18] = [
    // MOS and BJT whose source (emitter) is not on the side of the ground; rows by current depth
    Entry {
        objective: Objective::CurrentDirection,
        scope: Scope::Level,
        needs: &[Need::Supply, Need::Ground],
        structural: true,
        implemented: true,
    },
    // ground symbols whose pin is not above their body; they hang below their pins
    Entry {
        objective: Objective::GroundDirection,
        scope: Scope::Level,
        needs: &[Need::Ground],
        structural: true,
        implemented: true,
    },
    // pairs of an input port right of an output port; inputs left, outputs right
    Entry {
        objective: Objective::SignalFlow,
        scope: Scope::Level,
        needs: &[Need::PortKinds],
        structural: true,
        implemented: true,
    },
    // distinct x plus distinct y of the components' origins; who shares a row or a column
    Entry {
        objective: Objective::ComponentAlignment,
        scope: Scope::Group,
        needs: &[],
        structural: true,
        implemented: true,
    },
    // kinds of gaps between adjacent component coordinates (the prototype's gap kinds); even rows
    Entry { objective: Objective::Distribution, scope: Scope::Group, needs: &[], structural: true, implemented: true },
    // mirror pairs not symmetric; mirrored orientations
    Entry { objective: Objective::Symmetry, scope: Scope::Group, needs: &[], structural: true, implemented: true },
    // bends of the wires; no structural side without routing templates
    Entry {
        objective: Objective::Turns,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: false,
        implemented: true,
    },
    // crossings of wires of different nets; the order of the columns
    Entry {
        objective: Objective::Crossings,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: true,
        implemented: true,
    },
    // the length of the wires; what is connected is put side by side
    Entry {
        objective: Objective::WireLength,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: true,
        implemented: true,
    },
    // the area of the envelope; blocks side by side or stacked
    Entry { objective: Objective::Area, scope: Scope::Level, needs: &[], structural: true, implemented: true },
    // |width / height − 16/9| of the envelope
    Entry { objective: Objective::Aspect, scope: Scope::Level, needs: &[], structural: true, implemented: true },
    Entry {
        objective: Objective::TerminalWireAlignment,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: false,
        implemented: false,
    },
    Entry {
        objective: Objective::Labels,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: false,
        implemented: false,
    },
    Entry {
        objective: Objective::BendAlignment,
        scope: Scope::Group,
        needs: &[Need::Templates],
        structural: true,
        implemented: false,
    },
    Entry { objective: Objective::Overlaps, scope: Scope::Level, needs: &[], structural: false, implemented: true },
    Entry { objective: Objective::Crowding, scope: Scope::Level, needs: &[], structural: false, implemented: true },
    Entry {
        objective: Objective::Misleading,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: false,
        implemented: true,
    },
    Entry {
        objective: Objective::WireOverSymbol,
        scope: Scope::Level,
        needs: &[Need::Wires],
        structural: false,
        implemented: true,
    },
];

impl Objective {
    /// Its name in the options ([`OBJECTIVES`]).
    pub(crate) fn name(self) -> &'static str {
        OBJECTIVES[self as usize]
    }

    /// The objective of a name in the options.
    pub(crate) fn from_name(name: &str) -> Option<Objective> {
        let i = OBJECTIVES.iter().position(|n| *n == name)?;
        Some(TABLE[i].objective)
    }

    /// Its row of the table.
    pub(crate) fn entry(self) -> &'static Entry {
        &TABLE[self as usize]
    }
}

/// What the level offers the objectives (`crate::structure`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Inputs {
    /// None preserves released versions; Some records whether CURRENT can be judged.
    pub currents: Option<bool>,
    pub supply: bool,
    pub ground: bool,
    pub port_kinds: bool,
    pub wires: bool,
}

impl Inputs {
    fn has(&self, need: Need) -> bool {
        match need {
            Need::Supply => self.supply,
            Need::Ground => self.ground,
            Need::PortKinds => self.port_kinds,
            Need::Wires => self.wires,
            Need::Templates => false,
        }
    }
}

/// One layer of the objectives in force.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ActiveLayer {
    pub items: Vec<(Objective, u32)>,
    /// Two values within it count as equal (`Layer::tolerance`).
    pub tolerance: Q,
}

/// The objectives in force in a level: the layers configured, without the objectives that are
/// inert there, and a sentence for each of those.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Active {
    pub configured_only: bool,
    pub layers: Vec<ActiveLayer>,
    pub inert: Vec<String>,
}

impl Active {
    /// The layers of `objectives` that the level can measure ([`Inputs`]). A layer left with no
    /// objective is dropped.
    pub(crate) fn new(objectives: &Objectives, inputs: &Inputs) -> Active {
        let mut layers = Vec::new();
        let mut inert = Vec::new();
        for layer in &objectives.layers {
            let mut items = Vec::new();
            for (name, weight) in &layer.items {
                let Some(o) = Objective::from_name(name) else { continue };
                // a level of 0.4 tells no ground symbol: ground_direction is neither in force nor said
                // to be inert there; it goes with the levels of 0.3
                if o == Objective::GroundDirection && inputs.currents.is_some() {
                    continue;
                }
                match inert_reason(o, inputs) {
                    Some(reason) => inert.push(reason),
                    None => items.push((o, *weight)),
                }
            }
            if !items.is_empty() {
                let tolerance = from_f64(layer.tolerance).filter(|t| !t.is_negative()).unwrap_or_default();
                layers.push(ActiveLayer { items, tolerance });
            }
        }
        Active { layers, inert, configured_only: inputs.currents.is_some() }
    }

    /// Whether an objective is in force.
    #[cfg(test)]
    pub(crate) fn is_on(&self, o: Objective) -> bool {
        self.layers.iter().any(|l| l.items.iter().any(|(x, _)| *x == o))
    }

    /// The objectives in force in the order of their layers.
    pub(crate) fn in_order(&self) -> Vec<Objective> {
        self.layers.iter().flat_map(|l| l.items.iter().map(|(o, _)| *o)).collect()
    }

    /// The value of each layer on a sketch ([`estimate`]).
    pub(crate) fn estimate(&self, view: &View) -> Vec<Q> {
        self.layers.iter().map(|l| l.items.iter().map(|(o, w)| estimate(*o, view) * int(i64::from(*w))).sum()).collect()
    }

    /// The value of each layer on a placed candidate ([`score`]).
    pub(crate) fn score(&self, view: &View, routed: Option<&Routed>) -> Vec<Q> {
        self.score_drawing(view, routed, &Drawing::default())
    }

    pub(crate) fn score_drawing(&self, view: &View, routed: Option<&Routed>, drawing: &Drawing) -> Vec<Q> {
        let value = |o: Objective| match o {
            Objective::Overlaps => drawing.overlaps.into_q(),
            Objective::Crowding => drawing.crowding.into_q(),
            Objective::Misleading => drawing.misleading.into_q(),
            Objective::WireOverSymbol => drawing.wire_over_symbol.into_q(),
            _ => score(o, view, routed),
        };
        let mut out = Vec::with_capacity(self.layers.len());
        for l in &self.layers {
            if view.s.language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return vec![int(i64::MAX); self.layers.len()];
            }
            let sum = l.items.iter().map(|(o, w)| value(*o) * int(i64::from(*w))).sum();
            if view.s.language04 && crate::budget::stopped() {
                return vec![int(i64::MAX); self.layers.len()];
            }
            out.push(sum);
        }
        out
    }

    /// The order of some candidates, best first, from the value of each layer and the canonical
    /// code of each (plan 5.8). The best is chosen layer by layer: the least value of the first
    /// layer, the candidates within its tolerance of that value kept, then the least value of the
    /// next layer among those, and so on; of the candidates left, the smallest code wins, then the
    /// earlier entry. The best of the others comes next, and so on.
    ///
    /// A layer is compared with its least value, never one candidate with another: within a
    /// tolerance, "equal" is not transitive (0 ≈ 0.6 t and 0.6 t ≈ 1.2 t, yet 0 < 1.2 t), so a
    /// sort by a pairwise comparison would not be well defined. This order is, whatever the
    /// tolerances, and does not depend on the order of the entries but for those equal in
    /// everything. With every tolerance 0 it is the lexicographic order of the values, then the
    /// codes. An objective that is off has no layer here, so it breaks no tie.
    pub(crate) fn rank(&self, entries: &[(&[Q], &[u32])]) -> Vec<usize> {
        let by_code = |a: &usize, b: &usize| entries[*a].1.cmp(entries[*b].1).then(a.cmp(b));
        if self.layers.iter().all(|l| l.tolerance.is_zero()) {
            let mut order: Vec<usize> = (0..entries.len()).collect();
            order.sort_by(|a, b| entries[*a].0.cmp(entries[*b].0).then_with(|| by_code(a, b)));
            return order;
        }
        let mut left: Vec<usize> = (0..entries.len()).collect();
        let mut order = Vec::with_capacity(entries.len());
        while !left.is_empty() {
            let mut pool = left.clone();
            for (i, layer) in self.layers.iter().enumerate() {
                if pool.len() < 2 {
                    break;
                }
                let Some(least) = pool.iter().filter_map(|&j| entries[j].0.get(i)).min().cloned() else { break };
                let bound = least + &layer.tolerance;
                pool.retain(|&j| entries[j].0.get(i).is_none_or(|v| *v <= bound));
            }
            let Some(best) = pool.into_iter().min_by(by_code) else { break };
            order.push(best);
            left.retain(|&j| j != best);
        }
        order
    }
}

/// Why an objective is inert in a level, in one sentence; none when it is in force.
fn inert_reason(o: Objective, inputs: &Inputs) -> Option<String> {
    if o == Objective::CurrentDirection {
        if let Some(currents) = inputs.currents {
            return (!currents).then(|| "current_direction has nothing to work with in this level, which has no CURRENT on a pin with a direction: it is treated as off".to_string());
        }
    }
    let entry = o.entry();
    let name = o.name();
    if !entry.implemented {
        return Some(format!("{name} is not computed by this version of the solver (solver v1): it is treated as off"));
    }
    let missing: Vec<&str> = entry
        .needs
        .iter()
        .filter(|n| !inputs.has(**n))
        .map(|n| match n {
            Need::Supply => "no supply symbol (a symbol attached to a net or a terminal that hangs above its pin)",
            Need::Ground => "no ground symbol (a symbol attached to a net or a terminal that hangs below its pin)",
            Need::PortKinds => "no port whose kind, input or output, can be told",
            Need::Wires => "nothing drawn as wires (no ROUTE and no wire)",
            Need::Templates => "no routing templates",
        })
        .collect();
    if missing.is_empty() {
        None
    } else {
        Some(format!(
            "{name} has nothing to work with in this level, which has {}: it is treated as off",
            missing.join(" and ")
        ))
    }
}

/// A placement to measure: an origin and an orientation for every object of the problem. The
/// origin of an object drawn at the point of its main object (12.1) is that point, and of a text
/// placed by its symbol its own position (13.3).
#[derive(Clone, Copy)]
pub(crate) struct View<'a> {
    pub s: &'a Structure,
    pub at: &'a [[Q; 2]],
    pub orient: &'a [Orient],
}

impl View<'_> {
    fn pin(&self, k: usize, pin: usize) -> Option<[Q; 2]> {
        self.s.pin_at(self.at, self.orient, k, pin)
    }

    fn bbox(&self, k: usize) -> Option<[Q; 4]> {
        self.s.box_at(self.at, self.orient, k)
    }

    fn point(&self, p: PointId) -> Option<[Q; 2]> {
        self.s.point_at(self.at, self.orient, p)
    }
}

/// Whole-drawing measurements that a partial sketch does not yet have.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Drawing {
    pub overlaps: usize,
    pub crowding: usize,
    pub misleading: usize,
    pub wire_over_symbol: usize,
}

/// The wires of a routed candidate (stage S4): each a polyline, by the index of the drawn net
/// of `crate::structure::Connections::drawn` it belongs to.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Routed {
    pub paths: Vec<(usize, Vec<[Q; 2]>)>,
}

/// The value of an objective on a sketch, for a partial candidate (plan 5.5): as [`score`]
/// measures a placed candidate that is not routed. The routing objectives measure the straight
/// connections of a minimum spanning tree of each net: their length; an L for each connection not
/// along an axis, crossing what it crosses; the turns the router makes of each, by the direction
/// each pin leaves ([`connection_turns`]).
pub(crate) fn estimate(o: Objective, view: &View) -> Q {
    score(o, view, None)
}

/// The value of an objective on a placed candidate (plan 5.8); smaller is better. With `routed`,
/// the routing objectives measure the wires; without, the connections as [`estimate`] does.
/// An objective this version does not compute is 0.
pub(crate) fn score(o: Objective, view: &View, routed: Option<&Routed>) -> Q {
    match o {
        Objective::CurrentDirection => current_direction(view),
        Objective::GroundDirection => ground_direction(view),
        Objective::SignalFlow => signal_flow(view),
        Objective::ComponentAlignment => scoped(view, o.entry().scope, alignment),
        Objective::Distribution => scoped(view, o.entry().scope, |pts| {
            gap_kinds(pts.iter().map(|p| &p[0])) + gap_kinds(pts.iter().map(|p| &p[1]))
        }),
        Objective::Symmetry => symmetry(view),
        Objective::Turns => match routed {
            Some(r) => r.paths.iter().map(|(_, path)| int(bends(path) as i64)).sum(),
            None => turns(view),
        },
        Objective::Crossings => match routed {
            Some(r) => {
                let segments: Vec<(usize, [Q; 2], [Q; 2])> = r
                    .paths
                    .iter()
                    .flat_map(|(net, path)| path.windows(2).map(move |w| (*net, w[0].clone(), w[1].clone())))
                    .collect();
                crossings(&segments)
            }
            None => {
                // each connection drawn as an L, horizontal from its first end
                let mut segments = Vec::new();
                for (net, a, b) in connections(view) {
                    let corner = [b[0].clone(), a[1].clone()];
                    segments.push((net, a, corner.clone()));
                    segments.push((net, corner, b));
                }
                crossings(&segments)
            }
        },
        Objective::WireLength => match routed {
            Some(r) => r.paths.iter().flat_map(|(_, path)| path.windows(2).map(|w| manhattan(&w[0], &w[1]))).sum(),
            None => connections(view).iter().map(|(_, a, b)| manhattan(a, b)).sum(),
        },
        Objective::Area => match envelope(view) {
            Some(e) => (&e[2] - &e[0]) * (&e[3] - &e[1]),
            None => Q::zero(),
        },
        Objective::Aspect => match envelope(view) {
            Some(e) => aspect(&(&e[2] - &e[0]), &(&e[3] - &e[1])),
            None => Q::zero(),
        },
        Objective::TerminalWireAlignment
        | Objective::Labels
        | Objective::BendAlignment
        | Objective::Overlaps
        | Objective::Crowding
        | Objective::Misleading
        | Objective::WireOverSymbol => Q::zero(),
    }
}

trait IntoQ {
    fn into_q(self) -> Q;
}

impl IntoQ for usize {
    fn into_q(self) -> Q {
        int(self as i64)
    }
}

/// MOS and BJT whose source (emitter) is not on the side of the ground: an n-type with its source
/// not below its drain, a p-type with its source not above it. Two-terminal elements and other
/// devices are left out.
fn current_direction(view: &View) -> Q {
    if view.s.language04 {
        return (0..view.s.objects.len()).map(|k| view.s.against_current(k, view.orient[k])).sum::<usize>().into_q();
    }
    let mut count = 0usize;
    for &k in &view.s.elements {
        let Some(n_type) = view.s.objects[k].device.n_type() else { continue };
        let (Some(d), Some(s)) = (view.s.drain(k), view.s.source(k)) else { continue };
        let (Some(d), Some(s)) = (view.pin(k, d), view.pin(k, s)) else { continue };
        let wrong = if n_type { s[1] >= d[1] } else { s[1] <= d[1] };
        count += usize::from(wrong);
    }
    count.into_q()
}

/// Ground symbols whose pin is not above the middle of their body.
fn ground_direction(view: &View) -> Q {
    let mut count = 0usize;
    for (k, info) in view.s.objects.iter().enumerate() {
        if info.role != Role::Ground {
            continue;
        }
        let (Some(pin), Some(b)) = (view.pin(k, 0), view.bbox(k)) else { continue };
        count += usize::from(pin[1].clone() * int(2) <= &b[1] + &b[3]);
    }
    count.into_q()
}

/// Pairs of an input port right of an output port.
fn signal_flow(view: &View) -> Q {
    use crate::structure::PortKind;
    let x = |k: usize| view.at[k][0].clone();
    let inputs: Vec<usize> = view.s.ports.iter().filter(|p| p.kind == PortKind::Input).map(|p| p.object).collect();
    let outputs: Vec<usize> = view.s.ports.iter().filter(|p| p.kind == PortKind::Output).map(|p| p.object).collect();
    let mut count = 0usize;
    for &i in &inputs {
        for &o in &outputs {
            count += usize::from(x(i) > x(o));
        }
    }
    count.into_q()
}

/// A measure of the components' origins: summed over the scopes of the groups (`Structure::scopes`)
/// for an objective measured within groups, none for the components in no group; over all of them
/// for one measured over the level.
fn scoped(view: &View, scope: Scope, measure: impl Fn(&[[Q; 2]]) -> Q) -> Q {
    let of = |ks: &mut dyn Iterator<Item = usize>| {
        let points: Vec<[Q; 2]> = ks.map(|k| view.at[k].clone()).collect();
        measure(&points)
    };
    match scope {
        Scope::Group => view.s.scopes.iter().map(|ks| of(&mut ks.iter().copied())).sum(),
        Scope::Level => of(&mut view.s.components()),
    }
}

/// Distinct x plus distinct y.
fn alignment(points: &[[Q; 2]]) -> Q {
    let xs: BTreeSet<&Q> = points.iter().map(|p| &p[0]).collect();
    let ys: BTreeSet<&Q> = points.iter().map(|p| &p[1]).collect();
    (xs.len() + ys.len()).into_q()
}

/// The prototype's gap kinds of one projection (its `regularity.gap_kinds`): the distinct
/// coordinates sorted, the gaps between neighbours, and the number of kinds of gaps less one,
/// plus `1 − Σ (nₖ / n)²` over the kinds, which is below 1 and prefers one dominant spacing. No
/// gap, no cost.
pub(crate) fn gap_kinds<'a>(coords: impl Iterator<Item = &'a Q>) -> Q {
    let xs: Vec<&Q> = coords.collect::<BTreeSet<&Q>>().into_iter().collect();
    if xs.len() < 2 {
        return Q::zero();
    }
    let mut counts: std::collections::BTreeMap<Q, i64> = std::collections::BTreeMap::new();
    for w in xs.windows(2) {
        *counts.entry(w[1] - w[0]).or_default() += 1;
    }
    let n = (xs.len() - 1) as i64;
    let shares: Q = counts.values().map(|c| frac(c * c, n * n)).sum();
    int(counts.len() as i64 - 1) + int(1) - shares
}

/// Mirror pairs not symmetric: not on one row, orientations not mirrored (`b` is `a` then MY,
/// 14.9), or not equally far from their axis when they have one.
fn symmetry(view: &View) -> Q {
    let mut count = 0usize;
    for pair in &view.s.pairs {
        let (a, b) = (&view.at[pair.a], &view.at[pair.b]);
        let mut ok = a[1] == b[1] && view.orient[pair.b] == view.orient[pair.a].then(Orient::MY);
        if let Some(axis) = pair.axis {
            ok &= &a[0] + &b[0] == view.at[axis][0].clone() * int(2);
        }
        count += usize::from(!ok);
    }
    count.into_q()
}

fn manhattan(a: &[Q; 2], b: &[Q; 2]) -> Q {
    (&a[0] - &b[0]).abs() + (&a[1] - &b[1]).abs()
}

/// The connections of every net drawn as wires: the edges of a minimum spanning tree of its
/// points by rectilinear distance (Prim's, from its first point, ties to the earlier point), each
/// with the index of its net.
fn connections(view: &View) -> Vec<(usize, [Q; 2], [Q; 2])> {
    let mut out = Vec::new();
    for (i, drawn) in view.s.connections.drawn.iter().enumerate() {
        let points: Vec<[Q; 2]> = drawn.points.iter().filter_map(|p| view.point(*p)).collect();
        for (a, b) in spanning_tree(&points) {
            out.push((i, points[a].clone(), points[b].clone()));
        }
    }
    out
}

/// The edges of a minimum spanning tree of points by rectilinear distance (Prim's): each joins a
/// point not yet in the tree, the first of the nearest, to the first nearest point in it.
pub(crate) fn spanning_tree(points: &[[Q; 2]]) -> Vec<(usize, usize)> {
    let n = points.len();
    if n < 2 {
        return Vec::new();
    }
    let mut inside = vec![false; n];
    inside[0] = true;
    let mut best: Vec<(Q, usize)> = (0..n).map(|j| (manhattan(&points[0], &points[j]), 0)).collect();
    let mut edges = Vec::new();
    for _ in 1..n {
        let mut pick: Option<usize> = None;
        for j in 0..n {
            if !inside[j] && pick.is_none_or(|p| best[j].0 < best[p].0) {
                pick = Some(j);
            }
        }
        let Some(j) = pick else { break };
        inside[j] = true;
        edges.push((best[j].1, j));
        for m in 0..n {
            if !inside[m] {
                let d = manhattan(&points[j], &points[m]);
                if d < best[m].0 {
                    best[m] = (d, j);
                }
            }
        }
    }
    edges
}

/// The turns of the connections drawn straight, with the direction each pin leaves (9.2.4): for a
/// net routed, as the router draws each ([`connection_turns`]); for a wire written, one for a
/// connection not along an axis and one at each end whose pin does not leave towards the other
/// end.
fn turns(view: &View) -> Q {
    let mut count = 0usize;
    for drawn in &view.s.connections.drawn {
        let points: Vec<(PointId, [Q; 2])> = drawn.points.iter().filter_map(|p| Some((*p, view.point(*p)?))).collect();
        let positions: Vec<[Q; 2]> = points.iter().map(|(_, q)| q.clone()).collect();
        let exit = |p: PointId| match p {
            PointId::Pin(k, pin) => view.s.exit(k, pin, view.orient[k]),
            _ => None,
        };
        for (a, b) in spanning_tree(&positions) {
            let (pa, qa) = &points[a];
            let (pb, qb) = &points[b];
            let (ea, eb) = (exit(*pa), exit(*pb));
            count += if drawn.routed {
                connection_turns(qa, ea, qb, eb)
            } else {
                usize::from(qa[0] != qb[0] && qa[1] != qb[1])
                    + usize::from(!leaves_towards(qa, ea, qb))
                    + usize::from(!leaves_towards(qb, eb, qa))
            };
        }
    }
    count.into_q()
}

/// Whether a pin at `from` that leaves by `exit` leaves towards `to`; a point that is no pin, or a
/// pin without a direction, leaves any way.
fn leaves_towards(from: &[Q; 2], exit: Option<(i64, i64)>, to: &[Q; 2]) -> bool {
    let Some((x, y)) = exit else { return true };
    let dot = int(x) * (&to[0] - &from[0]) + int(y) * (&to[1] - &from[1]);
    dot.is_positive()
}

/// How the end of a connection leaves towards its other end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Leaving {
    /// Any way: a point that is no pin, or a pin without a direction.
    Free,
    /// Towards the other end: straight at it, or so that the other end is beyond the end of its
    /// lead, `CLEARANCE` its own way.
    Towards,
    /// Across the connection, the other end not beyond the end of its lead: the direction.
    Across((i64, i64)),
    /// Away from the other end.
    Away,
}

/// How a pin at `from` that leaves by `exit` leaves towards `to`.
fn leaving(from: &[Q; 2], exit: Option<(i64, i64)>, to: &[Q; 2]) -> Leaving {
    let Some((x, y)) = exit else { return Leaving::Free };
    let v = [&to[0] - &from[0], &to[1] - &from[1]];
    let along = int(x) * &v[0] + int(y) * &v[1];
    let aside = int(-y) * &v[0] + int(x) * &v[1];
    if along.is_negative() {
        Leaving::Away
    } else if aside.is_zero() || along >= int(CLEARANCE) {
        Leaving::Towards
    } else {
        Leaving::Across((x, y))
    }
}

/// The turns of a straight connection between two points of a net, `a` leaving by `ea` and `b` by
/// `eb`, as the router draws it, a pin leaving by a lead a unit its own way (quality review SC-1):
/// none for a straight line, one for an L, that is a connection not along an axis whose ends
/// leave towards each other; three for a jog, where an end leaves across the connection and the
/// other is not beyond its lead, as the wire must go out, across and back; two for a U, where both
/// leave the same way, across the connection, or off an axis the one beyond the other, as the wire
/// goes out past the farther and comes back to it; four where they leave across opposite ways;
/// and two more for each end that leaves away from the other, as the wire must turn round its
/// symbol.
fn connection_turns(a: &[Q; 2], ea: Option<(i64, i64)>, b: &[Q; 2], eb: Option<(i64, i64)>) -> usize {
    let off_axis = a[0] != b[0] && a[1] != b[1];
    if off_axis && ea.is_some() && ea == eb {
        return 2;
    }
    let (la, lb) = (leaving(a, ea, b), leaving(b, eb, a));
    let away = 2 * usize::from(la == Leaving::Away) + 2 * usize::from(lb == Leaving::Away);
    match (la, lb) {
        (Leaving::Across(x), Leaving::Across(y)) => {
            if x == y {
                2
            } else {
                4
            }
        }
        (Leaving::Across(_), _) | (_, Leaving::Across(_)) => 3,
        _ => usize::from(off_axis) + away,
    }
}

/// The bends of a polyline: vertices where it changes direction.
pub(crate) fn bends(path: &[[Q; 2]]) -> usize {
    let dir = |a: &[Q; 2], b: &[Q; 2]| ((&b[0] - &a[0]).signum(), (&b[1] - &a[1]).signum());
    let mut dirs: Vec<(Q, Q)> =
        path.windows(2).map(|w| dir(&w[0], &w[1])).filter(|d| !(d.0.is_zero() && d.1.is_zero())).collect();
    dirs.dedup();
    dirs.len().saturating_sub(1)
}

/// The pairs of segments of different nets that cross: they share a point inside both, and are
/// not on one line. A horizontal and a vertical segment, which is what rectilinear wires are made
/// of, are compared by their coordinates alone.
fn crossings(segments: &[(usize, [Q; 2], [Q; 2])]) -> Q {
    // (net, the fixed coordinate, the lower and the upper end of the other)
    let mut horizontal: Vec<(usize, &Q, &Q, &Q)> = Vec::new();
    let mut vertical: Vec<(usize, &Q, &Q, &Q)> = Vec::new();
    let mut other: Vec<usize> = Vec::new();
    let span = |a: &'_ Q, b: &'_ Q| if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
    let mut spans: Vec<(Q, Q)> = Vec::with_capacity(segments.len());
    for (_, a, b) in segments {
        spans.push(if a[1] == b[1] { span(&a[0], &b[0]) } else { span(&a[1], &b[1]) });
    }
    for (i, (net, a, b)) in segments.iter().enumerate() {
        if a == b {
            continue;
        }
        let (lo, hi) = (&spans[i].0, &spans[i].1);
        if a[1] == b[1] {
            horizontal.push((*net, &a[1], lo, hi));
        } else if a[0] == b[0] {
            vertical.push((*net, &a[0], lo, hi));
        } else {
            other.push(i);
        }
    }
    let mut count = count_hv_crossings(&horizontal, &vertical);
    let mut h_by_net: std::collections::BTreeMap<usize, Vec<(usize, &Q, &Q, &Q)>> = std::collections::BTreeMap::new();
    let mut v_by_net: std::collections::BTreeMap<usize, Vec<(usize, &Q, &Q, &Q)>> = std::collections::BTreeMap::new();
    for &h in &horizontal {
        h_by_net.entry(h.0).or_default().push(h);
    }
    for &v in &vertical {
        v_by_net.entry(v.0).or_default().push(v);
    }
    for (net, hs) in &h_by_net {
        if let Some(vs) = v_by_net.get(net) {
            count -= count_hv_crossings(hs, vs);
        }
    }
    for (n, &i) in other.iter().enumerate() {
        let (ni, a, b) = &segments[i];
        // against every other segment, the oblique ones once
        for (j, (nj, c, d)) in segments.iter().enumerate() {
            let earlier_oblique = other[..n].contains(&j);
            if j != i && !earlier_oblique && ni != nj && c != d && proper_crossing(a, b, c, d) {
                count += 1;
            }
        }
    }
    count.into_q()
}

/// Counts pairs `(h, v)` with `x1 < x < x2` and `y1 < y < y2` in O((H + V) log(H + V)) using a
/// coordinate-compressed Fenwick tree sweep along x.
fn count_hv_crossings(horizontal: &[(usize, &Q, &Q, &Q)], vertical: &[(usize, &Q, &Q, &Q)]) -> usize {
    if horizontal.is_empty() || vertical.is_empty() {
        return 0;
    }
    let mut ys: Vec<&Q> = horizontal.iter().map(|&(_, y, _, _)| y).collect();
    ys.sort();
    ys.dedup();
    // Event kind ordering at equal x: 0 = remove (at x2), 1 = query (at x), 2 = add (at x1),
    // enforcing strict `x1 < x < x2`.
    let mut events: Vec<(&Q, u8, usize)> = Vec::with_capacity(horizontal.len() * 2 + vertical.len());
    for (idx, &(_, _, x1, x2)) in horizontal.iter().enumerate() {
        events.push((x1, 2, idx));
        events.push((x2, 0, idx));
    }
    for (idx, &(_, x, _, _)) in vertical.iter().enumerate() {
        events.push((x, 1, idx));
    }
    events.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
    let m = ys.len();
    let mut bit = vec![0i64; m + 1];
    let add = |bit: &mut [i64], mut i: usize, delta: i64| {
        i += 1;
        while i < bit.len() {
            bit[i] += delta;
            i += i & i.wrapping_neg();
        }
    };
    let prefix = |bit: &[i64], mut i: usize| -> i64 {
        let mut s = 0i64;
        while i > 0 {
            s += bit[i];
            i -= i & i.wrapping_neg();
        }
        s
    };
    let mut total = 0usize;
    for (_, kind, idx) in events {
        if !crate::budget::permit(crate::budget::Step::Structure, 1) {
            break;
        }
        match kind {
            0 => {
                let yi = ys.binary_search(&horizontal[idx].1).expect("y indexed");
                add(&mut bit, yi, -1);
            }
            2 => {
                let yi = ys.binary_search(&horizontal[idx].1).expect("y indexed");
                add(&mut bit, yi, 1);
            }
            _ => {
                let (_, _, y1, y2) = vertical[idx];
                let lo = ys.partition_point(|&yv| yv <= y1);
                let hi = ys.partition_point(|&yv| yv < y2);
                if lo < hi {
                    total += (prefix(&bit, hi) - prefix(&bit, lo)) as usize;
                }
            }
        }
    }
    total
}

/// Whether segments `ab` and `cd` cross at a point inside both, exactly.
fn proper_crossing(a: &[Q; 2], b: &[Q; 2], c: &[Q; 2], d: &[Q; 2]) -> bool {
    let cross =
        |o: &[Q; 2], p: &[Q; 2], q: &[Q; 2]| (&p[0] - &o[0]) * (&q[1] - &o[1]) - (&p[1] - &o[1]) * (&q[0] - &o[0]);
    let (d1, d2) = (cross(a, b, c), cross(a, b, d));
    let (d3, d4) = (cross(c, d, a), cross(c, d, b));
    let opposite = |x: &Q, y: &Q| (x.is_positive() && y.is_negative()) || (x.is_negative() && y.is_positive());
    opposite(&d1, &d2) && opposite(&d3, &d4)
}

/// The envelope of the components' boxes: x1, y1, x2, y2; none without a component.
fn envelope(view: &View) -> Option<[Q; 4]> {
    let mut out: Option<[Q; 4]> = None;
    for k in view.s.components().chain(view.s.annotation_views.keys().copied()) {
        let Some(b) = view.bbox(k) else { continue };
        out = Some(match out {
            None => b,
            Some(e) => [
                e[0].clone().min(b[0].clone()),
                e[1].clone().min(b[1].clone()),
                e[2].clone().max(b[2].clone()),
                e[3].clone().max(b[3].clone()),
            ],
        });
    }
    out
}

/// `|w / h − 16/9|`; for an envelope without height, its width, so that a flat drawing is not
/// taken for a well-proportioned one.
fn aspect(w: &Q, h: &Q) -> Q {
    if h.is_zero() {
        w.abs()
    } else {
        (w / h - frac(16, 9)).abs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Layer, SolverOptions};

    #[test]
    fn the_table_follows_the_names_of_the_options() {
        assert_eq!(TABLE.len(), OBJECTIVES.len());
        for (i, entry) in TABLE.iter().enumerate() {
            assert_eq!(entry.objective as usize, i);
            assert_eq!(entry.objective.name(), OBJECTIVES[i]);
            assert_eq!(Objective::from_name(OBJECTIVES[i]), Some(entry.objective));
        }
        assert_eq!(Objective::from_name("beauty"), None);
        let off: Vec<&str> = TABLE.iter().filter(|e| !e.implemented).map(|e| e.objective.name()).collect();
        assert_eq!(off, ["terminal_wire_alignment", "labels", "bend_alignment"]);
        assert!(!Objective::Turns.entry().structural && Objective::CurrentDirection.entry().structural);
        assert_eq!(Objective::Symmetry.entry().scope, Scope::Group);
    }

    #[test]
    fn objectives_without_their_inputs_are_inert_and_said_so() {
        let options = SolverOptions::without_time_limit();
        let all = Inputs { supply: true, ground: true, port_kinds: true, wires: true, currents: None };
        let active = Active::new(&options.objectives, &all);
        // the default layers less terminal_wire_alignment, which this version does not compute
        assert_eq!(active.layers.len(), 11);
        assert_eq!(active.inert.len(), 1);
        assert!(active.inert[0].starts_with("terminal_wire_alignment is not computed"));
        assert_eq!(active.in_order()[0], Objective::CurrentDirection);
        let none = Inputs::default();
        let active = Active::new(&options.objectives, &none);
        assert!(!active.is_on(Objective::CurrentDirection) && !active.is_on(Objective::Turns));
        assert!(active.is_on(Objective::ComponentAlignment) && active.is_on(Objective::Area));
        let current = active.inert.iter().find(|s| s.starts_with("current_direction")).unwrap();
        assert!(current.contains("no supply symbol") && current.contains("no ground symbol"), "{current}");
        // one sentence per objective configured but inert: current, turns, ground, terminal wire
        // alignment, crossings, wire length
        assert_eq!(active.inert.len(), 6, "{:?}", active.inert);
        // an objective off is neither in force nor inert
        assert!(!active.is_on(Objective::SignalFlow));
        assert!(!active.inert.iter().any(|s| s.starts_with("signal_flow")));
        // a level of 0.4 neither takes ground_direction nor says it is inert
        let active = Active::new(&options.objectives, &Inputs { currents: Some(true), ..all });
        assert!(!active.is_on(Objective::GroundDirection));
        assert!(!active.inert.iter().any(|s| s.starts_with("ground_direction")), "{:?}", active.inert);
    }

    fn ranked(active: &Active, entries: &[(Vec<Q>, Vec<u32>)]) -> Vec<usize> {
        let refs: Vec<(&[Q], &[u32])> = entries.iter().map(|(v, c)| (v.as_slice(), c.as_slice())).collect();
        active.rank(&refs)
    }

    #[test]
    fn layers_rank_lexicographically_within_their_tolerances() {
        let objectives = Objectives {
            layers: vec![
                Layer { items: vec![("area".to_string(), 1)], tolerance: 0.5 },
                Layer { items: vec![("aspect".to_string(), 2)], tolerance: 0.0 },
            ],
        };
        let active = Active::new(&objectives, &Inputs::default());
        assert_eq!(active.layers[0].tolerance, frac(1, 2));
        let e = |a: Q, b: i64, code: u32| (vec![a, int(b)], vec![code]);
        // 1 and 2 are further apart than the tolerance: the first layer decides
        assert_eq!(ranked(&active, &[e(int(2), 0, 0), e(int(1), 5, 1)]), vec![1, 0]);
        // within the tolerance of the first layer, the second decides
        assert_eq!(ranked(&active, &[e(int(1), 5, 0), e(frac(3, 2), 0, 1)]), vec![1, 0]);
        // equal in every layer: the smaller code, then the earlier entry
        assert_eq!(ranked(&active, &[e(int(1), 5, 3), e(int(1), 5, 2), e(int(1), 5, 2)]), vec![1, 2, 0]);
    }

    /// Within a tolerance "equal" is not transitive: a pairwise comparison would put A before C,
    /// C before B and B before A. The rank is still one order, whatever the order of the entries.
    #[test]
    fn a_rank_is_well_defined_where_tolerances_are_not_transitive() {
        let objectives = Objectives {
            layers: vec![
                Layer { items: vec![("area".to_string(), 1)], tolerance: 1.0 },
                Layer { items: vec![("aspect".to_string(), 1)], tolerance: 0.0 },
            ],
        };
        let active = Active::new(&objectives, &Inputs::default());
        let (a, b, c) =
            ((vec![int(0), int(5)], vec![0]), (vec![frac(3, 5), int(3)], vec![1]), (vec![frac(6, 5), int(1)], vec![2]));
        // the least of the first layer is 0: A and B are within 1 of it, and B is better in the
        // second; then A, the least of what is left; then C
        let entries = [a.clone(), b.clone(), c.clone()];
        let codes = |order: Vec<usize>, entries: &[(Vec<Q>, Vec<u32>)]| -> Vec<u32> {
            order.into_iter().map(|i| entries[i].1[0]).collect()
        };
        assert_eq!(codes(ranked(&active, &entries), &entries), vec![1, 0, 2]);
        for permutation in
            [[c.clone(), b.clone(), a.clone()], [b.clone(), c.clone(), a.clone()], [c.clone(), a.clone(), b.clone()]]
        {
            assert_eq!(codes(ranked(&active, &permutation), &permutation), vec![1, 0, 2]);
        }
        // with no tolerance it is the lexicographic order
        let exact = Active::new(
            &Objectives { layers: vec![Layer::single("area"), Layer::single("aspect")] },
            &Inputs::default(),
        );
        assert_eq!(codes(ranked(&exact, &entries), &entries), vec![0, 1, 2]);
        // and the layer-by-layer choice agrees with the sort when every tolerance is 0
        let many: Vec<(Vec<Q>, Vec<u32>)> = (0..40u32)
            .map(|i| (vec![int(i64::from(i % 5)), int(i64::from((i * 7) % 3))], vec![(i * 13) % 11]))
            .collect();
        let mut by_hand: Vec<usize> = (0..many.len()).collect();
        by_hand.sort_by(|&x, &y| many[x].0.cmp(&many[y].0).then(many[x].1.cmp(&many[y].1)).then(x.cmp(&y)));
        assert_eq!(ranked(&exact, &many), by_hand);
        let tiny = Active::new(
            &Objectives {
                layers: vec![Layer { items: vec![("area".to_string(), 1)], tolerance: 1e-9 }, Layer::single("aspect")],
            },
            &Inputs::default(),
        );
        assert_eq!(ranked(&tiny, &many), by_hand);
    }

    #[test]
    fn gap_kinds_count_kinds_and_prefer_one_dominant_spacing() {
        let q = |v: &[i64]| v.iter().map(|x| int(*x)).collect::<Vec<Q>>();
        // one gap kind: 0
        assert_eq!(gap_kinds(q(&[0, 2, 4, 6]).iter()), int(0));
        // repeats count once, fewer than two coordinates cost nothing
        assert_eq!(gap_kinds(q(&[3, 3, 3]).iter()), int(0));
        // two kinds 2, 2, 5: 1 + 1 − (4/9 + 1/9) = 13/9
        assert_eq!(gap_kinds(q(&[0, 2, 4, 9]).iter()), frac(13, 9));
        // two kinds 2, 5: 1 + 1 − (1/4 + 1/4) = 3/2, worse than one dominant kind
        assert_eq!(gap_kinds(q(&[0, 2, 7]).iter()), frac(3, 2));
    }

    #[test]
    fn spanning_trees_bends_and_crossings() {
        let p = |x: i64, y: i64| [int(x), int(y)];
        let points = [p(0, 0), p(10, 0), p(1, 1), p(10, 5)];
        // (1, 0) is as near to (0, 0) as to (1, 1): it hangs from the earlier
        assert_eq!(spanning_tree(&points), vec![(0, 2), (0, 1), (1, 3)]);
        assert_eq!(bends(&[p(0, 0), p(5, 0), p(5, 5), p(5, 9), p(7, 9)]), 2);
        assert_eq!(bends(&[p(0, 0), p(5, 0)]), 0);
        // a plus crosses, a T and a shared end do not
        assert!(proper_crossing(&p(0, 0), &p(4, 0), &p(2, -2), &p(2, 2)));
        assert!(!proper_crossing(&p(0, 0), &p(4, 0), &p(2, 0), &p(2, 2)));
        assert!(!proper_crossing(&p(0, 0), &p(4, 0), &p(4, 0), &p(4, 2)));
        let segments = vec![(0, p(0, 0), p(4, 0)), (1, p(2, -2), p(2, 2)), (0, p(3, -1), p(3, 1))];
        // the two of net 0 cross each other but count only against net 1
        assert_eq!(crossings(&segments), int(1));
        // oblique segments: against all the others, each pair once
        let segments =
            vec![(0, p(0, 0), p(4, 4)), (1, p(0, 4), p(4, 0)), (2, p(2, -1), p(2, 5)), (3, p(-1, 2), p(5, 2))];
        // the two diagonals cross each other at (2, 2), where the plus also crosses: every pair
        assert_eq!(crossings(&segments), int(6));
        // touching at an end is no crossing
        assert_eq!(crossings(&[(0, p(0, 0), p(4, 0)), (1, p(4, 0), p(4, 3))]), int(0));
        assert_eq!(aspect(&int(16), &int(9)), int(0));
        assert_eq!(aspect(&int(4), &int(0)), int(4));
    }

    /// The turns of a connection as the router draws it (quality review SC-1), with T1's pins: the
    /// source's pin leaving up, the resistor's leaving left towards it.
    #[test]
    fn a_connection_counts_the_turns_of_a_jog_an_l_and_a_straight_line() {
        let p = |x: i64, y: i64| [int(x), int(y)];
        let (up, down, left, right) = (Some((0, 1)), Some((0, -1)), Some((-1, 0)), Some((1, 0)));
        // the jog: on one height, the wire goes up, across and down again
        assert_eq!(connection_turns(&p(-7, 6), up, &p(-3, 6), left), 3);
        assert_eq!(connection_turns(&p(-3, 6), left, &p(-7, 6), up), 3);
        // less than a lead above is a jog too, off the grid
        assert_eq!(connection_turns(&p(0, 0), up, &[int(4), frac(1, 2)], left), 3);
        // the L: the resistor's pin above the end of the source's lead
        assert_eq!(connection_turns(&p(-7, 6), up, &p(-3, 7), left), 1);
        assert_eq!(connection_turns(&p(-7, 6), up, &p(-3, 9), left), 1);
        // the straight line: two pins facing each other, or a pin and a point on its way
        assert_eq!(connection_turns(&p(0, 0), right, &p(5, 0), left), 0);
        assert_eq!(connection_turns(&p(0, 0), up, &p(0, 4), down), 0);
        assert_eq!(connection_turns(&p(0, 0), right, &p(5, 0), None), 0);
        // a U: both leave up on one height; an S: one up, one down
        assert_eq!(connection_turns(&p(0, 0), up, &p(5, 0), up), 2);
        assert_eq!(connection_turns(&p(0, 0), up, &p(5, 0), down), 4);
        // a U too: both leave the same way, off an axis, the wire out past the farther and back
        // to it, (0, 0) (0, 2) (4, 2) (4, 1) and (0, 0) (-1, 0) (-1, 3) (5, 3)
        assert_eq!(connection_turns(&p(0, 0), up, &p(4, 1), up), 2);
        assert_eq!(connection_turns(&p(4, 1), up, &p(0, 0), up), 2);
        assert_eq!(connection_turns(&p(0, 0), up, &p(4, 5), up), 2);
        assert_eq!(connection_turns(&p(0, 0), down, &[int(4), frac(1, 2)], down), 2);
        assert_eq!(connection_turns(&p(0, 0), left, &p(5, 3), left), 2);
        // an end that leaves away from the other: two more
        assert_eq!(connection_turns(&p(0, 0), left, &p(5, 0), left), 2);
        assert_eq!(connection_turns(&p(0, 0), up, &p(5, 0), right), 3);
        assert_eq!(connection_turns(&p(0, 0), up, &p(5, 3), right), 3);
        // points that are no pins: an L when not along an axis
        assert_eq!(connection_turns(&p(0, 0), None, &p(5, 3), None), 1);
        assert_eq!(connection_turns(&p(0, 0), None, &p(5, 0), None), 0);
    }
}
