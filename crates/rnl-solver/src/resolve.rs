//! The resolution of 8.5: each fact checked on its own, a fact that has no solution on its own
//! failing; the others in the order of [`LevelProblem::facts`], each kept when it fits with those
//! kept before it, its literals searched depth first, a fact that does not fit discarded with
//! every minimal conflict group it has; the hints of each statement, and a witness that satisfies
//! every fact kept (plan 5.3; the draft 0.3, 8.5).
//!
//! **State.** One incremental simplex per axis ([`crate::simplex`]) holds the bounds of the facts
//! kept that hold whatever is chosen, each tagged with its fact, and the bounds of every literal
//! open at the value the witness gives it, each tagged with the literal and its value; the
//! orientation classes ([`crate::orient`]) hold ORIENT and ORIENT-RELATION; the **witness** is a
//! placement of every object, an origin and an orientation each, that satisfies every fact kept.
//!
//! **Literals** (plan 5.3, five kinds): the direction of an ORDER given only an axis; the side of a
//! DISTANCE given only an axis with a lower bound; the pair that keeps a gap of a DISTANCE between
//! sets within its upper bound; the lowest and the highest point of a set of three or more whose
//! centre a fact constrains; and the orientation of a class whose orientation matters, that is,
//! one with an object two of whose points facts reach on one axis (plan 5.1). Only then are the
//! pins of the object linked to its origin, `x_pin − x_origin = c(orientation)`, and only on that
//! axis.
//!
//! **Facts that contradict themselves** (the draft 0.3, 8.5). Each fact is first checked on its
//! own, on a resolution with nothing taken in ([`Resolver::alone`]): taken in as below, every
//! value of the literals it opens tried, the orientations of the classes it touches among them.
//! A fact that has no solution on its own, such as `{#M1:d #M1:g} @ALIGN("y")` on a MOS whose
//! drain and gate are at different heights whatever its orientation, or an ORDER of two members
//! whose centres coincide wherever the objects are, fails (7.6): it is listed in
//! [`Resolved::failed`], with an error, and takes no part in the resolution. The facts that do
//! are resolved on a model that leaves the others out ([`Model::left_out`]), so their resolution
//! is the one of the problem without them. Disabled facts never reach the problem (14.8) and are
//! not checked. Every fact the problem holds is checked, those that a runtime could see contradict
//! themselves from what is written alone and those that do only through the pins of a symbol and
//! the orientations, which only a solver looks at.
//!
//! **Taking a fact in.**
//!
//! 1. When the witness satisfies it already, it is kept: its bounds go into the simplex, for later
//!    explanations, with those of the literals it opens at the witness's values, and nothing is
//!    searched.
//! 2. Otherwise its bounds go in with those of the literals it opens, and the simplex checks them
//!    with every literal at the value it holds. A solution keeps the fact, and becomes the witness;
//!    a conflict that names no literal discards it. When the conflict names a literal, or the fact
//!    changes the orientation classes, a depth-first search looks for values of the literals that
//!    have a solution, over the bounds of the facts alone: each node asserts the bounds of every
//!    literal not decided at the value the witness gives it (the new fact's own at the one the
//!    witness comes closest to), and checks. A solution keeps the fact, becomes the witness, and
//!    the literals are held at its values. A conflict is explained by the tags of the bounds behind
//!    it: when no literal still open is among them, the node fails with that explanation;
//!    otherwise the search decides one of them, trying each of its values, the witness's first. A
//!    value whose explanation does not involve the literal fails the node at once
//!    (conflict-directed backjumping); when every value fails, the node's explanation is the union
//!    of theirs without the literal, plus what made its values the only ones: its own fact, or,
//!    for an orientation, the ORIENT-RELATIONs that tie its objects together and the ORIENT that
//!    fixes the class. The explanations of the nodes that fail with a literal decided are kept as
//!    nogoods, combinations of values that cannot hold together, and prune later searches. Values
//!    of an orientation that give every link of its class the same constants are tried once.
//! 3. When the root fails, the fact is discarded. The facts of its explanation conflict with it;
//!    a deletion filter makes the set minimal: from the latest rank on, each fact is left out when
//!    the rest still conflicts with the fact discarded, each test a small resolution of its own.
//!    So this first group leans towards the facts that rank first.
//! 4. Once every fact is decided and each fact discarded has its first group, the other minimal
//!    conflict groups of each are enumerated (the draft 0.3, 8.5: the hint names every set of
//!    facts taken in that has no solution together with the discarded fact and from which no fact
//!    can be left out). MARCO over the deletion filter ([`all_groups`]): a seed, a largest subset
//!    of the facts kept before the fact that holds none of the groups found and is no subset of a
//!    set found to fit, either fits with the fact, and every later seed must hold one fact outside
//!    it, or holds a new group, which the filter makes minimal, and every later seed must leave out
//!    one fact of it. When no seed is left, the groups are all. The seeds come from one search
//!    over the facts, each in or out, the facts that rank first taken in first, with unit
//!    propagation over the two kinds of clauses, which goes on from each seed to the next ([`Map`]).
//!    A fact of priority low, whose hints may be left out as discarding it is expected (8.5, 7.6),
//!    keeps its first group only, `complete` false, and is in no hint by statement, unless
//!    [`SolverOptions::hints_for_low`] asks for its hints; a note says so. Its groups can cost far
//!    more than the rest of the resolution.
//!
//! The search is complete: a fact is discarded only when no values of the literals have a
//! solution, so what is kept is the lexicographically greatest consistent subset in the order of
//! 8.5. Every decision compares exact rationals.
//!
//! **The hints by statement** (the draft 0.3, 8.5; 7.6). A fact is named by the statement that
//! wrote it ([`Statement`]): where it is written, and, for a fact expanded from a usage, the usages
//! of its chain, the first of them the AS or ATTACH statement of the level. Each statement whose
//! facts are in a group gets the facts discarded because of them ([`StatementHint`]).
//!
//! **The time limit** (the draft 0.3, 8.5; [`SolverOptions::time_limit`]). Deciding the facts is
//! NP-hard in general (the side of `"x"` DISTANCEs alone can encode graph colouring), so the
//! resolution of a level may be limited in time, on the clock the caller gives ([`Deadline`]). The
//! limit runs from the start of the resolution and covers the checks of the facts, each on its own
//! first, then in order, then the first group of each fact discarded, then the other groups,
//! nothing else. The time is read at the start of each check of a fact, at each node of a search,
//! every few pivots of a simplex ([`crate::simplex::PIVOTS_PER_READ`]), at each seed of the
//! enumeration and every few nodes of its search ([`SEED_NODES_PER_READ`]). When it is out during
//! the check of a fact, the fact is discarded **undecided**, with no group and a warning (7.6),
//! and so is every later fact that needs a check; a later fact that the witness already
//! satisfies is kept, as step 1 needs no check, so that the witness satisfies every fact kept. A
//! fact whose check on its own does not finish is undecided too, not failed: nothing shows that
//! it has no solution. When it is out after every fact is decided, the groups found by then are
//! given, each minimal, and [`Discarded::complete`] is false for each fact whose groups were not
//! all found: a group that its filter had not made minimal is left out, as the hint names only
//! minimal ones. Without a limit, and whenever no check reaches it, the facts kept are those of
//! 8.5; when the enumeration ends within it too, the groups are all. What is not the resolution
//! of 8.5 is not timed: the witness taken as written below, and the solver's own uses of the
//! resolution, for the relations of a candidate (`crate::search`), are bounded by caps of work
//! ([`Caps`]), and a search or a simplex that reaches its cap leaves its relation undecided.
//!
//! **The witness given back** is taken, when it can be, from the facts kept resolved once more
//! without the tolerance: the tolerance decides conflicts (11.7), but a simplex stops on the bounds
//! it widens, and a PLACE at 4 should put its object at 4. When the facts kept need the tolerance
//! to hold together, each that has a constant (a coordinate, an offset, an ORDER, a DISTANCE with a
//! bound) is held with its constant as written, in the order of 8.5, as long as the facts kept
//! still hold together, the others within the tolerance ([`Model::with_exact`]); the witness is
//! taken from them so. Of two facts that hold together only within the tolerance, the one that
//! ranks first keeps its constant, and the coordinates sought on that model are what it says, so
//! that the record of the solver, which a viewer checks with its own tolerance (11.7), writes the
//! constants of the facts that rank first (17). These resolutions are not timed but bounded by the
//! caps of work ([`CAPS`]), so the witness is the same whenever every fact is decided. They are
//! made when a fact is left undecided too, as the facts kept hold together all the same: a PLACE
//! at 5.5 decided before the time ran out still puts its object at 5.5. Only when they cannot be
//! made within the caps is the witness the one of the resolution, which satisfies the facts kept
//! within the tolerance.

use crate::budget::Cx;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};

use num_traits::Zero;
use rnl_runtime::geom::{fmt_num, Orient};
use rnl_runtime::host::file_name;
use rnl_runtime::interp::obj::Priority;
use rnl_runtime::problem::{FactKind, LevelProblem, PointRef, Position};

use crate::model::{ax, turned, Bound, ChoiceKind, LitKey, Model, OrientEffect, PointId, VarKind};
use crate::options::{Caps, CAPS};
use crate::orient::{from_index, index, inverse, OrientClasses};
use crate::rational::{from_f64, to_f64, Q};
use crate::simplex::{Failure, LinExpr, Rel, Simplex, Var};
use crate::{Clock, Discarded, SolverOptions, Statement, StatementHint, Work};

/// The time limit of the resolution of one level (the draft 0.3, 8.5), on the clock the caller
/// gives: it runs from the reading when the resolution begins, and once it is out it stays out,
/// the clock no longer read.
pub(crate) struct Deadline<'c> {
    clock: &'c dyn Clock,
    /// The reading of the clock after which the time is out; none without a limit.
    at: Option<f64>,
    out: Cell<bool>,
}

impl<'c> Deadline<'c> {
    /// A limit of `limit` seconds from now, or none.
    pub(crate) fn new(cx: Cx<'_>, clock: &'c dyn Clock, limit: Option<f64>) -> Deadline<'c> {
        let at = limit.filter(|_| !cx.active()).map(|l| clock.elapsed() + l);
        Deadline { clock, at, out: Cell::new(false) }
    }

    /// Whether the time is out: the clock is read, until it is.
    pub(crate) fn passed(&self, cx: Cx<'_>) -> bool {
        if cx.active() {
            return !cx.permit(crate::budget::Step::Resolve, 1);
        }
        if self.out.get() {
            return true;
        }
        let Some(at) = self.at else { return false };
        let out = self.clock.elapsed() > at;
        if out {
            crate::profile::set(cx, "deadline_reached", 1);
        }
        self.out.set(out);
        out
    }

    /// Whether the time was out when the clock was last read; the clock is not read.
    pub(crate) fn has_passed(&self, cx: Cx<'_>) -> bool {
        self.out.get() || cx.stopped()
    }
}

/// What bounds a resolution: the resolution of 8.5 has the time limit and no cap of work; the
/// witness taken as written and the solver's own uses of the resolution have caps of work and no
/// time limit (see the module).
#[derive(Clone, Copy)]
pub(crate) enum Limits<'a> {
    Time(&'a Deadline<'a>),
    Caps(Caps),
}

impl Limits<'_> {
    /// The nodes one search may make.
    fn nodes(&self) -> u64 {
        match self {
            Limits::Time(_) => u64::MAX,
            Limits::Caps(c) => c.nodes,
        }
    }

    /// Whether the time is out, reading the clock.
    fn out_of_time(&self, cx: Cx<'_>) -> bool {
        if cx.active() {
            return !cx.permit(crate::budget::Step::Resolve, 1);
        }
        matches!(self, Limits::Time(d) if d.passed(cx))
    }

    /// Whether the time was out at the last reading, without reading the clock.
    fn was_out(&self, cx: Cx<'_>) -> bool {
        cx.stopped() || matches!(self, Limits::Time(d) if d.has_passed(cx))
    }
}

/// What a bound of the simplex is asserted for: what an explanation names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Tag {
    /// A definition that always holds, such as the bounds that make a variable the centre of a
    /// set: never part of a conflict set.
    Def,
    /// A unit of 8.5, by its index.
    Fact(usize),
    /// A literal at a value.
    Lit(LitKey, u32),
    /// An object at an orientation, by its index in [`Orient::ALL`]: the links of its pins.
    Ori(usize, u8),
}

/// A placement of the objects of a problem, exact: the witness of the resolution.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Geometry {
    /// The origin of each object with a position of its own, x and y; 0 for the others.
    pub origin: Vec<[Q; 2]>,
    /// The orientation of each object; R0 for those without one.
    pub orient: Vec<Orient>,
}

/// How deep the main objects of objects drawn at a point are followed: as deep as any problem has
/// them ([`rnl_runtime::problem::MOST_POSITION_DEPTH`]), so that the cuts below are never reached.
const MAX_DEPTH: usize = rnl_runtime::problem::MOST_POSITION_DEPTH;

impl Geometry {
    /// Every object at the origin with R0.
    pub(crate) fn new(n: usize) -> Geometry {
        Geometry { origin: vec![[Q::zero(), Q::zero()]; n], orient: vec![Orient::R0; n] }
    }

    /// The value of a point on an axis (14.1): an origin as placed, a pin or a text as its object
    /// turns it, a text on the axis that the scene gives it as placed, a centre the middle of the
    /// extent of its set.
    pub(crate) fn value(&self, model: &Model, p: PointId, axis: usize) -> Q {
        self.value_at(model, p, axis, 0)
    }

