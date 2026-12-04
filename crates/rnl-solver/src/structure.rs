//! The structure of the problem, the same for every configuration (plan 5.4; algorithm synthesis
//! 5.3), and the sources of candidates that the configured objectives call for.
//!
//! - **What each object is** ([`ObjectInfo`]): an element of the rows (an instance, a bundle
//!   (11.8) or a virtual part with a position of its own, 12.1), a supply, ground or port symbol,
//!   a point or a text; the device it is, read off its symbol (NMOS, PMOS, NPN, PNP: the pins
//!   by the positional order of SPICE, drain or collector 1, gate or base 2, source or emitter 3);
//!   for a stub of the standard package, the pin it hangs from; whether the solution leaves it
//!   free ([`left_free`]), as what the solver has nothing to place by: a text that no fact kept
//!   reaches attached to what has no coordinate point, and a supply, ground or port symbol without
//!   a name that no fact kept reaches on no net with a pin that the problem shows.
//! - **Anchors** ([`Anchor`]): where a text with a position of its own goes on an axis that no
//!   fact kept reaches, as the viewer puts it (13.3).
//! - **The connection graph** ([`Connections`]): the nets as far as the problem shows them, from
//!   the ROUTEs (13.7), the wires (13.1) and the usages that attach a symbol to a net (12.1); and
//!   what is drawn as wires, the nets of the ROUTEs and the wires written, which the routing
//!   objectives measure and the wire length of the coordinate LP shortens. The problem does not
//!   carry the netlist itself, so a net that is neither routed nor wired is known only through
//!   the usages on it.
//! - **Supply and ground** ([`Power`]): the symbols attached to a net or a terminal (12.1) that hang
//!   above or below their pin, told by their drawing and not by a name ([`hang`]); the nets they
//!   attach to, the terminals they hang from (a stub, as its facts kept place it) or are drawn on,
//!   and the nets of those terminals as far as the problem shows them.
//! - **Current depth**: the distance from a supply terminal through the pins the current runs
//!   through (drain and source, collector and emitter, both ends of other devices) to each element,
//!   by breadth-first search, no operating point; an element reached only through a gate takes the
//!   depth of the element it is connected to.
//! - **The tree of groups** ([`GroupTree`]): the groups (11.5) nested by containment, two groups
//!   that overlap split in three, the part they share between the others (algorithm synthesis
//!   3.5), the whole level the root. A group is where symmetry and even spacing are judged, and a
//!   block of the search; it constrains nothing.
//! - **What is left to decide** ([`Open`]): the orientation classes no ORIENT fixes, and the
//!   ORDERs and DISTANCEs whose direction or side the facts leave open.
//! - **Rows and precedences**: the rows the elements start in, by current depth when the current
//!   direction is in force, otherwise by the height the witness of the resolution gives them. The
//!   facts are rows and columns too (plan 5.4): an ALIGN on y joins its elements in one row, and so,
//!   without the current depth, does an ORDER or a DISTRIBUTE on x, as far as the facts kept let
//!   its elements share a height; an ALIGN on x is a column, its elements in rows of their own.
//!   The left-to-right precedences are those that the facts on x with a side give the elements
//!   they join; an ORDER or a DISTANCE whose side is left open, and a DISTRIBUTE of three members
//!   or more, whose members come in its order one way or the other (14.4), give their own as the
//!   witness has them (a DISTRIBUTE all at one x the way of the netlist), and the search may
//!   reverse them ([`Reversible`]).
//! - **The sources of candidates** ([`Source`]), instantiated from the configured objectives in
//!   the order of their layers, each objective with a structural side adding its own, and the
//!   objectives configured but inert recorded with the reason ([`crate::objectives::Active`]).

use std::collections::{BTreeMap, BTreeSet};

use num_traits::{One, Zero};
use rnl_runtime::geom::{fixed_text_alignment, Orient};
use rnl_runtime::markup::Run;
use rnl_runtime::problem::{
    Axis, FactKind, Filler, LevelProblem, ObjectKind, PointRef, Position, Reference, Sense, TextInfo,
};

use crate::model::{turned, Model, PointId};
use crate::objectives::{Active, Inputs, Objective};
use crate::options::Caps;
use crate::rational::{frac, from_f64, int, Q};
use crate::resolve::{point_value, Geometry, Resolved};
use crate::search::{with_relations, RelKind, Relation, Tagged};
use crate::{SolverOptions, Work};

/// A pin, by object and by the index of the pin in its symbol (9.2.4).
pub(crate) type PinKey = (usize, usize);

/// Two pin owners and the orientation pairs allowed by a pin-direction relation.
pub(crate) type PinOrientations = (usize, usize, Vec<(Orient, Orient)>);

/// What an object is to the search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    /// An instance, a bundle, or a virtual part with a symbol and a position of its own: a member
    /// of the rows.
    Element,
    /// A symbol attached to a net or a terminal that hangs above its pin, such as `$SUPPLY`'s ([`hang`]).
    Supply,
    /// One that hangs below its pin, such as `$GROUND`'s ([`hang`]).
    Ground,
    /// One that hangs beside its pin, such as `$IO_PORT`'s ([`hang`]).
    Port,
    /// Of a level of 0.4: a symbol of a usage that the facts kept put with a pin on another
    /// object's pin on both axes ([`Structure::pinned`]): it goes with that pin, not as an element.
    Pinned,
    Point,
    Text,
    /// A virtual part drawn at the point of its main object (12.1) that is none of the above.
    Other,
}

/// The device an element is, by its symbol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Device {
    NMos,
    PMos,
    Npn,
    Pnp,
    Other,
}

impl Device {
    /// The device a symbol draws, by its name: one that has `NMOS`, `PMOS`, `NPN` or `PNP` in it.
    fn of(name: &str) -> Device {
        let n = name.to_ascii_uppercase();
        if n.contains("NMOS") {
            Device::NMos
        } else if n.contains("PMOS") {
            Device::PMos
        } else if n.contains("NPN") {
            Device::Npn
        } else if n.contains("PNP") {
            Device::Pnp
        } else {
            Device::Other
        }
    }

    /// For a transistor, whether its source (emitter) sits below its drain (collector) when the
    /// current runs down: an n-type. None for other devices.
    pub(crate) fn n_type(self) -> Option<bool> {
        match self {
            Device::NMos | Device::Npn => Some(true),
            Device::PMos | Device::Pnp => Some(false),
            Device::Other => None,
        }
    }

    /// Whether the static current runs through a pin with these terminals: drain and source,
    /// collector and emitter of a transistor, every pin of another device.
    fn conducts(self, terminals: &[String]) -> bool {
        match self {
            Device::Other => true,
            _ => terminals.iter().any(|t| t == "1" || t == "3"),
        }
    }
}

/// A pin of a symbol, exactly.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PinInfo {
    pub local: (Q, Q),
    /// The direction a wire leaves it (9.2.4), as a unit step; none when it has none or one not
    /// along an axis.
    pub dir: Option<(i64, i64)>,
    pub terminals: Vec<String>,
}

/// A symbol, exactly: its box and its pins (9.2.3, 9.2.4).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SymbolInfo {
    /// x1, y1, x2, y2, the smaller first.
    pub bbox: [Q; 4],
    pub pins: Vec<PinInfo>,
}

/// A stub, such as `$GROUND_STUB` and `$SUPPLY_STUB` of the standard package: a supply or ground
/// symbol made in a usage attached to a terminal, which hangs `rise` above the pin `host` (below for
/// a negative `rise`), as its facts say ([`power`]), and `run` beyond it the way the pin leaves
/// when it leaves sideways ([`Structure::stub_at`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Stub {
    pub host: PinKey,
    pub rise: Q,
    pub run: Q,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ObjectInfo {
    /// Of a level of 0.4: the pin it starts beside in the first arrangement of the tree layout
    /// and nowhere else ([`attach_host`]).
    pub attach_host: Option<PinKey>,
    pub role: Role,
    pub device: Device,
    pub symbol: Option<usize>,
    pub oriented: bool,
    /// It has a position of its own (11.1).
    pub own: bool,
    pub stub: Option<Stub>,
    /// A fact kept reaches one of its points.
    pub fact_touched: bool,
    /// On each axis, a fact kept reaches one of its points there.
    pub fact_axes: [bool; 2],
    /// The solution leaves its position free ([`left_free`]): it is no part of the drawing that
    /// the solver makes.
    pub left_free: bool,
}

/// A net as far as the problem shows it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Net {
    pub name: String,
    pub pins: Vec<PinKey>,
    pub supply: bool,
    pub ground: bool,
}

/// What is drawn as wires: a net that a ROUTE asks for, or a wire written.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Drawn {
    pub net: String,
    /// The points it joins, pins and point objects, in order.
    pub points: Vec<PointId>,
    /// Whether a ROUTE asks for it (13.7), as opposed to a wire written (13.1).
    pub routed: bool,
    /// Of a wire written, whether its route is the solver's: an `"auto"` wire of the default
    /// geometry (13.1), which the solve draws as it draws a ROUTE's, straight where the pins it
    /// joins let it be.
    pub auto: bool,
}

/// The connection graph.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Connections {
    /// Netlist nets for 0.4, stored per net rather than as all pin pairs.
    circuit_nets: Vec<Vec<PinKey>>,
    pin_circuit_nets: BTreeMap<PinKey, Vec<usize>>,
    /// The nets, by name.
    pub nets: Vec<Net>,
    /// The nets of each pin.
    pub nets_of: BTreeMap<PinKey, Vec<usize>>,
    /// Resolved routing trees (legacy requests grouped by net), then written wires.
    pub drawn: Vec<Drawn>,
    /// Sorted unique pins of each routed tree, and which routed trees each pin belongs to.
    routed_pins: Vec<Vec<PinKey>>,
    pin_routed: BTreeMap<PinKey, Vec<usize>>,
    /// Sorted unique neighbour pins along written wires for each pin.
    pub(crate) written_targets: BTreeMap<PinKey, Vec<PinKey>>,
    /// The net a ROUTE asks to draw that each pin is on, by its index in `drawn`: two pins with
    /// one are joined by the router, which leaves each by its lead (13.7).
    pub route_of: BTreeMap<PinKey, usize>,
    /// The modes of the wires written that run from a pin straight to the next one, by the pair
    /// in the order written (13.1).
    pub written: BTreeMap<(PinKey, PinKey), Vec<String>>,
}

impl Connections {
    /// Whether the router joins two pins: a ROUTE asks for the net they are both on.
    pub(crate) fn routed(&self, a: PinKey, b: PinKey) -> bool {
        self.route_of.get(&a).is_some_and(|n| self.route_of.get(&b) == Some(n))
    }

    /// The pins of other objects drawn to `pin`: those of its ROUTE's net, and its neighbours
    /// along the wires written, sorted without repeats.
    pub(crate) fn targets_of(&self, pin: PinKey) -> Vec<PinKey> {
        let routed = self.pin_routed.get(&pin);
        let written = self.written_targets.get(&pin);
        match (routed, written) {
            (None, None) => Vec::new(),
            (None, Some(w)) => w.clone(),
            (Some(rs), None) if rs.len() == 1 => {
                self.routed_pins[rs[0]].iter().copied().filter(|q| q.0 != pin.0).collect()
            }
            _ => {
                let mut set = BTreeSet::new();
                if let Some(rs) = routed {
                    for &r in rs {
                        set.extend(self.routed_pins[r].iter().copied().filter(|q| q.0 != pin.0));
                    }
                }
                if let Some(w) = written {
                    set.extend(w.iter().copied());
                }
                set.into_iter().collect()
            }
        }
    }

    /// The pins of other objects on the same 0.4 netlist net(s) as `pin`.
    pub(crate) fn circuit_of(&self, pin: PinKey) -> Vec<PinKey> {
        let Some(nets) = self.pin_circuit_nets.get(&pin) else { return Vec::new() };
        let mut out = Vec::new();
        for &i in nets {
            out.extend(self.circuit_nets[i].iter().copied().filter(|q| q.0 != pin.0));
        }
        out
    }
}

/// Supply and ground.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Power {
    pub supply_up: BTreeSet<PinKey>,
    /// The supply symbols, by object.
    pub supply: Vec<usize>,
    pub ground: Vec<usize>,
    pub supply_nets: BTreeSet<String>,
    pub ground_nets: BTreeSet<String>,
    /// The pins on a supply or ground net: the terminals stubs hang from, the terminals a supply
    /// or ground symbol is drawn on (12.1), and the pins on those nets.
    pub supply_pins: BTreeSet<PinKey>,
    pub ground_pins: BTreeSet<PinKey>,
}

/// What a port is, from what its net reaches: an input reaches the gate or base of a transistor
/// and no drain, source, collector or emitter; an output reaches a drain or a collector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PortKind {
    Input,
    Output,
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Port {
    pub object: usize,
    pub net: Option<String>,
    pub kind: PortKind,
}

/// Where a text goes when no fact decides its position (13.3): "a text attached to a point usually
/// goes at that point, and a text attached to an object next to the object". At the point itself,
/// or beside the coordinate point of the object, the origin of an instance, a usage drawn or a
/// bundle, or the pin of a terminal, by the offset that a viewer that does not solve puts it at.
/// A wire or a net has no coordinate point (13.3), and a text attached to one is anchored where
/// the viewer puts such a text only for the axis that no fact kept reaches, when a fact kept
/// reaches the other: with no fact kept reaching it, the solution leaves it free and the viewer
/// places it ([`left_free`]).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Anchor {
    /// The points it is from, each the origin of an object or a pin of it, by the object and the
    /// pin in the object's symbol: the one it is attached to, or whose terminal; for a wire, the
    /// two in the middle of its points, whose midpoint it is from; for a net, one of its points.
    pub from: Vec<(usize, Option<usize>)>,
    /// From the point, or the midpoint, along the axes of the scene.
    pub offset: [Q; 2],
    /// What the text is attached to has a coordinate point (13.3), which the anchor is: a point,
    /// an object or a terminal; not a wire or a net, whose anchor is only near some of its points.
    pub point: bool,
}

/// Where a viewer that does not solve puts a text attached to an object, from the object's
/// coordinate point (13.3); the solver puts it there too, so that a text looks the same solved.
fn beside() -> [Q; 2] {
    [frac(6, 5), frac(6, 5)]
}

/// The origin of an object or a pin, as a point of an anchor.
fn anchor_point(r: &PointRef) -> Option<(usize, Option<usize>)> {
    match r {
        PointRef::Origin(k) => Some((*k, None)),
        PointRef::Pin { object, pin, .. }
        | PointRef::SymbolPin { object, pin, .. }
        | PointRef::PinPosition { object, pin, .. } => Some((*object, Some(*pin))),
        PointRef::Centre(_) => None,
    }
}

/// The first of some points that is the origin of an object or a pin, as a point of an anchor.
fn first_point(points: &[PointRef]) -> Option<(usize, Option<usize>)> {
    points.iter().find_map(anchor_point)
}

/// The anchors of the texts with a position of their own ([`Structure::anchors`]): those attached
/// to a point, an object with a coordinate point, or a terminal with a pin; and, as the viewer
/// puts a text attached to what has no coordinate point (13.3), those attached to a wire 0.6
/// above the midpoint of the two points in the middle of the wire's, the middle of its middle
/// segment when the wire is drawn straight between them, and those attached to a net at the first
/// point of its first wire, else of its first ROUTE, else at its first pin of an object that the
/// solution places. `objects` say which objects the solution leaves free.
fn anchors(problem: &LevelProblem, connections: &Connections, objects: &[ObjectInfo]) -> BTreeMap<usize, Anchor> {
    let mut out = BTreeMap::new();
    let zero = || [Q::zero(), Q::zero()];
    let has_net_text = problem.objects.iter().any(|o| {
        matches!(
            (o.kind, &o.position, &o.text),
            (ObjectKind::Text, Position::Own { .. }, Some(t)) if matches!(t.attach, Filler::Net(_))
        )
    });
    let mut wire_by_net: BTreeMap<&str, (usize, Option<usize>)> = BTreeMap::new();
    let mut route_by_net: BTreeMap<&str, (usize, Option<usize>)> = BTreeMap::new();
    let mut net_by_name: BTreeMap<&str, usize> = BTreeMap::new();
    if has_net_text {
        for w in &problem.wires {
            let Some(pt) = first_point(&w.anchors) else { continue };
            for net in &w.nets {
                wire_by_net.entry(net.as_str()).or_insert(pt);
            }
        }
        for r in &problem.routes {
            if let Some(pt) = first_point(&r.pins) {
                route_by_net.entry(r.net.as_str()).or_insert(pt);
            }
        }
        for (i, n) in connections.nets.iter().enumerate() {
            net_by_name.entry(n.name.as_str()).or_insert(i);
        }
    }
    for (k, o) in problem.objects.iter().enumerate() {
        let (ObjectKind::Text, Position::Own { .. }, Some(t)) = (o.kind, &o.position, &o.text) else {
            continue;
        };
        let anchor = match &t.attach {
            Filler::Object(j) => match problem.objects.get(*j).map(|a| a.kind) {
                Some(ObjectKind::Point) => Anchor { from: vec![(*j, None)], offset: zero(), point: true },
                Some(ObjectKind::Instance | ObjectKind::Usage | ObjectKind::Bundle) => {
                    Anchor { from: vec![(*j, None)], offset: beside(), point: true }
                }
                _ => continue,
            },
            Filler::Terminal { object, pin: Some(pin), .. } | Filler::Pin { object, pin } => {
                Anchor { from: vec![(*object, Some(*pin))], offset: beside(), point: true }
            }
            Filler::Wire(w) => {
                let Some(w) = problem.wires.get(*w) else {
                    continue;
                };
                let points: Vec<(usize, Option<usize>)> = w.anchors.iter().filter_map(anchor_point).collect();
                if points.len() < 2 {
                    continue;
                }
                let m = points.len() / 2;
                Anchor { from: points[m - 1..=m].to_vec(), offset: [Q::zero(), frac(3, 5)], point: false }
            }
            Filler::Net(name) => {
                let wire = wire_by_net.get(name.as_str()).copied();
                let route = || route_by_net.get(name.as_str()).copied();
                let pin = || {
                    let &i = net_by_name.get(name.as_str())?;
                    connections.nets[i]
                        .pins
                        .iter()
                        .find(|p| !objects[p.0].left_free)
                        .map(|&(object, pin)| (object, Some(pin)))
                };
                let Some(point) = wire.or_else(route).or_else(pin) else {
                    continue;
                };
                Anchor { from: vec![point], offset: zero(), point: false }
            }
            _ => continue,
        };
        out.insert(k, anchor);
    }
    out
}

/// Whether the solution leaves the position of object `k` free, so that it is no part of the
/// drawing that the solver makes ([`ObjectInfo::left_free`]): an object with a position of its
/// own that no fact kept reaches, and that the solver has nothing to place by. The LP would leave
/// it where the witness of the resolution happens to be, such as the origin, and the record would
/// fix it there.
///
/// - A text attached to what has no coordinate point, a wire or a net ("Wires and nets have no
///   coordinate point", 13.3), or to anything else that the solver has no point for, such as a
///   terminal without a pin or a graphic, named or not: "When no PLACE, dx, dy or constraint fixes
///   it, the solver and the viewer decide" (13.3). Left free, the viewer places it next to what it
///   is attached to (13.3): a label of a wire above the middle of the wire drawn, one of a net at
///   the start of its first wire or on one of its pins, one of a graphic beside its first point;
///   and it follows them when they move, or is not drawn when nothing of that is. A text attached
///   to a point or to an object with a coordinate point is placed at its [`Anchor`].
/// - A supply, ground or port symbol without a name (5.9), no stub, that has no pin or is on no
///   net with a pin of an element that the problem shows, by a ROUTE or a wire written
///   ([`Connections`]), so that the search has no pin to put it beside (`crate::search`): nothing
///   decides where it goes in the drawing, and drawn where the witness is, beside a wire of
///   another net, it would say that it is on that one. Left free, a viewer leaves it unplaced, as
///   a record of 0.2, which cannot refer to it, did; in the draft 0.3, which could refer to it by
///   its number, it is left free all the same, so that a level is solved the same in both
///   versions (16.1), and a file of 0.2 is not raised to 0.3 for it. One with a name, its own or
///   the one that the record gives a usage made by a rule (10.5), is placed where the witness and
///   the repair of overlaps put it, as it was before files were raised: it is still drawn, beside
///   nothing it is on, rather than not at all, as the ports of a level without an element are.
///
/// A point `(_, _)` that nothing else places is the solver's to place all the same (11.1).
fn left_free(
    problem: &LevelProblem,
    objects: &[ObjectInfo],
    symbols: &[SymbolInfo],
    connections: &Connections,
    anchors: &BTreeMap<usize, Anchor>,
    k: usize,
) -> bool {
    let o = &objects[k];
    if !o.own || o.fact_touched {
        return false;
    }
    match o.role {
        Role::Text => anchors.get(&k).is_none_or(|a| !a.point),
        Role::Port | Role::Supply | Role::Ground => {
            if problem.version == "0.4" {
                return false;
            }
            let unnamed = matches!(
                problem.objects[k].reference,
                Reference::Number { .. } | Reference::GeneratedNumber { .. } | Reference::Anonymous
            );
            let pinless = o.symbol.and_then(|s| symbols.get(s)).is_none_or(|s| s.pins.is_empty());
            let nowhere = pinless || attach_pins(objects, connections, k).is_empty();
            o.symbol.is_some() && o.stub.is_none() && unnamed && nowhere
        }
        _ => false,
    }
}

/// The pins of elements that a port or a supply or ground symbol `k` goes beside
/// ([`Structure::attach_pins`]).
fn attach_pins(objects: &[ObjectInfo], connections: &Connections, k: usize) -> Vec<PinKey> {
    let mut pins: Vec<PinKey> = connections.targets_of((k, 0));
    if pins.is_empty() {
        for &i in connections.nets_of.get(&(k, 0)).map_or(&[][..], |v| v) {
            pins.extend(connections.nets[i].pins.iter().copied().filter(|p| p.0 != k));
        }
    }
    let element = |p: &PinKey| objects[p.0].role == Role::Element;
    if !pins.iter().any(element) && matches!(objects[k].role, Role::Supply | Role::Ground | Role::Port) {
        let mut netlist: Vec<PinKey> = connections.circuit_of((k, 0));
        netlist.retain(element);
        if !netlist.is_empty() {
            let stub_hosts: BTreeSet<PinKey> =
                objects.iter().filter_map(|o| o.stub.as_ref().map(|st| st.host)).collect();
            netlist.sort_by_key(|&p| (stub_hosts.contains(&p), p));
            netlist.dedup();
            return netlist;
        }
    }
    pins.retain(element);
    pins.sort_unstable();
    pins.dedup();
    pins
}

/// A pair drawn as mirror images: `b` is `a` mirrored (14.9), about `axis` when it has one. From
/// `$MIRROR_PAIR`, `$DIFFPAIR`, `$DIFFPAIR_TAIL` and `$CURRENT_MIRROR`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Pair {
    pub a: usize,
    pub b: usize,
    pub axis: Option<usize>,
}

/// Where a node of the tree of groups comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NodeKind {
    /// The whole level.
    Root,
    /// A group, by its index in [`LevelProblem::groups`].
    Group(usize),
    /// Two groups that overlap, by index: their union, whose children are the part only in the
    /// first, the part they share and the part only in the second, in that order. A group with
    /// the same members is this node.
    Union(usize, usize),
    /// A part of a [`NodeKind::Union`]: 0 only in the first group, 1 shared, 2 only in the second.
    /// A part with the members of a node made before is that node, of its own kind.
    Part(usize, usize, u8),
    /// Of a level of 0.4: an element of the netlist and the symbols of usages of one role attached
    /// to it ([`attached_element`]), as one group.
    Attached(usize),
}

/// A node of the tree of groups.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GroupNode {
    pub kind: NodeKind,
    /// Every element in it, sorted.
    pub members: Vec<usize>,
    /// Its children, in order: for a union, the three parts in their order.
    pub children: Vec<usize>,
    /// The elements in it and in no child, sorted.
    pub own: Vec<usize>,
    /// The order of its children is fixed: a union keeps the shared part between the others, its
    /// children in their order or the reverse.
    pub fixed_order: bool,
}

/// The groups nested as a tree; node 0 is the root.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct GroupTree {
    pub nodes: Vec<GroupNode>,
}

impl GroupTree {
    /// The nodes, children before their parents, the root last.
    pub(crate) fn post_order(&self) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack = vec![(0usize, false)];
        while let Some((n, done)) = stack.pop() {
            if done {
                out.push(n);
            } else {
                stack.push((n, true));
                for &c in self.nodes[n].children.iter().rev() {
                    stack.push((c, false));
                }
            }
        }
        out
    }

    /// The deepest node that holds every one of `objects`.
    pub(crate) fn lowest_common(&self, objects: &[usize]) -> usize {
        let mut node = 0;
        loop {
            let next = self.nodes[node]
                .children
                .iter()
                .copied()
                .find(|&c| objects.iter().all(|k| self.nodes[c].members.binary_search(k).is_ok()));
            match next {
                Some(c) => node = c,
                None => return node,
            }
        }
    }
}

/// An orientation class no ORIENT fixes: its root, and each member with its label,
/// `ori(member) = ori(root).then(label)` (14.9).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FreeClass {
    pub root: usize,
    pub members: Vec<(usize, Orient)>,
    /// The values of the root the listed facts on its members allow: an ORIENT list, an
    /// absolute pin direction. All eight when none narrows it, the witness's first.
    pub allowed: Vec<Orient>,
}

impl FreeClass {
    pub(crate) fn allows(&self, v: Orient) -> bool {
        self.allowed.contains(&v)
    }

    /// A value the class may take: `v`, or the first allowed.
    pub(crate) fn allowed_or(&self, v: Orient) -> Orient {
        if self.allows(v) {
            v
        } else {
            self.allowed.first().copied().unwrap_or(v)
        }
    }
}

/// What the facts kept leave to decide.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Open {
    pub search_classes: bool,
    pub ways: Vec<crate::search_choices::Way>,
    pub classes: Vec<FreeClass>,
    /// Index from object id to its class in `classes`, for O(1) lookup.
    pub(crate) class_of: Vec<Option<usize>>,
    /// The ORDERs given only an axis, by fact: which way they run.
    pub orders: Vec<usize>,
    /// The DISTANCEs given only an axis, by fact: which side.
    pub sides: Vec<usize>,
}

impl Open {
    pub(crate) fn rebuild_class_index(&mut self, n_objects: usize) {
        self.class_of = vec![None; n_objects];
        for (c, class) in self.classes.iter().enumerate() {
            for &(m, _) in &class.members {
                if let Some(slot) = self.class_of.get_mut(m) {
                    *slot = Some(c);
                }
            }
        }
    }
}

/// Facts kept on x whose direction or side the facts leave open ([`Open::orders`],
/// [`Open::sides`]), or a DISTRIBUTE, which runs either way (14.4): the pairs of elements `(a, b)`
/// they put `a` left of `b`, as the witness has them (a DISTRIBUTE that it puts all at one x the
/// way of the netlist, `netlist_way`). The search may reverse them all, and the
/// resolution then turns the facts' literals. Facts that order the same two elements are one, as
/// they turn together.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Reversible {
    /// The facts, in order.
    pub facts: Vec<usize>,
    pub pairs: Vec<(usize, usize)>,
}

/// A source of candidates (algorithm synthesis 5.3), what a configured objective's structural
/// side, or the problem itself, contributes to making them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Source {
    /// Rows by current depth (current_direction).
    DepthRows,
    /// Transistors oriented with their sources towards the ground, two-terminal elements with an
    /// end on a supply or the ground hung towards it, those between two signals laid across
    /// (current_direction).
    SourcesDown,
    /// Ground symbols hang below their pins, two-terminal elements with an end on the ground hang
    /// that end down (ground_direction).
    GroundsDown,
    /// Inputs on the left, outputs on the right (signal_flow).
    InputsLeft,
    /// Elements connected across rows put in one column, in an order that keeps connections short
    /// and uncrossed: the barycentre of what each is connected to (component_alignment,
    /// crossings, wire_length).
    Barycentre,
    /// The members of a row of one set to space evenly ([`Structure::even_sets`]) evenly spaced
    /// (distribution).
    EvenRows,
    /// Mirror pairs given mirrored orientations (symmetry).
    MirrorPairs,
    /// Elements in neighbouring rows connected pin to pin put in one column, the pins on one
    /// vertical line (component_alignment).
    Columns,
    /// Pins turned to face what they are connected to: always.
    FacingPins,
    /// The facts: an ALIGN on y joins a row, and so, without the current depth, does an ORDER or
    /// a DISTRIBUTE on x; an ALIGN on x is a column; the facts on x with a side order what they
    /// join: always.
    Facts,
    /// The order of the netlist, the last tie-break: always.
    NetlistOrder,
}

/// The structure of a level.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Structure {
    pub annotation_views: BTreeMap<usize, (usize, rnl_runtime::model::AnnotationView)>,
    pub pin_pairs: Vec<PinOrientations>,
    pub pinned: BTreeMap<usize, (PinKey, usize)>,
    pub pin_texts: BTreeMap<PinKey, Vec<[Q; 4]>>,
    pub language04: bool,
    pub currents: BTreeMap<PinKey, bool>,
    pub fitting: BTreeMap<usize, Vec<Orient>>,
    pub symbols: Vec<SymbolInfo>,
    pub objects: Vec<ObjectInfo>,
    /// The elements, in the order of the objects.
    pub elements: Vec<usize>,
    pub connections: Connections,
    pub power: Power,
    pub ports: Vec<Port>,
    pub pairs: Vec<Pair>,
    /// The stubs that hang from each object, by the object.
    pub hanging: BTreeMap<usize, Vec<usize>>,
    /// The box of the texts each object's symbol places (13.3), about the object's origin, for
    /// each orientation of the object in the order of `Orient::ALL`, by the object ([`text_box`]).
    pub labels: BTreeMap<usize, Vec<[Q; 4]>>,
    /// The boxes of the texts that offsets kept place from an element's origin on both axes, such
    /// as `#R1 @TEXT("R0", dx=-1, dy=3.5)`, about its origin, by the element: they move with it
    /// but do not turn (13.3; review of phase 2 of the quality review).
    pub offset_labels: BTreeMap<usize, Vec<[Q; 4]>>,
    /// The box of each text an object's symbol places, about the object's origin, for each
    /// orientation of the object in the order of `Orient::ALL`, by the object: the boxes that
    /// `labels` joins ([`text_box`]), kept apart for the texts over texts, which `rnl check` counts
    /// text by text (RNL7012).
    pub symbol_texts: BTreeMap<usize, Vec<Vec<[Q; 4]>>>,
    /// Where each text with a position of its own goes when nothing decides it, by the text: at
    /// the point it is attached to, or beside the object; above the middle of a wire, at the start
    /// of a net (13.3).
    pub anchors: BTreeMap<usize, Anchor>,
    pub tree: GroupTree,
    /// The components of each scope of the objectives measured within groups: each group; the
    /// components in no group are no scope ([`scopes`]).
    pub scopes: Vec<Vec<usize>>,
    /// Accepted GROUP declarations before projection onto layout elements.
    pub selected_groups: Vec<usize>,
    /// The sets of elements that a candidate with even rows spaces evenly where three or more of
    /// one are in a row ([`even_sets`]).
    pub even_sets: Vec<Vec<usize>>,
    pub open: Open,
    /// The current depth of each object, when the current direction is in force: none for those
    /// not elements and those not reached.
    pub depth: Option<Vec<Option<u32>>>,
    /// The rows the elements start in, the top first, each in the order of the objects.
    pub rows: Vec<Vec<usize>>,
    /// Pairs of elements `(a, b)` that a fact kept on x with a side puts `a` left of `b`, as the
    /// witness has them: an ORDER with a direction, a DISTANCE with a direction and a gap not
    /// below 0.
    pub precedence: BTreeSet<(usize, usize)>,
    /// The facts kept on x whose side is open, and the DISTRIBUTEs on x of three members or more,
    /// with the pairs they order.
    pub reversible: Vec<Reversible>,
    pub active: Active,
    pub sources: Vec<Source>,
    /// Anything worth saying, such as groups that cannot be nested.
    pub notes: Vec<String>,
    /// The model the candidates are resolved on: without the tolerance when the facts kept hold so
    /// (`Resolved::as_written`), otherwise with the constants of the facts kept that rank first held
    /// as written as far as they can be (`Resolved::placing`).
    pub model: Model,
    /// The witness of the resolution: the facts kept hold there.
    pub witness: Geometry,
    /// The facts kept, in order.
    pub kept: Vec<usize>,
    /// The caps of work of the solver's own resolutions on this structure: the relations of the
    /// candidates, the analysis of the rows, the coordinate LP ([`crate::options::CAPS`]).
    pub caps: Caps,
}

impl Structure {
    /// Whether a source is in force.
    pub(crate) fn has(&self, s: Source) -> bool {
        self.sources.contains(&s)
    }

    /// The objects measured as components: elements, and supply, ground and port symbols, with a
    /// symbol and a place, but those that the solution leaves free.
    pub(crate) fn components(&self) -> impl Iterator<Item = usize> + '_ {
        self.objects.iter().enumerate().filter_map(|(k, o)| {
            let component = matches!(o.role, Role::Element | Role::Supply | Role::Ground | Role::Port | Role::Pinned);
            (component && o.symbol.is_some() && !o.left_free).then_some(k)
        })
    }

    /// The pins of elements that a port or a supply or ground symbol `k` goes beside: those its
    /// pin is drawn to, or else those on its nets, as far as the problem shows them (the nets of
    /// the ROUTEs and the wires written, [`Connections`]).
    pub(crate) fn attach_pins(&self, k: usize) -> Vec<PinKey> {
        attach_pins(&self.objects, &self.connections, k)
    }

    /// Text boxes anchored on this pin, relative to the symbol's origin.
    pub(crate) fn labels_on_pin(&self, k: usize, pin: usize, orient: Orient) -> Vec<[Q; 4]> {
        let Some(at) = self.pin_offset(k, pin, orient) else {
            return Vec::new();
        };
        self.pin_texts
            .get(&(k, pin))
            .into_iter()
            .flatten()
            .map(|b| [&b[0] + &at[0], &b[1] + &at[1], &b[2] + &at[0], &b[3] + &at[1]])
            .collect()
    }

    /// All independently anchored pin text boxes, relative to their symbol's origin.
    pub(crate) fn pin_labels(&self, k: usize, orient: Orient) -> Vec<[Q; 4]> {
        self.pin_texts
            .range((k, 0)..(k + 1, 0))
            .flat_map(|(&(object, pin), _)| self.labels_on_pin(object, pin, orient))
            .collect()
    }

    /// Every text rectangle associated with an object, relative to its current origin, the texts
    /// its symbol places in one box (`labels`), as the solver keeps them clear of its neighbours.
    pub(crate) fn text_offsets(&self, problem: &LevelProblem, g: &Geometry, k: usize) -> Vec<[Q; 4]> {
        self.texts_of(problem, g, k, false)
    }

    /// [`Structure::text_offsets`] with each text the object's symbol places in a box of its own
    /// (`symbol_texts`), as `rnl check` measures the texts over texts (RNL7012).
    pub(crate) fn text_offsets_each(&self, problem: &LevelProblem, g: &Geometry, k: usize) -> Vec<[Q; 4]> {
        self.texts_of(problem, g, k, true)
    }

    fn texts_of(&self, problem: &LevelProblem, g: &Geometry, k: usize, each: bool) -> Vec<[Q; 4]> {
        let mut boxes: Vec<_> = if each {
            let turn = usize::from(crate::orient::index(g.orient[k]));
            self.symbol_texts.get(&k).and_then(|t| t.get(turn)).cloned().unwrap_or_default()
        } else {
            self.label_offset(k, g.orient[k]).into_iter().collect()
        };
        boxes.extend(self.offset_labels.get(&k).into_iter().flatten().cloned());
        boxes.extend(self.pin_labels(k, g.orient[k]));
        if self.objects[k].role == Role::Text && self.objects[k].own {
            if let Some(t) = problem.objects[k].text.as_ref() {
                let at = &g.origin[k];
                if let Some(b) = text_box(t, &(at[0].clone(), at[1].clone()), Orient::R0) {
                    boxes.push([&b[0] - &at[0], &b[1] - &at[1], &b[2] - &at[0], &b[3] - &at[1]]);
                }
            }
        } else if let (Position::InSymbol { owner, replaced: Some(_), .. }, Some(t)) =
            (&problem.objects[k].position, &problem.objects[k].text)
        {
            let turn = g.orient[*owner];
            if let Some(local) = problem.objects[k].symbol_local(turn) {
                let local = (number(local.0), number(local.1));
                if let Some(b) = text_box(t, &local, turn) {
                    let anchor = [turned(turn, &local, 0), turned(turn, &local, 1)];
                    boxes.push([&b[0] - &anchor[0], &b[1] - &anchor[1], &b[2] - &anchor[0], &b[3] - &anchor[1]]);
                }
            }
        }
        boxes
    }

    /// The pins of an object's symbol.
    pub(crate) fn pins(&self, k: usize) -> &[PinInfo] {
        self.objects[k].symbol.and_then(|s| self.symbols.get(s)).map_or(&[], |s| &s.pins)
    }

    fn pin_with(&self, k: usize, terminal: &str) -> Option<usize> {
        self.pins(k).iter().position(|p| p.terminals.iter().any(|t| t == terminal))
    }

    /// Whether the static current runs through a pin (see [`Device`]).
    pub(crate) fn conducts(&self, (k, pin): PinKey) -> bool {
        if self.language04 {
            self.currents.contains_key(&(k, pin))
        } else {
            self.pins(k).get(pin).is_some_and(|p| self.objects[k].device.conducts(&p.terminals))
        }
    }

    /// How many pins of an object turned by `o` that CURRENT marks do not leave the way the current
    /// runs: down at a pin marked `out`, up at one marked `in`. A pin without a direction is not
    /// judged, nor is an object left free.
    pub(crate) fn against_current(&self, k: usize, o: Orient) -> usize {
        if self.objects[k].left_free {
            return 0;
        }
        let marked = self.currents.range((k, 0)..(k + 1, 0));
        marked
            .filter(|((_, pin), out)| self.exit(k, *pin, o).is_some_and(|e| e != if **out { (0, -1) } else { (0, 1) }))
            .count()
    }

    /// The drain (collector) of a transistor: the pin of terminal 1.
    pub(crate) fn drain(&self, k: usize) -> Option<usize> {
        self.pin_with(k, "1")
    }

    /// The source (emitter) of a transistor: the pin of terminal 3.
    pub(crate) fn source(&self, k: usize) -> Option<usize> {
        self.pin_with(k, "3")
    }

    /// The position of a pin in its symbol turned by `o` (11.2).
    pub(crate) fn pin_offset(&self, k: usize, pin: usize, o: Orient) -> Option<[Q; 2]> {
        let local = &self.pins(k).get(pin)?.local;
        Some([turned(o, local, 0), turned(o, local, 1)])
    }

    /// Where the stub `j` goes from the origin of its host turned by `host`, itself turned by
    /// `own`: its pin `rise` above the host's pin, and `run` beyond it the way that pin leaves
    /// when it leaves sideways ([`Stub`]).
    pub(crate) fn stub_at(&self, j: usize, host: Orient, own: Orient) -> Option<[Q; 2]> {
        let stub = self.objects.get(j)?.stub.as_ref()?;
        let (h, hp) = stub.host;
        let (hpin, sp) = (self.pin_offset(h, hp, host)?, self.pin_offset(j, 0, own)?);
        Some([&hpin[0] + &self.stub_run(j, host) - &sp[0], &hpin[1] + &stub.rise - &sp[1]])
    }

    /// How far the stub `j` goes beyond its host's pin on x, the host turned by `host`.
    pub(crate) fn stub_run(&self, j: usize, host: Orient) -> Q {
        let Some(stub) = self.objects.get(j).and_then(|o| o.stub.as_ref()) else { return Q::zero() };
        match self.exit(stub.host.0, stub.host.1, host) {
            Some((x, 0)) if x != 0 && !stub.run.is_zero() => int(x) * &stub.run,
            _ => Q::zero(),
        }
    }

    /// The direction a wire leaves a pin, turned by `o`.
    pub(crate) fn exit(&self, k: usize, pin: usize, o: Orient) -> Option<(i64, i64)> {
        let (x, y) = self.pins(k).get(pin)?.dir?;
        let (a, b, c, d) = o.matrix();
        Some((i64::from(a) * x + i64::from(b) * y, i64::from(c) * x + i64::from(d) * y))
    }

    /// The box of an object's symbol turned by `o`, about its origin.
    pub(crate) fn box_offset(&self, k: usize, o: Orient) -> Option<[Q; 4]> {
        turned_box(&self.symbols.get(self.objects[k].symbol?)?.bbox, o)
    }

    /// The box of the texts an object's symbol places, about its origin, with the object turned by
    /// `o`: each text's anchor turned with it, the text laid out upright as the renderer keeps it
    /// (9.2.5; [`text_box`]).
    pub(crate) fn label_offset(&self, k: usize, o: Orient) -> Option<[Q; 4]> {
        self.labels.get(&k)?.get(usize::from(crate::orient::index(o))).cloned()
    }

    /// Where a pin is, with every object's origin at `at` and orientation `orient`.
    pub(crate) fn pin_at(&self, at: &[[Q; 2]], orient: &[Orient], k: usize, pin: usize) -> Option<[Q; 2]> {
        let o = self.pin_offset(k, pin, orient[k])?;
        Some([&at[k][0] + &o[0], &at[k][1] + &o[1]])
    }

    /// Where an object's box is.
    pub(crate) fn box_at(&self, at: &[[Q; 2]], orient: &[Orient], k: usize) -> Option<[Q; 4]> {
        if let Some((index, view)) = self.annotation_views.get(&k) {
            let origin = at.get(k)?;
            // The candidate's mandatory annotation validation reports Err rather than accepting
            // the absent box. Empty geometry is the only successful None.
            return crate::annotation::bounds_at(view, &origin[0], &origin[1], *index).ok().flatten();
        }
        let b = self.box_offset(k, orient[k])?;
        Some([&at[k][0] + &b[0], &at[k][1] + &b[1], &at[k][0] + &b[2], &at[k][1] + &b[3]])
    }

    /// Where a point of the model is; none for a centre.
    pub(crate) fn point_at(&self, at: &[[Q; 2]], orient: &[Orient], p: PointId) -> Option<[Q; 2]> {
        match p {
            PointId::Origin(k) | PointId::Text(k) => at.get(k).cloned(),
            PointId::Pin(k, pin) | PointId::PinPosition(k, pin) => self.pin_at(at, orient, k, pin),
            PointId::Centre(_) => None,
        }
    }

    /// The free class an object is in, by the index in [`Open::classes`].
    pub(crate) fn class_of(&self, k: usize) -> Option<usize> {
        if let Some(&c) = self.open.class_of.get(k) {
            return c;
        }
        self.open.classes.iter().position(|c| c.members.iter().any(|(m, _)| *m == k))
    }

    /// The origin of every object under a placement: its own position, the point it is drawn at
    /// (12.1), or its place in its owner's symbol (13.3).
    pub(crate) fn origins(&self, problem: &LevelProblem, g: &Geometry) -> Vec<[Q; 2]> {
        (0..problem.objects.len())
            .map(|k| {
                let at = |axis| point_value(problem, g, &PointRef::Origin(k), axis, 0).unwrap_or_default();
                [at(0), at(1)]
            })
            .collect()
    }
}