    fn value_at(&self, model: &Model, p: PointId, axis: usize, depth: usize) -> Q {
        match p {
            PointId::Origin(k) => self.origin[k][axis].clone(),
            PointId::Text(t) if model.points[&p].free == Some(axis) => self.origin[t][axis].clone(),
            PointId::Pin(..) | PointId::PinPosition(..) | PointId::Text(_) => {
                let info = &model.points[&p];
                let Some(k) = info.object else { return Q::zero() };
                let base = match model.origin_point[k] {
                    Some(b) if depth < MAX_DEPTH => self.value_at(model, b, axis, depth + 1),
                    Some(_) => {
                        debug_assert!(depth < MAX_DEPTH, "a point follows more than {MAX_DEPTH} objects");
                        Q::zero()
                    }
                    // an object with a position of its own
                    None => Q::zero(),
                };
                match info.local_for(self.orient[k]) {
                    Some(local) => base + turned(self.orient[k], local, axis),
                    None => base,
                }
            }
            PointId::Centre(c) => {
                let (lo, hi) = self.extent(model, &model.centres[c].members, axis);
                (lo + hi) / Q::from_integer(2.into())
            }
        }
    }

    /// The lowest and the highest value of some points; 0 for none.
    fn extent(&self, model: &Model, points: &[PointId], axis: usize) -> (Q, Q) {
        let mut values = points.iter().map(|p| self.value(model, *p, axis));
        let Some(first) = values.next() else { return (Q::zero(), Q::zero()) };
        values.fold((first.clone(), first), |(lo, hi), v| {
            let lo = if v < lo { v.clone() } else { lo };
            let hi = if v > hi { v } else { hi };
            (lo, hi)
        })
    }

    /// The value of a variable of the model: a point as above, the lowest and highest point of a
    /// centre's set, a separator at the highest point before it, the least it can be.
    pub(crate) fn var_value(&self, model: &Model, v: Var, axis: usize) -> Q {
        match &model.vars[v] {
            VarKind::Point(p) => self.value(model, *p, axis),
            VarKind::CentreLo(c) => self.extent(model, &model.centres[*c].members, axis).0,
            VarKind::CentreHi(c) => self.extent(model, &model.centres[*c].members, axis).1,
            VarKind::Separator { before, .. } => self.extent(model, before, axis).1,
        }
    }
}

/// What became of a unit taken in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Kept,
    /// It conflicts with these units kept before it (not yet minimal).
    Conflict(Vec<usize>),
    /// Its check did not finish: the time limit of the resolution was out, or a cap of the
    /// solver's own use of it ran out ([`Limits`]).
    Undecided,
}

/// A literal open in one search.
#[derive(Clone, Debug)]
struct Lit {
    key: LitKey,
    /// The witness value, or the current authored alternative's preference, tried before branching.
    default: u32,
    /// The bounds of the default value, with their tags, made once for the search.
    defaults: Vec<(Bound, Tag)>,
    /// How many values it has: for an orientation, the values its class allows, before those
    /// that give the links the same constants are taken as one ([`Resolver::values`]).
    count: usize,
    body: LitBody,
    preferred: Vec<u32>,
}

#[derive(Clone, Debug)]
enum LitBody {
    /// A choice of a unit, by unit and index.
    Choice { unit: usize, choice: usize },
    /// The lowest (`high` false) or highest point of a centre's set on an axis.
    Centre { centre: usize, axis: usize, high: bool },
    /// The orientation of the class rooted at `root`, with the links of its pins that matter.
    Class { root: usize, links: Vec<ClassLink> },
}

/// `point − base = turned(ori(object), local)` on an axis, with `ori(object) = ori(root).then(label)`.
#[derive(Clone, Debug)]
struct ClassLink {
    object: usize,
    label: Orient,
    axis: usize,
    id: PointId,
    point: Var,
    base: Var,
    local: (Q, Q),
    alternate_local: Option<(Q, Q)>,
}

impl ClassLink {
    fn local_for(&self, orient: Orient) -> &(Q, Q) {
        if orient.reverses_text_column() {
            self.alternate_local.as_ref().unwrap_or(&self.local)
        } else {
            &self.local
        }
    }
}

/// The result of a node of the search.
enum Node {
    Sat,
    /// No solution under the literals decided: the explanation, which names only literals decided
    /// and units.
    Conflict(Vec<Tag>),
    /// The time was out, or the cap of nodes or pivots ran out ([`Limits`]).
    Stopped,
}

/// How many literals a search decides one under another at most: each is a level of
/// [`Resolver::node`] on the stack, about 0.9 KB in a release build and 3.3 KB in a debug build, so
/// 128 of them stay far inside a stack of 1 MiB, the smallest the solver runs on (the main thread
/// of Windows, and WebAssembly). The resolutions of the corpus go 7 deep at most. A search that
/// would go deeper stops, and its fact is discarded undecided with a warning that says why
/// (7.6), as when the work runs out; the facts after it are resolved as before.
const MAX_SEARCH_DEPTH: usize = 128;

/// The state of one search.
struct Search {
    nodes: u64,
    limit: u64,
    /// Whether it stopped for going deeper than [`MAX_SEARCH_DEPTH`].
    too_deep: bool,
    /// The values of the literals at the solution found.
    solution: Option<Vec<u32>>,
    /// Index of each `LitBody::Class` literal by its class root for O(log L) lookup.
    lit_of_root: BTreeMap<usize, usize>,
    /// Class roots currently referenced by any orientation predicate in `predicate_units`.
    predicate_roots: BTreeSet<usize>,
}

/// Values of literals that cannot hold together while the units of `facts` are in.
#[derive(Clone, Debug)]
struct Nogood {
    lits: Vec<Tag>,
    facts: Vec<Tag>,
}

/// How many literals a nogood may have, and how many are kept: beyond these, learning helps less
/// than matching costs.
const NOGOOD_LITS: usize = 8;
const NOGOODS: usize = 4096;

/// A literal bound held in the simplex between searches, at the value the witness gives it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Held {
    /// A choice of a unit, by unit and index.
    Choice(usize, usize),
    /// The lowest (false) or highest point of a centre's set on an axis.
    Centre(usize, usize, bool),
    /// The link of a point of an object to its origin on an axis, the value the object's
    /// orientation.
    Link(usize, usize, PointId),
}

/// What a tentative unit changes, to undo.
struct Saved {
    classes: usize,
    touched: usize,
    centres_on: usize,
    choices: usize,
    predicate_units: usize,
    nogoods: usize,
    held: usize,
    kept: usize,
    checkpoint: [usize; 2],
    fixed_kept: usize,
    fixed_cp: [usize; 2],
}

/// The resolution of 8.5 in progress: units are taken in one by one ([`Resolver::add`]).
pub(crate) struct Resolver<'a> {
    trying: Option<(usize, usize)>,
    model: &'a Model,
    limits: Limits<'a>,
    sx: [Simplex<Tag>; 2],
    classes: OrientClasses,
    geometry: Geometry,
    /// The points that the units kept constrain, by axis (plan 5.1).
    touched: [BTreeSet<PointId>; 2],
    touched_trail: Vec<(usize, PointId)>,
    /// Per-object count of non-origin linked points currently in `touched[axis]`, and the set of
    /// oriented objects with count > 0 so [`Self::links`] is O(|linked|) instead of O(n).
    linked_touched_count: [Vec<usize>; 2],
    linked_candidates: [BTreeSet<usize>; 2],
    /// The centres of three or more points that the units kept constrain, by axis.
    centres_on: [BTreeSet<usize>; 2],
    centres_trail: Vec<(usize, usize)>,
    /// The choices of the units kept, by unit and index.
    choices: Vec<(usize, usize)>,
    /// Orientation predicates, including lists of codes and directed-pin facts.
    predicate_units: Vec<usize>,
    /// Number of active `predicate_units` referencing each object.
    predicate_object_count: Vec<usize>,
    nogoods: Vec<Nogood>,
    /// The units kept, in order.
    kept: Vec<usize>,
    /// The literals whose bounds the simplex holds, at their values: every literal open, at the
    /// value the witness gives it. A search that must change one asserts the literals node by
    /// node instead, from the bounds of the units kept, and holds them again after.
    held: BTreeMap<Held, u32>,
    held_trail: Vec<(Held, Option<u32>)>,
    /// Whether `geometry` matches `sx` on all previously touched points, so `update_geometry_quick`
    /// only needs to inspect simplex variables dirtied since the last sync.
    geometry_synced: bool,
    /// Active only during [`Self::alone`]: records indices mutated in `geometry` so they can be
    /// reset in O(Δ) instead of reallocating `Geometry::new(n)` per fact.
    track_geom: bool,
    geom_origin_changed: Vec<usize>,
    geom_orient_changed: Vec<usize>,
    /// Prefix of `kept` whose `fixed` bounds sit below `fixed_cp` with no `held` bounds beneath
    /// them, so [`Self::rebuild`] never needs to tear down and re-assert already-fixed facts.
    fixed_kept: usize,
    fixed_cp: [usize; 2],
    /// The nodes searched.
    pub(crate) nodes: u64,
    /// The units left undecided because their search went deeper than [`MAX_SEARCH_DEPTH`].
    pub(crate) too_deep: BTreeSet<usize>,
}