/// The structure of a level, from its resolution, for the options given, its own resolutions,
/// those of the rows here and of the relations of the candidates later, bounded by `caps`. The work
/// of the resolutions it makes is added to `work`.
pub(crate) fn analyse(
    problem: &LevelProblem,
    resolved: &Resolved,
    options: &SolverOptions,
    caps: Caps,
    work: &mut Work,
) -> Structure {
    let mut notes = Vec::new();
    let symbols: Vec<SymbolInfo> = problem.symbols.iter().map(symbol_info).collect();
    let model = resolved.placing.clone();
    let witness = resolved.witness.geometry.clone();
    let kept = resolved.kept.clone();
    let mut objects = object_infos(problem, &model, &kept);
    let pin_facts = PinFactIndex::new(problem, &kept);
    // of a level of 0.4: the symbols of usages that the facts kept put with a pin on another
    // object's pin on both axes go with that pin ([`Role::Pinned`]), not as elements of their own
    let mut pinned = BTreeMap::new();
    if problem.version == "0.4" {
        for (k, o) in objects.iter_mut().enumerate() {
            let usage = problem.objects.get(k).is_some_and(|x| x.kind == ObjectKind::Usage);
            if o.role != Role::Element || o.symbol.is_none() || !usage {
                continue;
            }
            if let Some(host) = pin_facts.on_pin(k) {
                o.role = Role::Pinned;
                pinned.insert(k, host);
            } else if let Some(stub) = pin_facts.exact_stub(k).filter(|_| o.own) {
                // a pin the facts put exactly above or below another's: it hangs from that pin
                o.role = Role::Pinned;
                o.stub = Some(stub);
            }
        }
    }
    let power = power(problem, &pin_facts, &mut objects);
    let mut connections = connections(problem, &model);
    if problem.version == "0.4" {
        let net_index: BTreeMap<&str, usize> =
            connections.nets.iter().enumerate().map(|(i, n)| (n.name.as_str(), i)).collect();
        for k in 0..objects.len() {
            objects[k].attach_host = attach_host(problem, &pin_facts, &objects, &connections, &net_index, k);
        }
        // the symbols attached to an element that the facts keep above or below a pin of it hang
        // from that pin, within the group they make with the element
        for k in 0..objects.len() {
            let (Some(host), Some(e)) = (objects[k].attach_host, attached_element(problem, &objects, k)) else {
                continue;
            };
            if host.0 != e {
                continue;
            }
            if !objects[k].own {
                continue;
            }
            if let Some(stub) = pin_facts.bounded_stub(k, host) {
                objects[k].role = Role::Pinned;
                objects[k].stub = Some(stub);
            }
        }
    }
    let power = power_pins(power, &mut connections);
    let elements: Vec<usize> = (0..objects.len()).filter(|&k| objects[k].role == Role::Element).collect();
    let ports = ports(problem, &objects, &symbols, &connections);
    let language04 = problem.version == "0.4";
    let currents: BTreeMap<PinKey, bool> = problem
        .currents
        .iter()
        .filter_map(|t| {
            if !language04 || !matches!(t.direction.as_str(), "in" | "out") {
                return None;
            }
            Some((t.pin.pin_key()?, t.direction == "out"))
        })
        .collect();
    let pairs = pairs(problem, &resolved.kept, &objects);
    let open = open(problem, resolved);
    let (tree, tree_notes, selected_groups) = if language04 {
        let mut attached: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &k in &elements {
            if let Some(e) = attached_element(problem, &objects, k) {
                attached.entry(e).or_default().push(k);
            }
        }
        crate::group_tree::analyse(problem, &elements, &attached)
    } else {
        let (tree, notes) = group_tree(problem, &objects, &elements);
        (tree, notes, (0..problem.groups.len()).collect())
    };
    notes.extend(tree_notes);
    let scopes = scopes(problem, &objects, &selected_groups);
    let has_current_direction = currents.keys().any(|&(k, pin)| {
        objects.get(k).is_some_and(|o| {
            !o.left_free
                && o.symbol.and_then(|s| symbols.get(s)).and_then(|s| s.pins.get(pin)).is_some_and(|p| p.dir.is_some())
        })
    });
    let inputs = Inputs {
        currents: language04.then_some(has_current_direction),
        supply: !power.supply.is_empty(),
        ground: !power.ground.is_empty(),
        port_kinds: ports.iter().any(|p| p.kind != PortKind::Unknown),
        wires: !problem.routes.is_empty() || !problem.wires.is_empty(),
    };
    let active = Active::new(&options.objectives, &inputs);
    let sources = sources(&active);
    let mut hanging: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (k, o) in objects.iter().enumerate() {
        if let Some(stub) = &o.stub {
            hanging.entry(stub.host.0).or_default().push(k);
        }
    }
    let mut labels: BTreeMap<usize, Vec<[Q; 4]>> = BTreeMap::new();
    let mut symbol_texts: BTreeMap<usize, Vec<Vec<[Q; 4]>>> = BTreeMap::new();
    let mut text_cache: BTreeMap<String, Option<[Q; 4]>> = BTreeMap::new();
    for o in &problem.objects {
        // the texts that move with their owner on both axes; one that the scene places on an axis
        // does not (13.3)
        let (Position::InSymbol { owner, local, replaced: None }, Some(t)) = (&o.position, &o.text) else {
            continue;
        };
        if language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            break;
        }
        let local = (number(local.0), number(local.1));
        let Some(boxes) = Orient::ALL
            .into_iter()
            .map(|turn| text_box_cached(t, &local, turn, &mut text_cache))
            .collect::<Option<Vec<_>>>()
        else {
            continue;
        };
        let each = symbol_texts.entry(*owner).or_insert_with(|| vec![Vec::new(); boxes.len()]);
        for (turned, b) in each.iter_mut().zip(&boxes) {
            turned.push(b.clone());
        }
        add_labels(&mut labels, *owner, boxes);
    }
    // the texts that offsets kept place from an element's origin on both axes: at the offsets,
    // unturned
    let mut offset_labels: BTreeMap<usize, Vec<[Q; 4]>> = BTreeMap::new();
    let mut offsets: BTreeMap<usize, [Option<(usize, Q)>; 2]> = BTreeMap::new();
    for &i in &kept {
        let Some(FactKind::Offset { text, from: PointRef::Origin(owner), axis, value }) =
            problem.facts.get(i).map(|f| &f.kind)
        else {
            continue;
        };
        let (Some(o), Some(value)) = (objects.get(*owner), from_f64(*value)) else {
            continue;
        };
        if o.role == Role::Element {
            offsets.entry(*text).or_default()[usize::from(*axis == Axis::Y)] = Some((*owner, value));
        }
    }
    for (text, [x, y]) in offsets {
        if language04 && !crate::budget::permit(crate::budget::Step::Structure, 1) {
            break;
        }
        let (Some((owner, dx)), Some((other, dy)), Some(t)) =
            (x, y, problem.objects.get(text).and_then(|o| o.text.as_ref()))
        else {
            continue;
        };
        if owner != other || !matches!(problem.objects[text].position, Position::Own { .. }) {
            continue;
        }
        if let Some(b) = text_box_cached(t, &(dx, dy), Orient::R0, &mut text_cache) {
            offset_labels.entry(owner).or_default().push(b);
        }
    }
    // the symbols that the solution leaves free first, as no text is anchored on their pins, then
    // the texts
    let none = BTreeMap::new();
    for k in 0..objects.len() {
        if objects[k].role != Role::Text {
            objects[k].left_free = left_free(problem, &objects, &symbols, &connections, &none, k);
        }
    }
    let anchors = anchors(problem, &connections, &objects);
    for k in 0..objects.len() {
        if objects[k].role == Role::Text {
            objects[k].left_free = left_free(problem, &objects, &symbols, &connections, &anchors, k);
        }
    }
    let mut pin_pairs = Vec::new();
    let mut pin_texts: BTreeMap<PinKey, Vec<[Q; 4]>> = BTreeMap::new();
    if language04 && !crate::budget::stopped() {
        for &f in &kept {
            let effect = &model.units[f].orient;
            if let crate::model::OrientEffect::Pins { from, to: Some(to), .. } = effect {
                if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                    break;
                }
                let mut pairs = Vec::new();
                for a in Orient::ALL {
                    for b in Orient::ALL {
                        if from.object == to.object && a != b {
                            continue;
                        }
                        if effect.predicate_holds(|k| if k == from.object { a } else { b }) {
                            pairs.push((a, b));
                        }
                    }
                }
                pin_pairs.push((from.object, to.object, pairs));
            }
        }
        // Main's text anchors already describe the renderer's position. Use those offsets,
        // with its orientation-aware text boxes, rather than a separate layout of text.
        for (&k, a) in &anchors {
            let [(object, Some(pin))] = a.from.as_slice() else {
                continue;
            };
            if objects[k].left_free || objects[k].fact_axes.iter().any(|f| *f) {
                continue;
            }
            if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                break;
            }
            let Some(t) = problem.objects[k].text.as_ref() else {
                continue;
            };
            if let Some(b) =
                text_box_cached(t, &(a.offset[0].clone(), a.offset[1].clone()), Orient::R0, &mut text_cache)
            {
                pin_texts.entry((*object, *pin)).or_default().push(b);
            }
        }
    }
    let mut s = Structure {
        annotation_views: problem
            .annotations
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.object.map(|k| (k, (i, a.view.clone()))))
            .collect(),
        pin_pairs,
        pinned,
        pin_texts,
        language04,
        currents,
        fitting: BTreeMap::new(),
        symbols,
        objects,
        elements,
        connections,
        power,
        ports,
        pairs,
        hanging,
        labels,
        offset_labels,
        symbol_texts,
        anchors,
        tree,
        scopes,
        selected_groups,
        even_sets: Vec::new(),
        open,
        depth: None,
        rows: Vec::new(),
        precedence: BTreeSet::new(),
        reversible: Vec::new(),
        active,
        sources,
        notes,
        model,
        witness,
        kept,
        caps,
    };
    if !language04 || !crate::budget::stopped() {
        if s.has(Source::DepthRows) {
            s.depth = if language04 {
                Some(current_depths(&s)).filter(|d| d.iter().any(Option::is_some))
            } else {
                Some(depths(&s))
            };
        }
        if language04 {
            let (fitting, stopped) = fitting_values(&s, work);
            s.fitting = fitting;
            if stopped {
                s.notes.push(
                    "current-direction orientation checks reached their work limit; unchecked values remain available"
                        .into(),
                );
            }
        }
        if !language04 || !crate::budget::stopped() {
            s.rows = rows(problem, &s, work);
        }
        if !language04 || !crate::budget::stopped() {
            (s.precedence, s.reversible) = precedence(problem, &s);
        }
        if !language04 || !crate::budget::stopped() {
            s.even_sets = even_sets(problem, &s);
        }
    }
    s
}

/// For each free class that the witness has against the current: the values the facts kept allow it,
/// as a value they do not is dropped when a candidate is placed and the class falls back on the
/// witness. The others cost nothing: the candidates find out for themselves.
pub(crate) fn fitting_values(s: &Structure, work: &mut Work) -> (BTreeMap<usize, Vec<Orient>>, bool) {
    let mut out = BTreeMap::new();
    let mut stopped = false;
    if !s.has(Source::SourcesDown) {
        return (out, stopped);
    }
    for class in &s.open.classes {
        if crate::budget::stopped() {
            stopped = true;
            break;
        }
        let against = |v: Orient| class.members.iter().any(|&(m, label)| s.against_current(m, v.then(label)) > 0);
        let witness = s.witness.orient[class.root];
        if !against(witness) {
            continue;
        }
        let fits = |v: Orient, work: &mut Work| {
            let rel = Tagged { kind: RelKind::Orientation, rel: Relation::Orient { root: class.root, value: v } };
            with_relations(s, &[rel], work, |_, _, t| (t.kept[0], t.undecided))
        };
        let mut class_stopped = false;
        let values: Vec<Orient> = Orient::ALL
            .into_iter()
            .filter(|v| {
                if crate::budget::stopped() {
                    class_stopped = true;
                    return false;
                }
                if against(*v) {
                    return false;
                }
                let (kept, undecided) = fits(*v, work);
                class_stopped |= undecided;
                kept
            })
            .collect();
        stopped |= class_stopped;
        if !class_stopped && !values.is_empty() {
            out.insert(class.root, values);
        }
    }
    (out, stopped)
}

/// The boxes of some texts of an object, one for each orientation, added to those of `labels`.
fn add_labels(labels: &mut BTreeMap<usize, Vec<[Q; 4]>>, owner: usize, boxes: Vec<[Q; 4]>) {
    match labels.get_mut(&owner) {
        Some(all) => {
            for (a, b) in all.iter_mut().zip(&boxes) {
                for i in 0..2 {
                    if b[i] < a[i] {
                        a[i] = b[i].clone();
                    }
                    if b[i + 2] > a[i + 2] {
                        a[i + 2] = b[i + 2].clone();
                    }
                }
            }
        }
        None => {
            labels.insert(owner, boxes);
        }
    }
}

/// A box turned by an orientation about the origin (11.2).
pub(crate) fn turned_box(b: &[Q; 4], o: Orient) -> Option<[Q; 4]> {
    let corners = [(b[0].clone(), b[1].clone()), (b[2].clone(), b[3].clone())];
    let xs = [turned(o, &corners[0], 0), turned(o, &corners[1], 0)];
    let ys = [turned(o, &corners[0], 1), turned(o, &corners[1], 1)];
    let (x1, x2) = if xs[0] <= xs[1] { (xs[0].clone(), xs[1].clone()) } else { (xs[1].clone(), xs[0].clone()) };
    let (y1, y2) = if ys[0] <= ys[1] { (ys[0].clone(), ys[1].clone()) } else { (ys[1].clone(), ys[0].clone()) };
    Some([x1, y1, x2, y2])
}

/// The characters of a line of markup, as wide as they are drawn side by side: a fraction as wide
/// as the wider of its parts (13.6).
fn line_chars(runs: &[Run]) -> usize {
    runs.iter()
        .map(|r| match r {
            Run::Text { text, .. } => text.chars().filter(|c| *c != rnl_runtime::markup::LITERAL).count(),
            Run::Frac { num, den, .. } => line_chars(num).max(line_chars(den)),
            Run::Sqrt { radicand, .. } => 1 + line_chars(radicand),
        })
        .sum()
}

/// `rnl_render::TEXT_MARGIN` as a fraction, which the box of a text of 0.4 adds to the renderer's
/// box exactly: the one measure of a text's clearance (`rnl_render::clearance_box`).
const TEXT_MARGIN: (i64, i64) = (1, 10);

/// The box of a text of a symbol anchored at `at` in the symbol's coordinates (9.2.5), about the
/// owner's origin with the owner turned by `turn`, as the renderer lays it out (quality review
/// ST-7): along its lines, from the start of the first run to the end of the last, each run as
/// wide as the advances of its characters in the shipped fonts (`rnl_render::lay_out`, decision
/// 0009), with the style's size, bold and italic (9.3; the font named is a hint that the layout
/// does not follow), and `TEXT_MARGIN` more at each end; across them, each run from
/// `rnl_render::RUN_BELOW` below its baseline to `RUN_ABOVE` above it, and the bars of fractions
/// and overlines (`rnl_render::clearance_box`, which the check of texts over texts reads too), the lines
/// and the box beside the anchor where the renderer puts them as `halign` and `valign` say; the
/// sides on a hundredth of a unit, outwards. The anchor turns with the owner, but the glyphs read
/// upright, as the renderer draws them: the text runs across or up by `rotate` and `turn`, with
/// `halign` reversed where they would read backwards and a `valign` of top or bottom swapped
/// where they would stand upside down, a baseline staying a baseline (the review of phase 2 of
/// the quality review: a value at the baseline of a symbol turned R270 lay mirrored across its
/// baseline). The solver keeps the symbols' texts clear of their neighbours by it. None for a
/// text without characters.
pub(crate) fn text_box(t: &TextInfo, at: &(Q, Q), turn: Orient) -> Option<[Q; 4]> {
    let base = text_box_origin(t, turn)?;
    let alternate = t.column_position.filter(|_| turn.reverses_text_column()).map(|(x, y)| (number(x), number(y)));
    let at = alternate.as_ref().unwrap_or(at);
    let a = [turned(turn, at, 0), turned(turn, at, 1)];
    Some([&base[0] + &a[0], &base[1] + &a[1], &base[2] + &a[0], &base[3] + &a[1]])
}

fn text_box_cached(
    t: &TextInfo,
    at: &(Q, Q),
    turn: Orient,
    cache: &mut BTreeMap<String, Option<[Q; 4]>>,
) -> Option<[Q; 4]> {
    let key = format!(
        "{:?}|{:?}|{}|{}|{:x}|{}|{}|{}|{:?}",
        t.lines,
        t.style,
        t.halign,
        t.valign,
        t.rotate.to_bits(),
        t.fix_rotate,
        t.upright,
        t.baseline_mirrors,
        turn
    );
    let base = cache.entry(key).or_insert_with(|| text_box_origin(t, turn)).as_ref()?;
    let alternate = t.column_position.filter(|_| turn.reverses_text_column()).map(|(x, y)| (number(x), number(y)));
    let at = alternate.as_ref().unwrap_or(at);
    let a = [turned(turn, at, 0), turned(turn, at, 1)];
    Some([&base[0] + &a[0], &base[1] + &a[1], &base[2] + &a[0], &base[3] + &a[1]])
}