impl<'a> Resolver<'a> {
    /// A resolution with nothing taken in yet, every object at the origin with R0.
    pub(crate) fn new(cx: Cx<'_>, model: &'a Model, n_objects: usize, limits: Limits<'a>) -> Resolver<'a> {
        let mut sx = [Simplex::new(), Simplex::new()];
        for s in &mut sx {
            for _ in 0..model.vars.len() {
                s.new_var();
            }
            if let Limits::Caps(caps) = limits {
                s.set_pivot_limit(Some(caps.pivots));
            }
        }
        // the centres are defined from the start: the definitions restrict no point
        cx.required(|| {
            for c in 0..model.centres.len() {
                for (axis, s) in sx.iter_mut().enumerate() {
                    for b in model.centre_definition(c, axis) {
                        // a definition alone always has a solution
                        let _ = assert_bound(cx, s, &b, Tag::Def);
                    }
                }
            }
        });
        let base = [sx[0].checkpoint(), sx[1].checkpoint()];
        Resolver {
            trying: None,
            model,
            limits,
            sx,
            classes: OrientClasses::new(n_objects),
            geometry: Geometry::new(n_objects),
            touched: [BTreeSet::new(), BTreeSet::new()],
            touched_trail: Vec::new(),
            linked_touched_count: [vec![0; n_objects], vec![0; n_objects]],
            linked_candidates: [BTreeSet::new(), BTreeSet::new()],
            centres_on: [BTreeSet::new(), BTreeSet::new()],
            centres_trail: Vec::new(),
            choices: Vec::new(),
            predicate_units: Vec::new(),
            predicate_object_count: vec![0; n_objects],
            nogoods: Vec::new(),
            kept: Vec::new(),
            held: BTreeMap::new(),
            held_trail: Vec::new(),
            geometry_synced: true,
            track_geom: false,
            geom_origin_changed: Vec::new(),
            geom_orient_changed: Vec::new(),
            fixed_kept: 0,
            fixed_cp: base,
            nodes: 0,
            too_deep: BTreeSet::new(),
        }
    }

    /// Starts from a placement other than every object at the origin with R0: the witness of an
    /// earlier resolution, so that the facts it kept are taken in again without a check (step 1
    /// of the module). Only before the first unit is taken in.
    pub(crate) fn seed(&mut self, geometry: Geometry) {
        debug_assert!(self.kept.is_empty() && geometry.orient.len() == self.geometry.orient.len());
        self.geometry = geometry;
        self.geometry_synced = false;
    }

    /// The simplex of an axis, with the bounds of the units kept and of the literals held: the
    /// coordinates of a candidate are optimised over it (`crate::coords`).
    pub(crate) fn simplex_mut(&mut self, axis: usize) -> &mut Simplex<Tag> {
        &mut self.sx[axis]
    }

    /// The pivots of both simplexes.
    pub(crate) fn pivots(&self) -> u64 {
        self.sx[0].pivots() + self.sx[1].pivots()
    }

    /// The witness: it satisfies every unit kept.
    pub(crate) fn geometry(&self) -> &Geometry {
        &self.geometry
    }

    pub(crate) fn classes(&self) -> &OrientClasses {
        &self.classes
    }

    /// Takes a unit in (8.5), trying authored orientation alternatives in order.
    pub(crate) fn add(&mut self, cx: Cx<'_>, u: usize) -> Outcome {
        let count = match &self.model.units[u].orient {
            OrientEffect::FixOneOf { codes, .. } => codes.len(),
            OrientEffect::RelateOneOf { relations, .. } => relations.len(),
            _ => return self.add_at_witness(cx, u),
        };
        let mut reasons = BTreeSet::new();
        let mut stopped = false;
        for value in 0..count {
            let learned_before = self.nogoods.len();
            self.trying = Some((u, value));
            let outcome = self.add_at_witness(cx, u);
            // These explanations were proved under one alternative, not under the full list.
            self.nogoods.truncate(learned_before);
            self.trying = None;
            match outcome {
                Outcome::Kept => return Outcome::Kept,
                Outcome::Conflict(why) => reasons.extend(why),
                Outcome::Undecided => stopped = true,
            }
        }
        if stopped {
            Outcome::Undecided
        } else {
            Outcome::Conflict(reasons.into_iter().collect())
        }
    }

    /// Takes a fact at the current witness when possible, searching otherwise. Replaying a fact
    /// already verified at a seeded witness does not retry earlier alternatives of its list.
    pub(crate) fn add_at_witness(&mut self, cx: Cx<'_>, u: usize) -> Outcome {
        crate::profile::add(cx, "fact_add_calls", 1);
        crate::profile::checkpoint(cx);
        if self.holds(u) {
            let saved = self.save();
            if self.commit(cx, u).is_ok() && self.hold_new(cx, u).is_ok() {
                for &(axis, p) in &self.touched_trail[saved.touched..] {
                    self.sx[axis].mark_dirty(self.model.var(p));
                }
                self.kept.push(u);
                if self.held.is_empty() {
                    self.fixed_kept = self.kept.len();
                    self.fixed_cp = self.checkpoint();
                }
                return Outcome::Kept;
            }
            self.restore(saved);
        }
        self.decide(cx, u)
    }

    /// Checks a unit on its own (the draft 0.3, 8.5, facts that contradict themselves): takes it in
    /// as [`Self::add`] does, every value of the literals it opens tried, then undoes it, so that
    /// the resolution is again as [`Resolver::new`] made it, every object at the origin with R0.
    /// Kept when the unit has a solution alone, a conflict, which names no other unit, when it has
    /// none, undecided when its check did not finish. Only while nothing is taken in.
    pub(crate) fn alone(&mut self, cx: Cx<'_>, u: usize) -> Outcome {
        crate::profile::add(cx, "individual_checks", 1);
        crate::profile::checkpoint(cx);
        debug_assert!(self.kept.is_empty() && self.held.is_empty());
        let saved = self.save();
        self.track_geom = true;
        let outcome = self.add(cx, u);
        self.track_geom = false;
        self.restore(saved);
        for k in self.geom_origin_changed.drain(..) {
            self.geometry.origin[k] = [Q::zero(), Q::zero()];
        }
        for k in self.geom_orient_changed.drain(..) {
            self.geometry.orient[k] = Orient::R0;
        }
        self.sx[0].drain_dirty();
        self.sx[1].drain_dirty();
        self.geometry_synced = true;
        outcome
    }

    /// Whether the witness satisfies a unit: its orientations, its bounds, and for each choice
    /// the bounds of one of its values.
    pub(crate) fn holds(&self, u: usize) -> bool {
        let unit = &self.model.units[u];
        let ori = &self.geometry.orient;
        let oriented = match &unit.orient {
            OrientEffect::None => true,
            OrientEffect::Pins { .. } | OrientEffect::FixOneOf { .. } | OrientEffect::RelateOneOf { .. } => {
                self.predicate_holds(u, |object| ori[object])
            }
            OrientEffect::Fix { object, code } => ori.get(*object) == Some(code),
            OrientEffect::Relate { relation, from, to } => relation_holds(ori, *relation, from, to),
        };
        let holds = |b: &Bound| b.holds(|v| self.geometry.var_value(self.model, v, b.axis));
        oriented
            && unit.fixed.iter().all(holds)
            && unit.choices.iter().all(|c| c.values.iter().any(|bounds| bounds.iter().all(holds)))
    }

    fn save(&self) -> Saved {
        Saved {
            classes: self.classes.mark(),
            touched: self.touched_trail.len(),
            centres_on: self.centres_trail.len(),
            choices: self.choices.len(),
            predicate_units: self.predicate_units.len(),
            nogoods: self.nogoods.len(),
            held: self.held_trail.len(),
            kept: self.kept.len(),
            checkpoint: self.checkpoint(),
            fixed_kept: self.fixed_kept,
            fixed_cp: self.fixed_cp,
        }
    }

    /// Undoes a tentative unit. When a search has rebuilt the bounds since, they are to be rebuilt
    /// again ([`Self::rebuild`]).
    fn restore(&mut self, saved: Saved) {
        self.backtrack(saved.checkpoint);
        self.classes.rollback(saved.classes);
        while self.touched_trail.len() > saved.touched {
            let (axis, p) = self.touched_trail.pop().expect("touched trail");
            self.touched[axis].remove(&p);
            let info = &self.model.points[&p];
            if let Some(k) = info.object {
                if self.model.oriented[k]
                    && self.model.origin_point[k].is_some_and(|origin| origin != p)
                    && info.linked(axis)
                {
                    let c = &mut self.linked_touched_count[axis][k];
                    *c -= 1;
                    if *c == 0 {
                        self.linked_candidates[axis].remove(&k);
                    }
                }
            }
        }
        while self.centres_trail.len() > saved.centres_on {
            let (axis, c) = self.centres_trail.pop().expect("centres trail");
            self.centres_on[axis].remove(&c);
        }
        self.choices.truncate(saved.choices);
        while self.predicate_units.len() > saved.predicate_units {
            let unit = self.predicate_units.pop().expect("predicate unit");
            for object in self.model.units[unit].orient.predicate_objects() {
                if let Some(c) = self.predicate_object_count.get_mut(object) {
                    *c -= 1;
                }
            }
        }
        self.nogoods.truncate(saved.nogoods);
        while self.held_trail.len() > saved.held {
            let (h, old) = self.held_trail.pop().expect("held trail");
            match old {
                Some(v) => {
                    self.held.insert(h, v);
                }
                None => {
                    self.held.remove(&h);
                }
            }
        }
        self.kept.truncate(saved.kept);
        self.fixed_kept = saved.fixed_kept;
        self.fixed_cp = saved.fixed_cp;
        self.geometry_synced = false;
    }

    fn insert_held(&mut self, h: Held, v: u32) {
        let old = self.held.insert(h, v);
        self.held_trail.push((h, old));
    }

    fn replace_held(&mut self, next: BTreeMap<Held, u32>) {
        let removed: Vec<(Held, u32)> =
            self.held.iter().filter(|(h, _)| !next.contains_key(h)).map(|(&h, &v)| (h, v)).collect();
        for (h, old) in removed {
            self.held.remove(&h);
            self.held_trail.push((h, Some(old)));
        }
        for (h, v) in next {
            if self.held.get(&h) != Some(&v) {
                self.insert_held(h, v);
            }
        }
    }

    /// The bounds in the simplex made again from the units kept, then those of `extra`, and, with
    /// `held`, those of the literals held. The bounds of `extra` may contradict those of the units
    /// kept at once: that conflict is given.
    fn rebuild(&mut self, cx: Cx<'_>, extra: Option<usize>, held: bool) -> Result<(), Failure<Tag>> {
        self.backtrack(self.fixed_cp);
        let model = self.model;
        cx.required(|| {
            for i in self.fixed_kept..self.kept.len() {
                let u = self.kept[i];
                for b in &model.units[u].fixed {
                    let r = assert_bound(cx, &mut self.sx[b.axis], b, Tag::Fact(u));
                    debug_assert!(r.is_ok(), "the units kept hold together");
                }
            }
        });
        if extra.is_none() {
            self.fixed_kept = self.kept.len();
            self.fixed_cp = self.checkpoint();
        }
        if let Some(u) = extra {
            for b in &model.units[u].fixed {
                assert_bound(cx, &mut self.sx[b.axis], b, Tag::Fact(u))?;
            }
        }
        if held {
            let entries: Vec<(Held, u32)> = self.held.iter().map(|(h, v)| (*h, *v)).collect();
            cx.required(|| {
                for (h, v) in entries {
                    for (b, tag) in self.held_bounds(h, v) {
                        let r = assert_bound(cx, &mut self.sx[b.axis], &b, tag);
                        debug_assert!(r.is_ok(), "the literals held hold with the units kept");
                    }
                }
            });
        }
        Ok(())
    }

    /// The bounds of a literal held at a value, with their tags.
    fn held_bounds(&self, h: Held, v: u32) -> Vec<(Bound, Tag)> {
        let model = self.model;
        match h {
            Held::Choice(unit, idx) => {
                let c = &model.units[unit].choices[idx];
                c.values[v as usize].iter().map(|b| (b.clone(), Tag::Lit(c.key, v))).collect()
            }
            Held::Centre(c, axis, high) => {
                let key = if high { LitKey::CentreHi(c, axis as u8) } else { LitKey::CentreLo(c, axis as u8) };
                vec![(model.centre_extreme(c, axis, high, v as usize), Tag::Lit(key, v))]
            }
            Held::Link(k, axis, p) => {
                let (Some(origin), Some(local)) =
                    (model.origin_point[k], model.points[&p].local_for(from_index(v as u8)))
                else {
                    return Vec::new();
                };
                let c = turned(from_index(v as u8), local, axis);
                let expr = LinExpr::diff(model.var(p), model.var(origin));
                vec![(Bound { axis, expr, lo: Some(c.clone()), hi: Some(c) }, Tag::Ori(k, v as u8))]
            }
        }
    }

    /// Holds the literals that a unit just put in opens: its choices, the extremes of the centres
    /// it constrains, the links of the objects whose orientation now matters; each at the value
    /// the witness gives it.
    fn hold_new(&mut self, cx: Cx<'_>, u: usize) -> Result<(), Failure<Tag>> {
        let model = self.model;
        let unit = &model.units[u];
        let mut new: Vec<(Held, u32)> = Vec::new();
        for (idx, c) in unit.choices.iter().enumerate() {
            new.push((Held::Choice(u, idx), self.choice_default(&c.kind) as u32));
        }
        for axis in 0..2 {
            for &c in &unit.centres[axis] {
                let values: Vec<Q> =
                    model.centres[c].members.iter().map(|p| self.geometry.value(model, *p, axis)).collect();
                for high in [false, true] {
                    new.push((Held::Centre(c, axis, high), extreme(&values, high) as u32));
                }
            }
            // the objects whose points it reaches, and the main objects of those drawn at a point
            let mut objects = BTreeSet::new();
            for p in &unit.touched[axis] {
                let mut point = Some(*p);
                for _ in 0..MAX_DEPTH {
                    let Some(k) = point.and_then(|p| model.points[&p].object_on(axis)) else { break };
                    objects.insert(k);
                    point = if model.own[k] { None } else { model.origin_point[k] };
                }
                // the chain ended, not the count
                debug_assert!(
                    point.and_then(|p| model.points[&p].object_on(axis)).is_none(),
                    "a point follows more than {MAX_DEPTH} objects"
                );
            }
            for k in objects {
                for link in self.object_links(k, axis) {
                    new.push((Held::Link(k, axis, link), u32::from(index(self.geometry.orient[k]))));
                }
            }
        }
        for (h, v) in new {
            if self.held.contains_key(&h) {
                continue;
            }
            for (b, tag) in self.held_bounds(h, v) {
                assert_bound(cx, &mut self.sx[b.axis], &b, tag)?;
            }
            self.insert_held(h, v);
        }
        Ok(())
    }

    /// The points of an object linked to its origin on an axis: none unless the object has an
    /// orientation and the units reach two of its points on that axis, its origin counted as one
    /// (plan 5.1); then each point of it reached but its origin.
    fn object_links(&self, k: usize, axis: usize) -> Vec<PointId> {
        let model = self.model;
        let Some(origin) = model.origin_point[k] else { return Vec::new() };
        if !model.oriented[k] {
            return Vec::new();
        }
        let points: Vec<PointId> = model.object_points[k]
            .iter()
            .copied()
            .filter(|p| *p != origin && self.touched[axis].contains(p) && model.points[p].linked(axis))
            .collect();
        if points.len() + usize::from(self.touched[axis].contains(&origin)) < 2 {
            return Vec::new();
        }
        points
    }

    fn checkpoint(&self) -> [usize; 2] {
        [self.sx[0].checkpoint(), self.sx[1].checkpoint()]
    }

    fn backtrack(&mut self, cp: [usize; 2]) {
        self.sx[0].backtrack(cp[0]);
        self.sx[1].backtrack(cp[1]);
    }

    /// Puts a unit in: its orientations into the classes, its points among those reached, its
    /// choices among the literals, and last its bounds into the simplex. A conflict found on the
    /// way gives the tags of what it involves: the facts of a cycle of orientations, or the bounds
    /// that the unit's contradict at once, which may be those of a literal held.
    fn commit(&mut self, cx: Cx<'_>, u: usize) -> Result<(), Failure<Tag>> {
        let model = self.model;
        let unit = &model.units[u];
        self.apply_orient(u)
            .map_err(|facts| Failure::Conflict(facts.into_iter().map(Tag::Fact).collect::<Vec<_>>()))?;
        for axis in 0..2 {
            for &p in &unit.touched[axis] {
                self.touch(p, axis);
            }
            for &c in &unit.centres[axis] {
                if self.centres_on[axis].insert(c) {
                    self.centres_trail.push((axis, c));
                }
            }
        }
        self.choices.extend((0..unit.choices.len()).map(|c| (u, c)));
        for b in &unit.fixed {
            assert_bound(cx, &mut self.sx[b.axis], b, Tag::Fact(u))?;
        }
        Ok(())
    }

    /// ORIENT and ORIENT-RELATION into the classes (11.2, 14.9).
    fn apply_orient(&mut self, u: usize) -> Result<(), Vec<usize>> {
        let n = self.geometry.orient.len();
        match &self.model.units[u].orient {
            OrientEffect::None => Ok(()),
            OrientEffect::Pins { .. } | OrientEffect::FixOneOf { .. } | OrientEffect::RelateOneOf { .. } => {
                self.predicate_units.push(u);
                for object in self.model.units[u].orient.predicate_objects() {
                    if let Some(c) = self.predicate_object_count.get_mut(object) {
                        *c += 1;
                    }
                }
                Ok(())
            }
            OrientEffect::Fix { object, code } if *object < n => self.classes.fix(*object, *code, u),
            OrientEffect::Fix { .. } => Ok(()),
            OrientEffect::Relate { relation, from, to } => {
                let from: Vec<usize> = from.iter().copied().filter(|&k| k < n).collect();
                let to: Vec<usize> = to.iter().copied().filter(|&k| k < n).collect();
                // a side that is empty: it holds trivially (14.9)
                let (Some(&a), Some(&b)) = (from.first(), to.first()) else { return Ok(()) };
                for &k in &from[1..] {
                    self.classes.relate(a, k, Orient::R0, u)?;
                }
                for &k in &to[1..] {
                    self.classes.relate(b, k, Orient::R0, u)?;
                }
                self.classes.relate(a, b, *relation, u)
            }
        }
    }

    /// Marks a point reached on an axis. A point of an object drawn at its main object's point
    /// (12.1) reaches that point too, so that the object's orientation matters with it.
    fn touch(&mut self, p: PointId, axis: usize) {
        if !self.touched[axis].insert(p) {
            return;
        }
        self.touched_trail.push((axis, p));
        let info = &self.model.points[&p];
        if let Some(k) = info.object {
            if self.model.oriented[k]
                && self.model.origin_point[k].is_some_and(|origin| origin != p)
                && info.linked(axis)
            {
                let c = &mut self.linked_touched_count[axis][k];
                if *c == 0 {
                    self.linked_candidates[axis].insert(k);
                }
                *c += 1;
            }
        }
        if let Some(k) = info.object_on(axis) {
            if let Some(o) = self.model.origin_point[k] {
                if o != p && !self.model.own[k] {
                    self.touch(o, axis);
                }
            }
        }
    }

    /// Takes a unit in that the witness does not satisfy (step 2 of the module). First quickly:
    /// the literals held at the witness's values and the new ones too, and one check; when the
    /// conflict names a literal, a search, which may change any. Undecided when the time is out
    /// before or during the check, or a cap runs out.
    fn decide(&mut self, cx: Cx<'_>, u: usize) -> Outcome {
        crate::profile::add(cx, "fact_checks", 1);
        if self.limits.out_of_time(cx) {
            return Outcome::Undecided;
        }
        let saved = self.save();
        // a unit that changes the classes may change orientations the links hold: it searches,
        // unless it only fixes a singleton class that has neither active links nor predicates
        let mut quick_orient: Option<(usize, Orient)> = None;
        let mut quickly = match &self.model.units[u].orient {
            OrientEffect::None => true,
            OrientEffect::Fix { object, code }
                if *object < self.geometry.orient.len()
                    && self.limits.nodes() > 0
                    && self.model.units[u].fixed.is_empty()
                    && self.model.units[u].choices.is_empty()
                    && self.classes.is_singleton(*object)
                    && self.predicate_object_count[*object] == 0
                    && self.object_links(*object, 0).is_empty()
                    && self.object_links(*object, 1).is_empty() =>
            {
                quick_orient = Some((*object, *code));
                true
            }
            _ => false,
        };
        match self.commit(cx, u) {
            Ok(()) => {}
            // its bounds contradict a literal held: the search may change the literal
            Err(Failure::Conflict(tags)) if names_literal(&tags) => quickly = false,
            Err(Failure::Conflict(tags)) => {
                self.restore(saved);
                return Outcome::Conflict(facts_of(&tags, u));
            }
            Err(_) => {
                self.restore(saved);
                return Outcome::Undecided;
            }
        }
        if quickly {
            if quick_orient.is_some() && self.limits.out_of_time(cx) {
                self.restore(saved);
                return Outcome::Undecided;
            }
            self.nodes += 1;
            crate::profile::add(cx, "resolve_nodes", 1);
            let quick = match self.hold_new(cx, u) {
                Ok(()) => self.check(cx),
                Err(err) => Err(err),
            };
            match quick {
                Ok(()) => {
                    if let Some((object, code)) = quick_orient {
                        if self.geometry_synced {
                            self.set_orient(object, code);
                            self.update_dirty_origins(saved.touched, &[object]);
                        } else {
                            self.update_geometry(&[], &[], saved.touched);
                        }
                    } else {
                        self.update_geometry_quick(saved.touched);
                    }
                    self.kept.push(u);
                    if self.held.is_empty() {
                        self.fixed_kept = self.kept.len();
                        self.fixed_cp = self.checkpoint();
                    }
                    return Outcome::Kept;
                }
                Err(Failure::Conflict(tags)) if !names_literal(&tags) => {
                    self.restore(saved);
                    return Outcome::Conflict(facts_of(&tags, u));
                }
                Err(Failure::Conflict(_)) => {}
                Err(_) => {
                    self.restore(saved);
                    return Outcome::Undecided;
                }
            }
        }
        match self.rebuild(cx, Some(u), false) {
            Ok(()) => {}
            Err(Failure::Conflict(tags)) => {
                self.restore(saved);
                let _ = self.rebuild(cx, None, true);
                return Outcome::Conflict(facts_of(&tags, u));
            }
            Err(_) => {
                self.restore(saved);
                let _ = self.rebuild(cx, None, true);
                return Outcome::Undecided;
            }
        }
        let cp = self.checkpoint();
        let lits = self.literals(u);
        let lit_of_root: BTreeMap<usize, usize> = lits
            .iter()
            .enumerate()
            .filter_map(|(i, lit)| match lit.body {
                LitBody::Class { root, .. } => Some((root, i)),
                _ => None,
            })
            .collect();
        let mut predicate_roots = BTreeSet::new();
        for &unit in &self.predicate_units {
            for object in self.model.units[unit].orient.predicate_objects() {
                predicate_roots.insert(self.classes.find(object).0);
            }
        }
        let mut search = Search {
            nodes: 0,
            limit: self.limits.nodes(),
            too_deep: false,
            solution: None,
            lit_of_root,
            predicate_roots,
        };
        let result = self.node(cx, &lits, &mut Vec::new(), &mut search);
        self.nodes += search.nodes;
        match result {
            Node::Sat => {
                let values = search.solution.take().unwrap_or_default();
                self.update_geometry(&lits, &values, saved.touched);
                self.backtrack(cp);
                self.replace_held(held_from(&lits, &values));
                self.kept.push(u);
                let _ = self.rebuild(cx, None, true);
                Outcome::Kept
            }
            Node::Conflict(tags) => {
                self.restore(saved);
                let _ = self.rebuild(cx, None, true);
                Outcome::Conflict(facts_of(&tags, u))
            }
            Node::Stopped => {
                self.restore(saved);
                let _ = self.rebuild(cx, None, true);
                if search.too_deep {
                    self.too_deep.insert(u);
                }
                Outcome::Undecided
            }
        }
    }

    /// The literals open while `u` is taken in: the choices of `u`, then those of the units kept,
    /// the extremes of the centres constrained, and the orientations that matter.
    fn literals(&self, u: usize) -> Vec<Lit> {
        let mut out = Vec::new();
        let mut order: Vec<(usize, usize)> = self.choices.iter().copied().filter(|(v, _)| *v == u).collect();
        order.extend(self.choices.iter().copied().filter(|(v, _)| *v != u));
        for (unit, choice) in order {
            let c = &self.model.units[unit].choices[choice];
            let default = match self.held.get(&Held::Choice(unit, choice)) {
                Some(v) => *v,
                None => self.choice_default(&c.kind) as u32,
            };
            out.push(Lit {
                key: c.key,
                default,
                defaults: Vec::new(),
                count: c.values.len(),
                body: LitBody::Choice { unit, choice },
                preferred: Vec::new(),
            });
        }
        for axis in 0..2 {
            for &c in &self.centres_on[axis] {
                let members = &self.model.centres[c].members;
                let values: Vec<Q> = members.iter().map(|p| self.geometry.value(self.model, *p, axis)).collect();
                for high in [false, true] {
                    let pick = match self.held.get(&Held::Centre(c, axis, high)) {
                        Some(v) => *v,
                        None => extreme(&values, high) as u32,
                    };
                    let key = if high { LitKey::CentreHi(c, axis as u8) } else { LitKey::CentreLo(c, axis as u8) };
                    out.push(Lit {
                        key,
                        default: pick,
                        defaults: Vec::new(),
                        count: members.len(),
                        body: LitBody::Centre { centre: c, axis, high },
                        preferred: Vec::new(),
                    });
                }
            }
        }
        for (root, links) in self.links() {
            // the witness gives a class a value it allows
            let (default, count) = match self.classes.fixed(root) {
                Some(f) => (u32::from(index(f.value)), 1),
                None => (u32::from(index(self.geometry.orient[root])), 8),
            };
            let preferred = self.preferred_orientations(u, root);
            let default = preferred.first().copied().unwrap_or(default);
            out.push(Lit {
                key: LitKey::Class(root),
                default,
                defaults: Vec::new(),
                count,
                body: LitBody::Class { root, links },
                preferred,
            });
        }
        for lit in &mut out {
            lit.defaults = self.lit_bounds(lit, lit.default);
        }
        out
    }

    /// Authored list order, expressed in the frame of a free orientation class.
    fn preferred_orientations(&self, unit: usize, root: usize) -> Vec<u32> {
        if self.classes.fixed(root).is_some() {
            return Vec::new();
        }
        let values: Vec<Orient> = match &self.model.units[unit].orient {
            OrientEffect::FixOneOf { object, codes } => {
                let (r, label) = self.classes.find(*object);
                if r != root {
                    return Vec::new();
                }
                codes
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| self.trying.is_none_or(|(u, v)| u != unit || v == *i))
                    .map(|(_, code)| code.then(inverse(label)))
                    .collect()
            }
            OrientEffect::RelateOneOf { from, to, relations } => {
                let (Some(&a), Some(&b)) = (from.first(), to.first()) else { return Vec::new() };
                let (ra, ga) = self.classes.find(a);
                let (rb, gb) = self.classes.find(b);
                if ra == rb {
                    return Vec::new();
                }
                if self.classes.fixed(rb).is_none() {
                    if root != rb {
                        return Vec::new();
                    }
                    relations
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| self.trying.is_none_or(|(u, v)| u != unit || v == *i))
                        .map(|(_, r)| self.geometry.orient[a].then(*r).then(inverse(gb)))
                        .collect()
                } else {
                    if root != ra {
                        return Vec::new();
                    }
                    relations
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| self.trying.is_none_or(|(u, v)| u != unit || v == *i))
                        .map(|(_, r)| self.geometry.orient[b].then(inverse(*r)).then(inverse(ga)))
                        .collect()
                }
            }
            _ => return Vec::new(),
        };
        values.into_iter().map(|v| u32::from(index(v))).collect()
    }

    /// The values of a literal to try, its default first. For an orientation, the values its class
    /// allows, one of each group that gives every link of the class the same constants: those
    /// make the same bounds.
    fn values(&self, lit: &Lit, search: &Search) -> Vec<u32> {
        let LitBody::Class { root, links } = &lit.body else {
            return first(lit.default as usize, lit.count);
        };
        let domain: Vec<u32> = match self.classes.fixed(*root) {
            Some(f) => vec![u32::from(index(f.value))],
            None => (0..8).collect(),
        };
        let mut ordered: Vec<u32> = domain.iter().copied().filter(|&v| v == lit.default).collect();
        for &v in lit.preferred.iter().chain(&domain) {
            if domain.contains(&v) && !ordered.contains(&v) {
                ordered.push(v);
            }
        }
        // Coordinate-equivalent values can have different pin directions. Keep each value
        // when an orientation predicate reaches this class, even if it has no coordinate links.
        if search.predicate_roots.contains(root) {
            return ordered;
        }
        let mut values = Vec::new();
        let mut seen: Vec<Vec<Q>> = Vec::new();
        for v in ordered {
            let o = from_index(v as u8);
            let signature: Vec<Q> =
                links.iter().map(|l| turned(o.then(l.label), l.local_for(o.then(l.label)), l.axis)).collect();
            if !seen.contains(&signature) {
                seen.push(signature);
                values.push(v);
            }
        }
        values
    }

    /// The value of a choice that the witness comes closest to.
    fn choice_default(&self, kind: &ChoiceKind) -> usize {
        let value = |p: &PointId, axis: usize| self.geometry.value(self.model, *p, axis);
        match kind {
            ChoiceKind::Order { axis, members } => {
                let first = members.first().map(|p| value(p, *axis));
                let last = members.last().map(|p| value(p, *axis));
                usize::from(last < first)
            }
            ChoiceKind::Side { axis, from, to } => {
                let (a, b) =
                    (self.geometry.extent(self.model, from, *axis), self.geometry.extent(self.model, to, *axis));
                // gap 0 = min(to) − max(from), gap 1 = min(from) − max(to)
                usize::from(&a.0 - &b.1 > &b.0 - &a.1)
            }
            // the solver's own alternatives: the one it prefers
            ChoiceKind::Ranked => 0,
            ChoiceKind::Pair { axis, gap, pairs } => {
                // the pair with the smallest gap
                let gap_of = |(a, b): &(PointId, PointId)| {
                    if *gap == 0 {
                        value(b, *axis) - value(a, *axis)
                    } else {
                        value(a, *axis) - value(b, *axis)
                    }
                };
                let gaps: Vec<Q> = pairs.iter().map(gap_of).collect();
                extreme(&gaps, false)
            }
        }
    }

    /// The links of the pins whose orientation matters ([`Self::object_links`]), by the root of
    /// their class.
    fn links(&self) -> BTreeMap<usize, Vec<ClassLink>> {
        let model = self.model;
        let mut out: BTreeMap<usize, Vec<ClassLink>> = BTreeMap::new();
        for &unit in &self.predicate_units {
            for object in self.model.units[unit].orient.predicate_objects() {
                out.entry(self.classes.find(object).0).or_default();
            }
        }
        for &k in self.linked_candidates[0].union(&self.linked_candidates[1]) {
            for axis in 0..2 {
                if !self.linked_candidates[axis].contains(&k) {
                    continue;
                }
                let points = self.object_links(k, axis);
                let (Some(origin), false) = (model.origin_point[k], points.is_empty()) else { continue };
                let base = model.var(origin);
                let (root, label) = self.classes.find(k);
                for p in points {
                    let info = &model.points[&p];
                    out.entry(root).or_default().push(ClassLink {
                        object: k,
                        label,
                        axis,
                        id: p,
                        point: info.var,
                        base,
                        local: info.local.clone().unwrap_or_default(),
                        alternate_local: info.alternate_local.clone(),
                    });
                }
            }
        }
        out
    }

    /// The bounds of a literal at a value, with their tags.
    fn lit_bounds(&self, lit: &Lit, v: u32) -> Vec<(Bound, Tag)> {
        match &lit.body {
            LitBody::Choice { unit, choice } => self.model.units[*unit].choices[*choice].values[v as usize]
                .iter()
                .map(|b| (b.clone(), Tag::Lit(lit.key, v)))
                .collect(),
            LitBody::Centre { centre, axis, high } => {
                vec![(self.model.centre_extreme(*centre, *axis, *high, v as usize), Tag::Lit(lit.key, v))]
            }
            LitBody::Class { links, .. } => links
                .iter()
                .map(|l| {
                    let o = from_index(v as u8).then(l.label);
                    let c = turned(o, l.local_for(o), l.axis);
                    let b =
                        Bound { axis: l.axis, expr: LinExpr::diff(l.point, l.base), lo: Some(c.clone()), hi: Some(c) };
                    (b, Tag::Ori(l.object, index(o)))
                })
                .collect(),
        }
    }

    /// Whether a tag is one of the literal's.
    fn owns(&self, lit: &Lit, tag: &Tag) -> bool {
        match (tag, &lit.body) {
            (Tag::Lit(key, _), _) => *key == lit.key,
            (Tag::Ori(k, _), LitBody::Class { root, .. }) => self.classes.find(*k).0 == *root,
            _ => false,
        }
    }

    /// What makes the values of a literal the only ones: its unit for a choice; nothing for a
    /// centre, whose set has a lowest and a highest point whatever the facts; for an orientation,
    /// the ORIENT-RELATIONs from the objects `involved` to the root of the class, and the ORIENT
    /// that fixes it.
    fn reason(&self, lit: &Lit, involved: &BTreeSet<usize>) -> Vec<Tag> {
        match &lit.body {
            LitBody::Choice { unit, .. } => vec![Tag::Fact(*unit)],
            LitBody::Centre { .. } => Vec::new(),
            LitBody::Class { root, .. } => {
                let mut facts = BTreeSet::new();
                for &k in involved {
                    facts.extend(self.classes.path_to_root(k));
                }
                if let Some(f) = self.classes.fixed(*root) {
                    facts.extend(self.classes.path_to_root(f.node));
                    facts.insert(f.fact);
                }
                facts.into_iter().map(Tag::Fact).collect()
            }
        }
    }

    /// One node of the search: the literals in `decided` hold their values; the others take the
    /// witness's (see the module).
    fn node(&mut self, cx: Cx<'_>, lits: &[Lit], decided: &mut Vec<(usize, u32)>, search: &mut Search) -> Node {
        if decided.len() >= MAX_SEARCH_DEPTH {
            search.too_deep = true;
            return Node::Stopped;
        }
        if search.nodes >= search.limit || self.limits.out_of_time(cx) {
            return Node::Stopped;
        }
        search.nodes += 1;
        crate::profile::add(cx, "resolve_nodes", 1);
        crate::profile::checkpoint(cx);
        let cp = self.checkpoint();
        let mut conflict = self.orientation_conflict(lits, decided, search);
        'assert: for (i, lit) in lits.iter().enumerate() {
            if conflict.is_some() {
                break;
            }
            if decided.iter().any(|(j, _)| *j == i) {
                continue;
            }
            for (b, tag) in &lit.defaults {
                match assert_bound(cx, &mut self.sx[b.axis], b, *tag) {
                    Ok(()) => {}
                    Err(Failure::Conflict(tags)) => {
                        conflict = Some(tags);
                        break 'assert;
                    }
                    Err(_) => {
                        self.backtrack(cp);
                        return Node::Stopped;
                    }
                }
            }
        }
        if conflict.is_none() {
            match self.check(cx) {
                Ok(()) => {
                    let values = (0..lits.len())
                        .map(|i| decided.iter().find(|(j, _)| *j == i).map_or(lits[i].default, |(_, v)| *v))
                        .collect();
                    search.solution = Some(values);
                    self.backtrack(cp);
                    crate::profile::add(cx, "feasible_leaves", 1);
                    return Node::Sat;
                }
                Err(Failure::Conflict(tags)) => conflict = Some(tags),
                Err(_) => {
                    self.backtrack(cp);
                    return Node::Stopped;
                }
            }
        }
        self.backtrack(cp);
        let explanation: Vec<Tag> = conflict.unwrap_or_default().into_iter().filter(|t| *t != Tag::Def).collect();
        let open = (0..lits.len())
            .filter(|i| !decided.iter().any(|(j, _)| j == i) && explanation.iter().any(|t| self.owns(&lits[*i], t)));
        // the literal with the fewest values first, then the first
        let Some(i) = open.min_by_key(|&i| (lits[i].count, i)) else {
            return Node::Conflict(explanation);
        };
        let lit = &lits[i];
        let mut union: BTreeSet<Tag> = BTreeSet::new();
        let mut involved: BTreeSet<usize> = BTreeSet::new();
        for v in self.values(lit, search) {
            crate::profile::add(cx, "branch_attempts", 1);
            let result = if let Some(n) = self.pruned(lits, decided, (i, v)) {
                Node::Conflict(self.nogoods[n].lits.iter().chain(&self.nogoods[n].facts).copied().collect())
            } else {
                let cp = self.checkpoint();
                let mut result = None;
                for (b, tag) in self.lit_bounds(lit, v) {
                    match assert_bound(cx, &mut self.sx[b.axis], &b, tag) {
                        Ok(()) => {}
                        Err(Failure::Conflict(tags)) => {
                            result = Some(Node::Conflict(tags.into_iter().filter(|t| *t != Tag::Def).collect()));
                            break;
                        }
                        Err(_) => {
                            result = Some(Node::Stopped);
                            break;
                        }
                    }
                }
                let result = result.unwrap_or_else(|| {
                    crate::profile::add(cx, "branches", 1);
                    decided.push((i, v));
                    let r = self.node(cx, lits, decided, search);
                    decided.pop();
                    r
                });
                self.backtrack(cp);
                result
            };
            match result {
                Node::Conflict(tags) => {
                    if !tags.iter().any(|t| self.owns(lit, t)) {
                        // the literal does not matter to this conflict: neither do its other values
                        return Node::Conflict(tags);
                    }
                    for t in tags {
                        if self.owns(lit, &t) {
                            if let Tag::Ori(k, _) = t {
                                involved.insert(k);
                            }
                        } else {
                            union.insert(t);
                        }
                    }
                }
                other => return other,
            }
        }
        union.extend(self.reason(lit, &involved));
        let union: Vec<Tag> = union.into_iter().collect();
        self.learn(&union);
        Node::Conflict(union)
    }

    fn predicate_holds(&self, unit: usize, orientation: impl Fn(usize) -> Orient) -> bool {
        let effect = &self.model.units[unit].orient;
        if let Some((_, value)) = self.trying.filter(|(u, _)| *u == unit) {
            return match effect {
                OrientEffect::FixOneOf { object, codes } => orientation(*object) == codes[value],
                OrientEffect::RelateOneOf { from, to, relations } => {
                    from.iter().all(|a| to.iter().all(|b| orientation(*b) == orientation(*a).then(relations[value])))
                }
                _ => effect.predicate_holds(orientation),
            };
        }
        effect.predicate_holds(orientation)
    }

    /// Rejects an orientation assignment when an orientation predicate does not hold.
    fn orientation_conflict(&self, lits: &[Lit], decided: &[(usize, u32)], search: &Search) -> Option<Vec<Tag>> {
        let orientation = |object: usize| {
            let (root, label) = self.classes.find(object);
            let value = search
                .lit_of_root
                .get(&root)
                .map(|&i| from_index(decided.iter().find(|(j, _)| *j == i).map_or(lits[i].default, |(_, v)| *v) as u8))
                .or_else(|| self.classes.fixed(root).map(|fixed| fixed.value))
                .unwrap_or(self.geometry.orient[root]);
            value.then(label)
        };
        for &unit in &self.predicate_units {
            let effect = &self.model.units[unit].orient;
            if !self.predicate_holds(unit, orientation) {
                let mut tags = vec![Tag::Fact(unit)];
                tags.extend(
                    effect.predicate_objects().iter().map(|object| Tag::Ori(*object, index(orientation(*object)))),
                );
                return Some(tags);
            }
        }
        None
    }

    /// Checks both axes; when the resolution has a time limit, a check stops once it is out.
    fn check(&mut self, cx: Cx<'_>) -> Result<(), Failure<Tag>> {
        let limits = self.limits;
        let out_of_time = move || limits.out_of_time(cx);
        self.sx[0].check_until(cx, &out_of_time)?;
        self.sx[1].check_until(cx, &out_of_time)
    }

    /// A nogood that the literals decided and `extra` match, by index.
    fn pruned(&self, lits: &[Lit], decided: &[(usize, u32)], extra: (usize, u32)) -> Option<usize> {
        self.nogoods.iter().position(|ng| ng.lits.iter().all(|t| self.assigned(lits, decided, extra, t)))
    }

    /// Whether the literals decided and `extra` give a literal tag its value.
    fn assigned(&self, lits: &[Lit], decided: &[(usize, u32)], extra: (usize, u32), tag: &Tag) -> bool {
        let mut values = decided.iter().copied().chain(std::iter::once(extra));
        match tag {
            Tag::Lit(key, value) => values.any(|(j, w)| lits[j].key == *key && w == *value),
            Tag::Ori(k, o) => {
                let (r, g) = self.classes.find(*k);
                values.any(|(j, w)| {
                    matches!(lits[j].body, LitBody::Class { root, .. } if root == r)
                        && index(from_index(w as u8).then(g)) == *o
                })
            }
            Tag::Def | Tag::Fact(_) => true,
        }
    }

    /// Keeps an explanation that names literals as a nogood.
    fn learn(&mut self, explanation: &[Tag]) {
        let (lits, facts): (Vec<Tag>, Vec<Tag>) =
            explanation.iter().partition(|t| matches!(t, Tag::Lit(..) | Tag::Ori(..)));
        if !lits.is_empty() && lits.len() <= NOGOOD_LITS && self.nogoods.len() < NOGOODS {
            self.nogoods.push(Nogood { lits, facts });
        }
    }

    fn set_origin(&mut self, k: usize, axis: usize, value: Q) {
        self.geometry.origin[k][axis] = value;
        if self.track_geom {
            self.geom_origin_changed.push(k);
        }
    }

    fn set_orient(&mut self, k: usize, value: Orient) {
        if self.geometry.orient[k] != value {
            self.geometry.orient[k] = value;
            if self.track_geom {
                self.geom_orient_changed.push(k);
            }
        }
    }

    /// Incremental witness sync for the quick path where orientations are unchanged and `geometry`
    /// already matched `sx` on previously touched points.
    fn update_geometry_quick(&mut self, touched_from: usize) {
        if !self.geometry_synced {
            self.update_geometry(&[], &[], touched_from);
            return;
        }
        self.update_dirty_origins(touched_from, &[]);
    }

    /// Updates `geometry.origin` only for objects whose simplex variables changed, whose points
    /// were newly touched since `touched_from`, or whose orientations changed (`orient_changed`).
    fn update_dirty_origins(&mut self, touched_from: usize, orient_changed: &[usize]) {
        let model = self.model;
        let mut dirty_objects: BTreeSet<(usize, usize)> = BTreeSet::new();
        for &k in orient_changed {
            if model.own[k] {
                dirty_objects.insert((k, 0));
                dirty_objects.insert((k, 1));
            }
        }
        for axis in 0..2 {
            let dirty = self.sx[axis].drain_dirty();
            for v in dirty {
                let Some(&VarKind::Point(p)) = model.vars.get(v) else { continue };
                match (p, model.points[&p].object_on(axis)) {
                    (PointId::Text(t), None) if self.touched[axis].contains(&p) => {
                        let val = self.sx[axis].value(v).clone();
                        self.set_origin(t, axis, val);
                    }
                    (_, Some(k)) if model.own[k] => {
                        dirty_objects.insert((k, axis));
                    }
                    _ => {}
                }
            }
        }
        for i in touched_from..self.touched_trail.len() {
            let (axis, p) = self.touched_trail[i];
            match (p, model.points[&p].object_on(axis)) {
                (PointId::Text(t), None) => {
                    let val = self.sx[axis].value(model.var(p)).clone();
                    self.set_origin(t, axis, val);
                }
                (_, Some(k)) if model.own[k] => {
                    dirty_objects.insert((k, axis));
                }
                _ => {}
            }
        }
        for (k, axis) in dirty_objects {
            let mut count = 0usize;
            let mut has_origin = false;
            let mut first = None;
            let origin = PointId::Origin(k);
            for &p in &model.object_points[k] {
                if self.touched[axis].contains(&p) && model.points[&p].object_on(axis) == Some(k) {
                    count += 1;
                    if p == origin {
                        has_origin = true;
                    }
                    if first.is_none() {
                        first = Some(p);
                    }
                }
            }
            let Some(p) = first else { continue };
            let value = if has_origin || count >= 2 {
                self.sx[axis].value(model.var(origin)).clone()
            } else {
                let local = model.points[&p].local_for(self.geometry.orient[k]).cloned().unwrap_or_default();
                self.sx[axis].value(model.var(p)) - turned(self.geometry.orient[k], &local, axis)
            };
            self.set_origin(k, axis, value);
        }
    }

    /// The witness from the solution of a search: the orientations of the classes as the literals
    /// say, of a class whose orientation does not matter its fixed value or the one it had; each
    /// coordinate reached by the simplex's value, or from the one pin or text reached on that axis
    /// turned back to the origin; the others as they were.
    fn update_geometry(&mut self, lits: &[Lit], values: &[u32], touched_from: usize) {
        let model = self.model;
        let mut root_value: BTreeMap<usize, Orient> = BTreeMap::new();
        for (lit, &v) in lits.iter().zip(values) {
            if let LitBody::Class { root, .. } = lit.body {
                root_value.insert(root, from_index(v as u8));
            }
        }
        let n = self.geometry.orient.len();
        let mut orient_changed: Vec<usize> = Vec::new();
        if self.classes.mark() + root_value.len() < n / 4 {
            let mut candidates: BTreeSet<usize> = self.classes.modified_nodes().collect();
            candidates.extend(root_value.keys().copied());
            let old: BTreeMap<usize, Orient> = candidates.iter().map(|&k| (k, self.geometry.orient[k])).collect();
            for k in candidates {
                if model.oriented[k] {
                    let (r, g) = self.classes.find(k);
                    let value = root_value.get(&r).copied().or_else(|| self.classes.fixed(r).map(|f| f.value));
                    let base = value.unwrap_or_else(|| old.get(&r).copied().unwrap_or(self.geometry.orient[r]));
                    let next = base.then(g);
                    if self.geometry.orient[k] != next {
                        orient_changed.push(k);
                        self.set_orient(k, next);
                    }
                }
            }
        } else {
            let old = self.geometry.orient.clone();
            for k in 0..n {
                if model.oriented[k] {
                    let (r, g) = self.classes.find(k);
                    let value = root_value.get(&r).copied().or_else(|| self.classes.fixed(r).map(|f| f.value));
                    let next = value.unwrap_or(old[r]).then(g);
                    if self.geometry.orient[k] != next {
                        orient_changed.push(k);
                        self.set_orient(k, next);
                    }
                }
            }
        }
        if self.geometry_synced {
            self.update_dirty_origins(touched_from, &orient_changed);
            return;
        }
        let mut of: BTreeMap<(usize, usize), Vec<PointId>> = BTreeMap::new();
        for axis in 0..2 {
            let touched: Vec<PointId> = self.touched[axis].iter().copied().collect();
            for p in touched {
                match (p, model.points[&p].object_on(axis)) {
                    // a text on the axis that the scene gives it: its own coordinate (13.3)
                    (PointId::Text(t), None) => {
                        let val = self.sx[axis].value(model.var(p)).clone();
                        self.set_origin(t, axis, val);
                    }
                    (_, Some(k)) => of.entry((k, axis)).or_default().push(p),
                    _ => {}
                }
            }
        }
        for ((k, axis), points) in of {
            if !model.own[k] {
                continue;
            }
            let origin = PointId::Origin(k);
            let value = if points.contains(&origin) || points.len() >= 2 {
                self.sx[axis].value(model.var(origin)).clone()
            } else {
                let p = points[0];
                let local = model.points[&p].local_for(self.geometry.orient[k]).cloned().unwrap_or_default();
                self.sx[axis].value(model.var(p)) - turned(self.geometry.orient[k], &local, axis)
            };
            self.set_origin(k, axis, value);
        }
        self.sx[0].drain_dirty();
        self.sx[1].drain_dirty();
        self.geometry_synced = true;
    }
}