fn text_box_origin(t: &TextInfo, turn: Orient) -> Option<[Q; 4]> {
    let style = |name: &str| t.style.iter().find(|(n, _)| n == name).map(|(_, v)| v);
    if style("textvisible").and_then(|v| v.boolean()) == Some(false) {
        return None;
    }
    let size = style("size").and_then(|v| v.num()).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(1.0);
    let flag = |name: &str| style(name).and_then(|v| v.boolean()).unwrap_or(false);
    if t.lines.iter().all(|l| line_chars(l) == 0) {
        return None;
    }
    if t.baseline_mirrors {
        // Retain the renderer's transformed bounds, including reflected baselines.
        // The run-end clearance follows its glyph direction, even for fixed rotation.
        let st = t.style.iter().cloned().collect();
        let (text, b) = rnl_render::modern_text(
            (0.0, 0.0),
            t.lines.clone(),
            &t.halign,
            &t.valign,
            t.rotate,
            &st,
            turn,
            t.fix_rotate,
            t.upright,
            rnl_render::RenderOptions::default().scale,
        );
        let margin = from_f64(size)? * frac(TEXT_MARGIN.0, TEXT_MARGIN.1);
        let glyph = text.transform.unwrap_or([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
        let pad = [from_f64(glyph[0].abs())? * &margin, from_f64(glyph[2].abs())? * &margin];
        // the margin is added before the outward rounding, so that the sides stay on a hundredth
        let q = |v: f64, pad: &Q, up: bool| {
            let exact = from_f64(v)?;
            let x = if up { exact + pad } else { exact - pad } * int(100);
            Some(if up { x.ceil() } else { x.floor() } / int(100))
        };
        return Some([
            q(b[0], &pad[0], false)?,
            q(b[1], &pad[1], false)?,
            q(b[2], &pad[0], true)?,
            q(b[3], &pad[1], true)?,
        ]);
    }
    // 0, 90, 180 or 270 (9.2.5), read exactly
    let r = from_f64(t.rotate).unwrap_or_default();
    let full = int(360);
    let r = &r - (&r / &full).floor() * &full;
    let quarter = [(90, Orient::R90), (180, Orient::R180), (270, Orient::R270)]
        .into_iter()
        .find(|(d, _)| r == int(*d))
        .map_or(Orient::R0, |(_, o)| o);
    // which way the text reads, `u`, and its glyphs stand, `v`, turned by its rotate and then
    // with its owner, as rnl_render's text() has them: a text that would read down reads up, one
    // that would read leftwards reads rightwards, each from the other end of its box
    let text_turn = if t.fix_rotate { Orient::R0 } else { turn };
    let (u0, v0, u1, v1) = quarter.then(text_turn).matrix();
    let (u, v) = ((u0, u1), (v0, v1));
    let vertical = u.0 == 0;
    let backwards = if vertical { u.1 < 0 } else { u.0 < 0 };
    let upside_down = if vertical { v.0 > 0 } else { v.1 < 0 };
    let (written_halign, written_valign) = if t.baseline_mirrors && t.fix_rotate {
        fixed_text_alignment(&t.halign, &t.valign, t.rotate, turn)
    } else {
        (t.halign.as_str(), t.valign.as_str())
    };
    let halign = match (backwards, written_halign) {
        (true, "start") => "end".to_string(),
        (true, "end") => "start".to_string(),
        (_, h) => h.to_string(),
    };
    let valign = match (upside_down, written_valign) {
        (true, "top") => "bottom".to_string(),
        (true, "bottom") => "top".to_string(),
        (_, h) => h.to_string(),
    };
    let mut laid = rnl_render::TextPrim {
        anchor: (0.0, 0.0),
        lines: t.lines.clone(),
        size,
        color: String::new(),
        font: String::new(),
        bold: flag("bold"),
        italic: flag("italic"),
        halign,
        valign,
        vertical: false,
        transform: None,
        runs: Vec::new(),
        bars: Vec::new(),
    };
    // the renderer's own scale, which decides only how thin a bar may be
    let scale = rnl_render::RenderOptions::default().scale;
    let laid_box = if t.baseline_mirrors && upside_down && written_valign == "baseline" {
        rnl_render::lay_out_reflected_baseline(&mut laid, scale)
    } else {
        rnl_render::lay_out(&mut laid, scale)
    };
    // the one measure of a text's clearance, which the check of texts over texts reads too: along
    // the lines the box laid out and a margin at each end, across them the glyphs of each run
    // rather than the ascender and the descender of the face, which go well past them
    let [x1, y1, x2, y2] = rnl_render::clearance_box(&laid, laid_box, false)?;
    let hundredths = |v: f64, up: bool| {
        // the noise of the floating point off first, so that a side on a hundredth stays there
        let c = (v * 100.0 * 1e6).round() / 1e6;
        let c = if up { c.ceil() } else { c.floor() };
        // a box the size of a page, as no text drawn is wider than that
        frac(c.clamp(-1e12, 1e12) as i64, 100)
    };
    let b = [hundredths(x1, false), hundredths(y1, false), hundredths(x2, true), hundredths(y2, true)];
    // a text that reads up has the tops of its glyphs to the left
    if vertical {
        turned_box(&b, Orient::R90)
    } else {
        Some(b)
    }
}

fn number(v: f64) -> Q {
    from_f64(v).unwrap_or_default()
}

fn symbol_info(s: &rnl_runtime::problem::ProblemSymbol) -> SymbolInfo {
    // the corners compared as rationals, as every decision is
    let b = s.bbox.map(number);
    let order = |a: &Q, c: &Q| {
        if a <= c {
            (a.clone(), c.clone())
        } else {
            (c.clone(), a.clone())
        }
    };
    let ((x1, x2), (y1, y2)) = (order(&b[0], &b[2]), order(&b[1], &b[3]));
    let pins = s
        .pins
        .iter()
        .map(|p| PinInfo {
            local: (number(p.pos.0), number(p.pos.1)),
            dir: p.dir.and_then(|d| match d % 360 {
                0 => Some((1, 0)),
                90 => Some((0, 1)),
                180 => Some((-1, 0)),
                270 => Some((0, -1)),
                _ => None,
            }),
            terminals: p.terminals.clone(),
        })
        .collect();
    SymbolInfo { bbox: [x1, y1, x2, y2], pins }
}

fn object_infos(problem: &LevelProblem, model: &Model, kept: &[usize]) -> Vec<ObjectInfo> {
    let mut touched = vec![[false; 2]; problem.objects.len()];
    for &f in kept {
        for axis in 0..2 {
            for p in &model.units[f].touched[axis] {
                let k = match p {
                    PointId::Origin(k) => Some(*k),
                    PointId::Pin(k, _) | PointId::PinPosition(k, _) => {
                        model.points.get(p).and_then(|i| i.object).or(Some(*k))
                    }
                    // the owner of a text on the axes its symbol gives; on the one the scene gives,
                    // the fact reaches the text alone (13.3)
                    PointId::Text(k) => model.points.get(p).and_then(|i| i.object_on(axis)).or(Some(*k)),
                    PointId::Centre(_) => None,
                };
                if let Some(t) = k.and_then(|k| touched.get_mut(k)) {
                    t[axis] = true;
                }
            }
        }
    }
    problem
        .objects
        .iter()
        .enumerate()
        .map(|(k, o)| {
            let own = matches!(o.position, Position::Own { .. });
            // a level of 0.4 tells no supply, ground or port: such a symbol is an object as any other
            let hung = if problem.version == "0.4" { None } else { hang(problem, k) };
            let role = match (o.kind, hung) {
                (ObjectKind::Point, _) => Role::Point,
                (ObjectKind::Annotation, _) => Role::Other,
                (ObjectKind::Text, _) => Role::Text,
                (ObjectKind::Usage, Some(Hang::Below)) => Role::Ground,
                (ObjectKind::Usage, Some(Hang::Above)) => Role::Supply,
                (ObjectKind::Usage, Some(Hang::Beside)) => Role::Port,
                (ObjectKind::Usage, None) if own && o.symbol.is_some() => Role::Element,
                (ObjectKind::Usage, None) if own && o.symbol.is_none() && o.orient.is_none() => Role::Point,
                (ObjectKind::Usage, None) => Role::Other,
                (ObjectKind::Instance | ObjectKind::Bundle, _) if own => Role::Element,
                (ObjectKind::Instance | ObjectKind::Bundle, _) => Role::Other,
            };
            let device = if problem.version == "0.4" {
                Device::Other
            } else {
                o.symbol.and_then(|s| problem.symbols.get(s)).map_or(Device::Other, |s| Device::of(&s.name))
            };
            ObjectInfo {
                role,
                device: if role == Role::Element { device } else { Device::Other },
                symbol: o.symbol,
                oriented: o.orient.is_some(),
                own,
                stub: None,
                attach_host: None,
                fact_touched: touched[k][0] || touched[k][1],
                fact_axes: touched[k],
                left_free: false,
            }
        })
        .collect()
}

/// Which way a symbol attached to a net or a terminal hangs from the pin it joins it by (12.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Hang {
    /// Its body below its pin, the wire leaving the pin up: drawn as a ground is.
    Below,
    /// Its body above its pin: drawn as a supply is.
    Above,
    /// Its body beside its pin: drawn as a port is.
    Beside,
}

/// How the symbol of object `k` hangs, when `k` is the object of a usage that attaches it to a net
/// or a terminal (12.1) and its symbol has one pin; none otherwise. Read off the symbol as it is
/// drawn unturned: the way its pin leaves (9.2.4), or, for a pin without a direction along an axis,
/// the way from the pin to the middle of its box. No name of a definition or a symbol decides it,
/// so a ground, a supply or a port of any series of the standard package, or of a package of one's
/// own, is told by its drawing alone.
pub(crate) fn hang(problem: &LevelProblem, k: usize) -> Option<Hang> {
    let o = problem.objects.get(k)?;
    let usage = problem.usages.get(o.usage?)?;
    let attached = usage
        .roles
        .iter()
        .flat_map(|r| &r.members)
        .any(|m| matches!(m, Filler::Net(_) | Filler::Terminal { pin: Some(_), .. } | Filler::Pin { .. }));
    let symbol = problem.symbols.get(o.symbol?)?;
    let [pin] = symbol.pins.as_slice() else {
        return None;
    };
    if !attached || usage.object != Some(k) {
        return None;
    }
    let way = match pin.dir.map(|d| d.rem_euclid(360)) {
        Some(90) => (0, 1),
        Some(270) => (0, -1),
        Some(0) => (1, 0),
        Some(180) => (-1, 0),
        _ => {
            // from the middle of the box to the pin, the longer way
            let b = symbol.bbox.map(number);
            let (px, py) = (number(pin.pos.0), number(pin.pos.1));
            let dx = px * int(2) - &b[0] - &b[2];
            let dy = py * int(2) - &b[1] - &b[3];
            let sign = |v: &Q| if v.is_positive() { 1 } else { -1 };
            if dy.abs() > dx.abs() {
                (0, sign(&dy))
            } else if !dx.is_zero() {
                (sign(&dx), 0)
            } else {
                return None;
            }
        }
    };
    match way {
        (0, 1) => Some(Hang::Below),
        (0, -1) => Some(Hang::Above),
        (x, 0) if x != 0 => Some(Hang::Beside),
        _ => None,
    }
}

/// Pre-indexed kept pin facts so per-object stub/attach queries run in O(1) instead of scanning
/// every kept fact per object.
type DistYEntry = (Sense, Option<f64>, Option<f64>, bool);

struct PinFactIndex {
    /// Kept 2-pin ALIGN on x (matching `Pin | SymbolPin | PinPosition`), per object: `(own, host)`.
    on_pin_x: BTreeMap<usize, Vec<(PinKey, PinKey)>>,
    /// Kept 2-pin ALIGN on y (matching `Pin | SymbolPin | PinPosition`), per object: `(own, host)`.
    on_pin_y: BTreeMap<usize, BTreeSet<(PinKey, PinKey)>>,
    /// Kept 2-pin ALIGN on x (matching `PointRef::pin_key()`), per object: `(own, host)`.
    align_x: BTreeMap<usize, Vec<(PinKey, PinKey)>>,
    /// Kept 2-pin DISTANCE on y (matching `PointRef::pin_key()`): `(own, host)` -> `(sense, min, max, host_is_from)`.
    dist_y: BTreeMap<(PinKey, PinKey), Vec<DistYEntry>>,
    /// Objects touched on x by a kept `Place`, `Distance`, or non-2-pin `Align`.
    x_blocked: BTreeSet<usize>,
    /// Kept 2-pin ALIGN on x per object (using `PointRef::pin_key()` on both members) for `bounded_stub`.
    x_align_pairs: BTreeMap<usize, Vec<(PinKey, PinKey)>>,
    /// Kept `Align`/`Distance` fact indices mentioning a pin (`Pin | SymbolPin | PinPosition`) of object `k`.
    pin_facts_by_obj: BTreeMap<usize, Vec<usize>>,
}

fn pin_or_pos_key(r: &PointRef) -> Option<PinKey> {
    match r {
        PointRef::Pin { object, pin, .. }
        | PointRef::SymbolPin { object, pin, .. }
        | PointRef::PinPosition { object, pin, .. } => Some((*object, *pin)),
        _ => None,
    }
}

fn collect_x_objects(r: &PointRef, out: &mut Vec<usize>) {
    match r {
        PointRef::Origin(o) => out.push(*o),
        PointRef::Centre(rs) => {
            for r in rs {
                if let Some((o, _)) = r.pin_key() {
                    out.push(o);
                } else if let PointRef::Origin(o) = r {
                    out.push(*o);
                }
            }
        }
        _ => {
            if let Some((o, _)) = r.pin_key() {
                out.push(o);
            }
        }
    }
}

impl PinFactIndex {
    fn new(problem: &LevelProblem, kept: &[usize]) -> Self {
        let mut idx = Self {
            on_pin_x: BTreeMap::new(),
            on_pin_y: BTreeMap::new(),
            align_x: BTreeMap::new(),
            dist_y: BTreeMap::new(),
            x_blocked: BTreeSet::new(),
            x_align_pairs: BTreeMap::new(),
            pin_facts_by_obj: BTreeMap::new(),
        };
        let mut objs_buf = Vec::new();
        for &f in kept {
            let Some(kind) = problem.facts.get(f).map(|x| &x.kind) else { continue };
            match kind {
                FactKind::Align { axis, members } => {
                    // Index for attach_host (`pin_facts_by_obj`)
                    let mut seen_objs = BTreeSet::new();
                    for r in members {
                        if let Some((o, _)) = pin_or_pos_key(r) {
                            if seen_objs.insert(o) {
                                idx.pin_facts_by_obj.entry(o).or_default().push(f);
                            }
                        }
                    }
                    if let [r1, r2] = members.as_slice() {
                        if let (Some(a), Some(b)) = (pin_or_pos_key(r1), pin_or_pos_key(r2)) {
                            if a.0 != b.0 {
                                match axis {
                                    Axis::X => {
                                        idx.on_pin_x.entry(a.0).or_default().push((a, b));
                                        idx.on_pin_x.entry(b.0).or_default().push((b, a));
                                    }
                                    Axis::Y => {
                                        idx.on_pin_y.entry(a.0).or_default().insert((a, b));
                                        idx.on_pin_y.entry(b.0).or_default().insert((b, a));
                                    }
                                }
                            }
                        }
                    }
                    if *axis == Axis::X {
                        if let [r1, r2] = members.as_slice() {
                            if let (Some(a), Some(b)) = (r1.pin_key(), r2.pin_key()) {
                                if a.0 != b.0 {
                                    idx.align_x.entry(a.0).or_default().push((a, b));
                                    idx.align_x.entry(b.0).or_default().push((b, a));
                                }
                                idx.x_align_pairs.entry(a.0).or_default().push((a, b));
                                if b.0 != a.0 {
                                    idx.x_align_pairs.entry(b.0).or_default().push((b, a));
                                }
                                continue;
                            }
                        }
                        objs_buf.clear();
                        for r in members {
                            collect_x_objects(r, &mut objs_buf);
                        }
                        idx.x_blocked.extend(objs_buf.drain(..));
                    }
                }
                FactKind::Distance { axis, sense, min, max, from, to } => {
                    let mut seen_objs = BTreeSet::new();
                    for r in from.iter().chain(to) {
                        if let Some((o, _)) = pin_or_pos_key(r) {
                            if seen_objs.insert(o) {
                                idx.pin_facts_by_obj.entry(o).or_default().push(f);
                            }
                        }
                    }
                    match axis {
                        Axis::Y => {
                            if let ([rf], [rt]) = (from.as_slice(), to.as_slice()) {
                                if let (Some(pf), Some(pt)) = (rf.pin_key(), rt.pin_key()) {
                                    idx.dist_y.entry((pt, pf)).or_default().push((*sense, *min, *max, true));
                                    if pf != pt {
                                        idx.dist_y.entry((pf, pt)).or_default().push((*sense, *min, *max, false));
                                    }
                                }
                            }
                        }
                        Axis::X => {
                            objs_buf.clear();
                            for r in from.iter().chain(to) {
                                collect_x_objects(r, &mut objs_buf);
                            }
                            idx.x_blocked.extend(objs_buf.drain(..));
                        }
                    }
                }
                FactKind::Place { at, axis: Axis::X, .. } => {
                    objs_buf.clear();
                    collect_x_objects(at, &mut objs_buf);
                    idx.x_blocked.extend(objs_buf.drain(..));
                }
                _ => {}
            }
        }
        idx
    }

    fn on_pin(&self, k: usize) -> Option<(PinKey, usize)> {
        let xs = self.on_pin_x.get(&k)?;
        let ys = self.on_pin_y.get(&k)?;
        xs.iter().find(|pair| ys.contains(pair)).map(|&(own, host)| (host, own.1))
    }

    fn rise_bounds(&self, own: PinKey, host: PinKey) -> (Option<Q>, Option<Q>) {
        let Some(entries) = self.dist_y.get(&(own, host)) else { return (None, None) };
        let (mut lo, mut hi): (Option<Q>, Option<Q>) = (None, None);
        for &(sense, min, max, host_is_from) in entries {
            let sign = match (sense, host_is_from) {
                (Sense::Increasing, true) | (Sense::Decreasing, false) => 1,
                (Sense::Decreasing, true) | (Sense::Increasing, false) => -1,
                _ => continue,
            };
            let (least, most) = (min.and_then(from_f64), max.and_then(from_f64));
            let (low, high) = if sign > 0 { (least, most) } else { (most.map(|m| -m), least.map(|m| -m)) };
            if let Some(v) = low {
                lo = Some(lo.map_or(v.clone(), |l| if v > l { v.clone() } else { l }));
            }
            if let Some(v) = high {
                hi = Some(hi.map_or(v.clone(), |h| if v < h { v.clone() } else { h }));
            }
        }
        (lo, hi)
    }

    fn exact_stub(&self, k: usize) -> Option<Stub> {
        let xs = self.align_x.get(&k)?;
        xs.iter().find_map(|&(own, host)| {
            let (Some(lo), Some(hi)) = self.rise_bounds(own, host) else { return None };
            (lo == hi && own.1 == 0).then_some(Stub { host, rise: lo, run: Q::zero() })
        })
    }

    fn bounded_stub(&self, k: usize, host: PinKey) -> Option<Stub> {
        let (lo, hi) = self.rise_bounds((k, 0), host);
        let gap = int(crate::search::ATTACH_GAP);
        let rise = match (lo, hi) {
            (Some(lo), hi) if !lo.is_negative() => {
                let up = hi.map_or(gap.clone(), |h| if gap > h { h } else { gap.clone() });
                if up < lo {
                    lo
                } else {
                    up
                }
            }
            (lo, Some(hi)) if !hi.is_positive() => {
                let down = lo.map_or(-gap.clone(), |l| if -gap.clone() < l { l } else { -gap.clone() });
                if down > hi {
                    hi
                } else {
                    down
                }
            }
            _ => return None,
        };
        if self.x_blocked.contains(&k) {
            return None;
        }
        let mut aligned = false;
        if let Some(pairs) = self.x_align_pairs.get(&k) {
            for &(own, other) in pairs {
                if own == (k, 0) && other == host {
                    aligned = true;
                } else {
                    return None;
                }
            }
        }
        let run = if aligned { Q::zero() } else { gap };
        (!rise.is_zero()).then_some(Stub { host, rise, run })
    }

    fn stub_rise(&self, k: usize, host: PinKey) -> Option<Q> {
        let entries = self.dist_y.get(&((k, 0), host))?;
        entries.iter().find_map(|&(sense, min, _, host_is_from)| {
            let gap = from_f64(min?)?;
            let up = match sense {
                Sense::Increasing => true,
                Sense::Decreasing => false,
                Sense::Either => return None,
            };
            if host_is_from {
                Some(if up { gap } else { -gap })
            } else {
                Some(if up { -gap } else { gap })
            }
        })
    }
}

/// The pin that an object a usage of one role makes, attached (12.1) to a terminal or a net,
/// starts beside in the first arrangement of the tree layout: the terminal, or of the net's pins
/// of instances and bundles the one a fact kept (an ALIGN, a DISTANCE) ties a pin of the object
/// to, else the first. Only that arrangement reads it; the search,
/// the lines, the alignments, compaction and the order take the object as any other.
/// Of a level of 0.4: the element of the netlist that the symbol `k` is attached to, as the user
/// wrote it: the symbol of a usage of one role, attached (12.1) to a terminal or pin of an
/// instance or bundle, or made in a usage of one role so attached, such as the ground of
/// `$GROUND_STUB`, attached to the net of the terminal its usage is attached to. One attached to a
/// net that no usage of one role around it ties to a terminal, such as a label on a net, has none.
pub(crate) fn attached_element(problem: &LevelProblem, objects: &[ObjectInfo], k: usize) -> Option<usize> {
    let o = objects.get(k)?;
    let object = problem.objects.get(k)?;
    if o.role != Role::Element || o.symbol.is_none() || object.kind != ObjectKind::Usage {
        return None;
    }
    let mut usage = problem.usages.get(object.usage?)?;
    if usage.object != Some(k) {
        return None;
    }
    loop {
        let [role] = usage.roles.as_slice() else { return None };
        let [member] = role.members.as_slice() else { return None };
        match member {
            Filler::Terminal { object, .. } | Filler::Pin { object, .. } => {
                let element = objects.get(*object).is_some_and(|x| x.role == Role::Element)
                    && problem
                        .objects
                        .get(*object)
                        .is_some_and(|x| matches!(x.kind, ObjectKind::Instance | ObjectKind::Bundle));
                return element.then_some(*object);
            }
            Filler::Net(_) => usage = problem.usages.get(usage.parent?)?,
            _ => return None,
        }
    }
}

fn attach_host(
    problem: &LevelProblem,
    pin_facts: &PinFactIndex,
    objects: &[ObjectInfo],
    connections: &Connections,
    net_index: &BTreeMap<&str, usize>,
    k: usize,
) -> Option<PinKey> {
    let o = &objects[k];
    let object = problem.objects.get(k)?;
    if o.role != Role::Element || !o.own || o.symbol.is_none() || object.kind != ObjectKind::Usage {
        return None;
    }
    let usage = problem.usages.get(object.usage?)?;
    let ([role], Some(true)) = (usage.roles.as_slice(), usage.object.map(|j| j == k)) else { return None };
    let [member] = role.members.as_slice() else { return None };
    let of_netlist = |p: &PinKey| {
        objects.get(p.0).is_some_and(|o| o.role == Role::Element)
            && problem.objects.get(p.0).is_some_and(|o| matches!(o.kind, ObjectKind::Instance | ObjectKind::Bundle))
    };
    match member {
        Filler::Terminal { object, pin: Some(pin), .. } | Filler::Pin { object, pin } => {
            Some((*object, *pin)).filter(of_netlist)
        }
        Filler::Net(n) => {
            let &ni = net_index.get(n.as_str())?;
            let mut pins: Vec<PinKey> = connections.nets[ni].pins.iter().copied().filter(of_netlist).collect();
            pins.sort_unstable();
            // the pin of the net that a fact kept ties a pin of the object to, else the first
            let facts = pin_facts.pin_facts_by_obj.get(&k).map_or(&[][..], |v| v.as_slice());
            if !facts.is_empty() {
                let mut tied_pins: BTreeSet<PinKey> = BTreeSet::new();
                for &f in facts {
                    match problem.facts.get(f).map(|x| &x.kind) {
                        Some(FactKind::Align { members, .. }) => {
                            tied_pins.extend(members.iter().filter_map(pin_or_pos_key));
                        }
                        Some(FactKind::Distance { from, to, .. }) => {
                            tied_pins.extend(from.iter().chain(to).filter_map(pin_or_pos_key));
                        }
                        _ => {}
                    }
                }
                if let Some(hit) = pins.iter().copied().find(|p| tied_pins.contains(p)) {
                    return Some(hit);
                }
            }
            pins.first().copied()
        }
        _ => None,
    }
}

/// The supply and ground symbols ([`Role::Supply`], [`Role::Ground`]: those that hang above and
/// below their pins, [`hang`]), the nets they attach to, the terminals they are drawn on, and the
/// stubs with the pins they hang from: a supply or ground symbol made in a usage that attaches
/// to a terminal, such as `$SUPPLY_STUB` or `$GROUND_STUB` of the standard package, hangs from that
/// terminal as far above or below it as a fact kept says ([`PinFactIndex::stub_rise`]), else `ATTACH_GAP`.
fn power(problem: &LevelProblem, pin_facts: &PinFactIndex, objects: &mut [ObjectInfo]) -> Power {
    let mut p = Power::default();
    for usage in &problem.usages {
        let Some(k) = usage.object else { continue };
        let supply = match objects.get(k).map(|o| o.role) {
            Some(Role::Supply) => true,
            Some(Role::Ground) => false,
            _ => continue,
        };
        if supply {
            p.supply.push(k);
        } else {
            p.ground.push(k);
        }
        for role in &usage.roles {
            for m in &role.members {
                match m {
                    Filler::Net(name) if supply => {
                        p.supply_nets.insert(name.clone());
                    }
                    Filler::Net(name) => {
                        p.ground_nets.insert(name.clone());
                    }
                    // drawn right on a terminal (12.1): the terminal is on the supply or the
                    // ground, and so is its net when the problem shows it ([`power_pins`])
                    Filler::Terminal { object, pin: Some(pin), .. } | Filler::Pin { object, pin } if supply => {
                        p.supply_pins.insert((*object, *pin));
                    }
                    Filler::Terminal { object, pin: Some(pin), .. } | Filler::Pin { object, pin } => {
                        p.ground_pins.insert((*object, *pin));
                    }
                    _ => {}
                }
            }
        }
        // a stub: the usage this one is made in hangs it from a terminal
        let Some(parent) = usage.parent else { continue };
        let host = problem.usages[parent].roles.iter().flat_map(|r| &r.members).find_map(|m| match m {
            Filler::Terminal { object, pin: Some(pin), .. } | Filler::Pin { object, pin } => Some((*object, *pin)),
            _ => None,
        });
        // drawn at a point of its own, not right on the terminal (12.1)
        let (Some(host), true) = (host, objects[k].own) else {
            continue;
        };
        let gap = int(crate::search::ATTACH_GAP);
        let rise = pin_facts.stub_rise(k, host).unwrap_or_else(|| if supply { gap } else { -gap });
        let rises = rise.is_positive();
        if let Some(o) = objects.get_mut(k) {
            o.stub = Some(Stub { host, rise, run: Q::zero() });
        }
        if rises {
            p.supply_pins.insert(host);
        } else {
            p.ground_pins.insert(host);
        }
    }
    p.supply.sort_unstable();
    p.ground.sort_unstable();
    p
}

/// The supply and ground nets marked: those the usages attach a supply or ground symbol to, and
/// those of the terminals one is drawn on or a stub hangs from; then the pins on those nets added
/// to the supply and ground pins.
fn power_pins(mut p: Power, c: &mut Connections) -> Power {
    for net in &c.nets {
        if net.pins.iter().any(|q| p.supply_pins.contains(q)) {
            p.supply_nets.insert(net.name.clone());
        }
        if net.pins.iter().any(|q| p.ground_pins.contains(q)) {
            p.ground_nets.insert(net.name.clone());
        }
    }
    for net in &mut c.nets {
        net.supply = p.supply_nets.contains(&net.name);
        net.ground = p.ground_nets.contains(&net.name);
        if net.supply {
            p.supply_pins.extend(net.pins.iter().copied());
        }
        if net.ground {
            p.ground_pins.extend(net.pins.iter().copied());
        }
    }
    p
}

/// The connection graph; the nets are marked supply or ground by [`power_pins`].
fn connections(problem: &LevelProblem, model: &Model) -> Connections {
    let mut nets: BTreeMap<String, BTreeSet<PinKey>> = BTreeMap::new();
    let pin_of = |r: &PointRef| match r {
        PointRef::Pin { object, pin, .. } | PointRef::SymbolPin { object, pin, .. } => Some((*object, *pin)),
        _ => None,
    };
    let mut drawn: Vec<Drawn> = Vec::new();
    let mut drawn_seen: Vec<BTreeSet<PointId>> = Vec::new();
    // Legacy requests on the same net combine their members. Resolved 0.4 trees stay
    // separate: matching net names do not imply shared drawing connectivity.
    let mut routed: Vec<(String, BTreeSet<PinKey>)> = Vec::new();
    let mut route_indexes: Vec<usize> = Vec::new();
    let mut legacy_route_by_net: BTreeMap<String, usize> = BTreeMap::new();
    for (i, route) in problem.routes.iter().enumerate() {
        let pins: Vec<PinKey> = route.pins.iter().filter_map(pin_of).collect();
        nets.entry(route.net.clone()).or_default().extend(pins.iter().copied());
        let points: Vec<PointId> =
            model.route_points.get(i).map_or(Vec::new(), |ps| ps.iter().flatten().copied().collect());
        let at = if problem.version != "0.4" && !route.tree {
            match legacy_route_by_net.get(&route.net).copied() {
                Some(at) => at,
                None => {
                    let at = routed.len();
                    legacy_route_by_net.insert(route.net.clone(), at);
                    routed.push((route.net.clone(), BTreeSet::new()));
                    route_indexes.push(i);
                    drawn.push(Drawn { net: route.net.clone(), points: Vec::new(), routed: true, auto: false });
                    drawn_seen.push(BTreeSet::new());
                    at
                }
            }
        } else {
            let at = routed.len();
            routed.push((route.net.clone(), BTreeSet::new()));
            route_indexes.push(i);
            drawn.push(Drawn { net: route.net.clone(), points: Vec::new(), routed: true, auto: false });
            drawn_seen.push(BTreeSet::new());
            at
        };
        routed[at].1.extend(pins);
        for p in points {
            if drawn_seen[at].insert(p) {
                drawn[at].points.push(p);
            }
        }
    }
    let mut route_of: BTreeMap<PinKey, usize> = BTreeMap::new();
    let mut routed_pins: Vec<Vec<PinKey>> = Vec::with_capacity(routed.len());
    let mut pin_routed: BTreeMap<PinKey, Vec<usize>> = BTreeMap::new();
    for (i, (_, pins)) in routed.into_iter().enumerate() {
        let sorted_pins: Vec<PinKey> = pins.into_iter().collect();
        for &a in &sorted_pins {
            route_of.insert(a, i);
            pin_routed.entry(a).or_default().push(i);
        }
        routed_pins.push(sorted_pins);
    }
    let mut written_sets: BTreeMap<PinKey, BTreeSet<PinKey>> = BTreeMap::new();
    let mut written: BTreeMap<(PinKey, PinKey), Vec<String>> = BTreeMap::new();
    for (i, wire) in problem.wires.iter().enumerate() {
        let pins: Vec<PinKey> = wire.anchors.iter().filter_map(pin_of).collect();
        if let [net] = wire.nets.as_slice() {
            nets.entry(net.clone()).or_default().extend(pins.iter().copied());
        }
        for w in wire.anchors.windows(2) {
            if let (Some(a), Some(b)) = (pin_of(&w[0]), pin_of(&w[1])) {
                if a.0 != b.0 {
                    written_sets.entry(a).or_default().insert(b);
                    written_sets.entry(b).or_default().insert(a);
                    written.entry((a, b)).or_default().push(wire.mode.clone());
                }
            }
        }
        let points: Vec<PointId> =
            model.wire_points.get(i).map_or(Vec::new(), |ps| ps.iter().flatten().copied().collect());
        let auto = wire.default_auto && wire.mode == "auto";
        drawn.push(Drawn { net: wire.nets.join(","), points, routed: false, auto });
    }
    // the symbols that usages attach to a net are on it (12.1)
    for usage in &problem.usages {
        let Some(k) = usage.object else { continue };
        for role in &usage.roles {
            for m in &role.members {
                if let Filler::Net(name) = m {
                    let has_pin = problem.objects.get(k).and_then(|o| o.symbol).and_then(|s| problem.symbols.get(s));
                    if has_pin.is_some_and(|s| !s.pins.is_empty()) {
                        nets.entry(name.clone()).or_default().insert((k, 0));
                    }
                }
            }
        }
    }
    let mut circuit_nets: Vec<Vec<PinKey>> = Vec::new();
    let mut pin_circuit_nets: BTreeMap<PinKey, Vec<usize>> = BTreeMap::new();
    if problem.version == "0.4" {
        for net in &problem.nets {
            let pins: Vec<PinKey> = net.pins.iter().filter_map(pin_of).collect();
            if pins.is_empty() {
                continue;
            }
            let idx = circuit_nets.len();
            for &p in &pins {
                pin_circuit_nets.entry(p).or_default().push(idx);
            }
            circuit_nets.push(pins);
        }
    }
    let written_targets = written_sets.into_iter().map(|(k, v)| (k, v.into_iter().collect())).collect();
    // Routing trees are first in `drawn`, in the order of `routed`.
    let mut out = Connections {
        circuit_nets,
        pin_circuit_nets,
        drawn,
        routed_pins,
        pin_routed,
        written_targets,
        route_of,
        written,
        ..Connections::default()
    };
    for (name, pins) in nets {
        let i = out.nets.len();
        for p in &pins {
            out.nets_of.entry(*p).or_default().push(i);
        }
        out.nets.push(Net { supply: false, ground: false, name, pins: pins.into_iter().collect() });
    }
    out
}

/// The ports and their kinds.
fn ports(problem: &LevelProblem, objects: &[ObjectInfo], symbols: &[SymbolInfo], c: &Connections) -> Vec<Port> {
    let mut out = Vec::new();
    for (k, info) in objects.iter().enumerate() {
        if info.role != Role::Port {
            continue;
        }
        let usage = problem.objects[k].usage.and_then(|u| problem.usages.get(u));
        let net = usage.and_then(|u| {
            u.roles.iter().flat_map(|r| &r.members).find_map(|m| match m {
                Filler::Net(n) => Some(n.clone()),
                _ => None,
            })
        });
        let mut control = false;
        let mut conducting = false;
        let mut drain = false;
        if let Some(n) =
            net.as_ref().filter(|_| problem.version != "0.4").and_then(|n| c.nets.iter().find(|x| x.name == *n))
        {
            for &(o, pin) in &n.pins {
                let oi = &objects[o];
                if oi.role != Role::Element || oi.device == Device::Other {
                    continue;
                }
                let terminals =
                    oi.symbol.and_then(|s| symbols.get(s)).and_then(|s| s.pins.get(pin)).map(|p| &p.terminals);
                let has = |t: &str| terminals.is_some_and(|ts| ts.iter().any(|x| x == t));
                control |= has("2");
                conducting |= has("1") || has("3");
                drain |= has("1");
            }
        }
        let kind = if drain {
            PortKind::Output
        } else if control && !conducting {
            PortKind::Input
        } else {
            PortKind::Unknown
        };
        out.push(Port { object: k, net, kind });
    }
    out
}

/// The mirror pairs of the semantic and layout usages.
fn pairs(problem: &LevelProblem, kept: &[usize], objects: &[ObjectInfo]) -> Vec<Pair> {
    if problem.version == "0.4" {
        return crate::bound::pairs(problem, kept, objects);
    }
    let mut out = BTreeSet::new();
    for usage in &problem.usages {
        let roles: (&str, &str, Option<&str>) = match usage.definition.as_str() {
            "$MIRROR_PAIR" => ("a", "b", Some("axis")),
            "$DIFFPAIR" | "$DIFFPAIR_TAIL" => ("in_p", "in_n", None),
            "$CURRENT_MIRROR" => ("ref", "out", None),
            _ => continue,
        };
        let one = |role: &str| -> Option<usize> {
            let fill = usage.roles.iter().find(|r| r.role == role)?;
            match fill.members.as_slice() {
                [Filler::Object(k)] => Some(*k),
                _ => None,
            }
        };
        let (Some(a), Some(b)) = (one(roles.0), one(roles.1)) else {
            continue;
        };
        if a == b || objects.get(a).is_none_or(|o| !o.oriented) || objects.get(b).is_none_or(|o| !o.oriented) {
            continue;
        }
        let axis = roles.2.and_then(one).filter(|&k| objects.get(k).is_some_and(|o| o.own));
        out.insert(Pair { a, b, axis });
    }
    // a pair given twice, once with its axis and once without, counts once, with its axis
    let all: Vec<Pair> = out.into_iter().collect();
    all.iter()
        .filter(|p| p.axis.is_some() || !all.iter().any(|q| q.a == p.a && q.b == p.b && q.axis.is_some()))
        .cloned()
        .collect()
}

/// The free orientation classes and the open literals of the facts kept.
fn open(problem: &LevelProblem, resolved: &Resolved) -> Open {
    let classes = &resolved.witness.classes;
    let mut by_root: BTreeMap<usize, Vec<(usize, Orient)>> = BTreeMap::new();
    for (k, o) in problem.objects.iter().enumerate() {
        if o.orient.is_none() {
            continue;
        }
        let (root, label) = classes.find(k);
        if classes.fixed(root).is_none() {
            by_root.entry(root).or_default().push((k, label));
        }
    }
    let mut out = Open {
        classes: by_root
            .into_iter()
            .map(|(root, members)| FreeClass { root, members, allowed: Orient::ALL.to_vec() })
            .collect(),
        ..Open::default()
    };
    for &f in &resolved.kept {
        for c in &resolved.model.units[f].choices {
            match c.key {
                crate::model::LitKey::Order(_) => out.orders.push(f),
                crate::model::LitKey::Side(_) => out.sides.push(f),
                _ => {}
            }
        }
    }
    out.orders.dedup();
    out.sides.dedup();
    out.rebuild_class_index(problem.objects.len());
    out
}

/// The tree of groups over the elements (algorithm synthesis 3.5). Every set of elements is one
/// block, made once: a group written again, or the same set as a part or the union of two groups
/// that overlap, is that block.
fn group_tree(problem: &LevelProblem, objects: &[ObjectInfo], elements: &[usize]) -> (GroupTree, Vec<String>) {
    let fallback = || {
        (
            GroupTree {
                nodes: vec![GroupNode {
                    kind: NodeKind::Root,
                    members: elements.to_vec(),
                    children: Vec::new(),
                    own: elements.to_vec(),
                    fixed_order: false,
                }],
            },
            vec!["group search stopped at the shared budget; using one layout block".into()],
        )
    };
    let mut notes = Vec::new();
    let elements_of = |g: usize| -> BTreeSet<usize> {
        problem.groups[g]
            .members
            .iter()
            .copied()
            .filter(|&k| objects.get(k).is_some_and(|o| o.role == Role::Element))
            .collect()
    };
    // blocks: (members, kind), no two with the same members
    let mut blocks: Vec<(BTreeSet<usize>, NodeKind)> = Vec::new();
    // the two groups of each union, which are no blocks themselves: a later group must nest with
    // them as with the blocks, so that both stay in one piece
    let mut absorbed: Vec<BTreeSet<usize>> = Vec::new();
    let laminar = |a: &BTreeSet<usize>, b: &BTreeSet<usize>| a.is_disjoint(b) || a.is_subset(b) || b.is_subset(a);
    for (g, group) in problem.groups.iter().enumerate() {
        if !crate::budget::permit_size(crate::budget::Step::Structure, crate::budget::product(elements.len(), g + 1)) {
            return fallback();
        }
        let set = elements_of(g);
        if set.len() < 2 || blocks.iter().any(|(b, _)| *b == set) || absorbed.contains(&set) {
            continue;
        }
        let crossing: Vec<usize> = (0..blocks.len()).filter(|&i| !laminar(&blocks[i].0, &set)).collect();
        let nests_absorbed = absorbed.iter().all(|a| laminar(a, &set));
        if crossing.is_empty() && nests_absorbed {
            blocks.push((set, NodeKind::Group(g)));
            continue;
        }
        // one group it overlaps: the union, with three parts, when that nests with the rest
        if let ([i], true) = (crossing.as_slice(), nests_absorbed) {
            if let NodeKind::Group(h) = blocks[*i].1 {
                let other = blocks[*i].0.clone();
                let parts = [
                    (other.difference(&set).copied().collect::<BTreeSet<usize>>(), 0u8),
                    (other.intersection(&set).copied().collect(), 1),
                    (set.difference(&other).copied().collect(), 2),
                ];
                let union: BTreeSet<usize> = other.union(&set).copied().collect();
                let rest: Vec<&BTreeSet<usize>> =
                    blocks.iter().enumerate().filter(|(j, _)| j != i).map(|(_, b)| &b.0).collect();
                let nests = std::iter::once(&union)
                    .chain(parts.iter().map(|(p, _)| p))
                    .all(|x| rest.iter().all(|b| laminar(x, b)));
                // a block with the members of the union is the union: a group, or a part of
                // another union, not itself a union, whose order it would have to keep too
                let same = blocks.iter().position(|(b, _)| *b == union);
                let reusable = same.is_none_or(|j| !matches!(blocks[j].1, NodeKind::Union(..)));
                if nests && reusable {
                    match same {
                        Some(j) => {
                            blocks[j].1 = NodeKind::Union(h, g);
                            blocks.remove(*i);
                        }
                        None => blocks[*i] = (union, NodeKind::Union(h, g)),
                    }
                    // a part with the members of a block is that block
                    for (p, which) in parts {
                        if !p.is_empty() && !blocks.iter().any(|(b, _)| *b == p) {
                            blocks.push((p, NodeKind::Part(h, g, which)));
                        }
                    }
                    absorbed.push(other);
                    absorbed.push(set);
                    continue;
                }
            }
        }
        notes.push(format!(
            "the group {} overlaps other groups in a way that does not nest: it is measured as a group but not searched as a block",
            group.label
        ));
    }
    let all: BTreeSet<usize> = elements.iter().copied().collect();
    // the root, then the blocks from the largest down, so that each finds its parent before it
    let mut order: Vec<usize> = (0..blocks.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(blocks[i].0.len()), i));
    let mut nodes = vec![GroupNode {
        kind: NodeKind::Root,
        members: all.iter().copied().collect(),
        children: Vec::new(),
        own: Vec::new(),
        fixed_order: false,
    }];
    let mut sets: Vec<BTreeSet<usize>> = vec![all];
    for i in order {
        let (set, kind) = &blocks[i];
        // the smallest node made so far that holds it: the last, since they come largest first
        let parent = (0..sets.len()).rev().find(|&n| set.is_subset(&sets[n]) && *set != sets[n]).unwrap_or(0);
        let n = nodes.len();
        nodes.push(GroupNode {
            kind: kind.clone(),
            members: set.iter().copied().collect(),
            children: Vec::new(),
            own: Vec::new(),
            fixed_order: matches!(kind, NodeKind::Union(..)),
        });
        sets.push(set.clone());
        nodes[parent].children.push(n);
    }
    // a union's parts in their order, by where their members are, as a part may be a block made
    // before; other children by their first element
    for n in 0..nodes.len() {
        let mut children = std::mem::take(&mut nodes[n].children);
        let groups = match nodes[n].kind {
            NodeKind::Union(h, g) => Some((elements_of(h), elements_of(g))),
            _ => None,
        };
        children.sort_by_key(|&c| {
            let first = nodes[c].members[0];
            match &groups {
                Some((h, g)) => (u8::from(g.contains(&first)) + u8::from(!h.contains(&first)), first),
                None => (0, first),
            }
        });
        let inner: BTreeSet<usize> = children.iter().flat_map(|&c| nodes[c].members.iter().copied()).collect();
        nodes[n].own = nodes[n].members.iter().copied().filter(|k| !inner.contains(k)).collect();
        nodes[n].children = children;
    }
    debug_assert!(
        nodes.iter().all(|n| {
            let mut m: Vec<usize> = n.children.iter().flat_map(|&c| nodes[c].members.iter().copied()).collect();
            m.extend(n.own.iter().copied());
            m.sort_unstable();
            m == n.members
        }),
        "the children of a node and its own elements are its members, each once: {nodes:?}"
    );
    (GroupTree { nodes }, notes)
}