/// The literals held at the values a search found: each choice and extreme at its value, each
/// link at the orientation its class's value gives its object.
fn held_from(lits: &[Lit], values: &[u32]) -> BTreeMap<Held, u32> {
    let mut out = BTreeMap::new();
    for (lit, &v) in lits.iter().zip(values) {
        match &lit.body {
            LitBody::Choice { unit, choice } => {
                out.insert(Held::Choice(*unit, *choice), v);
            }
            LitBody::Centre { centre, axis, high } => {
                out.insert(Held::Centre(*centre, *axis, *high), v);
            }
            LitBody::Class { links, .. } => {
                for l in links {
                    let o = from_index(v as u8).then(l.label);
                    out.insert(Held::Link(l.object, l.axis, l.id), u32::from(index(o)));
                }
            }
        }
    }
    out
}

/// The literal values `0..n`, `d` first.
fn first(d: usize, n: usize) -> Vec<u32> {
    let d = d.min(n.saturating_sub(1));
    std::iter::once(d).chain((0..n).filter(|&v| v != d)).map(|v| v as u32).collect()
}

/// The index of the lowest value (`high` false) or the highest, the first of equal ones.
fn extreme(values: &[Q], high: bool) -> usize {
    let mut best = 0;
    for (i, v) in values.iter().enumerate().skip(1) {
        if (high && *v > values[best]) || (!high && *v < values[best]) {
            best = i;
        }
    }
    best
}

/// Whether orientations satisfy an ORIENT-RELATION (14.9).
fn relation_holds(ori: &[Orient], relation: Orient, from: &[usize], to: &[usize]) -> bool {
    let get = |k: &usize| ori.get(*k).copied().unwrap_or_default();
    let (Some(a), Some(b)) = (from.first(), to.first()) else { return true };
    from.iter().all(|k| get(k) == get(a)) && to.iter().all(|k| get(k) == get(b)) && get(b) == get(a).then(relation)
}

/// Whether an explanation names a literal.
fn names_literal(tags: &[Tag]) -> bool {
    tags.iter().any(|t| matches!(t, Tag::Lit(..) | Tag::Ori(..)))
}

/// The unit behind a tag, if any: a fact, or the fact that owns a choice.
fn owner(tag: &Tag) -> Option<usize> {
    match tag {
        Tag::Fact(f) => Some(*f),
        Tag::Lit(LitKey::Order(f) | LitKey::Side(f) | LitKey::Pair(f, _), _) => Some(*f),
        _ => None,
    }
}

/// The units an explanation names, `u` left out, sorted.
fn facts_of(tags: &[Tag], u: usize) -> Vec<usize> {
    let set: BTreeSet<usize> = tags.iter().filter_map(owner).filter(|&f| f != u).collect();
    set.into_iter().collect()
}