/// The components of each scope of the objectives measured within groups: each group with the
/// stubs that hang from its members. The components in no group are no scope: they are not a
/// group, and no alignment or spacing is judged among them (algorithm synthesis 9.3, decided
/// 2026-10-17; quality review SE-3).
fn scopes(problem: &LevelProblem, objects: &[ObjectInfo], selected: &[usize]) -> Vec<Vec<usize>> {
    let component = |k: usize| {
        let o = &objects[k];
        matches!(o.role, Role::Element | Role::Supply | Role::Ground | Role::Port | Role::Pinned) && o.symbol.is_some()
    };
    let owner = |k: usize| objects[k].stub.as_ref().map_or(k, |s| s.host.0);
    let mut out = Vec::new();
    for &index in selected {
        let g = &problem.groups[index];
        let members: BTreeSet<usize> = g.members.iter().copied().collect();
        let scope: Vec<usize> = (0..objects.len()).filter(|&k| component(k) && members.contains(&owner(k))).collect();
        if !scope.is_empty() {
            out.push(scope);
        }
    }
    out
}

/// What a net is to the role of an element on it ([`even_sets`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum NetRole {
    Supply,
    Ground,
    /// A signal joining two pins of elements and ports.
    Link,
    /// A signal joining three or more: a node that branches.
    Node,
    /// On no net that the problem shows.
    Unknown,
}