/// Asserts a bound with a tag; a conflict or budget stop is returned as [`Failure`].
fn assert_bound(cx: Cx<'_>, s: &mut Simplex<Tag>, b: &Bound, tag: Tag) -> Result<(), Failure<Tag>> {
    match (&b.lo, &b.hi) {
        (Some(lo), Some(hi)) if lo == hi => s.assert(cx, &b.expr, Rel::Eq, lo, tag),
        (lo, hi) => {
            if let Some(lo) = lo {
                s.assert(cx, &b.expr, Rel::Ge, lo, tag)?;
            }
            if let Some(hi) = hi {
                s.assert(cx, &b.expr, Rel::Le, hi, tag)?;
            }
            Ok(())
        }
    }
}

/// The witness of the resolution: a value for every variable of the model on each axis, and an
/// orientation for every object, so for every class.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Witness {
    pub geometry: Geometry,
    /// Every variable of the model on x and on y.
    pub values: [Vec<Q>; 2],
    pub classes: OrientClasses,
}

/// The resolution of 8.5 of a level: what became of each fact, and a placement that satisfies
/// every fact kept, the witness from which the coordinates are sought.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    /// Budget of a standalone 0.4 resolution; a full solve reports its shared budget instead.
    pub budget: Option<crate::BudgetReport>,
    /// The facts kept, by their index in [`LevelProblem::facts`], in that order (8.5).
    pub kept: Vec<usize>,
    /// The facts discarded, in that order, each with its minimal conflict groups, all of them
    /// unless the time limit ran out before they were found, or the fact is of priority low and
    /// its hints are not asked for ([`SolverOptions::hints_for_low`]), or undecided ([`Discarded`]).
    pub discarded: Vec<Discarded>,
    /// The facts that contradict themselves (the draft 0.3, 8.5), by their index, in that order:
    /// each has no solution on its own, whatever values the literals it opens take, and fails
    /// (7.6). They take no part in the resolution: neither kept nor discarded, in no group and in
    /// no hint by statement; the other facts are resolved as in the problem without them.
    pub failed: Vec<usize>,
    /// The hints of 8.5 by statement (the draft 0.3, 8.5): each statement whose facts are in a
    /// group of `discarded`, with those facts and the facts discarded because of them; a fact of
    /// priority low only when [`SolverOptions::hints_for_low`] asks for its hints.
    pub statements: BTreeMap<Statement, StatementHint>,
    pub work: Work,
    /// The errors (7.6): one for each fact of `failed`, in order, such as `the fact [3] ORDER
    /// (amp.sp:12) contradicts itself and fails (8.5, 7.6)`.
    pub errors: Vec<String>,
    /// The warnings (7.6): one for each fact discarded undecided because the time limit was out
    /// (the draft 0.3, 8.5), in the order of the facts.
    pub warnings: Vec<String>,
    /// Anything else worth saying of the resolution, one sentence each, such as the facts of
    /// priority low whose groups were not all sought ([`SolverOptions::hints_for_low`]). What the
    /// time limit left undone is not here but in `warnings` and [`Discarded::complete`].
    pub notes: Vec<String>,
    pub(crate) model: Model,
    pub(crate) witness: Witness,
    /// The facts of priority low discarded whose other groups [`SolverOptions::hints_for_low`]
    /// asks for and [`seek_low_groups`] has not sought yet, in the order of the facts.
    pub(crate) low_unsought: Vec<usize>,
    /// Whether the facts kept hold together with their constants as written, the tolerance not
    /// needed: the witness is then taken from them so, and the coordinates are sought so.
    pub(crate) as_written: bool,
    /// The model the witness is taken from and the coordinates are sought on: without the
    /// tolerance when the facts kept hold so (`as_written`), otherwise with the facts kept that
    /// hold with their constants as written held so, in the order of 8.5 (see the module).
    pub(crate) placing: Model,
}

impl Resolved {
    /// Where the witness puts a point, such as the origin of an object or the pin of a terminal:
    /// exact, then rounded to the nearest `f64`. None for a reference to nothing in the problem.
    pub fn point(&self, problem: &LevelProblem, r: &PointRef) -> Option<(f64, f64)> {
        let x = point_value(problem, &self.witness.geometry, r, 0, 0)?;
        let y = point_value(problem, &self.witness.geometry, r, 1, 0)?;
        Some((to_f64(&x), to_f64(&y)))
    }

    /// The position the witness gives an object with a position of its own (11.1).
    pub fn position(&self, object: usize) -> Option<(f64, f64)> {
        if !*self.model.own.get(object)? {
            return None;
        }
        let [x, y] = &self.witness.geometry.origin[object];
        Some((to_f64(x), to_f64(y)))
    }

    /// The orientation the witness gives an object that has one (11.2).
    pub fn orientation(&self, object: usize) -> Option<Orient> {
        self.model.oriented.get(object)?.then(|| self.witness.geometry.orient[object])
    }
}

/// The value of a reference on an axis under a placement, from the problem itself (14.1): the
/// origin, a pin turned with its object, a text in its symbol, the middle of the extent of a set.
pub(crate) fn point_value(problem: &LevelProblem, g: &Geometry, r: &PointRef, axis: usize, depth: usize) -> Option<Q> {
    debug_assert!(depth <= MAX_DEPTH, "a point follows more than {MAX_DEPTH} points");
    if depth > MAX_DEPTH {
        return None;
    }
    let origin = |k: usize| -> Option<Q> {
        match &problem.objects.get(k)?.position {
            Position::Own { .. } => Some(g.origin[k][axis].clone()),
            Position::At(main) => point_value(problem, g, main, axis, depth + 1),
            // on the axis that the scene gives it, a text is where it is placed (13.3)
            Position::InSymbol { replaced: Some((a, _)), .. } if ax(*a) == axis => Some(g.origin[k][axis].clone()),
            Position::InSymbol { owner, .. } => {
                let base = point_value(problem, g, &PointRef::Origin(*owner), axis, depth + 1)?;
                let local = problem.objects[k].symbol_local(g.orient[*owner])?;
                let local = (from_f64(local.0)?, from_f64(local.1)?);
                Some(base + turned(g.orient[*owner], &local, axis))
            }
        }
    };
    match r {
        PointRef::Origin(k) => origin(*k),
        PointRef::Pin { object, pin, .. }
        | PointRef::SymbolPin { object, pin, .. }
        | PointRef::PinPosition { object, pin, .. } => {
            let o = problem.objects.get(*object)?;
            let pos = problem.symbols.get(o.symbol?)?.pins.get(*pin)?.pos;
            let local = (from_f64(pos.0)?, from_f64(pos.1)?);
            Some(origin(*object)? + turned(g.orient[*object], &local, axis))
        }
        PointRef::Centre(members) => {
            let values: Vec<Q> =
                members.iter().map(|m| point_value(problem, g, m, axis, depth + 1)).collect::<Option<_>>()?;
            let lo = values.iter().min()?;
            let hi = values.iter().max()?;
            Some((lo + hi) / Q::from_integer(2.into()))
        }
    }
}

/// Resolves the facts of a level (8.5), with the time limit of the options on `clock` (the draft
/// 0.3, 8.5): each fact on its own first, then the facts that have a solution on their own in
/// order, then a first minimal conflict group of each fact discarded, then the other groups of
/// each fact not of priority low, within the one limit; then, counted in work and not timed, the
/// witness taken as written (see the module). The other groups of a fact of priority low, which
/// [`SolverOptions::hints_for_low`] may ask for, are left to [`seek_low_groups`], outside the
/// limit, so that asking for them changes nothing that is kept or placed.
pub(crate) fn resolve(cx: Cx<'_>, problem: &LevelProblem, options: &SolverOptions, clock: &dyn Clock) -> Resolved {
    let tol = from_f64(options.tolerance)
        .filter(|t| *t >= Q::zero())
        .unwrap_or_else(|| from_f64(rnl_runtime::geom::TOL).unwrap_or_default());
    let n = problem.objects.len();
    crate::profile::add(cx, "deadline_reached", 0);
    let deadline = Deadline::new(cx, clock, options.time_limit);
    let limits = Limits::Time(&deadline);
    let seconds = fmt_num(options.time_limit.unwrap_or_default());
    let mut work = Work::default();
    // Facts that contradict themselves (the draft 0.3, 8.5): each fact is first checked on its
    // own, within the limit, as this is checking too. One with no solution fails (7.6) and takes
    // no part in the resolution; one whose check does not finish is discarded undecided.
    let phase = crate::profile::span(cx, "resolve_phase", "individual_checks");
    let whole = Model::new(cx, problem, tol.clone());
    if crate::profile::enabled(cx) {
        crate::profile::set(
            cx,
            "disjunction_facts",
            whole.units.iter().filter(|u| !u.choices.is_empty()).count() as u64,
        );
        crate::profile::set(cx, "selectors", whole.units.iter().map(|u| u.choices.len() as u64).sum());
    }
    let mut failed = Vec::new();
    let mut undecided: Vec<usize> = whole.unfinished.iter().copied().collect();
    let mut alone = Resolver::new(cx, &whole, n, limits);
    for f in 0..problem.facts.len() {
        if whole.unfinished.contains(&f) {
            continue;
        }
        match alone.alone(cx, f) {
            Outcome::Kept => {}
            Outcome::Conflict(_) => failed.push(f),
            Outcome::Undecided => undecided.push(f),
        }
    }
    work.resolve_nodes += alone.nodes;
    work.pivots += alone.pivots();
    let mut too_deep = std::mem::take(&mut alone.too_deep);
    drop(alone);
    drop(phase);
    let phase = crate::profile::span(cx, "resolve_phase", "ordered_selection");
    // the others are resolved on the model without them, as if they were not written
    let model = if failed.is_empty() {
        whole
    } else {
        Model::with_exact(cx, problem, tol, BTreeSet::new(), failed.iter().chain(&whole.unfinished).copied().collect())
    };
    let mut kept = Vec::new();
    let mut conflicts: Vec<(usize, Vec<usize>)> = Vec::new();
    let mut r = Resolver::new(cx, &model, n, limits);
    let decided: BTreeSet<usize> = failed.iter().chain(&undecided).copied().collect();
    for f in (0..problem.facts.len()).filter(|f| !decided.contains(f)) {
        match r.add(cx, f) {
            Outcome::Kept => kept.push(f),
            Outcome::Conflict(set) => conflicts.push((f, set)),
            Outcome::Undecided => undecided.push(f),
        }
    }
    too_deep.append(&mut r.too_deep);
    work.resolve_nodes += r.nodes;
    work.pivots += r.pivots();
    drop(phase);
    let phase = crate::profile::span(cx, "resolve_phase", "conflict_groups");
    undecided.sort_unstable();
    let warnings = undecided
        .iter()
        .map(|&f| {
            if too_deep.contains(&f) {
                return format!(
                    "the fact {} was not decided: its search went {MAX_SEARCH_DEPTH} choices deep, the most the \
                     solver goes, and it is discarded (8.5)",
                    fact_name(problem, f)
                );
            }
            if cx.active() {
                return format!(
                    "the fact {} was not decided within the shared solve budget and is discarded (8.5)",
                    fact_name(problem, f)
                );
            }
            format!(
                "the fact {} was not decided within the time limit of {seconds} s and is discarded (8.5)",
                fact_name(problem, f)
            )
        })
        .collect();
    let errors = failed
        .iter()
        .map(|&f| format!("the fact {} contradicts itself and fails (8.5, 7.6)", fact_name(problem, f)))
        .collect();
    // The minimal conflict groups, still within the limit (the draft 0.3, 8.5): first one group
    // of each fact discarded, the deletion filter of its explanation, so that every fact has one
    // before the time goes to the others; then the others of each, in the order of the facts. A
    // fact of priority low keeps its first only, and is in no hint by statement, unless its hints
    // are asked for: they may be left out (8.5, 7.6), and its groups can be many. Those asked
    // for are sought after the level is laid out (`seek_low_groups`), not within its limit.
    let hinted = |f: usize| problem.facts[f].priority != Priority::Low;
    let mut discarded: Vec<Discarded> = undecided
        .iter()
        .map(|&fact| Discarded { fact, groups: Vec::new(), complete: false, undecided: true })
        .collect();
    let mut found = Vec::new();
    for (f, set) in conflicts {
        let (group, minimal) = minimize(cx, &model, n, limits, f, set, &mut work);
        let groups = if minimal { vec![group] } else { Vec::new() };
        found.push(Discarded { fact: f, groups, complete: false, undecided: false });
    }
    let mut first_only = Vec::new();
    for d in &mut found {
        let Some(first) = d.groups.first().cloned() else { continue };
        if !hinted(d.fact) {
            first_only.push(d.fact);
            continue;
        }
        let before: Vec<usize> = kept.iter().copied().take_while(|&k| k < d.fact).collect();
        (d.groups, d.complete) = all_groups(cx, &model, n, limits, d.fact, &before, first, &mut work);
    }
    discarded.extend(found);
    discarded.sort_by_key(|d| d.fact);
    let shown: Vec<Discarded> = discarded.iter().filter(|d| hinted(d.fact)).cloned().collect();
    let statements = statement_hints(problem, &shown);
    // The tolerance decides conflicts (11.7); it need not move what the facts do not move. When
    // the facts kept hold with their constants as written, the witness is taken from them so: a
    // PLACE at 4 puts the object at 4, not at 4 less the tolerance, where a simplex stops.
    // Otherwise as many of them as can, in the order of 8.5 (see the module). Not timed, so that
    // it is the same whenever every fact is decided, and made also when a fact was left
    // undecided, as the facts kept then hold together all the same; only when it cannot be made
    // within the caps of work, the witness of the resolution, which satisfies the facts kept
    // within the tolerance.
    let mut notes = Vec::new();
    if !first_only.is_empty() && !options.hints_for_low {
        notes.push(first_groups_only(&first_only));
    }
    let low_unsought = if options.hints_for_low { first_only } else { Vec::new() };
    drop(phase);
    let _phase = crate::profile::span(cx, "resolve_phase", "witness_as_written");
    let placed = taken_as_written(cx, problem, &model, &kept, &mut work);
    if placed.is_none() {
        notes.push(
            "a cap of work ran out while the facts kept were resolved again with their constants as written: the \
             positions are those of the resolution, which hold the facts kept within the tolerance (11.7)"
                .to_string(),
        );
    }
    let (witness, as_written, placing) = placed.unwrap_or_else(|| (witness_of(&r, &model), false, model.clone()));
    drop(r);
    Resolved {
        budget: None,
        kept,
        discarded,
        failed,
        statements,
        work,
        errors,
        warnings,
        notes,
        witness,
        model,
        low_unsought,
        as_written,
        placing,
    }
}

/// The other minimal conflict groups of the facts of priority low discarded whose hints
/// [`SolverOptions::hints_for_low`] asks for, sought after the resolution and whatever came of
/// it, outside the budget of the level, so that a solve that reports them keeps and places what
/// one that does not would, in the same work; then the hints by statement again, with those
/// facts in them. They are sought within the time limit of the options, or else their safety
/// limit, as the resolution was; and, with a budget of `allowance` work units (the work the level
/// took), within that budget of their own too, so that a replay by the work of the level finds
/// the same unless the time stopped them first. A fact whose groups were not all found so is not
/// [`Discarded::complete`].
pub(crate) fn seek_low_groups(
    cx: Cx<'_>,
    problem: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    resolved: &mut Resolved,
    allowance: Option<u64>,
) {
    if resolved.low_unsought.is_empty() {
        return;
    }
    let unsought = std::mem::take(&mut resolved.low_unsought);
    let seconds = options.time_limit.or(options.safety_seconds);
    let seek = |cx: Cx<'_>, resolved: &mut Resolved, limit: Option<f64>| {
        let deadline = Deadline::new(cx, clock, limit);
        let limits = Limits::Time(&deadline);
        let n = problem.objects.len();
        // not the level's work: the work of a solve that reports them is that of one that does not
        let mut work = Work::default();
        for &f in &unsought {
            let Some(d) = resolved.discarded.iter_mut().find(|d| d.fact == f) else { continue };
            let Some(first) = d.groups.first().cloned() else { continue };
            let before: Vec<usize> = resolved.kept.iter().copied().take_while(|&k| k < f).collect();
            (d.groups, d.complete) = all_groups(cx, &resolved.model, n, limits, d.fact, &before, first, &mut work);
        }
    };
    let cx = cx.without();
    match allowance {
        Some(units) => {
            cx.with(clock, crate::RunLimit::Work(units.max(1)), seconds, |cx| seek(cx, resolved, None));
        }
        None => seek(cx, resolved, seconds),
    }
    resolved.statements = statement_hints(problem, &resolved.discarded);
}

/// The note on the facts of priority low discarded whose other groups were not sought
/// ([`SolverOptions::hints_for_low`]), such as `… are listed only with --report (hints_for_low), as
/// its hints may be left out (8.5, 7.6): [40] has its first group only, and is in no hint by
/// statement`.
fn first_groups_only(facts: &[usize]) -> String {
    let names: Vec<String> = facts.iter().map(|f| format!("[{f}]")).collect();
    let said = match names.split_last() {
        Some((one, [])) => format!("{one} has its first group only, and is"),
        Some((last, rest)) => format!("{} and {last} have their first group only, and are", rest.join(", ")),
        None => String::new(),
    };
    format!(
        "the minimal conflict groups of a fact of priority low discarded are listed only with --report \
         (hints_for_low), as its hints may be left out (8.5, 7.6): {said} in no hint by statement"
    )
}

/// The hints of 8.5 by statement (the draft 0.3, 8.5): for each statement whose facts are in a
/// minimal conflict group of a fact discarded, those facts and the facts discarded because of them.
pub(crate) fn statement_hints(problem: &LevelProblem, discarded: &[Discarded]) -> BTreeMap<Statement, StatementHint> {
    let mut by: BTreeMap<Statement, (BTreeSet<usize>, BTreeSet<usize>)> = BTreeMap::new();
    for d in discarded {
        for k in d.in_groups() {
            let (facts, lost) = by.entry(Statement::of(problem, k)).or_default();
            facts.insert(k);
            lost.insert(d.fact);
        }
    }
    by.into_iter()
        .map(|(s, (facts, lost))| {
            (s, StatementHint { facts: facts.into_iter().collect(), discarded: lost.into_iter().collect() })
        })
        .collect()
}

/// A fact as a warning names it: its index, its label, where its statement is written and the
/// definitions whose usages expanded to it, outermost first (8.5, 7.6).
pub(crate) fn fact_name(problem: &LevelProblem, f: usize) -> String {
    let fact = &problem.facts[f];
    let mut place = Vec::new();
    if let Some(l) = &fact.source {
        place.push(format!("{}:{}", file_name(&l.file), l.line));
    }
    let defs: Vec<&str> =
        fact.chain.iter().filter_map(|u| problem.usages.get(*u)).map(|u| u.definition.as_str()).collect();
    if !defs.is_empty() {
        place.push(format!("from {}", defs.join(" in ")));
    }
    if place.is_empty() {
        format!("[{f}] {}", fact.label)
    } else {
        format!("[{f}] {} ({})", fact.label, place.join(", "))
    }
}

/// The placement a resolution has reached, with every variable of `model` on each axis.
fn witness_of(r: &Resolver, model: &Model) -> Witness {
    let geometry = r.geometry().clone();
    let classes = r.classes().clone();
    let values = [0, 1].map(|axis| (0..model.vars.len()).map(|v| geometry.var_value(model, v, axis)).collect());
    Witness { geometry, values, classes }
}

/// The witness taken from the facts kept with their constants as written, as far as they hold so
/// (see the module), whether all of them do, and the model it is taken from; none when the facts
/// kept do not hold again on that model, as when a cap runs out. Bounded by the caps of work
/// ([`CAPS`]), not timed.
fn taken_as_written(
    cx: Cx<'_>,
    problem: &LevelProblem,
    model: &Model,
    kept: &[usize],
    work: &mut Work,
) -> Option<(Witness, bool, Model)> {
    if !cx.permit_size(crate::budget::Step::Resolve, crate::budget::product(problem.facts.len(), problem.objects.len()))
    {
        return None;
    }
    let n = problem.objects.len();
    let limits = Limits::Caps(CAPS);
    let exact = Model::with_exact(cx, problem, Q::zero(), BTreeSet::new(), model.left_out.clone());
    let mut e = Resolver::new(cx, &exact, n, limits);
    let all = kept.iter().all(|&f| e.add(cx, f) == Outcome::Kept);
    work.resolve_nodes += e.nodes;
    work.pivots += e.pivots();
    let witness = all.then(|| witness_of(&e, model));
    drop(e);
    if let Some(witness) = witness {
        return Some((witness, true, exact));
    }
    let exact_facts = held_as_written(cx, problem, model, kept, work);
    if cx.stopped() {
        return None;
    }
    let placing = Model::with_exact(cx, problem, model.tol.clone(), exact_facts, model.left_out.clone());
    let mut w = Resolver::new(cx, &placing, n, limits);
    let holds = kept.iter().all(|&f| w.add(cx, f) == Outcome::Kept);
    work.resolve_nodes += w.nodes;
    work.pivots += w.pivots();
    let witness = holds.then(|| witness_of(&w, model));
    drop(w);
    Some((witness?, false, placing))
}

/// The facts kept whose constants can hold as written, in the order of 8.5: each in turn is held
/// so when the facts kept still hold together with it and those before it held so, the others
/// within the tolerance of `model`. A fact without a constant to widen is the same either way.
/// Bounded by the caps of work ([`CAPS`]): a trial that reaches one does not hold its fact so.
///
/// Holding more facts as written only takes solutions away, so the facts that one at a time would
/// hold so are found by trying many at once: all that are left, and when they do not hold together,
/// a run of them from the first that doubles until it does not hold, then halves to the first fact
/// that cannot be held so. Each trial resolves every fact kept again, so a level with `k` such facts
/// among `m` takes about `k` times the logarithm of `m` trials instead of `m`.
fn held_as_written(
    cx: Cx<'_>,
    problem: &LevelProblem,
    model: &Model,
    kept: &[usize],
    work: &mut Work,
) -> BTreeSet<usize> {
    let n = problem.objects.len();
    let widened: Vec<usize> = kept
        .iter()
        .copied()
        .filter(|&f| {
            matches!(
                problem.facts[f].kind,
                FactKind::Place { .. }
                    | FactKind::PointCoordinate { .. }
                    | FactKind::Offset { .. }
                    | FactKind::Order { .. }
                    | FactKind::Table { .. }
                    | FactKind::Distance { .. }
            )
        })
        .collect();
    let mut exact = BTreeSet::new();
    // whether the facts kept hold with those of `exact` and `more` as written; none when the
    // budget does not allow the trial
    let holds = |exact: &BTreeSet<usize>, more: &[usize], work: &mut Work| -> Option<bool> {
        if !cx.permit_size(crate::budget::Step::Resolve, crate::budget::product(problem.facts.len(), n)) {
            return None;
        }
        let mut with = exact.clone();
        with.extend(more.iter().copied());
        let trial = Model::with_exact(cx, problem, model.tol.clone(), with, model.left_out.clone());
        let mut t = Resolver::new(cx, &trial, n, Limits::Caps(CAPS));
        let all = kept.iter().all(|&g| t.add(cx, g) == Outcome::Kept);
        work.resolve_nodes += t.nodes;
        work.pivots += t.pivots();
        Some(all)
    };
    let mut start = 0;
    while start < widened.len() {
        let rest = &widened[start..];
        match holds(&exact, rest, work) {
            None => break,
            Some(true) => {
                exact.extend(rest.iter().copied());
                break;
            }
            Some(false) => {}
        }
        // `rest[..held]` holds with `exact`, `rest[..failed]` does not
        let (mut held, mut failed) = (0, rest.len());
        let mut size = 1;
        while size < failed {
            match holds(&exact, &rest[..size], work) {
                None => return exact,
                Some(true) => held = size,
                Some(false) => failed = size,
            }
            if failed == size {
                break;
            }
            size *= 2;
        }
        while failed - held > 1 {
            let mid = held + (failed - held) / 2;
            match holds(&exact, &rest[..mid], work) {
                None => return exact,
                Some(true) => held = mid,
                Some(false) => failed = mid,
            }
        }
        // the facts before `rest[held]` hold so, one at a time as together; it does not
        exact.extend(rest[..held].iter().copied());
        start += held + 1;
    }
    exact
}