/// The sets of elements whose spacing a candidate with even rows makes equal, in a row where three
/// or more of one set are (`Source::EvenRows`; quality review SE-3): those that share a group,
/// each node of the tree of groups but the whole level; those joined by a DISTRIBUTE on x kept or a
/// mirror pair; and those of one kind and one role in the same group, or in none: the same symbol,
/// and the same roles of the nets of their pins, in any order, such as the legs of a ladder,
/// each from a node of the spine to a net of its own, or loads hung from one net to the ground; an
/// element on no net that the problem shows has no role. A chain of a `$SIGNAL_FLOW` (`$FLOW` before 0.4) is none of these,
/// nor are the elements in no group as such. Each set sorted, none twice, those of fewer than three
/// elements left out.
fn even_sets(problem: &LevelProblem, s: &Structure) -> Vec<Vec<usize>> {
    let mut out: BTreeSet<Vec<usize>> = BTreeSet::new();
    for node in s.tree.nodes.iter().skip(1) {
        out.insert(node.members.clone());
    }
    // the DISTRIBUTEs on x kept and the mirror pairs, joined
    let mut joined = Joined::new(&s.elements);
    let is_element = |k: usize| s.objects.get(k).is_some_and(|o| o.role == Role::Element);
    for &f in &s.kept {
        let FactKind::Distribute { axis: Axis::X, members, .. } = &problem.facts[f].kind else {
            continue;
        };
        let mut ks = Vec::new();
        for m in members {
            elements_of(m, &mut ks);
        }
        ks.retain(|&k| is_element(k));
        for w in ks.windows(2) {
            joined.join(w[0], w[1]);
        }
    }
    for pair in &s.pairs {
        let ends: Vec<usize> =
            [Some(pair.a), Some(pair.b), pair.axis].into_iter().flatten().filter(|&k| is_element(k)).collect();
        for w in ends.windows(2) {
            joined.join(w[0], w[1]);
        }
    }
    let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &k in &s.elements {
        by_root.entry(joined.find(k)).or_default().push(k);
    }
    out.extend(by_root.into_values());
    // one kind and one role, in the same node of the tree of groups
    let net_roles: Vec<NetRole> = s
        .connections
        .nets
        .iter()
        .map(|net| {
            if net.supply {
                return NetRole::Supply;
            }
            if net.ground {
                return NetRole::Ground;
            }
            let ends = net
                .pins
                .iter()
                .filter(|(k, _)| {
                    s.objects.get(*k).is_some_and(|o| matches!(o.role, Role::Element | Role::Port | Role::Pinned))
                })
                .count();
            if ends >= 3 {
                NetRole::Node
            } else {
                NetRole::Link
            }
        })
        .collect();
    let mut node_of_obj = vec![0usize; s.objects.len()];
    for (ni, node) in s.tree.nodes.iter().enumerate() {
        for &k in &node.own {
            if let Some(slot) = node_of_obj.get_mut(k) {
                *slot = ni;
            }
        }
    }
    let mut by_role: BTreeMap<(usize, Option<usize>, Vec<NetRole>), Vec<usize>> = BTreeMap::new();
    for &k in &s.elements {
        let mut roles: Vec<NetRole> = (0..s.pins(k).len())
            .map(|pin| {
                if s.power.supply_pins.contains(&(k, pin)) {
                    NetRole::Supply
                } else if s.power.ground_pins.contains(&(k, pin)) {
                    NetRole::Ground
                } else {
                    s.connections
                        .nets_of
                        .get(&(k, pin))
                        .and_then(|nets| nets.first())
                        .map_or(NetRole::Unknown, |&i| net_roles[i])
                }
            })
            .collect();
        // an element on no net that the problem shows has no role to tell
        if roles.iter().all(|r| *r == NetRole::Unknown) {
            continue;
        }
        roles.sort_unstable();
        by_role.entry((node_of_obj[k], s.objects[k].symbol, roles)).or_default().push(k);
    }
    out.extend(by_role.into_values());
    out.into_iter()
        .map(|mut set| {
            set.sort_unstable();
            set
        })
        .filter(|set| set.len() >= 3)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The sources the objectives in force call for, in the order of their layers, then those always
/// in force.
fn sources(active: &Active) -> Vec<Source> {
    let mut out = Vec::new();
    for o in active.in_order() {
        if !o.entry().structural {
            continue;
        }
        let add: &[Source] = match o {
            Objective::CurrentDirection => &[Source::DepthRows, Source::SourcesDown],
            Objective::GroundDirection => &[Source::GroundsDown],
            Objective::SignalFlow => &[Source::InputsLeft],
            Objective::ComponentAlignment => &[Source::Barycentre, Source::Columns],
            Objective::Crossings | Objective::WireLength => &[Source::Barycentre],
            Objective::Distribution => &[Source::EvenRows],
            Objective::Symmetry => &[Source::MirrorPairs],
            _ => &[],
        };
        for s in add {
            if !out.contains(s) {
                out.push(*s);
            }
        }
    }
    out.extend([Source::FacingPins, Source::Facts, Source::NetlistOrder]);
    out
}

/// The current depth of each element (see the module); none for the others and those not
/// reached at all.
/// Depth from declared current flow; mutually reachable elements share a depth.
fn current_depths(s: &Structure) -> Vec<Option<u32>> {
    current_depths_checked(s).unwrap_or_else(|| vec![None; s.objects.len()])
}

fn current_depths_checked(s: &Structure) -> Option<Vec<Option<u32>>> {
    let c = &s.connections;
    let is_element = |k: usize| s.objects[k].role == Role::Element;
    // who stands above whom, by the nets
    let mut below: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for net in &c.nets {
        if !crate::budget::permit_size(
            crate::budget::Step::Structure,
            crate::budget::product(net.pins.len(), net.pins.len()),
        ) {
            return None;
        }
        let marked = |out: bool| {
            let pins = net.pins.iter().filter(move |p| is_element(p.0) && s.currents.get(p) == Some(&out));
            pins.map(|p| p.0)
        };
        for a in marked(true) {
            for b in marked(false).filter(|b| *b != a) {
                below.entry(a).or_default().insert(b);
                below.entry(b).or_default();
            }
        }
    }
    // the loops: the elements that reach each other share a depth, and a loop is one more than the
    // deepest of those above it, the longest way down from an element with nothing above it
    let nodes: Vec<usize> = below.keys().copied().collect();
    let at: BTreeMap<usize, usize> = nodes.iter().enumerate().map(|(i, &k)| (k, i)).collect();
    let next: Vec<Vec<usize>> = nodes.iter().map(|k| below[k].iter().map(|b| at[b]).collect()).collect();
    let (loop_of, loops) = loops(&next)?;
    // a loop's elements, each loop after every loop below it, as `loops` numbers them
    let mut members: Vec<Vec<usize>> = vec![Vec::new(); loops];
    for (v, &l) in loop_of.iter().enumerate() {
        members[l].push(v);
    }
    let mut loop_depth = vec![0u32; loops];
    for l in (0..loops).rev() {
        for &v in &members[l] {
            if !crate::budget::permit(crate::budget::Step::Structure, next[v].len()) {
                return None;
            }
            for &w in &next[v] {
                if loop_of[w] != l {
                    loop_depth[loop_of[w]] = loop_depth[loop_of[w]].max(loop_depth[l] + 1);
                }
            }
        }
    }
    let mut depth: Vec<Option<u32>> = vec![None; s.objects.len()];
    for (v, &k) in nodes.iter().enumerate() {
        depth[k] = Some(loop_depth[loop_of[v]]);
    }
    // the others: the depth of what they are connected to, through the smallest net that has one,
    // and below a pin that the current leaves by, round by round. An element that a round gives no
    // depth has no element with one on its nets, so the next round looks only at the elements on
    // a net of one given a depth in this round: the others would find nothing again. Each is
    // charged for the pins it looks at.
    let elements: BTreeSet<usize> = s.elements.iter().copied().collect();
    let nets_of = |k: usize| (0..s.pins(k).len()).flat_map(move |j| c.nets_of.get(&(k, j)).map_or(&[][..], |v| v));
    let mut look: BTreeSet<usize> = elements.iter().copied().filter(|&k| depth[k].is_none()).collect();
    loop {
        let mut found = Vec::new();
        for &k in &look {
            let seen: usize = nets_of(k).map(|&i| c.nets[i].pins.len()).sum();
            if !crate::budget::permit(crate::budget::Step::Structure, seen) {
                return None;
            }
            let mut best: Option<(usize, u32, usize)> = None;
            for &i in nets_of(k) {
                for &q in &c.nets[i].pins {
                    if let Some(dq) = depth[q.0].filter(|_| is_element(q.0) && q.0 != k) {
                        let dq = dq + u32::from(s.currents.get(&q) == Some(&true));
                        let key = (c.nets[i].pins.len(), dq, q.0);
                        if best.is_none_or(|b| key < b) {
                            best = Some(key);
                        }
                    }
                }
            }
            if let Some((_, dq, _)) = best {
                found.push((k, dq));
            }
        }
        if found.is_empty() {
            break;
        }
        for &(k, dq) in &found {
            depth[k] = Some(dq);
        }
        look.clear();
        for &(k, _) in &found {
            for &i in nets_of(k) {
                look.extend(c.nets[i].pins.iter().map(|q| q.0).filter(|e| elements.contains(e) && depth[*e].is_none()));
            }
        }
    }
    Some(depth)
}

/// The loops of a graph given by the successors of each node, its strongly connected components
/// (Tarjan's algorithm, without recursion): the loop of each node, and how many there are. A loop
/// is numbered after every loop it reaches, so that an edge between two loops goes to a lower
/// number. None when the budget runs out.
fn loops(next: &[Vec<usize>]) -> Option<(Vec<usize>, usize)> {
    const NONE: usize = usize::MAX;
    let n = next.len();
    let (mut index, mut low, mut on) = (vec![NONE; n], vec![0; n], vec![false; n]);
    let (mut loop_of, mut loops, mut count) = (vec![NONE; n], 0, 0);
    let mut stack: Vec<usize> = Vec::new();
    for root in 0..n {
        if index[root] != NONE {
            continue;
        }
        // the nodes being visited, each with the next of its successors to look at
        let mut visit: Vec<(usize, usize)> = vec![(root, 0)];
        (index[root], low[root], on[root]) = (count, count, true);
        count += 1;
        stack.push(root);
        while let Some(&(v, i)) = visit.last() {
            if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return None;
            }
            if let Some(&w) = next[v].get(i) {
                visit.last_mut()?.1 += 1;
                if index[w] == NONE {
                    (index[w], low[w], on[w]) = (count, count, true);
                    count += 1;
                    stack.push(w);
                    visit.push((w, 0));
                } else if on[w] {
                    low[v] = low[v].min(index[w]);
                }
                continue;
            }
            visit.pop();
            if let Some(&(u, _)) = visit.last() {
                low[u] = low[u].min(low[v]);
            }
            if low[v] == index[v] {
                while let Some(w) = stack.pop() {
                    on[w] = false;
                    loop_of[w] = loops;
                    if w == v {
                        break;
                    }
                }
                loops += 1;
            }
        }
    }
    Some((loop_of, loops))
}

fn depths(s: &Structure) -> Vec<Option<u32>> {
    let n = s.objects.len();
    let mut depth: Vec<Option<u32>> = vec![None; n];
    let c = &s.connections;
    let is_element = |k: usize| s.objects[k].role == Role::Element;
    let conducts = |(k, pin): PinKey| s.pins(k).get(pin).is_some_and(|p| s.objects[k].device.conducts(&p.terminals));
    let power_net = |i: usize| c.nets[i].supply || c.nets[i].ground;
    let on_supply = |p: PinKey| s.power.supply_pins.contains(&p);
    let pins_of = |k: usize| (0..s.pins(k).len()).map(move |j| (k, j));
    // through the pins the current runs through, from the elements on a supply
    let mut level: Vec<usize> =
        s.elements.iter().copied().filter(|&k| pins_of(k).any(|p| conducts(p) && on_supply(p))).collect();
    for &k in &level {
        depth[k] = Some(0);
    }
    let mut d = 0;
    while !level.is_empty() {
        let mut next = BTreeSet::new();
        for &k in &level {
            for p in pins_of(k).filter(|p| conducts(*p)) {
                for &i in c.nets_of.get(&p).map_or(&[][..], |v| v) {
                    if power_net(i) {
                        continue;
                    }
                    for &q in &c.nets[i].pins {
                        if q.0 != k && is_element(q.0) && depth[q.0].is_none() && conducts(q) {
                            next.insert(q.0);
                        }
                    }
                }
            }
        }
        d += 1;
        for &k in &next {
            depth[k] = Some(d);
        }
        level = next.into_iter().collect();
    }
    // the others through any pin: the depth of what they are connected to
    loop {
        let mut found = Vec::new();
        for &k in &s.elements {
            if depth[k].is_some() {
                continue;
            }
            let mut best: Option<(u32, usize)> = None;
            for p in pins_of(k) {
                for &i in c.nets_of.get(&p).map_or(&[][..], |v| v) {
                    if power_net(i) {
                        continue;
                    }
                    for &q in &c.nets[i].pins {
                        if let Some(dq) = depth[q.0].filter(|_| is_element(q.0) && q.0 != k) {
                            if best.is_none_or(|b| (dq, q.0) < b) {
                                best = Some((dq, q.0));
                            }
                        }
                    }
                }
            }
            if let Some((dq, _)) = best {
                found.push((k, dq));
            }
        }
        if found.is_empty() {
            break;
        }
        for (k, dq) in found {
            depth[k] = Some(dq);
        }
    }
    depth
}

/// Classes of elements that share a row, a union-find: each class by its smallest element.
struct Joined {
    parent: BTreeMap<usize, usize>,
}

impl Joined {
    fn new(elements: &[usize]) -> Joined {
        Joined { parent: elements.iter().map(|&k| (k, k)).collect() }
    }

    fn find(&self, mut k: usize) -> usize {
        while self.parent[&k] != k {
            k = self.parent[&k];
        }
        k
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = if a < b { (a, b) } else { (b, a) };
            self.parent.insert(hi, lo);
        }
    }
}

/// Fixed vertical directions augment the initial current-depth rows. Axis-only choices
/// remain open to search; all point-reference forms refer to their owning elements here.
fn above_by_facts(problem: &LevelProblem, s: &Structure) -> Vec<(usize, usize)> {
    fn elements(s: &Structure, refs: &[PointRef]) -> Vec<usize> {
        let mut pending: Vec<_> = refs.iter().collect();
        let mut out = Vec::new();
        while let Some(r) = pending.pop() {
            if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                return Vec::new();
            }
            match r {
                PointRef::Origin(k)
                | PointRef::Pin { object: k, .. }
                | PointRef::SymbolPin { object: k, .. }
                | PointRef::PinPosition { object: k, .. } => {
                    if s.objects.get(*k).is_some_and(|o| o.role == Role::Element) {
                        out.push(*k);
                    }
                }
                PointRef::Centre(members) => pending.extend(members),
            }
        }
        out
    }
    let mut out = Vec::new();
    let mut pair = |a: &[PointRef], b: &[PointRef], sense: Sense| {
        if sense == Sense::Either {
            return;
        }
        let (first, second) = (elements(s, a), elements(s, b));
        for a in first {
            for &b in &second {
                if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                    return;
                }
                out.push(if sense == Sense::Decreasing { (a, b) } else { (b, a) });
            }
        }
    };
    for &f in &s.kept {
        if !crate::budget::permit(crate::budget::Step::Structure, 1) {
            break;
        }
        match &problem.facts[f].kind {
            FactKind::Order { axis: Axis::Y, sense, members }
            | FactKind::Distribute { axis: Axis::Y, sense, members } => {
                for w in members.windows(2) {
                    pair(&w[..1], &w[1..], *sense);
                }
            }
            FactKind::Distance { axis: Axis::Y, sense, min: Some(min), from, to, .. } if *min >= 0. => {
                pair(from, to, *sense);
            }
            _ => {}
        }
    }
    out
}

/// The rows the elements start in (see the module).
fn rows(problem: &LevelProblem, s: &Structure, work: &mut Work) -> Vec<Vec<usize>> {
    if s.elements.is_empty() {
        return Vec::new();
    }
    if crate::budget::stopped() {
        return vec![s.elements.clone()];
    }
    let kind = |f: usize| &problem.facts[f].kind;
    // an ALIGN on y kept joins its elements in one row
    let mut joined = Joined::new(&s.elements);
    for &f in &s.kept {
        if matches!(kind(f), FactKind::Align { axis: Axis::Y, .. }) {
            for w in touched_elements(s, f, 1).windows(2) {
                joined.join(w[0], w[1]);
            }
        }
    }
    if s.depth.is_none() {
        // without the current depth, an ORDER or a DISTRIBUTE on x is a row too, as far as the
        // facts kept let its elements share a height: each pair of neighbours at one height is a
        // relation of the solver's own taken in after the facts (8.5), and the pairs that fit join
        let origin = |k: usize| s.model.origin_point.get(k).copied().flatten();
        let mut pairs: Vec<(usize, usize, PointId, PointId)> = Vec::new();
        for &f in &s.kept {
            if matches!(kind(f), FactKind::Order { axis: Axis::X, .. } | FactKind::Distribute { axis: Axis::X, .. }) {
                let elements = touched_elements(s, f, 0);
                pairs.extend(elements.windows(2).filter_map(|w| Some((w[0], w[1], origin(w[0])?, origin(w[1])?))));
            }
        }
        if !pairs.is_empty() {
            let rels: Vec<Tagged> = pairs
                .iter()
                .map(|&(_, _, a, b)| Tagged {
                    kind: RelKind::Row,
                    rel: Relation::Linear {
                        axis: 1,
                        terms: vec![(b, Q::one()), (a, -Q::one())],
                        lo: Some(Q::zero()),
                        hi: Some(Q::zero()),
                    },
                })
                .collect();
            let fits = with_relations(s, &rels, work, |_, _, t| t.kept.clone());
            for (&(a, b, _, _), fit) in pairs.iter().zip(fits) {
                if fit {
                    joined.join(a, b);
                }
            }
        }
    }
    // the height of each class's row, by its smallest element: larger keys higher
    let mut key: BTreeMap<usize, Q> = BTreeMap::new();
    match &s.depth {
        Some(depth) => {
            let last = s.elements.iter().filter_map(|&k| depth[k]).max().map_or(0, |d| d + 1);
            let mut level = BTreeMap::new();
            for &k in &s.elements {
                if joined.find(k) == k {
                    level.insert(k, depth[k].unwrap_or(last));
                }
            }
            if s.language04 {
                let above: BTreeSet<_> = above_by_facts(problem, s)
                    .into_iter()
                    .map(|(a, b)| (joined.find(a), joined.find(b)))
                    .filter(|(a, b)| a != b)
                    .collect();
                for _ in 0..level.len() {
                    for &(a, b) in &above {
                        if !crate::budget::permit(crate::budget::Step::Structure, 1) {
                            return vec![s.elements.clone()];
                        }
                        if level[&b] < level[&a].saturating_add(1) {
                            level.insert(b, level[&a].saturating_add(1));
                        }
                    }
                }
            }
            for (k, l) in level {
                key.insert(k, -int(i64::from(l)));
            }
        }
        None => {
            // the heights of the elements that a fact kept on y relates to another element, or
            // places, the first of a class giving the class its height; other facts that reach
            // one element only, such as those of its stubs, say nothing of rows
            let mut related = BTreeSet::new();
            for &f in &s.kept {
                let joins = touched_elements(s, f, 1);
                let placed = matches!(
                    kind(f),
                    FactKind::Place { axis: Axis::Y, .. } | FactKind::PointCoordinate { axis: Axis::Y, .. }
                );
                if joins.len() >= 2 || placed {
                    related.extend(joins);
                }
            }
            for &k in &related {
                key.entry(joined.find(k)).or_insert_with(|| s.witness.origin[k][1].clone());
            }
            spread(s, &joined, &mut key);
        }
    }
    // an ALIGN on x kept is a column: the classes it reaches go in rows of their own, one under
    // the other, the highest at the witness on top
    let mut apart_adj: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &f in &s.kept {
        if matches!(kind(f), FactKind::Align { axis: Axis::X, .. }) {
            let roots: Vec<usize> = touched_elements(s, f, 0)
                .into_iter()
                .map(|k| joined.find(k))
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            for (i, &a) in roots.iter().enumerate() {
                for &b in &roots[i + 1..] {
                    apart_adj.entry(a).or_default().push(b);
                    apart_adj.entry(b).or_default().push(a);
                }
            }
        }
    }
    let mut members_of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &k in &s.elements {
        members_of.entry(joined.find(k)).or_default().push(k);
    }
    let mut by_level: BTreeMap<Q, Vec<usize>> = BTreeMap::new();
    for (r, q) in key {
        by_level.entry(q).or_default().push(r);
    }
    let mut rows = Vec::new();
    for (_, mut classes) in by_level.into_iter().rev() {
        classes.sort_by(|a, b| s.witness.origin[*b][1].cmp(&s.witness.origin[*a][1]).then(a.cmp(b)));
        // each class in the first row of its level that holds no class of a column with it
        let mut sub: BTreeMap<usize, usize> = BTreeMap::new();
        let mut grouped: Vec<Vec<usize>> = Vec::new();
        for &r in &classes {
            let mut taken: BTreeSet<usize> = BTreeSet::new();
            if let Some(adj) = apart_adj.get(&r) {
                for &q in adj {
                    if let Some(&c) = sub.get(&q) {
                        taken.insert(c);
                    }
                }
            }
            let c = (0..classes.len()).find(|c| !taken.contains(c)).unwrap_or(0);
            sub.insert(r, c);
            if grouped.len() <= c {
                grouped.resize_with(c + 1, Vec::new);
            }
            if let Some(ms) = members_of.get(&r) {
                grouped[c].extend(ms.iter().copied());
            }
        }
        for mut row in grouped {
            if !row.is_empty() {
                row.sort_unstable();
                rows.push(row);
            }
        }
    }
    rows
}