/// The deletion filter (steps 3 and 4 of the module): a minimal subset of `set` that `f`
/// conflicts with, the facts of the latest rank left out first, and whether it is minimal. When
/// `f` still conflicts without a fact, the set shrinks to what that test's own explanation names,
/// which leaves out at once the facts the conflict does not need. When the time is out, before
/// the filter or during it, the filter stops, and the set it has reached, which still conflicts
/// with `f`, is not known to be minimal: a test that did not finish keeps its fact. The caller
/// then leaves it out of the groups. An empty set is minimal as it is.
fn minimize(
    cx: Cx<'_>,
    model: &Model,
    n: usize,
    limits: Limits,
    f: usize,
    set: Vec<usize>,
    work: &mut Work,
) -> (Vec<usize>, bool) {
    let mut set = set;
    let mut tried: BTreeSet<usize> = BTreeSet::new();
    // the latest fact of the set not tried yet
    while let Some(c) = set.iter().rev().copied().find(|c| !tried.contains(c)) {
        if limits.was_out(cx) {
            return (set, false);
        }
        tried.insert(c);
        let rest: Vec<usize> = set.iter().copied().filter(|&g| g != c).collect();
        let mut r = Resolver::new(cx, model, n, limits);
        let fits = rest.iter().all(|&g| r.add(cx, g) == Outcome::Kept);
        if fits {
            if let Outcome::Conflict(smaller) = r.add(cx, f) {
                // what the conflict without `c` needs: a subset of `rest`
                set = if smaller.iter().all(|g| rest.contains(g)) { smaller } else { rest };
            }
        }
        work.resolve_nodes += r.nodes;
        work.pivots += r.pivots();
        if limits.was_out(cx) {
            return (set, false);
        }
    }
    (set, true)
}

/// Every minimal conflict group of `f` (step 4 of the module): the minimal subsets of `before`,
/// the facts kept before `f` in order, that have no solution together with `f`, `first` among
/// them; sorted by rank inside and between groups, and whether they are all, which they are
/// unless the time is out before the enumeration ends.
///
/// MARCO (Liffiton, Previti, Malik and Marques-Silva, 2016) over the deletion filter: a [`Map`]
/// of the subsets not yet explored gives a seed, a largest subset that holds no group found whole
/// and is no subset of a set found to fit. A seed that fits with `f` is a largest set that does,
/// as each fact more would complete a group: every later seed must hold one fact outside it. A
/// seed that does not fit holds a group not found yet; [`minimize`] makes its explanation
/// minimal, and every later seed must leave out one fact of that group. When the map has no seed
/// left, every group is found: a group not found would be a subset of no set that fits and hold
/// none of the groups found. The nodes of the search of the map are counted in `work` with those
/// of the resolutions.
#[allow(clippy::too_many_arguments)]
fn all_groups(
    cx: Cx<'_>,
    model: &Model,
    n: usize,
    limits: Limits,
    f: usize,
    before: &[usize],
    first: Vec<usize>,
    work: &mut Work,
) -> (Vec<Vec<usize>>, bool) {
    let at = |facts: &[usize]| -> Vec<usize> { facts.iter().filter_map(|g| before.binary_search(g).ok()).collect() };
    let mut map = Map::new(before.len(), at(&first));
    let mut groups = vec![first];
    let complete = loop {
        if limits.out_of_time(cx) {
            break false;
        }
        let seed = match map.seed(cx, limits) {
            Seed::Found(seed) => seed,
            Seed::None => break true,
            Seed::Stopped => break false,
        };
        let facts: Vec<usize> = seed.iter().map(|&i| before[i]).collect();
        let mut r = Resolver::new(cx, model, n, limits);
        let fits = facts.iter().all(|&g| r.add(cx, g) == Outcome::Kept);
        // the facts kept before `f` hold together, so every seed does, unless the time is out
        let outcome = if fits { r.add(cx, f) } else { Outcome::Undecided };
        work.resolve_nodes += r.nodes;
        work.pivots += r.pivots();
        match outcome {
            Outcome::Kept => map.add_fit((0..before.len()).filter(|i| seed.binary_search(i).is_err()).collect()),
            Outcome::Conflict(explanation) => {
                let (group, minimal) = minimize(cx, model, n, limits, f, explanation, work);
                if !minimal {
                    break false;
                }
                map.add_group(at(&group));
                groups.push(group);
            }
            Outcome::Undecided => break false,
        }
    };
    work.resolve_nodes += map.nodes;
    groups.sort();
    (groups, complete)
}

/// What [`Map::seed`] gives.
enum Seed {
    /// A seed, by position, sorted.
    Found(Vec<usize>),
    /// No subset is left to explore.
    None,
    /// The time was out.
    Stopped,
}

/// The subsets of the facts that a fact discarded may conflict with, by position among them, that
/// MARCO has not explored yet ([`all_groups`]): those that hold no group found whole and are no
/// subset of a set found to fit. Its clauses: each group wants one of its positions out, and each
/// set found to fit one of the positions it leaves out in.
///
/// The seeds are found by one search over the positions, in or out, that goes on from each seed
/// to the next (see [`Map::seed`]).
struct Map {
    /// How many facts there are.
    size: usize,
    /// The groups found: a seed leaves out one position of each.
    groups: Vec<Vec<usize>>,
    /// The positions that each set found to fit leaves out: a seed holds one of each.
    fits: Vec<Vec<usize>>,
    /// The groups of each position, by index.
    groups_of: Vec<Vec<usize>>,
    /// The sets found to fit that leave each position out, by index.
    fits_of: Vec<Vec<usize>>,
    /// How many of the groups and of the sets the search has looked at: those after came since
    /// the last seed.
    seen: (usize, usize),
    /// Each position in (true), out (false), or not given yet.
    value: Vec<Option<bool>>,
    /// The positions given a value, in order, each with whether it was taken in by a decision
    /// that may still be undone and left out.
    trail: Vec<(usize, bool)>,
    /// How many of the trail have been propagated.
    head: usize,
    /// The nodes of the search: one for each position taken in by a decision and for each left
    /// out on backtracking.
    nodes: u64,
}

/// How many nodes the search of a seed makes between two readings of the clock.
const SEED_NODES_PER_READ: u64 = 4096;

/// The state of a clause of the map under the values given so far.
enum State {
    /// One of its positions has the value it wants.
    Met,
    /// Two or more of its positions have no value yet.
    Open,
    /// Only this position has no value, and the others have the value the clause does not want:
    /// it must have the value the clause wants.
    Unit(usize),
    /// Every position has the value the clause does not want.
    Broken,
}

impl Map {
    /// The map of `size` facts, with the first group found.
    fn new(size: usize, first: Vec<usize>) -> Map {
        let mut map = Map {
            size,
            groups: Vec::new(),
            fits: Vec::new(),
            groups_of: vec![Vec::new(); size],
            fits_of: vec![Vec::new(); size],
            seen: (0, 0),
            value: vec![None; size],
            trail: Vec::new(),
            head: 0,
            nodes: 0,
        };
        map.add_group(first);
        map
    }

    /// A group found, by position: every later seed leaves out one of its positions.
    fn add_group(&mut self, group: Vec<usize>) {
        for &i in &group {
            self.groups_of[i].push(self.groups.len());
        }
        self.groups.push(group);
    }

    /// The positions that a set found to fit leaves out: every later seed holds one of them.
    fn add_fit(&mut self, outside: Vec<usize>) {
        for &i in &outside {
            self.fits_of[i].push(self.fits.len());
        }
        self.fits.push(outside);
    }

    /// A seed: a subset not explored, as large as can be, so that no position can be added without
    /// completing a group found. The positions are taken in, in order, before they are left out,
    /// so that the seed leans towards the facts that rank first: a search with backtracking, in
    /// which a position is in or out, finds the first subset not explored in that order, and the
    /// positions left out that complete no group are then taken in. None when every subset is
    /// explored.
    ///
    /// The search propagates the clauses: a group of which every position but one is in leaves
    /// that one out, and a set found to fit outside which every position but one is out takes
    /// that one in. A value propagated is the only one that the subsets not explored below the
    /// node have, so the subset found is the first in that order all the same. And the search
    /// goes on from the subset of the last seed rather than from the start: the clauses only
    /// grow, so no subset before it in that order is unexplored, and the next is found after it.
    /// Without either, a map of `k` independent groups costs a search exponential in `k` for each
    /// of its 2^k sets that fit.
    fn seed(&mut self, cx: Cx<'_>, limits: Limits) -> Seed {
        if self.groups.iter().chain(&self.fits).any(Vec::is_empty) {
            return Seed::None;
        }
        // The clauses that came since the last seed: the search goes back from its subset to where
        // none of them is broken, as below the decisions undone every other subset has been
        // explored; then each of them with one position left gives it its value. At the start
        // every clause is new, and one of a single position gives its value.
        let (groups, fits) = self.seen;
        let fresh: Vec<(usize, bool)> =
            (groups..self.groups.len()).map(|g| (g, false)).chain((fits..self.fits.len()).map(|s| (s, true))).collect();
        self.seen = (self.groups.len(), self.fits.len());
        while fresh.iter().any(|&(c, want)| matches!(self.state(self.clause(c, want), want), State::Broken)) {
            if !self.backtrack() {
                return Seed::None;
            }
            self.nodes += 1;
            crate::profile::add(cx, "resolve_nodes", 1);
            if self.nodes.is_multiple_of(SEED_NODES_PER_READ) {
                crate::profile::checkpoint(cx);
            }
        }
        for &(c, want) in &fresh {
            if let State::Unit(j) = self.state(self.clause(c, want), want) {
                self.give(j, want, false);
            }
        }
        loop {
            if self.propagate() {
                // the first position without a value is taken in before it is left out
                let Some(i) = self.value.iter().position(Option::is_none) else { break };
                self.give(i, true, true);
            } else if !self.backtrack() {
                return Seed::None;
            }
            self.nodes += 1;
            crate::profile::add(cx, "resolve_nodes", 1);
            if self.nodes.is_multiple_of(SEED_NODES_PER_READ) {
                crate::profile::checkpoint(cx);
            }
            if self.nodes.is_multiple_of(SEED_NODES_PER_READ) && limits.out_of_time(cx) {
                return Seed::Stopped;
            }
        }
        let mut seed: Vec<bool> = self.value.iter().map(|v| *v == Some(true)).collect();
        for i in 0..self.size {
            if !seed[i] {
                seed[i] = true;
                if self.groups_of[i].iter().any(|&g| self.groups[g].iter().all(|&j| seed[j])) {
                    seed[i] = false;
                }
            }
        }
        Seed::Found((0..self.size).filter(|&i| seed[i]).collect())
    }

    /// A clause by its index: a set found to fit when it wants a position in (`want`), a group
    /// otherwise.
    fn clause(&self, c: usize, want: bool) -> &[usize] {
        if want {
            &self.fits[c]
        } else {
            &self.groups[c]
        }
    }

    /// The state of a clause that wants one of its positions to have the value `want`.
    fn state(&self, clause: &[usize], want: bool) -> State {
        let mut free = None;
        let mut count = 0;
        for &j in clause {
            match self.value[j] {
                Some(v) if v == want => return State::Met,
                Some(_) => {}
                None => {
                    count += 1;
                    free = Some(j);
                }
            }
        }
        match (count, free) {
            (0, _) => State::Broken,
            (1, Some(j)) => State::Unit(j),
            _ => State::Open,
        }
    }

    fn give(&mut self, i: usize, v: bool, decision: bool) {
        self.value[i] = Some(v);
        self.trail.push((i, decision));
    }

    /// Unit propagation from the values given since the last: false when a clause is broken. A
    /// position taken in can only break or narrow its groups, one left out its sets to meet.
    fn propagate(&mut self) -> bool {
        while self.head < self.trail.len() {
            let (i, _) = self.trail[self.head];
            self.head += 1;
            let taken = self.value[i] == Some(true);
            let count = if taken { self.groups_of[i].len() } else { self.fits_of[i].len() };
            for k in 0..count {
                let state = if taken {
                    self.state(&self.groups[self.groups_of[i][k]], false)
                } else {
                    self.state(&self.fits[self.fits_of[i][k]], true)
                };
                match state {
                    State::Broken => return false,
                    State::Unit(j) => self.give(j, !taken, false),
                    State::Met | State::Open => {}
                }
            }
        }
        true
    }

    /// Undoes the values back to the latest decision still to undo, and leaves its position out
    /// instead: false when there is none.
    fn backtrack(&mut self) -> bool {
        let Some(at) = self.trail.iter().rposition(|(_, decision)| *decision) else { return false };
        let i = self.trail[at].0;
        for &(j, _) in &self.trail[at..] {
            self.value[j] = None;
        }
        self.trail.truncate(at);
        self.head = at;
        self.give(i, false, false);
        true
    }
}

#[cfg(test)]
pub(crate) mod tests;