/// The row keys of the classes without one: the key of the first element their elements are
/// connected to whose class has one, round after round; then, for those connected to none, the key
/// that most elements have, the highest of equals; 0 when no element has one.
fn spread(s: &Structure, joined: &Joined, key: &mut BTreeMap<usize, Q>) {
    let mut roots: Vec<usize> = Vec::new();
    let mut members_of: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &k in &s.elements {
        let r = joined.find(k);
        if r == k {
            roots.push(r);
        }
        members_of.entry(r).or_default().push(k);
    }
    let c = &s.connections;
    let mut net_elements: Vec<Vec<usize>> = vec![Vec::new(); c.nets.len()];
    let mut elem_nets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (ni, net) in c.nets.iter().enumerate() {
        if net.supply || net.ground {
            continue;
        }
        let mut seen = BTreeSet::new();
        for &(j, _) in &net.pins {
            if s.objects.get(j).is_some_and(|o| o.role == Role::Element) && seen.insert(j) {
                net_elements[ni].push(j);
                elem_nets.entry(j).or_default().push(ni);
            }
        }
    }
    let mut net_min_keyed: Vec<Option<usize>> = vec![None; c.nets.len()];
    let mut frontier: BTreeSet<usize> = BTreeSet::new();
    for (ni, elems) in net_elements.iter().enumerate() {
        let mut min_j: Option<usize> = None;
        for &j in elems {
            if key.contains_key(&joined.find(j)) {
                min_j = Some(min_j.map_or(j, |old| old.min(j)));
            }
        }
        if min_j.is_some() {
            net_min_keyed[ni] = min_j;
            for &j in elems {
                let r = joined.find(j);
                if !key.contains_key(&r) {
                    frontier.insert(r);
                }
            }
        }
    }
    while !frontier.is_empty() {
        let mut found: Vec<(usize, Q)> = Vec::new();
        for &r in &frontier {
            if key.contains_key(&r) {
                continue;
            }
            let Some(ms) = members_of.get(&r) else { continue };
            let pick = ms.iter().find_map(|&k| {
                let nets = elem_nets.get(&k)?;
                let j = nets.iter().filter_map(|&ni| net_min_keyed[ni]).min()?;
                key.get(&joined.find(j)).cloned()
            });
            if let Some(q) = pick {
                found.push((r, q));
            }
        }
        if found.is_empty() {
            break;
        }
        let mut next_frontier = BTreeSet::new();
        for (r, q) in &found {
            key.insert(*r, q.clone());
        }
        for (r, _) in found {
            if let Some(ms) = members_of.get(&r) {
                for &j in ms {
                    if let Some(nets) = elem_nets.get(&j) {
                        for &ni in nets {
                            let was_none = net_min_keyed[ni].is_none();
                            net_min_keyed[ni] = Some(net_min_keyed[ni].map_or(j, |old| old.min(j)));
                            if was_none {
                                for &u in &net_elements[ni] {
                                    let ur = joined.find(u);
                                    if !key.contains_key(&ur) {
                                        next_frontier.insert(ur);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        frontier = next_frontier;
    }
    let mut counts: BTreeMap<Q, usize> = BTreeMap::new();
    for &k in &s.elements {
        if let Some(q) = key.get(&joined.find(k)) {
            *counts.entry(q.clone()).or_default() += 1;
        }
    }
    let common = counts.iter().max_by(|a, b| a.1.cmp(b.1).then_with(|| a.0.cmp(b.0))).map(|(q, _)| q.clone());
    let common = common.unwrap_or_default();
    for r in roots {
        key.entry(r).or_insert_with(|| common.clone());
    }
}

/// The elements whose points a fact kept reaches on an axis, sorted.
fn touched_elements(s: &Structure, f: usize, axis: usize) -> Vec<usize> {
    let mut out = BTreeSet::new();
    for p in &s.model.units[f].touched[axis] {
        let k = match p {
            PointId::Origin(k) => Some(*k),
            PointId::Pin(k, _) | PointId::PinPosition(k, _) => Some(*k),
            _ => None,
        };
        if let Some(k) = k.filter(|&k| s.objects.get(k).is_some_and(|o| o.role == Role::Element)) {
            out.insert(k);
        }
    }
    out.into_iter().collect()
}

/// The left-to-right precedences of the facts kept on x ([`Structure::precedence`],
/// [`Reversible`]), as the witness orders their elements: each member at the witness's x of the
/// point the fact takes it by, the elements of a set (a centre, 6.5) all at the centre's, and an
/// element before another when it is further left. An ORDER puts every member before the next; a
/// DISTANCE puts one side before the other only when its gap is not below 0, and leaves the
/// members of one side unordered; an ALIGN fixes no side (14.2). A DISTRIBUTE fixes no side
/// either, but its members come in its order one way or the other, each a step further than the
/// one before (14.4), so it orders them as an ORDER given only an axis does: the way the witness
/// has them, or, where the witness puts them all at one x, the way of the netlist
/// ([`netlist_way`]), however it is written, and the search may reverse it. With fewer than three
/// members it holds wherever they are (14.4), and orders nothing. Its members that are no
/// elements, such as the axis of a `$MIRROR_PAIR` or the middle point of a `$TAIL_CENTER`, keep
/// their places in the order and order nothing themselves (review of phase 2 of the quality
/// review: a swap of neighbours broke the order of a DISTRIBUTE, the resolution then dropped the
/// gaps between them, and a text lay over the next symbol).
///
/// Two facts whose side is open that order the same two elements turn together, as one, since one
/// turned without the other leaves the search no order of them, the earlier turned the way of the
/// later where they run against each other (two DISTRIBUTEs at one x, each the way of the
/// netlist); and one that orders two elements that a fact with a side orders is not open at all,
/// its precedences fixed the way that fact has them.
fn precedence(problem: &LevelProblem, s: &Structure) -> (BTreeSet<(usize, usize)>, Vec<Reversible>) {
    let element = |k: usize| s.objects.get(k).is_some_and(|o| o.role == Role::Element);
    let elements = |m: &PointRef| -> Vec<usize> {
        let mut ks = Vec::new();
        elements_of(m, &mut ks);
        ks.retain(|&k| element(k));
        ks
    };
    let at = |ms: &[PointRef]| -> Vec<(usize, Q)> {
        let mut out = Vec::new();
        for m in ms {
            let Some(v) = point_value(problem, &s.witness, m, 0, 0) else {
                continue;
            };
            out.extend(elements(m).into_iter().map(|k| (k, v.clone())));
        }
        out
    };
    let before = |a: &[(usize, Q)], b: &[(usize, Q)]| -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        for (x, vx) in a {
            out.extend(b.iter().filter(|(y, vy)| x != y && vx < vy).map(|(y, _)| (*x, *y)));
        }
        out
    };
    let mut fixed = BTreeSet::new();
    let mut open: Vec<Reversible> = Vec::new();
    for &f in &s.kept {
        let (sense, mut pairs) = match &problem.facts[f].kind {
            FactKind::Order { axis: Axis::X, sense, members } => {
                let at = at(members);
                (*sense, before(&at, &at))
            }
            FactKind::Distance { axis: Axis::X, sense, min, from, to, .. } => {
                if !min.and_then(from_f64).is_some_and(|m| !m.is_negative()) {
                    continue;
                }
                let (a, b) = (at(from), at(to));
                let mut pairs = before(&a, &b);
                pairs.extend(before(&b, &a));
                (*sense, pairs)
            }
            FactKind::Distribute { axis: Axis::X, members, .. } => {
                // with fewer than three members it holds wherever they are (14.4)
                if members.len() < 3 {
                    continue;
                }
                // the members with a place at the witness, in order: they run the way its first
                // and last are; all at one x, the way of the netlist, read from either end
                let chain: Vec<(Q, Vec<usize>)> = members
                    .iter()
                    .filter_map(|m| Some((point_value(problem, &s.witness, m, 0, 0)?, elements(m))))
                    .collect();
                let forward = match (chain.first(), chain.last()) {
                    (Some((first, _)), Some((last, _))) if first != last => first < last,
                    _ => netlist_way(chain.iter().map(|(_, ks)| ks.as_slice())),
                };
                let mut pairs = Vec::new();
                for (i, (_, a)) in chain.iter().enumerate() {
                    for (_, b) in &chain[i + 1..] {
                        for &x in a {
                            pairs.extend(b.iter().filter(|&&y| x != y).map(|&y| if forward { (x, y) } else { (y, x) }));
                        }
                    }
                }
                // an element in two members, such as `{#R1 #R2 #R1}`, at one x with all between:
                // no order of them
                let both: BTreeSet<(usize, usize)> = pairs.iter().copied().collect();
                pairs.retain(|&(a, b)| !both.contains(&(b, a)));
                (Sense::Either, pairs)
            }
            _ => continue,
        };
        pairs.sort_unstable();
        pairs.dedup();
        match sense {
            Sense::Either
                if s.open.orders.contains(&f)
                    || s.open.sides.contains(&f)
                    || matches!(problem.facts[f].kind, FactKind::Distribute { .. }) =>
            {
                if !pairs.is_empty() {
                    open.push(Reversible { facts: vec![f], pairs });
                }
            }
            Sense::Either => {}
            Sense::Increasing | Sense::Decreasing => fixed.extend(pairs),
        }
    }
    // the facts whose side is open that order the same two elements, one after the other, as one
    let unordered =
        |r: &Reversible| -> BTreeSet<(usize, usize)> { r.pairs.iter().map(|&(a, b)| (a.min(b), a.max(b))).collect() };
    let turned = |pairs: &[(usize, usize)]| -> Vec<(usize, usize)> { pairs.iter().map(|&(a, b)| (b, a)).collect() };
    let mut merged: Vec<Reversible> = Vec::new();
    for mut r in open {
        loop {
            let shared = unordered(&r);
            let Some(i) = merged.iter().position(|m| !unordered(m).is_disjoint(&shared)) else {
                break;
            };
            let mut m = merged.remove(i);
            // the way of `r`, where they run against each other
            if m.pairs.iter().any(|&(a, b)| r.pairs.contains(&(b, a))) {
                m.pairs = turned(&m.pairs);
            }
            r.facts.extend(m.facts);
            r.pairs.extend(m.pairs);
        }
        r.facts.sort_unstable();
        r.pairs.sort_unstable();
        r.pairs.dedup();
        merged.push(r);
    }
    merged.sort_by(|a, b| a.facts.cmp(&b.facts));
    // and those that a fact with a side turns already, fixed, the way it turns them
    let mut reversible = Vec::new();
    for r in merged {
        if r.pairs.iter().any(|p| fixed.contains(p)) {
            fixed.extend(r.pairs);
        } else if r.pairs.iter().any(|&(a, b)| fixed.contains(&(b, a))) {
            fixed.extend(turned(&r.pairs));
        } else {
            reversible.push(r);
        }
    }
    (fixed, reversible)
}

/// Whether a DISTRIBUTE whose members the witness puts all at one x runs as written, by the
/// elements of its members in order (`members`): a DISTRIBUTE has no direction (14.4), so the
/// members written the other way round must run the same way, which is the way of the netlist.
/// The members with elements, each by its elements in the order of the netlist, are read from
/// both ends, and the end that comes first in the netlist, compared as words are, goes left; the
/// members without elements, such as the axis of a `$MIRROR_PAIR`, order nothing and do not
/// count. Read the same from both ends, the way does not matter (review of the fix of phase 2:
/// the members ran as written, which drove the first plan, the barycentre rounds and the swaps).
fn netlist_way<'a>(members: impl DoubleEndedIterator<Item = &'a [usize]> + Clone) -> bool {
    let keyed = |ks: &[usize]| -> Option<Vec<usize>> {
        let mut ks = ks.to_vec();
        ks.sort_unstable();
        (!ks.is_empty()).then_some(ks)
    };
    members.clone().filter_map(keyed).le(members.rev().filter_map(keyed))
}

/// The objects a point refers to: its object, or the members of a set followed down.
fn elements_of(r: &PointRef, out: &mut Vec<usize>) {
    match r {
        PointRef::Origin(k) => out.push(*k),
        PointRef::Pin { object, .. } | PointRef::SymbolPin { object, .. } | PointRef::PinPosition { object, .. } => {
            out.push(*object)
        }
        PointRef::Centre(members) => {
            for m in members {
                elements_of(m, out);
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_margin_of_a_text_is_the_one_of_the_renderer() {
        // the one measure of a text's clearance, which the check of texts over texts reads too
        assert_eq!(TEXT_MARGIN.0 as f64 / TEXT_MARGIN.1 as f64, rnl_render::TEXT_MARGIN);
    }

    #[test]
    fn fixed_vertical_facts_refine_modern_current_depth_rows() {
        use crate::resolve::tests::{fact, instance, problem_of};
        let mut p = problem_of(
            vec![instance(); 3],
            vec![
                fact(FactKind::Order {
                    axis: Axis::Y,
                    sense: Sense::Decreasing,
                    members: vec![
                        PointRef::Origin(0),
                        PointRef::Centre(vec![PointRef::SymbolPin {
                            object: 1,
                            pin: 0,
                            reference: Reference::Anonymous,
                        }]),
                    ],
                }),
                fact(FactKind::Distance {
                    axis: Axis::Y,
                    sense: Sense::Decreasing,
                    min: Some(2.),
                    max: None,
                    from: vec![PointRef::Pin { object: 1, pin: 0, terminal: "1".into() }],
                    to: vec![PointRef::PinPosition { object: 2, pin: 0, reference: Reference::Anonymous }],
                }),
            ],
        );
        p.version = "0.4".into();
        let mut s = structure_of(&p);
        assert_eq!(s.kept.len(), 2);
        s.depth = Some(vec![Some(0); 3]);
        assert_eq!(rows(&p, &s, &mut Work::default()), vec![vec![0], vec![1], vec![2]]);
        s.language04 = false;
        assert_eq!(rows(&p, &s, &mut Work::default()), vec![vec![0, 1, 2]]);
    }
    use crate::resolve::tests::{fact, instance, point, problem_of};
    use rnl_runtime::problem::ProblemGroup;

    fn structure_of(p: &LevelProblem) -> Structure {
        let options = SolverOptions::without_time_limit();
        let r = crate::resolve(p, &options);
        analyse(p, &r, &options, crate::options::CAPS, &mut Work::default())
    }

    #[test]
    fn current_is_declared_and_does_not_require_supply_symbols() {
        use rnl_runtime::problem::TerminalCurrent;
        let mut p = problem_of(vec![instance(), instance()], vec![]);
        p.version = "0.4".into();
        let unmarked = structure_of(&p);
        assert!(!unmarked.has(Source::SourcesDown));
        assert!(!unmarked.conducts((0, 1)));
        assert!(unmarked.objects.iter().all(|o| o.device == Device::Other));
        let pin = |object, pin| PointRef::Pin { object, pin, terminal: String::new() };
        p.currents = vec![
            TerminalCurrent { pin: pin(0, 2), direction: "out".into() },
            TerminalCurrent { pin: pin(1, 1), direction: "in".into() },
        ];
        let s = structure_of(&p);
        assert!(s.has(Source::SourcesDown));
        assert!(s.depth.is_none(), "CURRENT without a connected pair must leave rows to facts");
        assert!(s.conducts((0, 2)));
        assert!(!s.conducts((0, 0)));
        assert_eq!(s.against_current(0, Orient::R0), 0);
        assert_eq!(s.against_current(0, Orient::MX), 1);
        assert_eq!(s.against_current(1, Orient::R90), 1);
        p.symbols[0].name = "$CUSTOM".into();
        let renamed = structure_of(&p);
        assert_eq!(s.rows, renamed.rows);
        assert_eq!(s.currents, renamed.currents);
        assert_eq!(s.active, renamed.active);
    }

    #[test]
    fn current_depths_collapse_cycles_and_count_the_longest_path() {
        let mut p = problem_of((0..4).map(|_| instance()).collect(), vec![]);
        p.version = "0.4".into();
        let mut s = structure_of(&p);
        // A two-object cycle followed by two objects downstream.
        s.currents = (0..4).flat_map(|k| [((k, 1), false), ((k, 2), true)]).collect();
        s.connections.nets = [(0, 1), (1, 0), (1, 2), (2, 3)]
            .into_iter()
            .map(|(a, b)| Net { name: String::new(), supply: false, ground: false, pins: vec![(a, 2), (b, 1)] })
            .collect();
        assert_eq!(current_depths(&s), [Some(0), Some(0), Some(1), Some(2)]);
    }

    /// A loop that an element above feeds, as the tail of a latch feeds its cross-coupled pair:
    /// the two of the loop share a depth, one below the element above, and what the loop feeds is
    /// one below it, whatever order the elements come in.
    #[test]
    fn a_loop_fed_from_above_shares_one_depth() {
        // 3 -> 0, 0 <-> 1, 1 -> 2, the element above last in the netlist
        for (above, a, b, under) in [(3, 0, 1, 2), (0, 1, 2, 3), (2, 3, 0, 1)] {
            let mut p = problem_of((0..4).map(|_| instance()).collect(), vec![]);
            p.version = "0.4".into();
            let mut s = structure_of(&p);
            s.currents = (0..4).flat_map(|k| [((k, 1), false), ((k, 2), true)]).collect();
            s.connections.nets = [(above, a), (a, b), (b, a), (b, under)]
                .into_iter()
                .map(|(x, y)| Net { name: String::new(), supply: false, ground: false, pins: vec![(x, 2), (y, 1)] })
                .collect();
            let d = current_depths(&s);
            assert_eq!(
                (d[above], d[a], d[b], d[under]),
                (Some(0), Some(1), Some(1), Some(2)),
                "{above} {a} {b} {under}"
            );
        }
    }

    /// The elements with no current of their own take the depth of what they are connected to,
    /// round by round along a chain, and the work that takes grows with the chain, not with its
    /// square or its cube: a round looks only at the elements next to those the round before gave
    /// a depth.
    #[test]
    fn depths_spread_along_a_chain_for_work_that_grows_with_it() {
        use crate::budget::{with, RunLimit};
        let chain = |n: usize| {
            let mut p = problem_of((0..n).map(|_| instance()).collect(), vec![]);
            p.version = "0.4".into();
            let mut s = structure_of(&p);
            // a current from 0 down to 1, then a chain of elements with none
            s.currents = [((0, 2), true), ((1, 1), false)].into_iter().collect();
            s.connections.nets = (0..n - 1)
                .map(|k| Net { name: String::new(), supply: false, ground: false, pins: vec![(k, 2), (k + 1, 1)] })
                .collect();
            s.connections.nets_of =
                s.connections.nets.iter().enumerate().flat_map(|(i, net)| net.pins.iter().map(move |&p| (p, i))).fold(
                    BTreeMap::new(),
                    |mut m: BTreeMap<PinKey, Vec<usize>>, (p, i)| {
                        m.entry(p).or_default().push(i);
                        m
                    },
                );
            let (depth, report) = with(&crate::StoppedClock, RunLimit::Unlimited, None, || current_depths(&s));
            (depth, report.work)
        };
        let (depth, small) = chain(40);
        assert_eq!(depth[0], Some(0));
        assert_eq!(depth[1], Some(1));
        assert!(depth[2..].iter().all(|d| *d == Some(1)), "{depth:?}");
        let (_, large) = chain(80);
        assert!(large < 3 * small, "{small} for 40, {large} for 80");
    }

    #[test]
    fn loops_are_the_strongly_connected_components_numbered_from_the_bottom() {
        // 0 -> 1 <-> 2 -> 3, 3 -> 3, and 4 alone
        let next = vec![vec![1], vec![2], vec![1, 3], vec![3], vec![]];
        let (loop_of, loops) = loops(&next).unwrap();
        assert_eq!(loops, 4);
        assert_eq!(loop_of[1], loop_of[2]);
        assert!(loop_of[3] < loop_of[1] && loop_of[1] < loop_of[0]);
        let distinct: BTreeSet<usize> = loop_of.iter().copied().collect();
        assert_eq!(distinct.len(), 4);
    }

    #[test]
    fn unfinished_current_orientation_checks_do_not_remove_values() {
        use rnl_runtime::problem::TerminalCurrent;
        let mut p = problem_of(vec![instance()], vec![]);
        p.version = "0.4".into();
        p.currents = vec![TerminalCurrent {
            pin: PointRef::Pin { object: 0, pin: 2, terminal: String::new() },
            direction: "in".into(),
        }];
        let mut s = structure_of(&p);
        s.caps.nodes = 0;
        let (values, stopped) = fitting_values(&s, &mut Work::default());
        assert!(stopped);
        assert!(values.is_empty(), "an unfinished check must not constrain a class");
    }

    #[test]
    fn mirror_pairs_follow_facts_without_definition_names() {
        let mut p = problem_of(
            vec![instance(), instance(), point()],
            vec![
                fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] }),
                fact(FactKind::Distribute {
                    axis: Axis::X,
                    sense: Sense::Increasing,
                    members: vec![PointRef::Origin(0), PointRef::Origin(2), PointRef::Origin(1)],
                }),
            ],
        );
        p.version = "0.4".into();
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::MY])];
        assert_eq!(structure_of(&p).pairs, [Pair { a: 0, b: 1, axis: Some(2) }]);
        p.orient_lists.clear();
        assert!(structure_of(&p).pairs.is_empty());
    }

    /// A mirror pair comes from the facts the resolution keeps: an ORIENT-RELATION MY that 8.5
    /// discards, as two ORIENTs written before it conflict with it, makes no pair, and a DISTRIBUTE
    /// it discards gives a pair no axis.
    #[test]
    fn a_mirror_pair_comes_from_the_facts_kept() {
        let relation = || fact(FactKind::OrientRelation { relation: Orient::MY, from: vec![0], to: vec![1] });
        let distribute = |sense| {
            fact(FactKind::Distribute {
                axis: Axis::X,
                sense,
                members: vec![PointRef::Origin(0), PointRef::Origin(2), PointRef::Origin(1)],
            })
        };
        let level = |facts: Vec<rnl_runtime::problem::ProblemFact>| {
            let mut p = problem_of(vec![instance(), instance(), point()], facts);
            p.version = "0.4".into();
            p
        };
        let kept = level(vec![relation(), distribute(Sense::Increasing)]);
        assert_eq!(structure_of(&kept).pairs, [Pair { a: 0, b: 1, axis: Some(2) }]);
        // the two turned alike first: the relation is discarded
        let orient = |object| fact(FactKind::Orient { object, code: Orient::R0 });
        let discarded = level(vec![orient(0), orient(1), relation(), distribute(Sense::Increasing)]);
        let r = crate::resolve(&discarded, &SolverOptions::without_time_limit());
        assert!(r.discarded.iter().any(|d| d.fact == 2), "{:?}", r.discarded);
        assert!(structure_of(&discarded).pairs.is_empty());
        // the pair kept, its DISTRIBUTE discarded by PLACEs written before it that space the three
        // unevenly
        let place = |k, value| fact(FactKind::Place { at: PointRef::Origin(k), axis: Axis::X, value });
        let no_axis =
            level(vec![place(0, 0.0), place(2, 1.0), place(1, 5.0), relation(), distribute(Sense::Increasing)]);
        let r = crate::resolve(&no_axis, &SolverOptions::without_time_limit());
        assert!(r.discarded.iter().any(|d| d.fact == 4), "{:?}", r.discarded);
        assert_eq!(structure_of(&no_axis).pairs, [Pair { a: 0, b: 1, axis: None }]);
    }

    #[test]
    fn groups_nest_and_overlapping_groups_split_in_three() {
        let mut p = problem_of((0..6).map(|_| instance()).collect(), Vec::new());
        let group = |label: &str, members: Vec<usize>| ProblemGroup {
            identity: 0,
            first: true,
            direct: true,
            label: label.to_string(),
            members,
            spacing_x: None,
            spacing_y: None,
        };
        p.groups =
            vec![group("%a", vec![0, 1, 2]), group("%b", vec![2, 3]), group("%c", vec![0, 1]), group("%d", vec![4, 5])];
        let s = structure_of(&p);
        let nodes = &s.tree.nodes;
        assert_eq!(nodes[0].kind, NodeKind::Root);
        assert_eq!(nodes[0].members, vec![0, 1, 2, 3, 4, 5]);
        // %a and %b overlap: their union, with %a alone, the shared #2, %b alone; %c nests in the
        // first part, %d stands apart
        let union = nodes.iter().position(|n| n.kind == NodeKind::Union(0, 1)).unwrap();
        assert_eq!(nodes[union].members, vec![0, 1, 2, 3]);
        assert!(nodes[union].fixed_order);
        let parts: Vec<&Vec<usize>> = nodes[union].children.iter().map(|&c| &nodes[c].members).collect();
        assert_eq!(parts, vec![&vec![0, 1], &vec![2], &vec![3]]);
        // %c is the same set as the first part: it is not made twice
        assert_eq!(nodes.len(), 6, "{nodes:?}");
        let d = nodes.iter().position(|n| n.kind == NodeKind::Group(3)).unwrap();
        assert_eq!(nodes[0].children, vec![union, d]);
        assert!(nodes[0].own.is_empty());
        let order = s.tree.post_order();
        assert_eq!(*order.last().unwrap(), 0);
        assert!(
            order.iter().position(|&n| n == union)
                > nodes[union].children.iter().map(|&c| order.iter().position(|&n| n == c)).max().unwrap()
        );
        assert_eq!(s.tree.lowest_common(&[0, 1]), nodes[union].children[0]);
        assert_eq!(s.tree.lowest_common(&[0, 4]), 0);
        // the scopes: each group, nothing outside
        assert_eq!(s.scopes.len(), 4);
    }

    #[test]
    fn a_group_that_overlaps_two_others_is_not_nested_and_said_so() {
        let mut p = problem_of((0..5).map(|_| instance()).collect(), Vec::new());
        let group = |label: &str, members: Vec<usize>| ProblemGroup {
            identity: 0,
            first: true,
            direct: true,
            label: label.to_string(),
            members,
            spacing_x: None,
            spacing_y: None,
        };
        p.groups = vec![group("%a", vec![0, 1]), group("%b", vec![2, 3]), group("%c", vec![1, 2])];
        let s = structure_of(&p);
        assert_eq!(s.tree.nodes.len(), 3);
        assert!(s.notes[0].contains("%c"), "{:?}", s.notes);
    }

    /// The tree of groups over `n` free instances with these groups, `%g0`, `%g1`, …, and the notes.
    fn tree_of(n: usize, groups: &[Vec<usize>]) -> (GroupTree, Vec<String>) {
        let mut p = problem_of((0..n).map(|_| instance()).collect(), Vec::new());
        p.groups = groups
            .iter()
            .enumerate()
            .map(|(i, m)| ProblemGroup {
                identity: i,
                first: true,
                direct: true,
                label: format!("%g{i}"),
                members: m.clone(),
                spacing_x: None,
                spacing_y: None,
            })
            .collect();
        let s = structure_of(&p);
        (s.tree, s.notes)
    }

    #[test]
    fn a_part_or_a_union_with_the_members_of_a_group_is_that_group() {
        // the first part of the union of %g1 and %g2 is %g0
        let (t, notes) = tree_of(4, &[vec![0, 1], vec![0, 1, 2], vec![2, 3]]);
        let nodes = &t.nodes;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(nodes.len(), 5, "{nodes:?}");
        let union = nodes.iter().position(|n| n.kind == NodeKind::Union(1, 2)).unwrap();
        assert_eq!(nodes[0].children, vec![union]);
        let parts: Vec<(&NodeKind, &Vec<usize>)> =
            nodes[union].children.iter().map(|&c| (&nodes[c].kind, &nodes[c].members)).collect();
        assert_eq!(
            parts,
            vec![
                (&NodeKind::Group(0), &vec![0, 1]),
                (&NodeKind::Part(1, 2, 1), &vec![2]),
                (&NodeKind::Part(1, 2, 2), &vec![3])
            ]
        );
        // the union of %g2 and %g3 is %g1, inside %g0: %g1 is the union, its parts what only %g2
        // has, what both have, what only %g3 has
        let (t, notes) = tree_of(5, &[vec![0, 1, 2, 3, 4], vec![0, 1, 2, 3], vec![2, 3], vec![0, 1, 2]]);
        let nodes = &t.nodes;
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(nodes.len(), 6, "{nodes:?}");
        let top = nodes.iter().position(|n| n.kind == NodeKind::Group(0)).unwrap();
        let union = nodes.iter().position(|n| n.kind == NodeKind::Union(2, 3)).unwrap();
        assert_eq!((nodes[0].children.clone(), nodes[top].children.clone()), (vec![top], vec![union]));
        assert_eq!(nodes[union].members, vec![0, 1, 2, 3]);
        assert!(nodes[union].fixed_order);
        let parts: Vec<&Vec<usize>> = nodes[union].children.iter().map(|&c| &nodes[c].members).collect();
        assert_eq!(parts, vec![&vec![3], &vec![2], &vec![0, 1]]);
        // a group written after the union that is one of its two groups is in it already; one with
        // the two outer parts and not the shared one cannot be in one piece with them
        let (t, notes) = tree_of(4, &[vec![0, 1, 2], vec![2, 3], vec![0, 1, 2], vec![0, 1, 3]]);
        assert_eq!(t.nodes.len(), 5, "{:?}", t.nodes);
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("%g3"), "{notes:?}");
    }

    /// A fixed sequence of pseudo-random numbers below `n`, for the tests.
    pub(crate) struct Lcg(pub u64);

    impl Lcg {
        pub(crate) fn below(&mut self, n: u64) -> u64 {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % n
        }

        /// Sets of groups over `n` elements: two to five, each element in each by a coin.
        pub(crate) fn groups(&mut self, n: usize) -> Vec<Vec<usize>> {
            let count = 2 + self.below(4) as usize;
            (0..count).map(|_| (0..n).filter(|_| self.below(2) == 0).collect()).collect()
        }
    }

    /// Groups drawn at random: the nodes nest, each set of elements is one node, the children of a
    /// node and its own elements are its members, each once, a union's three parts are what only
    /// its first group has, what both have and what only the second has, and every group is a
    /// node, one of the two groups of a union, or noted.
    #[test]
    fn every_tree_of_groups_holds_each_set_once_and_splits_a_union_in_three() {
        let mut rng = Lcg(0x2545_f491_4f6c_dd1d);
        let mut unions = 0;
        for _ in 0..500 {
            let groups = rng.groups(6);
            let (t, notes) = tree_of(6, &groups);
            let nodes = &t.nodes;
            let what = format!("{groups:?}: {nodes:?}");
            let set = |n: usize| nodes[n].members.iter().copied().collect::<BTreeSet<usize>>();
            for a in 0..nodes.len() {
                for b in a + 1..nodes.len() {
                    let (x, y) = (set(a), set(b));
                    assert!(x.is_disjoint(&y) || x.is_subset(&y) || y.is_subset(&x), "{what}");
                    assert!(a == 0 || x != y, "{what}");
                }
                let mut m: Vec<usize> = nodes[a].children.iter().flat_map(|&c| nodes[c].members.clone()).collect();
                m.extend(nodes[a].own.iter().copied());
                m.sort_unstable();
                assert_eq!(m, nodes[a].members, "{what}");
                assert!(nodes[a].children.iter().all(|&c| a == 0 || nodes[c].members.len() < nodes[a].members.len()));
                if let NodeKind::Union(h, g) = nodes[a].kind {
                    unions += 1;
                    let (h, g): (BTreeSet<usize>, BTreeSet<usize>) =
                        (groups[h].iter().copied().collect(), groups[g].iter().copied().collect());
                    let parts: Vec<BTreeSet<usize>> = nodes[a].children.iter().map(|&c| set(c)).collect();
                    let expected: Vec<BTreeSet<usize>> = vec![
                        h.difference(&g).copied().collect(),
                        h.intersection(&g).copied().collect(),
                        g.difference(&h).copied().collect(),
                    ];
                    assert_eq!(parts, expected, "{what}");
                    assert!(nodes[a].fixed_order && nodes[a].own.is_empty(), "{what}");
                }
            }
            for (i, g) in groups.iter().enumerate() {
                let g: BTreeSet<usize> = g.iter().copied().collect();
                let in_union = nodes.iter().any(|n| match n.kind {
                    NodeKind::Union(a, b) => {
                        [a, b].iter().any(|&j| groups[j].iter().copied().collect::<BTreeSet<usize>>() == g)
                    }
                    _ => false,
                });
                let noted = notes.iter().any(|n| n.contains(&format!("%g{i} ")));
                assert!(g.len() < 2 || (0..nodes.len()).any(|n| set(n) == g) || in_union || noted, "%g{i}: {what}");
            }
        }
        assert!(unions > 50, "{unions}");
    }

    #[test]
    fn rows_come_from_the_facts_on_heights_without_a_supply() {
        let o = |k| PointRef::Origin(k);
        let p = problem_of(
            vec![instance(), instance(), instance(), instance()],
            vec![
                fact(FactKind::Distance {
                    axis: Axis::Y,
                    sense: rnl_runtime::problem::Sense::Increasing,
                    min: Some(5.0),
                    max: None,
                    from: vec![o(0)],
                    to: vec![o(1)],
                }),
                fact(FactKind::Order {
                    axis: Axis::X,
                    sense: rnl_runtime::problem::Sense::Increasing,
                    members: vec![o(2), o(0)],
                }),
                fact(FactKind::Place { at: o(3), axis: Axis::Y, value: -20.0 }),
            ],
        );
        let s = structure_of(&p);
        assert!(s.depth.is_none());
        // 1 above 0, 3 placed below; 2, which the ORDER joins to 0 and nothing on y keeps from
        // it, in the row of 0
        assert_eq!(s.rows, vec![vec![1], vec![0, 2], vec![3]]);
        assert!(s.precedence.contains(&(2, 0)) && !s.precedence.contains(&(0, 2)));
        // every element is its own free class
        assert_eq!(s.open.classes.len(), 4);
        // no wires, no supply: current_direction and the routing objectives are inert
        assert!(s.active.inert.iter().any(|i| i.starts_with("current_direction")));
        assert!(!s.has(Source::DepthRows) && s.has(Source::Barycentre) && s.has(Source::FacingPins));
    }

    #[test]
    fn an_order_is_a_row_where_the_facts_let_it_be_and_an_align_on_x_a_column() {
        let o = |k| PointRef::Origin(k);
        let order = |members: Vec<PointRef>| {
            fact(FactKind::Order { axis: Axis::X, sense: rnl_runtime::problem::Sense::Increasing, members })
        };
        let p = problem_of(
            (0..6).map(|_| instance()).collect(),
            vec![
                // 1 is kept above 0 by 5, so the ORDER cannot hold them in one row; 2 joins 1
                fact(FactKind::Distance {
                    axis: Axis::Y,
                    sense: rnl_runtime::problem::Sense::Increasing,
                    min: Some(5.0),
                    max: None,
                    from: vec![o(0)],
                    to: vec![o(1)],
                }),
                order(vec![o(0), o(1), o(2)]),
                // 3 and 4 in one column: rows of their own, though nothing else tells them apart
                fact(FactKind::Align { axis: Axis::X, members: vec![o(3), o(4)] }),
            ],
        );
        let s = structure_of(&p);
        let row_of = |k: usize| s.rows.iter().position(|r| r.contains(&k)).unwrap();
        assert_eq!(row_of(1), row_of(2), "{:?}", s.rows);
        assert_ne!(row_of(0), row_of(1), "{:?}", s.rows);
        assert_ne!(row_of(3), row_of(4), "{:?}", s.rows);
        // 5, connected to nothing, goes with the most
        assert_eq!(row_of(5), row_of(3).min(row_of(4)), "{:?}", s.rows);
    }

    #[test]
    fn only_the_facts_with_a_side_give_precedences_and_those_left_open_can_be_reversed() {
        let o = |k| PointRef::Origin(k);
        let distance = |sense, min: Option<f64>, max: Option<f64>, a: usize, b: usize| {
            fact(FactKind::Distance { axis: Axis::X, sense, min, max, from: vec![o(a)], to: vec![o(b)] })
        };
        use rnl_runtime::problem::Sense::{Either, Increasing};
        let p = problem_of(
            (0..8).map(|_| instance()).collect(),
            vec![
                // a side: 0 before 1
                distance(Increasing, Some(2.0), None, 0, 1),
                // no side: within 5 of each other, either way; and a DISTRIBUTE, an ALIGN
                distance(Either, None, Some(5.0), 2, 3),
                fact(FactKind::Distribute { axis: Axis::X, sense: Sense::Either, members: vec![o(2), o(3), o(4)] }),
                fact(FactKind::Align { axis: Axis::X, members: vec![o(5), o(6)] }),
                // a side left open: reversible
                fact(FactKind::Order { axis: Axis::X, sense: Either, members: vec![o(6), o(7)] }),
            ],
        );
        let s = structure_of(&p);
        assert_eq!(s.precedence.iter().copied().collect::<Vec<_>>(), vec![(0, 1)]);
        assert_eq!(s.open.orders, vec![4]);
        assert_eq!(s.reversible.len(), 2, "{:?}", s.reversible);
        // the DISTRIBUTE fixes no side, but its members come in its order, one way or the other
        assert_eq!(s.reversible[0].facts, vec![2]);
        assert!(monotone(&s.reversible[0].pairs, &[2, 3, 4]), "{:?}", s.reversible);
        assert_eq!(s.reversible[1].facts, vec![4]);
        let [(a, b)] = s.reversible[1].pairs[..] else { panic!("{:?}", s.reversible) };
        assert_eq!((a.min(b), a.max(b)), (6, 7));
    }

    /// Whether `pairs` puts every element of `chain` before each later one, or every one after
    /// each later one, and nothing else.
    fn monotone(pairs: &[(usize, usize)], chain: &[usize]) -> bool {
        let way = |forward: bool| -> Vec<(usize, usize)> {
            let mut out = Vec::new();
            for (i, &a) in chain.iter().enumerate() {
                out.extend(chain[i + 1..].iter().map(|&b| if forward { (a, b) } else { (b, a) }));
            }
            out.sort_unstable();
            out
        };
        let mut pairs = pairs.to_vec();
        pairs.sort_unstable();
        pairs == way(true) || pairs == way(false)
    }

    /// A DISTRIBUTE on x orders its elements as an ORDER given only an axis does (review of phase
    /// 2 of the quality review): those of a `$MIRROR_PAIR`'s, its axis a point between them, one
    /// before the other; with an ORDER given only an axis on two of its elements, both turn
    /// together; with an ORDER with a direction on two of them, it runs that way, not reversible.
    #[test]
    fn a_distribute_orders_its_elements_either_way() {
        let o = |k| PointRef::Origin(k);
        let distribute =
            |members: Vec<PointRef>| fact(FactKind::Distribute { axis: Axis::X, sense: Sense::Either, members });
        let order = |sense, members: Vec<PointRef>| fact(FactKind::Order { axis: Axis::X, sense, members });
        use rnl_runtime::problem::Sense::{Either, Increasing};
        let mut objects: Vec<_> = (0..9).map(|_| instance()).collect();
        objects.push(point());
        let p = problem_of(
            objects,
            vec![
                distribute(vec![o(0), o(1), o(2)]),
                order(Either, vec![o(2), o(0)]),
                distribute(vec![o(3), o(4), o(5)]),
                order(Increasing, vec![o(5), o(3)]),
                distribute(vec![o(6), o(9), o(7)]),
            ],
        );
        let s = structure_of(&p);
        assert_eq!(s.reversible.len(), 2, "{:?}", s.reversible);
        assert_eq!(s.reversible[0].facts, vec![0, 1]);
        assert!(monotone(&s.reversible[0].pairs, &[0, 1, 2]), "{:?}", s.reversible);
        // the ORDER puts 5 first, so the DISTRIBUTE runs from 5 to 3
        for pair in [(5, 4), (4, 3), (5, 3)] {
            assert!(s.precedence.contains(&pair), "{:?}", s.precedence);
        }
        assert_eq!(s.precedence.len(), 3, "{:?}", s.precedence);
        // the point orders nothing, and keeps its place between 6 and 7
        assert_eq!(s.reversible[1].facts, vec![4]);
        assert!(monotone(&s.reversible[1].pairs, &[6, 7]), "{:?}", s.reversible);
    }

    /// A DISTRIBUTE has no direction (14.4): where the witness puts all its members at one x, it
    /// runs the way the netlist has them, however it is written, and the same way written the other
    /// way round (review of the fix of phase 2: it ran as written). A DISTRIBUTE of two members
    /// holds wherever they are, and orders nothing.
    #[test]
    fn a_distribute_at_one_x_runs_the_way_of_the_netlist() {
        let distribute = |members: &[usize]| {
            let members = members.iter().map(|&k| PointRef::Origin(k)).collect();
            fact(FactKind::Distribute { axis: Axis::X, sense: Sense::Either, members })
        };
        // the pairs of the reversible facts, and the precedences, of some DISTRIBUTEs on 0..6 and a
        // point 6, all at x 0 at the witness
        type Orders = (Vec<Vec<(usize, usize)>>, BTreeSet<(usize, usize)>);
        let pairs = |written: &[&[usize]]| -> Orders {
            let mut objects: Vec<_> = (0..6).map(|_| instance()).collect();
            objects.push(point());
            let p = problem_of(objects, written.iter().map(|m| distribute(m)).collect());
            let s = structure_of(&p);
            assert!(s.witness.origin.iter().all(|o| o[0].is_zero()), "{:?}", s.witness.origin);
            (s.reversible.into_iter().map(|r| r.pairs).collect(), s.precedence)
        };
        // the netlist puts the first before the last: written so, or the other way round
        for written in [[0, 1, 2], [2, 1, 0], [0, 2, 1], [1, 2, 0], [1, 0, 2], [2, 0, 1]] {
            let [a, b, c] = written;
            let mut way = vec![(a, b), (a, c), (b, c)];
            if a > c {
                way = way.into_iter().map(|(x, y)| (y, x)).collect();
            }
            way.sort_unstable();
            assert_eq!(pairs(&[&written]), (vec![way], BTreeSet::new()), "{written:?}");
        }
        // written the other way round, the same pairs
        for (written, reversed) in
            [(&[3, 6, 4][..], &[4, 6, 3][..]), (&[0, 1, 2, 0], &[0, 2, 1, 0]), (&[5, 1, 3, 2], &[2, 3, 1, 5])]
        {
            assert_eq!(pairs(&[written]), pairs(&[reversed]), "{written:?} and {reversed:?}");
        }
        // the point between orders nothing
        assert_eq!(pairs(&[&[4, 6, 3]]).0, vec![vec![(3, 4)]]);
        // two that run against each other the way of the netlist turn together, one the other's
        // way: 2, 1, 0 and 1, 0, 3 both hold in 2, 1, 0, 3
        assert_eq!(
            pairs(&[&[0, 1, 2], &[1, 0, 3]]),
            (vec![vec![(0, 3), (1, 0), (1, 3), (2, 0), (2, 1)]], BTreeSet::new())
        );
        // two members, nothing
        assert_eq!(pairs(&[&[4, 3], &[1, 5]]), (Vec::new(), BTreeSet::new()));
    }

    #[test]
    fn a_net_routed_twice_is_drawn_once_with_the_pins_of_both() {
        let mut p = problem_of(vec![instance(), instance(), instance()], Vec::new());
        let pin = |object: usize, pin: usize| PointRef::Pin { object, pin, terminal: ["g", "d", "s"][pin].to_string() };
        let route = |pins: Vec<PointRef>| rnl_runtime::problem::RouteIntent {
            tree: false,
            net: "n".to_string(),
            mode: "auto".to_string(),
            style: Vec::new(),
            pins,
            wires: Vec::new(),
        };
        p.routes = vec![route(vec![pin(0, 1), pin(1, 1)]), route(vec![pin(1, 1), pin(2, 0)])];
        let s = structure_of(&p);
        let drawn = &s.connections.drawn;
        assert_eq!(drawn.len(), 1, "{drawn:?}");
        assert_eq!(drawn[0].points, vec![PointId::Pin(0, 1), PointId::Pin(1, 1), PointId::Pin(2, 0)]);
        // every pin of the net drawn to the others
        assert_eq!(s.connections.targets_of((0, 1)), vec![(1, 1), (2, 0)]);
        assert_eq!(s.connections.targets_of((2, 0)), vec![(0, 1), (1, 1)]);
    }

    #[test]
    fn resolved_trees_on_one_net_keep_separate_connection_targets() {
        let mut p = problem_of(vec![instance(), instance(), instance(), instance()], Vec::new());
        let pin = |object| PointRef::Pin { object, pin: 1, terminal: "d".into() };
        let route = |a, b| rnl_runtime::problem::RouteIntent {
            tree: true,
            net: "n".into(),
            mode: "auto".into(),
            style: Vec::new(),
            pins: vec![pin(a), pin(b)],
            wires: Vec::new(),
        };
        p.routes = vec![route(0, 1), route(2, 3)];
        let structure = structure_of(&p);
        assert_eq!(structure.connections.drawn.len(), 2);
        assert_eq!(structure.connections.targets_of((0, 1)), vec![(1, 1)]);
        assert_eq!(structure.connections.targets_of((2, 1)), vec![(3, 1)]);
    }

    #[test]
    fn the_members_of_a_set_are_ordered_by_its_centre() {
        let o = |k| PointRef::Origin(k);
        let p = problem_of(
            vec![instance(), instance(), instance()],
            vec![fact(FactKind::Order {
                axis: Axis::X,
                sense: rnl_runtime::problem::Sense::Increasing,
                members: vec![o(0), PointRef::Centre(vec![o(1), o(2)])],
            })],
        );
        let s = structure_of(&p);
        assert!(s.precedence.contains(&(0, 1)) && s.precedence.contains(&(0, 2)));
        assert!(!s.precedence.contains(&(1, 2)) && !s.precedence.contains(&(2, 1)));
    }
}
