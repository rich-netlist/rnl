//! Layout by nested rows and columns of whole groups. Each arrangement specifies list
//! order, orientation choices and optional pin bindings. Exact placement admits these
//! preferences below all kept facts, then routing and the configured objectives rank it.
//! The search tries local list edits, coordinated turns and mirrors, and can release its
//! most recent binding after reaching a local minimum.

use crate::budget::Cx;
use std::collections::{BTreeMap, BTreeSet};

use num_traits::{One, Zero};
use rnl_runtime::geom::Orient;
use rnl_runtime::problem::{Axis, FactKind, LevelProblem, PointRef, Sense};

use crate::coords::{place_tree, Placed, Pull, Tie};
use crate::driver::count;
use crate::model::PointId;
use crate::orient::inverse;
use crate::rational::{int, Q};
use crate::resolve::point_value;
use crate::route::{route, Routing, CLEARANCE};
use crate::score::{drawn, Entry};
use crate::search::{
    effective_box, empty_box, grid_of, orientation_relations, orientations_with as orientations, ranked_values, up,
    with_relations, Candidate, RelKind, Relation, Tagged, Term, HGAP, VGAP,
};
use crate::structure::{GroupTree, NodeKind, Pair, PinKey, Structure};
use crate::{SolverOptions, Work};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Dir {
    Row,
    Column,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Item {
    Leaf(usize),
    Group(usize),
    List(Dir, Vec<Item>),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Arrangement {
    pub lists: Vec<Option<Item>>,
    pub values: Vec<Orient>,
    pub ways: Vec<usize>,
    pub flipped: BTreeSet<usize>,
    pub bound: Vec<Bound>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bound {
    pub tie: Tie,
    pub together: Option<(usize, usize, Dir)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    list: usize,
    dir: Dir,
    index: usize,
    len: usize,
}

#[derive(Clone, Debug, Default)]
struct Walk {
    chains: BTreeMap<usize, Vec<Step>>,
    lists: Vec<(Dir, Vec<Vec<usize>>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Open {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Debug, Default)]
struct Rules {
    left: BTreeSet<(usize, usize)>,
    above: BTreeSet<(usize, usize)>,
    above_pins: BTreeSet<(usize, usize)>,
    same_y: Vec<(usize, usize)>,
    same_x: Vec<(usize, usize)>,
}

#[derive(Clone, Debug)]
pub(crate) struct Evaluated {
    pub placed: Placed,
    pub routing: Routing,
    pub entry: Entry,
}

pub(crate) struct Laid {
    pub candidate: Candidate,
    pub placed: Placed,
    pub routing: Routing,
    pub entry: Entry,
    pub notes: Vec<String>,
    #[allow(dead_code)] // consumed by layouts that start from this arrangement
    pub arrangement: Option<(Arrangement, GroupTree)>,
    #[allow(dead_code)] // alternative arrangements retained for subsequent layout stages
    pub others: Vec<Arrangement>,
}

pub(crate) struct Tree<'a> {
    problem: &'a LevelProblem,
    s: &'a Structure,
    options: &'a SolverOptions,
    groups: GroupTree,
    left_out: Vec<String>,
    leaves: Vec<usize>,
    node_of: BTreeMap<usize, usize>,
    level: BTreeMap<usize, i64>,
    pairs: Vec<Pair>,
    rules: Rules,
    line_rank: Option<crate::lines::Rank>,
}

const ROUNDS: usize = 3;

/// How many of the arrangements a search inside the lines layout tried and did not step to it
/// hands on besides those it stepped through, the best by its rank first: the line search may draw
/// one of them better than the tree's own wires do.
const TRIED_KEPT: usize = 4;

const RELEASES: usize = 3;

/// The note of a level with no ROUTE whose components the facts kept all fix ([`crate::fixed::free`]).
pub(crate) const FIXED_NOTE: &str =
    "tree: the facts kept fix the position and the orientation of every component; no arrangement is searched";

/// Description, arrangement, moved leaves, and whether it turns or mirrors those leaves.
type Move = (String, Arrangement, Vec<usize>, bool);

#[derive(Default)]
pub(crate) struct Stop {
    placed: std::cell::Cell<u64>,
    routed: std::cell::Cell<u64>,
    best_at: std::cell::Cell<Option<u64>>,
}

/// A deterministic estimate for the initial tree phase, independent of the
/// requested time/work limit and of the tableau's structural variable numbering.
#[derive(Clone, Copy)]
struct Refinement {
    pivots: u64,
    expansions: u64,
    pivot_ns: u64,
    limit_ns: u64,
    /// The work of the level at which it stops too ([`Allowance::work`]).
    work: Option<u64>,
}

/// How far the group-tree start of the lines layout refines its arrangement past the first one and
/// its rounds: the solver's estimate of the nanoseconds it spends ([`Refinement`]), and the work of
/// the level ([`crate::budget::consumed`]), whichever it reaches first. Both are counts, not the
/// clock, so that where it stops does not depend on how busy the machine is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Allowance {
    pub ns: u64,
    pub work: Option<u64>,
}

impl Refinement {
    fn for_problem(problem: &LevelProblem, work: &Work, allowance: Allowance) -> Self {
        // The operation estimate scales with the coordinate problem, including
        // semantic objects without a drawing, rather than just its visible boxes.
        Self { work: allowance.work, ..Self::new(problem.objects.len() as u64, work, allowance.ns) }
    }

    fn new(objects: u64, work: &Work, limit_ns: u64) -> Self {
        Self {
            pivots: work.pivots,
            expansions: work.astar_expansions,
            pivot_ns: 4_754u64.saturating_add(157u64.saturating_mul(objects)),
            limit_ns,
            work: None,
        }
    }

    fn reached(self, cx: Cx<'_>, work: &Work) -> bool {
        work.pivots
            .saturating_sub(self.pivots)
            .saturating_mul(self.pivot_ns)
            .saturating_add(work.astar_expansions.saturating_sub(self.expansions).saturating_mul(114))
            >= self.limit_ns
            || self.work.is_some_and(|w| cx.consumed() >= w)
    }

    /// Whether it is reached, which the budget then notes for the replay of the solve.
    fn stops(self, cx: Cx<'_>, work: &Work) -> bool {
        let reached = self.reached(cx, work);
        if reached {
            cx.note_tree_stop();
        }
        reached
    }
}

impl Stop {
    pub(crate) fn reached(&self, cx: Cx<'_>, _work: &Work) -> bool {
        !cx.permit(crate::budget::Step::Candidate, 1)
    }
}

pub(crate) fn lay_out(
    cx: Cx<'_>,
    problem: &LevelProblem,
    s: &Structure,
    options: &SolverOptions,
    work: &mut Work,
    stop: &Stop,
) -> Laid {
    lay_out_from(cx, Tree::new(cx, problem, s, options), work, stop, None)
}

pub(crate) fn lay_out_from(
    cx: Cx<'_>,
    tree: Tree<'_>,
    work: &mut Work,
    stop: &Stop,
    allowance: Option<Allowance>,
) -> Laid {
    let refinement = allowance.map(|a| Refinement::for_problem(tree.problem, work, a));
    let (first, kept) = tree.keep_aligns(cx, tree.first(cx, work));
    let mut notes = Vec::new();
    if !tree.left_out.is_empty() {
        notes.push(format!(
            "tree: {} the tree leaves out, as each crosses one taken in before: {}",
            count(tree.left_out.len(), "group"),
            tree.left_out.join("; ")
        ));
    }
    if !kept.is_empty() {
        notes.push(format!("tree: the first arrangement keeps its aligned pairs whole by {}", kept.join("; ")));
    }
    notes.push(format!("tree: the first arrangement: {}", tree.describe(&first)));
    stop.placed.set(stop.placed.get() + 1);
    stop.routed.set(stop.routed.get() + 1);
    let rounds = ROUNDS;
    let (best, taken) = tree.evaluate_rounds(cx, &first, rounds, work);
    // The first arrangement is the drawing a level falls back on. When the limit stopped its
    // coordinates, the search is over and that drawing taken: it is evaluated again in its finish,
    // within the rest of the limit (`budget::finish`), placed, routed and straightened, its work
    // counted with the rest; otherwise its objects would be left where the resolution put them, on
    // top of one another.
    let (best, taken) = if !best.placed.optimised && cx.stopped() && !best.placed.overlaps.is_empty() {
        cx.finish();
        let best = tree.evaluate_fallback(cx, &first, work);
        notes.push("tree: the first arrangement placed in the finish of the drawing, the search stopped".to_string());
        (best, 0)
    } else {
        (best, taken)
    };
    if rounds > 0 {
        notes.push(format!("tree: {taken} of {rounds} rounds of straightening after routing kept"));
    }
    let broken = tree.broken_rules(&first);
    if !broken.is_empty() {
        notes.push(format!(
            "tree: the first arrangement breaks {} of the facts' rules for lists: {}",
            broken.len(),
            broken.join("; ")
        ));
    }
    let start = first.clone();
    // The shared budget always bounds initialization. A local stage allowance may stop
    // subsequent improvements, but must not manufacture an unfinished initial baseline. Where the
    // facts kept fix every component, no arrangement places one otherwise: none is searched. Not
    // where the level has ROUTEs: the line search starts from the arrangement taken, and searched or
    // not it would then route otherwise
    let fixed = tree.problem.routes.is_empty() && crate::fixed::free(tree.problem, tree.s).is_none();
    let (arr, best, said, path, tried) = if fixed {
        let said = vec![FIXED_NOTE.to_string()];
        (first, best, said, Vec::new(), Vec::new())
    } else if cx.search_cut() {
        // the search was stopped: its finish searches nothing more
        (first, best, Vec::new(), Vec::new(), Vec::new())
    } else {
        tree.search(cx, first, best, rounds, true, work, stop, refinement)
    };
    notes.extend(said);
    let mut others: Vec<Arrangement> = Vec::new();
    for a in std::iter::once(start).chain(path).chain(tried) {
        if a != arr && !others.contains(&a) {
            others.push(a);
        }
    }
    let candidate = Candidate { values: arr.values.clone(), ways: arr.ways.clone(), rows: Vec::new(), origin: "tree" };
    let best = tree.clear_facing_labels(cx, &arr, &candidate, best, work);
    if let Some(rank) = &tree.line_rank {
        notes.push(rank.note(tree.s));
    }
    let Evaluated { placed, routing, entry } = tree.given(cx, best);
    let arrangement = Some((arr.clone(), tree.groups.clone()));
    Laid { candidate, placed, routing, entry, notes, arrangement, others }
}

impl<'a> Tree<'a> {
    pub(crate) fn new(cx: Cx<'_>, problem: &'a LevelProblem, s: &'a Structure, options: &'a SolverOptions) -> Tree<'a> {
        let (groups, left_out) = (s.tree.clone(), Vec::new());
        let mut node_of: BTreeMap<usize, usize> = BTreeMap::new();
        for (n, node) in groups.nodes.iter().enumerate() {
            for &k in &node.own {
                node_of.insert(k, n);
            }
        }
        let mut leaves: Vec<usize> = s.elements.clone();
        leaves.sort_unstable();
        let pairs = s.pairs.clone();
        let mut tree = Tree {
            problem,
            s,
            options,
            groups,
            left_out,
            leaves,
            node_of,
            level: BTreeMap::new(),
            pairs,
            rules: Rules::default(),
            line_rank: None,
        };
        if !cx.permit(crate::budget::Step::Structure, tree.leaves.len()) {
            return tree;
        }
        tree.rules = tree.rules(cx);
        if !cx.stopped() {
            tree.level = tree.levels(cx);
        }
        tree
    }

    fn touched(&self, f: usize, axis: usize) -> Vec<usize> {
        let mut out = BTreeSet::new();
        for p in &self.s.model.units[f].touched[axis] {
            let k = match p {
                PointId::Origin(k) | PointId::Pin(k, _) | PointId::PinPosition(k, _) => *k,
                _ => continue,
            };
            if self.node_of.contains_key(&k) {
                out.insert(k);
            }
        }
        out.into_iter().collect()
    }

    fn leaves_of(&self, r: &PointRef, out: &mut Vec<usize>) {
        match r {
            PointRef::Origin(k)
            | PointRef::Pin { object: k, .. }
            | PointRef::SymbolPin { object: k, .. }
            | PointRef::PinPosition { object: k, .. } => {
                if self.node_of.contains_key(k) {
                    out.push(*k);
                }
            }
            PointRef::Centre(members) => {
                for m in members {
                    self.leaves_of(m, out);
                }
            }
        }
    }

    fn aligned_on(&self, f: usize, on: Axis) -> bool {
        match &self.problem.facts[f].kind {
            FactKind::Align { axis, .. } => *axis == on,
            _ => false,
        }
    }

    fn directed(&self, cx: Cx<'_>, axis: Axis, origins: bool) -> BTreeSet<(usize, usize)> {
        let a = usize::from(axis == Axis::Y);
        let at = |ms: &[PointRef]| -> Vec<(usize, Q)> {
            let mut out = Vec::new();
            for m in ms.iter().filter(|m| {
                !(origins
                    && matches!(m, PointRef::Pin { .. } | PointRef::SymbolPin { .. } | PointRef::PinPosition { .. }))
            }) {
                let Some(v) = point_value(self.problem, &self.s.witness, m, a, 0) else { continue };
                let mut ks = Vec::new();
                self.leaves_of(m, &mut ks);
                out.extend(ks.into_iter().map(|k| (k, v.clone())));
            }
            out
        };
        let before = |p: &Q, q: &Q| if a == 0 { p < q } else { p > q };
        let mut out = BTreeSet::new();
        for &f in &self.s.kept {
            if !cx.permit(crate::budget::Step::Structure, self.leaves.len()) {
                break;
            }
            match &self.problem.facts[f].kind {
                FactKind::Order { axis: on, sense, members } | FactKind::Distribute { axis: on, sense, members }
                    if *on == axis && *sense != Sense::Either =>
                {
                    let at = at(members);
                    for (x, vx) in &at {
                        if !cx.permit(crate::budget::Step::Structure, at.len()) {
                            return out;
                        }
                        out.extend(at.iter().filter(|(y, vy)| x != y && before(vx, vy)).map(|(y, _)| (*x, *y)));
                    }
                }
                FactKind::Distance { axis: on, sense, min, from, to, .. }
                    if *on == axis && *sense != Sense::Either && min.is_some_and(|m| m >= 0.0) =>
                {
                    let (f, t) = (at(from), at(to));
                    for (x, vx) in f.iter().chain(&t) {
                        for (y, vy) in f.iter().chain(&t) {
                            if !cx.permit(crate::budget::Step::Structure, f.len().saturating_add(t.len())) {
                                return out;
                            }
                            let across = f.iter().any(|(k, _)| k == x) != f.iter().any(|(k, _)| k == y);
                            if x != y && across && before(vx, vy) {
                                out.insert((*x, *y));
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    fn rules(&self, cx: Cx<'_>) -> Rules {
        let above = self.directed(cx, Axis::Y, false);
        let above_pins = above.difference(&self.directed(cx, Axis::Y, true)).copied().collect();
        let mut rules = Rules { left: self.directed(cx, Axis::X, false), above, above_pins, ..Rules::default() };
        for &f in &self.s.kept {
            if !cx.permit(crate::budget::Step::Structure, self.leaves.len()) {
                break;
            }
            for (on, list) in [(Axis::Y, &mut rules.same_y), (Axis::X, &mut rules.same_x)] {
                if self.aligned_on(f, on) {
                    let ks = self.touched(f, usize::from(on == Axis::Y));
                    list.extend(ks.windows(2).map(|w| (w[0], w[1])));
                }
            }
        }
        rules
    }

    fn left_of(&self, flipped: &BTreeSet<usize>) -> BTreeSet<(usize, usize)> {
        let mut out = self.rules.left.clone();
        for (r, rev) in self.s.reversible.iter().enumerate() {
            let flip = flipped.contains(&r);
            out.extend(rev.pairs.iter().map(|&(a, b)| if flip { (b, a) } else { (a, b) }));
        }
        out
    }

    pub(crate) fn broken(&self, arr: &Arrangement) -> usize {
        self.broken_rules(arr).len()
    }

    /// The aligned pairs an arrangement splits: the members of an ALIGN on y put in one column,
    /// or of an ALIGN on x in one row, where they can share no line.
    pub(crate) fn split_aligns(&self, arr: &Arrangement) -> BTreeSet<(usize, usize, bool)> {
        self.split_listed(arr).into_iter().collect()
    }

    /// The split aligned pairs as the rules list them: a pair two ALIGNs give is listed twice, and
    /// counted twice by [`Tree::broken`].
    fn split_listed(&self, arr: &Arrangement) -> Vec<(usize, usize, bool)> {
        let walk = self.walk(arr);
        let mut out = Vec::new();
        for (pairs, across, on_y) in [(&self.rules.same_y, Dir::Column, true), (&self.rules.same_x, Dir::Row, false)] {
            for &(a, b) in pairs {
                if matches!(lca(&walk, a, b), Some((_, d, ..)) if d == across) {
                    out.push((a, b, on_y));
                }
            }
        }
        out
    }

    /// The rules other than the aligned pairs an arrangement breaks.
    fn broken_others(&self, arr: &Arrangement) -> usize {
        self.broken(arr).saturating_sub(self.split_listed(arr).len())
    }

    /// An arrangement with the aligned pairs it splits put together again, from its lists alone:
    /// each time the list edit that leaves the fewest pairs split and breaks no more of the other
    /// rules, until none is split or no edit helps. The edits made, said.
    pub(crate) fn keep_aligns(&self, cx: Cx<'_>, mut arr: Arrangement) -> (Arrangement, Vec<String>) {
        let mut said = Vec::new();
        loop {
            let split = self.split_aligns(&arr).len();
            if split == 0 || cx.stopped() {
                return (arr, said);
            }
            let others = self.broken_others(&arr);
            let best = self
                .neighbours(cx, &arr)
                .into_iter()
                .filter(|m| !m.3)
                .map(|mut m| {
                    self.settle_flips(&mut m.1);
                    (self.split_aligns(&m.1).len(), self.broken_others(&m.1), m)
                })
                .filter(|(n, o, _)| *n < split && *o <= others)
                .min_by_key(|(n, o, _)| (*n, *o));
            let Some((_, _, m)) = best else { return (arr, said) };
            said.push(m.0);
            arr = m.1;
        }
    }

    pub(crate) fn broken_rules(&self, arr: &Arrangement) -> Vec<String> {
        let walk = self.walk(arr);
        let mut out = Vec::new();
        let lca = |a: usize, b: usize| lca(&walk, a, b);
        let name = |k: usize| self.leaf_name(k);
        for &(a, b) in &self.left_of(&arr.flipped) {
            if let Some((_, Dir::Row, ia, ib)) = lca(a, b) {
                if ia > ib {
                    out.push(format!("{} left of {}", name(a), name(b)));
                }
            }
        }
        for &(a, b) in &self.rules.above {
            if let Some((_, Dir::Column, ia, ib)) = lca(a, b) {
                if ia > ib {
                    out.push(format!("{} above {}", name(a), name(b)));
                }
            }
        }
        for &(a, b) in &self.rules.same_y {
            if matches!(lca(a, b), Some((_, Dir::Column, ..))) {
                out.push(format!("{} on the height of {}", name(a), name(b)));
            }
        }
        for &(a, b) in &self.rules.same_x {
            if matches!(lca(a, b), Some((_, Dir::Row, ..))) {
                out.push(format!("{} on the vertical line of {}", name(a), name(b)));
            }
        }
        for b in &arr.bound {
            let Some((x, y, dir)) = b.together else { continue };
            match lca(x, y) {
                Some((_, d, ia, ib)) if d == dir && ia.abs_diff(ib) == 1 => {}
                _ => out.push(format!("{} bound to {}", name(x), name(y))),
            }
        }
        out
    }

    fn levels(&self, cx: Cx<'_>) -> BTreeMap<usize, i64> {
        let s = self.s;
        let mut level: BTreeMap<usize, i64> = BTreeMap::new();
        for (r, row) in s.rows.iter().enumerate() {
            for &k in row {
                level.insert(k, r as i64);
            }
        }
        let last = s.rows.len() as i64;
        for &k in &s.elements {
            level.entry(k).or_insert(last);
        }
        crate::tree_hang::levels(cx, s, &mut level);
        let mut class: BTreeMap<usize, usize> = s.elements.iter().map(|&k| (k, k)).collect();
        let find = |class: &BTreeMap<usize, usize>, mut k: usize| {
            while class[&k] != k {
                k = class[&k];
            }
            k
        };
        let mut joins: Vec<(usize, usize)> = Vec::new();
        for &(a, b) in &self.rules.same_y {
            joins.push((a, b));
        }
        for p in &self.pairs {
            joins.push((p.a, p.b));
        }
        for (a, b) in joins {
            if !(class.contains_key(&a) && class.contains_key(&b)) {
                continue;
            }
            let (ra, rb) = (find(&class, a), find(&class, b));
            if ra != rb {
                class.insert(ra.max(rb), ra.min(rb));
            }
        }
        let mut of_class: BTreeMap<usize, i64> = BTreeMap::new();
        for &k in &s.elements {
            let r = find(&class, k);
            let l = level[&k];
            let e = of_class.entry(r).or_insert(l);
            *e = (*e).min(l);
        }
        let above: Vec<(usize, usize, i64)> = self
            .rules
            .above
            .iter()
            .filter(|(a, b)| class.contains_key(a) && class.contains_key(b))
            .map(|&(a, b)| (find(&class, a), find(&class, b), i64::from(!self.rules.above_pins.contains(&(a, b)))))
            .filter(|(a, b, _)| a != b)
            .collect();
        for _ in 0..of_class.len() {
            if !cx.permit(crate::budget::Step::Structure, above.len()) {
                break;
            }
            let mut moved = false;
            for &(a, b, down) in &above {
                let la = of_class[&a];
                if of_class[&b] < la + down {
                    of_class.insert(b, la + down);
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }
        let used: Vec<i64> = of_class.values().copied().collect::<BTreeSet<i64>>().into_iter().collect();
        s.elements
            .iter()
            .map(|&k| {
                let l = of_class[&find(&class, k)];
                (k, used.iter().position(|u| *u == l).unwrap_or(0) as i64)
            })
            .collect()
    }

    fn port_level(&self, k: usize) -> i64 {
        for &(a, b) in &self.rules.same_y {
            let other = if a == k {
                b
            } else if b == k {
                a
            } else {
                continue;
            };
            if let Some(l) = self.level.get(&other) {
                return *l;
            }
        }
        let mut ls: Vec<i64> = self.s.attach_pins(k).iter().filter_map(|p| self.level.get(&p.0).copied()).collect();
        ls.sort_unstable();
        if ls.is_empty() {
            return 0;
        }
        ls[(ls.len() - 1) / 2]
    }

    fn span(&self, arr: &Arrangement, item: &Item) -> (i64, i64) {
        let mut ls = Vec::new();
        for k in self.item_leaves(arr, item) {
            ls.push(match self.level.get(&k) {
                Some(l) => *l,
                None => self.port_level(k),
            });
        }
        (ls.iter().copied().min().unwrap_or(0), ls.iter().copied().max().unwrap_or(0))
    }

    fn item_leaves(&self, arr: &Arrangement, item: &Item) -> Vec<usize> {
        let mut out = Vec::new();
        self.collect(arr, item, &mut out);
        out
    }

    fn collect(&self, arr: &Arrangement, item: &Item, out: &mut Vec<usize>) {
        match item {
            Item::Leaf(k) => out.push(*k),
            Item::Group(n) => {
                if let Some(it) = arr.lists.get(*n).and_then(|x| x.as_ref()) {
                    self.collect(arr, it, out);
                }
            }
            Item::List(_, items) => {
                for it in items {
                    self.collect(arr, it, out);
                }
            }
        }
    }

    fn walk(&self, arr: &Arrangement) -> Walk {
        let mut w = Walk::default();
        if let Some(root) = arr.lists.first().and_then(|x| x.as_ref()) {
            self.walk_item(arr, root, &mut Vec::new(), &mut w);
        }
        w
    }

    fn walk_item(&self, arr: &Arrangement, item: &Item, chain: &mut Vec<Step>, w: &mut Walk) {
        match item {
            Item::Leaf(k) => {
                w.chains.insert(*k, chain.clone());
            }
            Item::Group(n) => {
                if let Some(it) = arr.lists.get(*n).and_then(|x| x.as_ref()) {
                    self.walk_item(arr, it, chain, w);
                }
            }
            Item::List(dir, items) => {
                let id = w.lists.len();
                let leaves: Vec<Vec<usize>> = items.iter().map(|it| self.item_leaves(arr, it)).collect();
                w.lists.push((*dir, leaves));
                for (index, it) in items.iter().enumerate() {
                    chain.push(Step { list: id, dir: *dir, index, len: items.len() });
                    self.walk_item(arr, it, chain, w);
                    chain.pop();
                }
            }
        }
    }

    pub(crate) fn describe(&self, arr: &Arrangement) -> String {
        let mut parts = Vec::new();
        for (n, list) in arr.lists.iter().enumerate() {
            let Some(item) = list else { continue };
            let name = if n == 0 { "root".to_string() } else { self.node_name(n) };
            parts.push(format!("{name} {}", self.item_text(item)));
        }
        parts.join("; ")
    }

    fn node_name(&self, n: usize) -> String {
        match self.groups.nodes[n].kind {
            NodeKind::Group(g) => match self.problem.groups.get(g) {
                Some(group) if group.direct => group.label.clone(),
                _ => {
                    let members = &self.groups.nodes[n].members;
                    let mut names: Vec<&str> =
                        members.iter().take(3).map(|&k| self.problem.objects[k].label.as_str()).collect();
                    if members.len() > 3 {
                        names.push("...");
                    }
                    format!("group({})", names.join(" "))
                }
            },
            NodeKind::Attached(k) => format!("{}+", self.problem.objects[k].label),
            _ => format!("node {n}"),
        }
    }

    fn leaf_name(&self, k: usize) -> String {
        self.problem.objects[k].label.clone()
    }

    fn item_text(&self, item: &Item) -> String {
        match item {
            Item::Leaf(k) => self.leaf_name(*k),
            Item::Group(n) => self.node_name(*n),
            Item::List(dir, items) => {
                let inner: Vec<String> = items.iter().map(|i| self.item_text(i)).collect();
                format!("{}[{}]", if *dir == Dir::Row { "row" } else { "column" }, inner.join(", "))
            }
        }
    }

    fn code(&self, arr: &Arrangement) -> Vec<u32> {
        let ori = orientations(self.s, &arr.values, &arr.ways);
        let mut code: Vec<u32> = (0..self.s.objects.len())
            .filter(|&k| self.s.objects[k].oriented)
            .map(|k| u32::from(crate::orient::index(ori[k])))
            .collect();
        fn write(item: &Item, code: &mut Vec<u32>) {
            match item {
                Item::Leaf(k) => code.push(10 + 2 * *k as u32),
                Item::Group(n) => code.push(11 + 2 * *n as u32),
                Item::List(dir, items) => {
                    // A singleton adds no ordering. Giving it a distinct tie code can reward
                    // endlessly wrapping the same drawing in rows and columns.
                    if items.len() == 1 {
                        write(&items[0], code);
                        return;
                    }
                    code.push(if *dir == Dir::Row { 0 } else { 2 });
                    for it in items {
                        write(it, code);
                    }
                    code.push(1);
                }
            }
        }
        for (n, list) in arr.lists.iter().enumerate() {
            code.push(u32::MAX - n as u32);
            if let Some(item) = list {
                write(item, &mut code);
            }
        }
        code.extend(arr.ways.iter().map(|w| *w as u32));
        for b in &arr.bound {
            code.extend([u32::MAX, b.tie.a as u32, b.tie.b as u32, b.tie.axis as u32]);
        }
        code
    }

    fn boxes(&self, ori: &[Orient]) -> BTreeMap<usize, [Q; 4]> {
        self.leaves.iter().map(|&k| (k, effective_box(self.s, k, ori))).collect()
    }

    fn sketch(&self, arr: &Arrangement, ori: &[Orient]) -> Vec<[Q; 2]> {
        let s = self.s;
        let boxes = self.boxes(ori);
        let mut g = s.witness.clone();
        g.orient = ori.to_vec();
        if let Some(root) = arr.lists.first().and_then(|x| x.as_ref()) {
            let mut sizes: BTreeMap<*const Item, [Q; 2]> = BTreeMap::new();
            self.size(arr, root, &boxes, &mut sizes);
            self.pack(arr, root, Q::zero(), Q::zero(), &boxes, &sizes, &mut g.origin);
        }
        for (j, info) in s.objects.iter().enumerate() {
            if let Some(stub) = &info.stub {
                let h = stub.host.0;
                if let Some(at) = s.stub_at(j, ori[h], ori[j]) {
                    let base = g.origin[h].clone();
                    g.origin[j] = [&base[0] + &at[0], &base[1] + &at[1]];
                }
            }
        }
        s.origins(self.problem, &g)
    }

    fn size(
        &self,
        arr: &Arrangement,
        item: &Item,
        boxes: &BTreeMap<usize, [Q; 4]>,
        sizes: &mut BTreeMap<*const Item, [Q; 2]>,
    ) -> [Q; 2] {
        let out = match item {
            Item::Leaf(k) => {
                let b = boxes.get(k).cloned().unwrap_or_else(empty_box);
                [&b[2] - &b[0], &b[3] - &b[1]]
            }
            Item::Group(n) => match arr.lists.get(*n).and_then(|x| x.as_ref()) {
                Some(it) => self.size(arr, it, boxes, sizes),
                None => [Q::zero(), Q::zero()],
            },
            Item::List(dir, items) => {
                let each: Vec<[Q; 2]> = items.iter().map(|it| self.size(arr, it, boxes, sizes)).collect();
                let gaps = int(items.len().saturating_sub(1) as i64);
                let (along, across) = if *dir == Dir::Row { (0, 1) } else { (1, 0) };
                let total: Q = each.iter().map(|e| e[along].clone()).sum::<Q>()
                    + gaps * int(if *dir == Dir::Row { HGAP } else { VGAP });
                let most = each.iter().map(|e| e[across].clone()).max().unwrap_or_default();
                if *dir == Dir::Row {
                    [total, most]
                } else {
                    [most, total]
                }
            }
        };
        sizes.insert(item as *const Item, out.clone());
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn pack(
        &self,
        arr: &Arrangement,
        item: &Item,
        left: Q,
        top: Q,
        boxes: &BTreeMap<usize, [Q; 4]>,
        sizes: &BTreeMap<*const Item, [Q; 2]>,
        origin: &mut [[Q; 2]],
    ) {
        match item {
            Item::Leaf(k) => {
                let b = boxes.get(k).cloned().unwrap_or_else(empty_box);
                origin[*k] = [&left - &b[0], &top - &b[3]];
            }
            Item::Group(n) => {
                if let Some(it) = arr.lists.get(*n).and_then(|x| x.as_ref()) {
                    self.pack(arr, it, left, top, boxes, sizes, origin);
                }
            }
            Item::List(dir, items) => {
                let whole = sizes[&(item as *const Item)].clone();
                let two = int(2);
                let (mut x, mut y) = (left, top);
                for it in items {
                    let size = sizes[&(it as *const Item)].clone();
                    match dir {
                        Dir::Row => {
                            let t = &y - (&whole[1] - &size[1]) / &two;
                            self.pack(arr, it, x.clone(), t, boxes, sizes, origin);
                            x = &x + &size[0] + int(HGAP);
                        }
                        Dir::Column => {
                            let l = &x + (&whole[0] - &size[0]) / &two;
                            self.pack(arr, it, l, y.clone(), boxes, sizes, origin);
                            y = &y - &size[1] - int(VGAP);
                        }
                    }
                }
            }
        }
    }

    fn node_items(&self, arr: &Arrangement, node: usize) -> Vec<Item> {
        let n = &self.groups.nodes[node];
        let mut items: Vec<Item> = Vec::new();
        for &c in &n.children {
            if arr.lists.get(c).is_some_and(|x| x.is_some()) {
                items.push(Item::Group(c));
            }
        }
        for &k in &self.leaves {
            if self.node_of.get(&k) == Some(&node) {
                items.push(Item::Leaf(k));
            }
        }
        items
    }

    fn order_row(&self, arr: &Arrangement, items: Vec<Item>, key: &dyn Fn(&Item) -> Q) -> Vec<Item> {
        let before = self.left_of(&arr.flipped);
        let n = items.len();
        let mut first_leaf = vec![0usize; n];
        let mut leaf_to_item: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, it) in items.iter().enumerate() {
            let mut min_leaf: Option<usize> = None;
            for leaf in self.item_leaves(arr, it) {
                leaf_to_item.insert(leaf, i);
                min_leaf = Some(min_leaf.map_or(leaf, |m| m.min(leaf)));
            }
            first_leaf[i] = min_leaf.unwrap_or(0);
        }
        let mut edges: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut add_edge = |a: usize, b: usize| {
            if let (Some(&i), Some(&j)) = (leaf_to_item.get(&a), leaf_to_item.get(&b)) {
                if i != j {
                    edges.insert((i, j));
                }
            }
        };
        for &(a, b) in &before {
            add_edge(a, b);
        }
        for p in &self.pairs {
            let mut check = |a: usize, b: usize| {
                if !before.contains(&(b, a)) {
                    add_edge(a, b);
                }
            };
            check(p.a, p.b);
            if let Some(ax) = p.axis {
                check(p.a, ax);
                check(ax, p.b);
            }
        }
        let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut indeg = vec![0usize; n];
        for (i, j) in edges {
            adj[i].push(j);
            indeg[j] += 1;
        }
        let ranks: Vec<(Q, usize)> = (0..n).map(|i| (key(&items[i]), first_leaf[i])).collect();
        let mut ready: BTreeSet<(Q, usize, usize)> = BTreeSet::new();
        for i in 0..n {
            if indeg[i] == 0 {
                ready.insert((ranks[i].0.clone(), ranks[i].1, i));
            }
        }
        let mut done = vec![false; n];
        let mut out = Vec::with_capacity(n);
        while out.len() < n {
            let pick = ready
                .pop_first()
                .map(|(_, _, j)| j)
                .or_else(|| (0..n).filter(|&j| !done[j]).min_by(|&a, &b| ranks[a].cmp(&ranks[b]).then(a.cmp(&b))));
            let Some(j) = pick else { break };
            done[j] = true;
            out.push(j);
            for &nxt in &adj[j] {
                indeg[nxt] -= 1;
                if indeg[nxt] == 0 && !done[nxt] {
                    ready.insert((ranks[nxt].0.clone(), ranks[nxt].1, nxt));
                }
            }
        }
        let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
        out.into_iter().filter_map(|j| slots[j].take()).collect()
    }

    fn cut(&self, arr: &Arrangement, items: Vec<Item>, key: &dyn Fn(&Item) -> Q, ykey: &dyn Fn(&Item) -> Q) -> Item {
        if items.len() == 1 {
            return items.into_iter().next().expect("one item");
        }
        let spans: Vec<(i64, i64)> = items.iter().map(|it| self.span(arr, it)).collect();
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&i| (spans[i], i));
        let mut bands: Vec<Vec<usize>> = Vec::new();
        let mut bottom = i64::MIN;
        for i in order {
            let (t, b) = spans[i];
            match bands.last_mut() {
                Some(band) if t <= bottom => {
                    band.push(i);
                    bottom = bottom.max(b);
                }
                _ => {
                    bands.push(vec![i]);
                    bottom = b;
                }
            }
        }
        let mut slots: Vec<Option<Item>> = items.into_iter().map(Some).collect();
        let mut bands: Vec<Vec<Item>> =
            bands.into_iter().map(|b| b.into_iter().filter_map(|i| slots[i].take()).collect()).collect();
        if bands.len() > 1 {
            let lists = bands.into_iter().map(|b| self.band(arr, b, key, ykey)).collect();
            return Item::List(Dir::Column, lists);
        }
        self.band(arr, bands.pop().unwrap_or_default(), key, ykey)
    }

    fn band(&self, arr: &Arrangement, items: Vec<Item>, key: &dyn Fn(&Item) -> Q, ykey: &dyn Fn(&Item) -> Q) -> Item {
        if items.len() == 1 {
            return items.into_iter().next().expect("one item");
        }
        let spans: Vec<(i64, i64)> = items.iter().map(|it| self.span(arr, it)).collect();
        let (top, bottom) =
            (spans.iter().map(|s| s.0).min().unwrap_or(0), spans.iter().map(|s| s.1).max().unwrap_or(0));
        let order = self.order_row(arr, items, key);
        let order = self.keep_columns(arr, order);
        let sorted: Vec<(Item, bool)> = order
            .into_iter()
            .map(|it| {
                let (t, b) = self.span(arr, &it);
                (it, t == top && b == bottom)
            })
            .collect();
        if top == bottom || sorted.iter().all(|(_, s)| !*s) || sorted.iter().all(|(_, s)| *s) {
            return Item::List(Dir::Row, sorted.into_iter().map(|(it, _)| it).collect());
        }
        let mut slabs: Vec<Item> = Vec::new();
        let mut run: Vec<Item> = Vec::new();
        for (it, span) in sorted {
            if span {
                if !run.is_empty() {
                    slabs.push(self.cut(arr, std::mem::take(&mut run), key, ykey));
                }
                slabs.push(it);
            } else {
                run.push(it);
            }
        }
        if !run.is_empty() {
            slabs.push(self.cut(arr, run, key, ykey));
        }
        if slabs.len() == 1 {
            return slabs.pop().expect("one slab");
        }
        Item::List(Dir::Row, slabs)
    }

    fn keep_columns(&self, arr: &Arrangement, order: Vec<Item>) -> Vec<Item> {
        if self.rules.same_x.is_empty() {
            return order;
        }
        let n = order.len();
        let mut leaf_to_item: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, it) in order.iter().enumerate() {
            for leaf in self.item_leaves(arr, it) {
                leaf_to_item.insert(leaf, i);
            }
        }
        let mut class: Vec<usize> = (0..n).collect();
        fn find(class: &[usize], mut i: usize) -> usize {
            while class[i] != i {
                i = class[i];
            }
            i
        }
        for &(a, b) in &self.rules.same_x {
            let (Some(&i), Some(&j)) = (leaf_to_item.get(&a), leaf_to_item.get(&b)) else {
                continue;
            };
            let (ri, rj) = (find(&class, i), find(&class, j));
            if ri != rj {
                class[ri.max(rj)] = ri.min(rj);
            }
        }
        let mut by_root: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut root_order: Vec<usize> = Vec::new();
        for i in 0..n {
            let r = find(&class, i);
            by_root
                .entry(r)
                .or_insert_with(|| {
                    root_order.push(r);
                    Vec::new()
                })
                .push(i);
        }
        let mut slots: Vec<Option<Item>> = order.into_iter().map(Some).collect();
        let mut out = Vec::with_capacity(n);
        for r in root_order {
            if let Some(group) = by_root.remove(&r) {
                for j in group {
                    if let Some(it) = slots[j].take() {
                        out.push(it);
                    }
                }
            }
        }
        out
    }

    fn barycentre(&self, arr: &Arrangement, item: &Item, at: &[[Q; 2]], ori: &[Orient], axis: usize) -> Q {
        let s = self.s;
        let members = self.item_leaves(arr, item);
        let inside: BTreeSet<usize> = members.iter().copied().collect();
        let mut sum = Q::zero();
        let mut count = 0i64;
        for &m in &members {
            for pin in 0..s.pins(m).len() {
                for t in s.connections.targets_of((m, pin)) {
                    if inside.contains(&t.0) || !self.node_of.contains_key(&t.0) {
                        continue;
                    }
                    if let Some(q) = s.pin_at(at, ori, t.0, t.1) {
                        sum += &q[axis];
                        count += 1;
                    }
                }
            }
        }
        if count > 0 {
            sum / int(count)
        } else {
            members.iter().map(|&m| at[m][axis].clone()).sum::<Q>() / int(members.len().max(1) as i64)
        }
    }

    fn build(
        &self,
        arr: &mut Arrangement,
        key: &dyn Fn(&Arrangement, &Item) -> Q,
        ykey: &dyn Fn(&Arrangement, &Item) -> Q,
    ) {
        let ori = orientations(self.s, &arr.values, &arr.ways);
        for node in self.groups.post_order() {
            let mut items = self.node_items(arr, node);
            // an object attached by a usage of one role starts beside the pin it is attached to
            // ([`crate::structure::ObjectInfo::attach_host`]): next to the pin's owner, in the list
            // of the group that owner is in, on the side the pin leaves by; the search then moves
            // it as any item of that list
            let mut beside: Vec<(usize, usize, Item, (Dir, bool))> = Vec::new();
            for &k in &self.leaves {
                let Some(host) = self.s.objects[k].attach_host else { continue };
                if self.node_of.get(&k) != Some(&node) || host.0 == k {
                    continue;
                }
                let carrier = items.iter().find(|it| match it {
                    Item::Leaf(j) => *j == host.0,
                    Item::Group(c) => self.node_of.get(&host.0).is_some_and(|n| self.subtree(*c).contains(n)),
                    Item::List(..) => false,
                });
                if let Some(carrier) = carrier.cloned() {
                    // before the carrier (left, above) or after it, as the pin leaves
                    let at = match self.s.exit(host.0, host.1, ori[host.0]) {
                        Some((-1, 0)) => (Dir::Row, true),
                        Some((0, 1)) => (Dir::Column, true),
                        Some((0, -1)) => (Dir::Column, false),
                        _ => (Dir::Row, false),
                    };
                    beside.push((k, host.0, carrier, at));
                }
            }
            items.retain(|it| !beside.iter().any(|(k, ..)| *it == Item::Leaf(*k)));
            let list = if items.is_empty() {
                None
            } else {
                let snapshot = arr.clone();
                let k = |it: &Item| key(&snapshot, it);
                let y = |it: &Item| ykey(&snapshot, it);
                Some(self.cut(&snapshot, items, &k, &y))
            };
            let mut list = list;
            for (k, host, carrier, (dir, first)) in beside {
                // the host in a group within this one: beside it in that group's list
                let inner = match (&carrier, self.node_of.get(&host)) {
                    (Item::Group(_), Some(&m)) if m != node => arr.lists[m]
                        .as_mut()
                        .is_some_and(|l| set_beside(l, &Item::Leaf(host), Item::Leaf(k), dir, first)),
                    _ => false,
                };
                if inner {
                    continue;
                }
                list = Some(match list {
                    Some(mut l) => {
                        if !set_beside(&mut l, &carrier, Item::Leaf(k), dir, first) {
                            l = Item::List(Dir::Row, vec![l, Item::Leaf(k)]);
                        }
                        l
                    }
                    None => Item::Leaf(k),
                });
            }
            arr.lists[node] = list;
        }
    }

    fn orient(&self, arr: &mut Arrangement) {
        let s = self.s;
        let ori = orientations(s, &arr.values, &arr.ways);
        let at = self.sketch(arr, &ori);
        let walk = self.walk(arr);
        let rows: Vec<Vec<usize>> = walk
            .lists
            .iter()
            .filter(|(d, _)| *d == Dir::Row)
            .map(|(_, items)| items.iter().filter(|l| l.len() == 1).map(|l| l[0]).collect())
            .collect();
        let mut ori = ori;
        for (c, class) in s.open.classes.iter().enumerate() {
            // a class its listed facts narrow starts where the witness has it, as the way of each
            // of those facts did; the search turns it as a whole
            if class.allowed.len() < Orient::ALL.len() {
                arr.values[c] = class.allowed[0];
                for (m, label) in &class.members {
                    ori[*m] = class.allowed[0].then(*label);
                }
                continue;
            }
            let ranked = ranked_values(s, &at, &ori, &rows, class);
            if let Some(&best) = ranked.first() {
                arr.values[c] = best;
                for (m, label) in &class.members {
                    ori[*m] = best.then(*label);
                }
            }
        }
        for p in &self.pairs {
            let (Some(ca), Some(cb)) = (s.class_of(p.a), s.class_of(p.b)) else { continue };
            if ca == cb {
                continue;
            }
            let ori = orientations(s, &arr.values, &arr.ways);
            let label_b = s.open.classes[cb].members.iter().find(|(m, _)| *m == p.b).map_or(Orient::R0, |(_, l)| *l);
            let v = ori[p.a].then(Orient::MY).then(inverse(label_b));
            if s.open.classes[cb].allows(v) && s.open.classes[cb].allowed.len() == Orient::ALL.len() {
                arr.values[cb] = v;
            }
        }
    }

    fn pointing(&self, arr: &Arrangement, dir: Dir, first: &Item, second: &Item, ori: &[Orient]) -> i64 {
        let s = self.s;
        let (la, lb): (BTreeSet<usize>, BTreeSet<usize>) =
            (self.item_leaves(arr, first).into_iter().collect(), self.item_leaves(arr, second).into_iter().collect());
        let towards = if dir == Dir::Row { (1, 0) } else { (0, -1) };
        let away = (-towards.0, -towards.1);
        let rigid = |k: usize, pin: usize| -> bool {
            let Some(c) = s.class_of(k) else { return true };
            let class = &s.open.classes[c];
            let label = class.members.iter().find(|(m, _)| *m == k).map_or(Orient::R0, |(_, l)| *l);
            let ways: BTreeSet<Option<(i64, i64)>> =
                crate::search::domain(s, class).into_iter().map(|v| s.exit(k, pin, v.then(label))).collect();
            ways.len() <= 1
        };
        let mut vote = 0i64;
        for &a in &la {
            for pin in 0..s.pins(a).len() {
                for t in s.connections.targets_of((a, pin)) {
                    if !lb.contains(&t.0) || !s.connections.routed((a, pin), t) {
                        continue;
                    }
                    for (k, q, out) in [(a, pin, away), (t.0, t.1, towards)] {
                        let w = if rigid(k, q) { 2 } else { 1 };
                        match s.exit(k, q, ori[k]) {
                            Some(e) if e == out => vote += w,
                            Some(e) if e == (-out.0, -out.1) => vote -= w,
                            _ => {}
                        }
                    }
                }
            }
        }
        vote
    }

    fn face(&self, arr: &mut Arrangement) -> bool {
        let ori = orientations(self.s, &arr.values, &arr.ways);
        let mut changed = false;
        for node in 0..arr.lists.len() {
            let Some(item) = arr.lists[node].clone() else { continue };
            let mut paths = Vec::new();
            list_paths(&item, &mut Vec::new(), &mut paths);
            for path in paths {
                let len = match arr.lists[node].as_ref().and_then(|it| list_ref(it, &path)) {
                    Some((_, items)) => items.len(),
                    None => continue,
                };
                for i in 0..len.saturating_sub(1) {
                    let Some((dir, items)) = arr.lists[node].as_ref().and_then(|it| list_ref(it, &path)) else { break };
                    if self.pointing(arr, dir, &items[i], &items[i + 1], &ori) <= 0 {
                        continue;
                    }
                    let mut trial = arr.clone();
                    if let Some(items) = trial.lists[node].as_mut().and_then(|it| list_mut(it, &path)) {
                        items.swap(i, i + 1);
                    }
                    if self.broken(&trial) <= self.broken(arr) {
                        *arr = trial;
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    pub(crate) fn first(&self, cx: Cx<'_>, work: &mut Work) -> Arrangement {
        let s = self.s;
        let _ = work;
        let flipped: BTreeSet<usize> = (0..s.reversible.len())
            .filter(|&r| {
                let pairs = &s.reversible[r].pairs;
                self.pairs.iter().any(|p| pairs.contains(&(p.b, p.a)))
                    && !self.pairs.iter().any(|p| pairs.contains(&(p.a, p.b)))
            })
            .collect();
        let mut arr = Arrangement {
            lists: vec![None; self.groups.nodes.len()],
            values: vec![Orient::R0; s.open.classes.len()],
            ways: s.open.ways.iter().map(|w| w.taken).collect(),
            flipped,
            bound: Vec::new(),
        };
        let netlist = |a: &Arrangement, it: &Item| int(self.item_leaves(a, it).into_iter().min().unwrap_or(0) as i64);
        let zero = |_: &Arrangement, _: &Item| Q::zero();
        if cx.stopped() {
            arr.lists[0] = self.witness_list();
            arr.values = s.open.classes.iter().map(|c| s.witness.orient[c.root]).collect();
            return arr;
        }
        self.build(&mut arr, &netlist, &zero);
        self.orient(&mut arr);
        let mut seen: Vec<(Vec<Option<Item>>, BTreeSet<usize>)> = vec![(arr.lists.clone(), arr.flipped.clone())];
        for _ in 0..8 {
            if !cx.permit(crate::budget::Step::Candidate, s.elements.len()) {
                break;
            }
            let ori = orientations(s, &arr.values, &arr.ways);
            let at = self.sketch(&arr, &ori);
            let x = |a: &Arrangement, it: &Item| self.barycentre(a, it, &at, &ori, 0);
            let y = |a: &Arrangement, it: &Item| self.barycentre(a, it, &at, &ori, 1);
            self.turn_open_facts(&mut arr, &x);
            self.build(&mut arr, &x, &y);
            self.orient(&mut arr);
            if self.face(&mut arr) {
                self.orient(&mut arr);
            }
            let now = (arr.lists.clone(), arr.flipped.clone());
            if seen.contains(&now) {
                break;
            }
            seen.push(now);
        }
        arr
    }

    /// Builds a fallback arrangement consistent with the witness coordinates so placed elements
    /// keep their row/column ordering without introducing contradictory order relations.
    fn witness_list(&self) -> Option<Item> {
        use std::cmp::Reverse;
        let mut placed_rows: BTreeMap<Reverse<&Q>, Vec<(&Q, usize)>> = BTreeMap::new();
        let mut fixed_x_cols: BTreeMap<&Q, Vec<usize>> = BTreeMap::new();
        let mut unplaced: Vec<usize> = Vec::new();
        for &k in &self.leaves {
            let axes = self.s.objects[k].fact_axes;
            let at = &self.s.witness.origin[k];
            if axes[1] {
                placed_rows.entry(Reverse(&at[1])).or_default().push((&at[0], k));
            } else if axes[0] {
                fixed_x_cols.entry(&at[0]).or_default().push(k);
            } else {
                unplaced.push(k);
            }
        }
        let mut rows: Vec<Item> = Vec::new();
        for (_, mut row) in placed_rows {
            row.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
            rows.push(Item::List(Dir::Row, row.into_iter().map(|(_, k)| Item::Leaf(k)).collect()));
        }
        if !fixed_x_cols.is_empty() {
            let mut cols: Vec<Item> = fixed_x_cols
                .into_values()
                .map(|col| {
                    if col.len() == 1 {
                        Item::Leaf(col[0])
                    } else {
                        Item::List(Dir::Column, col.into_iter().map(Item::Leaf).collect())
                    }
                })
                .collect();
            rows.push(if cols.len() == 1 { cols.pop().unwrap() } else { Item::List(Dir::Row, cols) });
        }
        if !unplaced.is_empty() {
            rows.push(Item::List(Dir::Row, unplaced.into_iter().map(Item::Leaf).collect()));
        }
        match rows.len() {
            0 => None,
            1 => rows.pop(),
            _ => Some(Item::List(Dir::Column, rows)),
        }
    }

    fn turn_open_facts(&self, arr: &mut Arrangement, key: &dyn Fn(&Arrangement, &Item) -> Q) {
        let s = self.s;
        let walk = self.walk(arr);
        for (r, rev) in s.reversible.iter().enumerate() {
            if self.pairs.iter().any(|p| rev.pairs.contains(&(p.a, p.b)) || rev.pairs.contains(&(p.b, p.a))) {
                continue;
            }
            let flip = arr.flipped.contains(&r);
            let mut vote = 0i64;
            for &(a, b) in &rev.pairs {
                let (a, b) = if flip { (b, a) } else { (a, b) };
                if !matches!(lca(&walk, a, b), Some((_, Dir::Row, ..))) {
                    continue;
                }
                let d = key(arr, &Item::Leaf(b)) - key(arr, &Item::Leaf(a));
                vote += if d.is_positive() {
                    1
                } else if d.is_negative() {
                    -1
                } else {
                    0
                };
            }
            if vote < 0 {
                if flip {
                    arr.flipped.remove(&r);
                } else {
                    arr.flipped.insert(r);
                }
            }
        }
    }

    fn settle_flips(&self, arr: &mut Arrangement) {
        let walk = self.walk(arr);
        for (r, rev) in self.s.reversible.iter().enumerate() {
            let (mut forward, mut backward) = (0, 0);
            for &(a, b) in &rev.pairs {
                if let Some((_, Dir::Row, ia, ib)) = lca(&walk, a, b) {
                    if ia > ib {
                        forward += 1;
                    } else {
                        backward += 1;
                    }
                }
            }
            let flip = arr.flipped.contains(&r);
            let (now, other) = if flip { (backward, forward) } else { (forward, backward) };
            if other < now {
                if flip {
                    arr.flipped.remove(&r);
                } else {
                    arr.flipped.insert(r);
                }
            }
        }
    }

    fn subtree(&self, node: usize) -> Vec<usize> {
        let mut out = vec![node];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.groups.nodes[out[i]].children.iter().copied());
            i += 1;
        }
        out
    }

    fn neighbours(&self, cx: Cx<'_>, arr: &Arrangement) -> Vec<Move> {
        let s = self.s;
        let mut out: Vec<Move> = Vec::new();
        let other = |d: Dir| if d == Dir::Row { Dir::Column } else { Dir::Row };
        for node in 0..arr.lists.len() {
            if !cx.permit(crate::budget::Step::Candidate, self.leaves.len()) {
                return out;
            }
            let Some(root) = arr.lists[node].clone() else { continue };
            let name = if node == 0 { "root".to_string() } else { self.node_name(node) };
            let mut paths = Vec::new();
            list_paths(&root, &mut Vec::new(), &mut paths);
            let with = |f: &dyn Fn(&mut Item) -> bool| -> Option<Arrangement> {
                let mut a = arr.clone();
                let item = a.lists[node].as_mut()?;
                f(item).then_some(a)
            };
            for path in &paths {
                let Some((dir, items)) = list_ref(&root, path) else { continue };
                let n = items.len();
                for i in 0..n {
                    let moved = self.item_leaves(arr, &items[i]);
                    if i + 1 < n {
                        let mut both = moved.clone();
                        both.extend(self.item_leaves(arr, &items[i + 1]));
                        if let Some(a) = with(&|it| list_mut(it, path).map(|l| l.swap(i, i + 1)).is_some()) {
                            out.push((
                                format!(
                                    "{name}: swap {} and {}",
                                    self.item_text(&items[i]),
                                    self.item_text(&items[i + 1])
                                ),
                                a,
                                both.clone(),
                                false,
                            ));
                        }
                        {
                            let wrapped = Item::List(other(dir), vec![items[i].clone(), items[i + 1].clone()]);
                            if let Some(a) = with(&|it| {
                                list_mut(it, path)
                                    .map(|l| {
                                        l.splice(i..i + 2, [wrapped.clone()]);
                                    })
                                    .is_some()
                            }) {
                                out.push((format!("{name}: wrap {}", self.item_text(&wrapped)), a, both, false));
                            }
                        }
                    }
                    if let Item::List(_, inner) = &items[i] {
                        let inner = inner.clone();
                        if let Some(a) = with(&|it| {
                            list_mut(it, path)
                                .map(|l| {
                                    l.splice(i..i + 1, inner.clone());
                                })
                                .is_some()
                        }) {
                            out.push((
                                format!("{name}: unwrap {}", self.item_text(&items[i])),
                                a,
                                moved.clone(),
                                false,
                            ));
                        }
                    }
                    for to in &paths {
                        if to == path || (to.len() > path.len() && to[..path.len()] == path[..] && to[path.len()] == i)
                        {
                            continue;
                        }
                        let Some((_, target)) = list_ref(&root, to) else { continue };
                        for at in 0..=target.len() {
                            if !cx.permit(crate::budget::Step::Candidate, self.leaves.len()) {
                                return out;
                            }
                            let item = items[i].clone();
                            let Some(a) = with(&|it| move_item(it, path, i, to, at, item.clone())) else { continue };
                            out.push((
                                format!(
                                    "{name}: move {} to place {at} of {}",
                                    self.item_text(&items[i]),
                                    self.item_text(&Item::List(
                                        list_ref(&root, to).map_or(Dir::Row, |x| x.0),
                                        target.clone()
                                    ))
                                ),
                                a,
                                moved.clone(),
                                false,
                            ));
                        }
                    }
                    if !path.is_empty() && n > 1 {
                        let (up, at) = path.split_at(path.len() - 1);
                        let at = at[0];
                        for side in [at, at + 1] {
                            let item = items[i].clone();
                            let Some(a) = with(&|it| {
                                let Some(l) = list_mut(it, path) else { return false };
                                l.remove(i);
                                let Some(parent) = list_mut(it, up) else { return false };
                                parent.insert(side, item.clone());
                                tidy(it);
                                true
                            }) else {
                                continue;
                            };
                            out.push((
                                format!("{name}: {} out of its list", self.item_text(&items[i])),
                                a,
                                moved.clone(),
                                false,
                            ));
                        }
                    }
                }
            }
            let leaves: BTreeSet<usize> = self.item_leaves(arr, &Item::Group(node)).into_iter().collect();
            let mut a = arr.clone();
            for m in self.subtree(node) {
                if let Some(it) = a.lists[m].as_mut() {
                    mirror(it);
                }
            }
            for (c, class) in s.open.classes.iter().enumerate() {
                if class.members.iter().all(|(m, _)| leaves.contains(m)) && class.allows(a.values[c].then(Orient::MY)) {
                    a.values[c] = a.values[c].then(Orient::MY);
                }
            }
            out.push((format!("{name}: mirrored"), a, leaves.into_iter().collect(), true));
        }
        for (c, class) in s.open.classes.iter().enumerate() {
            let members: Vec<usize> = class.members.iter().map(|(m, _)| *m).collect();
            let values: Vec<Orient> = crate::tree_hang::current_order(s, class).into_iter().map(|(v, _)| v).collect();
            for v in values {
                if !cx.permit(crate::budget::Step::Candidate, self.leaves.len()) {
                    return out;
                }
                if v == arr.values[c] {
                    continue;
                }
                let mut a = arr.clone();
                a.values[c] = v;
                out.push((format!("{} turned {v:?}", self.leaf_name(members[0])), a, members.clone(), true));
            }
        }
        for (i, w) in s.open.ways.iter().enumerate() {
            for v in 0..w.count {
                if v == arr.ways[i] {
                    continue;
                }
                let mut a = arr.clone();
                a.ways[i] = v;
                // a way the kept facts rule out is no arrangement: it would be drawn as the
                // witness has it, and the line search could list no orientation from it
                if crate::search_choices::classes(s, &s.open.ways, &a.ways).is_none() {
                    continue;
                }
                out.push((format!("the fact [{}] its way {v}", w.fact), a, Vec::new(), false));
            }
        }
        out
    }

    fn straight_pairs(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        eval: &Evaluated,
        ori: &[Orient],
        released: &[Tie],
    ) -> Vec<Tie> {
        let s = self.s;
        let mut candidates: Vec<Tie> = self.ties(cx, arr, ori).layers.into_iter().next().unwrap_or_default();
        candidates.extend(self.bent_ties(&eval.placed, &eval.routing));
        let at = &eval.placed.origins;
        let gori = &eval.placed.geometry.orient;
        let mut out: Vec<Tie> = Vec::new();
        for t in candidates {
            let Some((pa, pb)) = t.pins else { continue };
            if t.weight < 4 || out.contains(&t) || released.contains(&t) || arr.bound.iter().any(|b| b.tie == t) {
                continue;
            }
            let (Some(p), Some(q)) = (s.pin_at(at, gori, t.a, pa), s.pin_at(at, gori, t.b, pb)) else { continue };
            if p[t.axis] != q[t.axis] {
                continue;
            }
            let straight = eval.routing.paths.iter().any(|path| {
                let ends = (path.first(), path.last());
                let touches = matches!(ends, (Some(x), _) if *x == p || *x == q)
                    || matches!(ends, (_, Some(y)) if *y == p || *y == q);
                touches && crate::objectives::bends(path) == 0
            });
            if straight {
                out.push(t);
            }
        }
        out
    }

    fn bind(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        eval: &Evaluated,
        released: &[Tie],
    ) -> Option<(Arrangement, Vec<String>)> {
        let ori = eval.placed.geometry.orient.clone();
        let pairs = self.straight_pairs(cx, arr, eval, &ori, released);
        if pairs.is_empty() {
            return None;
        }
        let mut a = arr.clone();
        let mut said = Vec::new();
        for t in pairs {
            let dir = if t.axis == 1 { Dir::Row } else { Dir::Column };
            let mut together = None;
            for node in 0..a.lists.len() {
                let Some(root) = a.lists[node].clone() else { continue };
                let mut paths = Vec::new();
                list_paths(&root, &mut Vec::new(), &mut paths);
                for path in paths {
                    let Some((d, items)) = list_ref(&root, &path) else { continue };
                    if d != dir {
                        continue;
                    }
                    let at = |k: usize| items.iter().position(|it| *it == Item::Leaf(k));
                    let (Some(i), Some(j)) = (at(t.a), at(t.b)) else { continue };
                    if i.abs_diff(j) != 1 {
                        continue;
                    }
                    let lo = i.min(j);
                    if items.len() > 2 {
                        if let Some(l) = a.lists[node].as_mut().and_then(|it| list_mut(it, &path)) {
                            let pair = vec![l[lo].clone(), l[lo + 1].clone()];
                            l.splice(lo..lo + 2, [Item::List(dir, pair)]);
                        }
                    }
                    together = Some((t.a, t.b, dir));
                }
            }
            said.push(format!(
                "{} and {}{}",
                self.leaf_name(t.a),
                self.leaf_name(t.b),
                if together.is_some() { ", in a list of their own" } else { "" }
            ));
            a.bound.push(Bound { tie: t, together });
        }
        Some((a, said))
    }

    fn pointing_away(&self, eval: &Evaluated) -> BTreeSet<usize> {
        let s = self.s;
        let ori = &eval.placed.geometry.orient;
        let mut out = BTreeSet::new();
        for (wire, path) in eval.routing.wires.iter().zip(&eval.routing.paths) {
            if crate::objectives::bends(path) == 0 {
                continue;
            }
            let pins: Vec<PinKey> = [wire.points.first(), wire.points.last()]
                .into_iter()
                .filter_map(|w| match w {
                    Some(rnl_runtime::solution::WirePoint::Anchor(
                        PointRef::Pin { object, pin, .. } | PointRef::SymbolPin { object, pin, .. },
                    )) => Some((*object, *pin)),
                    _ => None,
                })
                .filter(|p| self.node_of.contains_key(&p.0))
                .collect();
            let (Some(a), Some(b)) = (path.first(), path.last()) else { continue };
            for &p in &pins {
                let Some(e) = s.exit(p.0, p.1, ori[p.0]) else { continue };
                let Some(at) = s.pin_at(&eval.placed.origins, ori, p.0, p.1) else { continue };
                let other = if at == *a { b } else { a };
                let d = [&other[0] - &at[0], &other[1] - &at[1]];
                if (int(e.0) * &d[0] + int(e.1) * &d[1]).is_negative() {
                    out.insert(p.0);
                }
            }
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn search(
        &self,
        cx: Cx<'_>,
        first: Arrangement,
        evaluated: Evaluated,
        rounds: usize,
        bindings: bool,
        work: &mut Work,
        stop: &Stop,
        refinement: Option<Refinement>,
    ) -> (Arrangement, Evaluated, Vec<String>, Vec<Arrangement>, Vec<Arrangement>) {
        let s = self.s;
        let better = |a: &Entry, b: &Entry| crate::score::order(self.active(), &[a.clone(), b.clone()])[0] == 1;
        let mut path: Vec<Arrangement> = Vec::new();
        let ranks = crate::tree_hang::current_ranks(s);
        let (mut current, mut eval) = (first, evaluated);
        let (mut best, mut best_eval) = (current.clone(), eval.clone());
        let mut seen: BTreeSet<Vec<u32>> = BTreeSet::new();
        seen.insert(self.code(&current));
        let mut tried = 0u64;
        let mut steps: Vec<String> = Vec::new();
        let mut bound_said: Vec<String> = Vec::new();
        let mut released: Vec<Tie> = Vec::new();
        let mut releases = 0;
        let mut finished = false;
        // inside the lines layout, the arrangements tried and not stepped to, to hand on the best
        let keep_tried = self.line_rank.is_some();
        let mut tried_all: Vec<(Entry, Arrangement)> = Vec::new();
        'search: loop {
            if refinement.is_some_and(|limit| limit.stops(cx, work)) || stop.reached(cx, work) {
                break;
            }
            if bindings {
                if let Some((a, said)) = self.bind(cx, &current, &eval, &released) {
                    if crate::annotation::estimated_work(self.problem) > 0
                        && !cx.permit_size(
                            crate::budget::Step::Placement,
                            crate::annotation::estimated_work(self.problem),
                        )
                    {
                        break 'search;
                    }
                    tried += 1;
                    let (next, _) = self.evaluate_rounds(cx, &a, rounds, work);
                    if cx.stopped() {
                        break 'search;
                    }
                    if !better(&eval.entry, &next.entry) {
                        bound_said.extend(said);
                        seen.insert(self.code(&a));
                        current = a;
                        eval = next;
                        if better(&best_eval.entry, &eval.entry) || self.code(&best) == self.code(&current) {
                            best = current.clone();
                            best_eval = eval.clone();
                        }
                    }
                }
            }
            let broken = self.broken(&current);
            // aligned members are one degree of freedom: no step puts apart a pair the arrangement keeps
            let split = self.split_aligns(&current);
            let trouble = match drawn(cx, self.problem, s, &eval.placed.geometry, &eval.routing) {
                Ok(wires) => crate::score::trouble(s, &eval.placed.origins, &eval.placed.geometry.orient, &wires),
                Err(_) => vec![0; s.objects.len()],
            };
            let away = if bindings { self.pointing_away(&eval) } else { BTreeSet::new() };
            let mut moves = self.neighbours(cx, &current);
            for m in &mut moves {
                self.settle_flips(&mut m.1);
            }
            let rank =
                |leaves: &[usize]| leaves.iter().map(|&k| trouble.get(k).copied().unwrap_or(0)).max().unwrap_or(0);
            let targeted = |m: &Move| {
                let turn = m.3;
                turn && m.2.iter().any(|k| away.contains(k))
            };
            let current_rank = |m: &Move| crate::tree_hang::move_rank(&ranks, &current, &m.1);
            // a flip of a whole class or group moves many objects at once: tried after the
            // structural moves and the one-object turns, so that it does not take the first step
            // a smaller move would have made
            let whole = |m: &Move| m.3 && m.2.len() > 1;
            let mut order: Vec<usize> = (0..moves.len()).collect();
            order.sort_by_cached_key(|&i| {
                (
                    current_rank(&moves[i]),
                    whole(&moves[i]),
                    !targeted(&moves[i]),
                    std::cmp::Reverse(rank(&moves[i].2)),
                    i,
                )
            });
            let mut stepped = false;
            for i in order {
                if refinement.is_some_and(|limit| limit.stops(cx, work)) || stop.reached(cx, work) {
                    break 'search;
                }
                let (what, arr, _, _) = &moves[i];
                if !seen.insert(self.code(arr)) || self.broken(arr) > broken {
                    continue;
                }
                if self.split_aligns(arr).iter().any(|p| !split.contains(p)) {
                    continue;
                }
                if crate::annotation::estimated_work(self.problem) > 0
                    && !cx.permit_size(crate::budget::Step::Placement, crate::annotation::estimated_work(self.problem))
                {
                    break 'search;
                }
                tried += 1;
                stop.placed.set(stop.placed.get() + 1);
                stop.routed.set(stop.routed.get() + 1);
                let next = self.screened(cx, arr, &eval.entry, rounds, work);
                if cx.stopped() {
                    break 'search;
                }
                if keep_tried {
                    tried_all.push((next.entry.clone(), arr.clone()));
                }
                if better(&eval.entry, &next.entry) {
                    steps.push(what.clone());
                    current = arr.clone();
                    path.push(current.clone());
                    eval = next;
                    stepped = true;
                    if better(&best_eval.entry, &eval.entry) {
                        best = current.clone();
                        best_eval = eval.clone();
                        stop.best_at.set(Some(stop.placed.get()));
                    }
                    break;
                }
            }
            if stepped {
                continue;
            }
            if bindings && releases < RELEASES {
                let mut unbound = current.clone();
                if let Some(b) = unbound.bound.pop() {
                    if crate::annotation::estimated_work(self.problem) > 0
                        && !cx.permit_size(
                            crate::budget::Step::Placement,
                            crate::annotation::estimated_work(self.problem),
                        )
                    {
                        break 'search;
                    }
                    let (next, _) = self.evaluate_rounds(cx, &unbound, rounds, work);
                    if cx.stopped() {
                        break 'search;
                    }
                    releases += 1;
                    released.push(b.tie.clone());
                    current = unbound;
                    eval = next;
                    seen.insert(self.code(&current));
                    continue;
                }
            }
            finished = true;
            break;
        }
        let mut notes = vec![format!(
            "tree: the search tried {tried} arrangements and took {} steps{}",
            steps.len(),
            if finished { ", none of the next ones better" } else { ", stopped by its limit" }
        )];
        if !steps.is_empty() {
            notes.push(format!("tree: the steps taken: {}", steps.join("; ")));
        }
        if bindings {
            notes.push(format!(
                "tree: {} bound, {releases} released{}{}",
                count(bound_said.len(), "pair"),
                if bound_said.is_empty() { "" } else { ": " },
                bound_said.join("; ")
            ));
        }
        notes.push(format!("tree: the arrangement taken: {}", self.describe(&best)));
        let kept = self.best_tried(&tried_all, &best, &path);
        (best, best_eval, notes, path, kept)
    }

    /// The best [`TRIED_KEPT`] of the arrangements tried, by the tree's rank, other than the one
    /// taken and those stepped through.
    fn best_tried(
        &self,
        tried: &[(Entry, Arrangement)],
        taken: &Arrangement,
        path: &[Arrangement],
    ) -> Vec<Arrangement> {
        let mut kept: Vec<Arrangement> = Vec::new();
        if tried.is_empty() {
            return kept;
        }
        let entries: Vec<Entry> = tried.iter().map(|(e, _)| e.clone()).collect();
        for i in crate::score::order(self.active(), &entries) {
            if kept.len() == TRIED_KEPT {
                break;
            }
            let a = &tried[i].1;
            if a != taken && !path.contains(a) && !kept.contains(a) {
                kept.push(a.clone());
            }
        }
        kept
    }

    fn relations(&self, cx: Cx<'_>, arr: &Arrangement, ori: &[Orient]) -> Vec<Tagged> {
        if !cx.permit(crate::budget::Step::Structure, self.leaves.len()) {
            return Vec::new();
        }
        let s = self.s;
        let grid = grid_of(self.options);
        let eff = self.boxes(ori);
        let o = |k: usize| s.model.origin_point.get(k).copied().flatten();
        let one = Q::one;
        let mut out = Vec::new();
        // a stub that hangs where no fact puts it on both axes (a [`crate::structure::Stub`] with a
        // run, of a symbol attached to an element): held at its place from its host's pin
        for (j, info) in s.objects.iter().enumerate() {
            let Some(stub) = info.stub.as_ref().filter(|stub| !stub.run.is_zero()) else { continue };
            let h = stub.host.0;
            let (Some(p), Some(q), Some(at)) = (o(j), o(h), s.stub_at(j, ori[h], ori[j])) else { continue };
            for (axis, v) in at.iter().enumerate() {
                out.push(Tagged {
                    kind: RelKind::Attachment,
                    rel: Relation::Linear {
                        axis,
                        terms: vec![(p, one()), (q, -one())],
                        lo: Some(v.clone()),
                        hi: Some(v.clone()),
                    },
                });
            }
        }
        for b in &arr.bound {
            let t = &b.tie;
            let (Some(pa), Some(pb)) = (o(t.a), o(t.b)) else { continue };
            let c = &t.cb - &t.ca;
            out.push(Tagged {
                kind: if t.axis == 1 { RelKind::Row } else { RelKind::Column },
                rel: Relation::Linear {
                    axis: t.axis,
                    terms: vec![(pa, one()), (pb, -one())],
                    lo: Some(c.clone()),
                    hi: Some(c),
                },
            });
        }
        let walk = self.walk(arr);
        for (dir, items) in &walk.lists {
            for w in items.windows(2) {
                if !cx.permit(crate::budget::Step::Structure, w[0].len().saturating_add(w[1].len())) {
                    return out;
                }
                let (first, second) = (&w[0], &w[1]);
                let (low, high, axis, gap): (Vec<Term>, Vec<Term>, usize, i64) = match dir {
                    Dir::Row => (
                        first.iter().filter_map(|&k| Some((o(k)?, up(eff[&k][2].clone(), &grid)))).collect(),
                        second.iter().filter_map(|&k| Some((o(k)?, -up(-eff[&k][0].clone(), &grid)))).collect(),
                        0,
                        HGAP,
                    ),
                    Dir::Column => (
                        second.iter().filter_map(|&k| Some((o(k)?, up(eff[&k][3].clone(), &grid)))).collect(),
                        first.iter().filter_map(|&k| Some((o(k)?, -up(-eff[&k][1].clone(), &grid)))).collect(),
                        1,
                        VGAP,
                    ),
                };
                if !low.is_empty() && !high.is_empty() {
                    out.push(Tagged { kind: RelKind::Gap, rel: Relation::Apart { axis, low, high, gap: int(gap) } });
                }
            }
        }
        out
    }

    /// The row gaps cover the elements, but two symbols pinned directly to them can
    /// still have overlapping labels. Try one more placement of the selected tree,
    /// before the line search can spend the rest of the budget and fall back to it.
    fn clear_facing_labels(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        candidate: &Candidate,
        best: Evaluated,
        work: &mut Work,
    ) -> Evaluated {
        let s = self.s;
        if s.pinned.len() < 2 || cx.stopped() || cx.search_cut() {
            return best;
        }
        let ori = &best.placed.geometry.orient;
        let at = &best.placed.origins;
        let grid = grid_of(self.options);
        let mut labels = Vec::new();
        for (&k, &((host, pin), _)) in &s.pinned {
            let Some(dir) = s.exit(host, pin, ori[host]) else { continue };
            let Some(boxes) = s.symbol_texts.get(&k) else { continue };
            for b in &boxes[usize::from(crate::orient::index(ori[k]))] {
                labels.push((k, dir, [0, 1, 2, 3].map(|i| &at[k][i % 2] + &b[i])));
            }
        }
        labels.sort_by(|a, b| a.2[0].cmp(&b.2[0]));
        let mut gaps = Vec::new();
        for (i, (a, (dx, dy), left)) in labels.iter().enumerate() {
            for (b, dir, right) in labels[i + 1..].iter().take_while(|t| t.2[0] < left[2]) {
                if !cx.permit(crate::budget::Step::Structure, 1) {
                    return best;
                }
                if *dir != (-dx, -dy) || left[1] >= right[3] || right[1] >= left[3] {
                    continue;
                }
                let axis = usize::from(*dx == 0);
                let (lo, hi, l, h) = if *dx + *dy > 0 { (*a, *b, left, right) } else { (*b, *a, right, left) };
                let (Some(p), Some(q)) = (s.model.origin_point[lo], s.model.origin_point[hi]) else { continue };
                let distance = &at[hi][axis] - &at[lo][axis];
                if distance > Q::zero() {
                    let gap = up(distance + &l[axis + 2] - &h[axis], &grid);
                    gaps.push(Tagged {
                        kind: RelKind::Gap,
                        rel: Relation::Linear {
                            axis,
                            terms: vec![(q, Q::one()), (p, -Q::one())],
                            lo: Some(gap),
                            hi: None,
                        },
                    });
                }
            }
        }
        if gaps.is_empty() {
            return best;
        }
        let orient = orientation_relations(s, candidate);
        let mut rels = self.relations(cx, arr, ori);
        rels.extend(gaps);
        let pull = self.ties(cx, arr, ori);
        let next = self.place_route_score(cx, arr, &orient, &rels, &pull, &best.entry.code, work);
        if !cx.stopped() && crate::score::order(self.active(), &[best.entry.clone(), next.entry.clone()])[0] == 1 {
            next
        } else {
            best
        }
    }

    fn ties(&self, cx: Cx<'_>, arr: &Arrangement, ori: &[Orient]) -> Pull {
        let empty = || Pull { layers: vec![Vec::new(), Vec::new()] };
        if !cx.permit(crate::budget::Step::Structure, self.leaves.len()) {
            return empty();
        }
        let s = self.s;
        let walk = self.walk(arr);
        let mut straight: Vec<Tie> = Vec::new();
        let pin = |p: PinKey, axis: usize| s.pin_offset(p.0, p.1, ori[p.0]).map(|o| o[axis].clone());
        let exit = |p: PinKey| s.exit(p.0, p.1, ori[p.0]);
        let clearance = int(CLEARANCE);
        // the nets a ROUTE draws and the auto wires written, which the solve draws alike: the wire
        // straightened between neighbours in a list. A routed net leaves each pin by its lead, so
        // between pins at right angles it is an L, the pin across a clearance above or below the
        // other; an auto wire is straight when the two pins are on one line.
        // Group each net's pins by (list, depth, item index) along the tree chains so a net of n
        // pins only pairs pins across adjacent items of a list, in O(n * depth) instead of O(n^2).
        for d in s.connections.drawn.iter().filter(|d| d.routed || d.auto) {
            let lift = |side: i64| if d.auto { Q::zero() } else { &clearance * int(side) };
            let pins: Vec<PinKey> = d
                .points
                .iter()
                .filter_map(|p| match p {
                    PointId::Pin(k, pin) if self.node_of.contains_key(k) => Some((*k, *pin)),
                    _ => None,
                })
                .collect();
            if pins.len() < 2 {
                continue;
            }
            type BucketKey = (usize, usize, Dir);
            let mut buckets: BTreeMap<BucketKey, BTreeMap<usize, Vec<(usize, PinKey)>>> = BTreeMap::new();
            for (i, &p) in pins.iter().enumerate() {
                let Some(chain) = walk.chains.get(&p.0) else { continue };
                if !cx.permit(crate::budget::Step::Structure, chain.len().max(1)) {
                    return Pull { layers: vec![straight, Vec::new()] };
                }
                for (depth, step) in chain.iter().enumerate() {
                    buckets
                        .entry((step.list, depth, step.dir))
                        .or_default()
                        .entry(step.index)
                        .or_default()
                        .push((i, p));
                }
            }
            let mut net_ties: Vec<((usize, usize), Tie)> = Vec::new();
            let sub_order = |k: usize, depth: usize| -> Vec<usize> {
                walk.chains.get(&k).map_or_else(Vec::new, |c| c.iter().skip(depth + 1).map(|st| st.index).collect())
            };
            for ((_, depth, dir), by_index) in buckets {
                for (&idx, left) in &by_index {
                    let Some(right) = by_index.get(&(idx + 1)) else { continue };
                    let mut left_ord = left.clone();
                    let mut right_ord = right.clone();
                    if left_ord.len() > 1 && right_ord.len() > 1 {
                        left_ord.sort_by_key(|&(i, p)| (sub_order(p.0, depth), i));
                        right_ord.sort_by_key(|&(j, q)| (sub_order(q.0, depth), j));
                    }
                    let (p_len, q_len) = (left_ord.len(), right_ord.len());
                    for t in 0..p_len.max(q_len) {
                        if !cx.permit(crate::budget::Step::Structure, 1) {
                            net_ties.sort_by_key(|(k, _)| *k);
                            straight.extend(net_ties.into_iter().map(|(_, tie)| tie));
                            return Pull { layers: vec![straight, Vec::new()] };
                        }
                        let (i, f) = left_ord[t.min(p_len - 1)];
                        let (j, g) = right_ord[t.min(q_len - 1)];
                        if f.0 == g.0 {
                            continue;
                        }
                        let (Some(ef), Some(eg)) = (exit(f), exit(g)) else { continue };
                        let open = |k: usize, side: Open| exposed(&walk.chains[&k], depth + 1, side);
                        let tie = |axis: usize, cf: Q, cg: Q, weight: i64| Tie {
                            axis,
                            a: f.0,
                            ca: cf,
                            b: g.0,
                            cb: cg,
                            weight,
                            pins: Some((f.1, g.1)),
                        };
                        let (Some(fx), Some(fy), Some(gx), Some(gy)) = (pin(f, 0), pin(f, 1), pin(g, 0), pin(g, 1))
                        else {
                            continue;
                        };
                        let found = match dir {
                            Dir::Row => {
                                if ef == (1, 0) && eg == (-1, 0) && open(f.0, Open::Right) && open(g.0, Open::Left) {
                                    Some(tie(1, fy, gy, 4))
                                } else if ef.0 == 0 && ef == eg {
                                    Some(tie(1, fy, gy, 2))
                                } else if ef == (1, 0) && eg.0 == 0 && open(f.0, Open::Right) {
                                    Some(tie(1, fy, gy + lift(eg.1), 1))
                                } else if eg == (-1, 0) && ef.0 == 0 && open(g.0, Open::Left) {
                                    Some(tie(1, fy + lift(ef.1), gy, 1))
                                } else {
                                    None
                                }
                            }
                            Dir::Column => {
                                if ef == (0, -1) && eg == (0, 1) && open(f.0, Open::Down) && open(g.0, Open::Up) {
                                    Some(tie(0, fx, gx, 4))
                                } else if ef.1 == 0 && ef == eg {
                                    Some(tie(0, fx, gx, 2))
                                } else if ef == (0, -1) && eg.1 == 0 && open(f.0, Open::Down) {
                                    Some(tie(0, fx, gx + lift(eg.0), 1))
                                } else if eg == (0, 1) && ef.1 == 0 && open(g.0, Open::Up) {
                                    Some(tie(0, fx + lift(ef.0), gx, 1))
                                } else {
                                    None
                                }
                            }
                        };
                        if let Some(tie) = found {
                            net_ties.push(((i.min(j), i.max(j)), tie));
                        }
                    }
                }
            }
            net_ties.sort_by_key(|(k, _)| *k);
            straight.extend(net_ties.into_iter().map(|(_, tie)| tie));
        }
        let middle = |k: usize, axis: usize| -> Q {
            s.box_offset(k, ori[k]).map_or_else(Q::zero, |b| (&b[axis] + &b[axis + 2]) / int(2))
        };
        // Precompute non-rail signal nets per leaf once; for each adjacent pair of items in a
        // list, group exposed leaves by shared net and pair them in tree order (O(n) ties per net
        // instead of an O(n^2) clique across high-fanout nets).
        let mut leaf_nets: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for &k in &self.leaves {
            let mut ns = Vec::new();
            for pin in 0..s.pins(k).len() {
                for &i in s.connections.nets_of.get(&(k, pin)).map_or(&[][..], |v| v) {
                    ns.push(i);
                }
            }
            ns.sort_unstable();
            ns.dedup();
            if !ns.is_empty() {
                leaf_nets.insert(k, ns);
            }
        }
        let mut align: Vec<Tie> = Vec::new();
        for (dir, items) in &walk.lists {
            let axis = if *dir == Dir::Row { 1 } else { 0 };
            for w in items.windows(2) {
                if let ([a], [b]) = (w[0].as_slice(), w[1].as_slice()) {
                    align.push(Tie {
                        axis,
                        a: *a,
                        ca: middle(*a, axis),
                        b: *b,
                        cb: middle(*b, axis),
                        weight: 1,
                        pins: None,
                    });
                    continue;
                }
                let (Some(&a0), Some(&b0)) = (w[0].first(), w[1].first()) else { continue };
                let Some((depth, ..)) = lca(&walk, a0, b0) else { continue };
                let (to_next, to_previous) = match dir {
                    Dir::Row => (Open::Right, Open::Left),
                    Dir::Column => (Open::Down, Open::Up),
                };
                if !cx.permit(crate::budget::Step::Structure, w[0].len().saturating_add(w[1].len())) {
                    return Pull { layers: vec![straight, align] };
                }
                let mut left_by_net: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for (ia, &a) in w[0].iter().enumerate() {
                    if !exposed(&walk.chains[&a], depth + 1, to_next) {
                        continue;
                    }
                    if let Some(ns) = leaf_nets.get(&a) {
                        for &net in ns {
                            left_by_net.entry(net).or_default().push(ia);
                        }
                    }
                }
                if left_by_net.is_empty() {
                    continue;
                }
                let mut right_by_net: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
                for (ib, &b) in w[1].iter().enumerate() {
                    if !exposed(&walk.chains[&b], depth + 1, to_previous) {
                        continue;
                    }
                    if let Some(ns) = leaf_nets.get(&b) {
                        for &net in ns {
                            if left_by_net.contains_key(&net) {
                                right_by_net.entry(net).or_default().push(ib);
                            }
                        }
                    }
                }
                let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
                for (net, right_idxs) in right_by_net {
                    let left_idxs = &left_by_net[&net];
                    let (p_len, q_len) = (left_idxs.len(), right_idxs.len());
                    for t in 0..p_len.max(q_len) {
                        if !cx.permit(crate::budget::Step::Structure, 1) {
                            for (ia, ib) in pairs {
                                let (a, b) = (w[0][ia], w[1][ib]);
                                align.push(Tie {
                                    axis,
                                    a,
                                    ca: middle(a, axis),
                                    b,
                                    cb: middle(b, axis),
                                    weight: 1,
                                    pins: None,
                                });
                            }
                            return Pull { layers: vec![straight, align] };
                        }
                        pairs.insert((left_idxs[t.min(p_len - 1)], right_idxs[t.min(q_len - 1)]));
                    }
                }
                for (ia, ib) in pairs {
                    let (a, b) = (w[0][ia], w[1][ib]);
                    align.push(Tie { axis, a, ca: middle(a, axis), b, cb: middle(b, axis), weight: 1, pins: None });
                }
            }
        }
        Pull { layers: vec![straight, align] }
    }

    fn bent_ties(&self, placed: &Placed, routing: &Routing) -> Vec<Tie> {
        use rnl_runtime::solution::WirePoint;
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
        enum Node {
            Pin(usize, usize),
            Branch(usize),
            Other,
        }
        let node = |w: Option<&WirePoint>| match w {
            Some(WirePoint::Anchor(PointRef::Pin { object, pin, .. } | PointRef::SymbolPin { object, pin, .. })) => {
                Node::Pin(*object, *pin)
            }
            Some(WirePoint::Branch(b)) => Node::Branch(*b),
            _ => Node::Other,
        };
        let mut adjacent: BTreeMap<Node, Vec<Node>> = BTreeMap::new();
        let ends: Vec<(Node, Node)> =
            routing.wires.iter().map(|w| (node(w.points.first()), node(w.points.last()))).collect();
        for &(a, b) in &ends {
            adjacent.entry(a).or_default().push(b);
            adjacent.entry(b).or_default().push(a);
        }
        let ori = &placed.geometry.orient;
        let mut out = Vec::new();
        for ((a, b), path) in ends.iter().zip(&routing.paths) {
            let bends = crate::objectives::bends(path);
            if bends == 0 {
                continue;
            }
            for (from, through) in [(*a, *b), (*b, *a)] {
                let Node::Pin(k, pin) = from else { continue };
                if !self.node_of.contains_key(&k) {
                    continue;
                }
                let mut seen: BTreeSet<Node> = [from, through].into_iter().collect();
                let mut layer = vec![through];
                let mut found: Vec<PinKey> = Vec::new();
                for _ in 0..4 {
                    for n in &layer {
                        if let Node::Pin(q, qp) = n {
                            if *q != k && self.node_of.contains_key(q) {
                                found.push((*q, *qp));
                            }
                        }
                    }
                    if !found.is_empty() {
                        break;
                    }
                    let mut next = Vec::new();
                    for n in &layer {
                        for m in adjacent.get(n).map_or(&[][..], |v| v) {
                            if seen.insert(*m) {
                                next.push(*m);
                            }
                        }
                    }
                    layer = next;
                }
                for q in found {
                    let pin_to_pin = matches!(through, Node::Pin(..));
                    if let Some(t) = self.tie_for((k, pin), q, placed, ori, pin_to_pin.then_some(bends)) {
                        out.push(t);
                    }
                }
            }
        }
        out
    }

    fn tie_for(&self, p: PinKey, q: PinKey, placed: &Placed, ori: &[Orient], bends: Option<usize>) -> Option<Tie> {
        let s = self.s;
        let (ep, eq) = (s.exit(p.0, p.1, ori[p.0])?, s.exit(q.0, q.1, ori[q.0])?);
        let (op, oq) = (s.pin_offset(p.0, p.1, ori[p.0])?, s.pin_offset(q.0, q.1, ori[q.0])?);
        let (pp, pq) = (s.pin_at(&placed.origins, ori, p.0, p.1)?, s.pin_at(&placed.origins, ori, q.0, q.1)?);
        let d = [&pq[0] - &pp[0], &pq[1] - &pp[1]];
        let back = [-d[0].clone(), -d[1].clone()];
        let towards = |e: (i64, i64), d: &[Q; 2]| (int(e.0) * &d[0] + int(e.1) * &d[1]).is_positive();
        let across = |e: (i64, i64)| if e.1 == 0 { 1 } else { 0 };
        if ep == (-eq.0, -eq.1) && towards(ep, &d) && towards(eq, &back) {
            let axis = across(ep);
            return Some(Tie {
                axis,
                a: p.0,
                ca: op[axis].clone(),
                b: q.0,
                cb: oq[axis].clone(),
                weight: 4,
                pins: Some((p.1, q.1)),
            });
        }
        if ep == eq {
            let axis = 1 - across(ep);
            return Some(Tie {
                axis,
                a: p.0,
                ca: op[axis].clone(),
                b: q.0,
                cb: oq[axis].clone(),
                weight: 2,
                pins: Some((p.1, q.1)),
            });
        }
        if ep.0 * eq.0 + ep.1 * eq.1 == 0 && bends.is_none_or(|b| b > 1) {
            let clearance = int(CLEARANCE);
            for ((x, ex, ox), (y, ey, oy), dd) in
                [((p, ep, &op), (q, eq, &oq), &d), ((q, eq, &oq), (p, ep, &op), &back)]
            {
                if !towards(ex, dd) {
                    continue;
                }
                let axis = across(ex);
                let lead = &clearance * int(if axis == 1 { ey.1 } else { ey.0 });
                return Some(Tie {
                    axis,
                    a: x.0,
                    ca: ox[axis].clone(),
                    b: y.0,
                    cb: &oy[axis] + lead,
                    weight: 1,
                    pins: Some((x.1, y.1)),
                });
            }
        }
        None
    }

    fn screened(&self, cx: Cx<'_>, arr: &Arrangement, _current: &Entry, rounds: usize, work: &mut Work) -> Evaluated {
        self.evaluate_rounds(cx, arr, rounds, work).0
    }

    /// Places and routes the first arrangement once without soft alignment ties or straightening
    /// rounds when the budget ran out before the initial placement separated overlapping symbols.
    fn evaluate_fallback(&self, cx: Cx<'_>, arr: &Arrangement, work: &mut Work) -> Evaluated {
        let s = self.s;
        let candidate =
            Candidate { values: arr.values.clone(), ways: arr.ways.clone(), rows: Vec::new(), origin: "tree" };
        let orient = orientation_relations(s, &candidate);
        let actual: Vec<Orient> = with_relations(cx, s, &orient, work, |r, _, _| r.geometry().orient.clone());
        let rels = self.relations(cx, arr, &actual);
        let pull = Pull::default();
        let code = self.code(arr);
        self.place_route_score(cx, arr, &orient, &rels, &pull, &code, work)
    }

    pub(crate) fn evaluate_rounds(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        rounds: usize,
        work: &mut Work,
    ) -> (Evaluated, usize) {
        let (problem, s) = (self.problem, self.s);
        let candidate =
            Candidate { values: arr.values.clone(), ways: arr.ways.clone(), rows: Vec::new(), origin: "tree" };
        let orient = orientation_relations(s, &candidate);
        let actual: Vec<Orient> = with_relations(cx, s, &orient, work, |r, _, _| r.geometry().orient.clone());
        let rels = self.relations(cx, arr, &actual);
        let mut pull = self.ties(cx, arr, &actual);
        let code = self.code(arr);
        let mut best = self.place_route_score(cx, arr, &orient, &rels, &pull, &code, work);
        let mut taken = 0;
        for _ in 0..rounds {
            if !cx.permit_size(
                crate::budget::Step::Placement,
                crate::annotation::with_estimated_work(s.objects.len(), problem),
            ) {
                break;
            }
            let mut new: Vec<Tie> = Vec::new();
            for t in self.bent_ties(&best.placed, &best.routing) {
                if !pull.layers[0].contains(&t) && !new.contains(&t) {
                    new.push(t);
                }
            }
            if new.is_empty() {
                break;
            }
            pull.layers[0].extend(new);
            let next = self.place_route_score(cx, arr, &orient, &rels, &pull, &code, work);
            if cx.stopped() {
                break;
            }
            let entries = [best.entry.clone(), next.entry.clone()];
            let better = crate::score::order(self.active(), &entries)[0] == 1;
            if better {
                best = next;
                taken += 1;
            } else {
                break;
            }
        }
        let _ = problem;
        (best, taken)
    }

    #[allow(clippy::too_many_arguments)]
    fn place_route_score(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        orient: &[Tagged],
        rels: &[Tagged],
        pull: &Pull,
        code: &[u32],
        work: &mut Work,
    ) -> Evaluated {
        let (problem, s) = (self.problem, self.s);
        let placed = self.coordinates(cx, arr, orient, rels, pull, work);
        let phase = crate::profile::span(cx, "tree", "route");
        let routing = route(cx, problem, s, &placed.geometry, &placed.origins, self.options, work);
        drop(phase);
        if cx.stopped() {
            let entry = Entry {
                written_path_error: routing.written_path_error,
                annotation_error: routing.annotation_error,
                overlaps: placed.overlaps.len(),
                crowding: 0,
                misleading: 0,
                joins_left: routing.joins_left(),
                layers: vec![int(i64::MAX); self.active().layers.len()],
                code: code.to_vec(),
            };
            return Evaluated { placed, routing, entry };
        }
        let _phase = crate::profile::span(cx, "tree", "score");
        let drawn_wires = drawn(cx, problem, s, &placed.geometry, &routing);
        let (objectives, joins) = match (&drawn_wires, routing.annotation_error) {
            (Ok(wires), None) => {
                let (objs, joins) = crate::score::measured_layers_with_joins(cx, problem, s, &placed, Some(wires));
                (objs, Some(joins))
            }
            _ => (Vec::new(), None),
        };
        let entry = self.entry_with_joins(cx, &placed, &routing, objectives, drawn_wires.as_ref().ok(), joins, code);
        Evaluated { placed, routing, entry }
    }

    pub(crate) fn with_line_rank(mut self) -> Self {
        self.line_rank = Some(crate::lines::Rank::new(self.s, self.options));
        self
    }

    #[allow(clippy::too_many_arguments)]
    fn entry_with_joins(
        &self,
        cx: Cx<'_>,
        placed: &Placed,
        routing: &Routing,
        objectives: Vec<Q>,
        wires: Option<&crate::objectives::Routed>,
        joins: Option<usize>,
        code: &[u32],
    ) -> Entry {
        if let Some(rank) = &self.line_rank {
            if routing.annotation_error.is_some()
                || wires.is_none()
                || crate::annotation::bounds(self.problem, &placed.geometry).is_err()
            {
                return self.objective_entry(cx, placed, routing, objectives, wires, joins, code);
            }
            return rank.entry_with_joins(
                cx,
                self.problem,
                self.s,
                self.options,
                placed,
                routing,
                objectives,
                joins,
                code,
            );
        }
        self.objective_entry(cx, placed, routing, objectives, wires, joins, code)
    }

    #[allow(clippy::too_many_arguments)]
    fn objective_entry(
        &self,
        cx: Cx<'_>,
        placed: &Placed,
        routing: &Routing,
        objectives: Vec<Q>,
        precomputed_wires: Option<&crate::objectives::Routed>,
        precomputed_joins: Option<usize>,
        code: &[u32],
    ) -> Entry {
        if let Some(index) =
            routing.annotation_error.or_else(|| crate::annotation::bounds(self.problem, &placed.geometry).err())
        {
            return Entry {
                written_path_error: None,
                annotation_error: Some(index),
                overlaps: 0,
                crowding: 0,
                misleading: 0,
                joins_left: 0,
                layers: Vec::new(),
                code: code.to_vec(),
            };
        }
        let owned;
        let wires = match precomputed_wires {
            Some(wires) => wires,
            None => match drawn(cx, self.problem, self.s, &placed.geometry, routing) {
                Ok(wires) => {
                    owned = wires;
                    &owned
                }
                Err(wire) => {
                    return Entry {
                        written_path_error: Some(wire),
                        annotation_error: None,
                        overlaps: 0,
                        crowding: 0,
                        misleading: 0,
                        joins_left: 0,
                        layers: Vec::new(),
                        code: code.to_vec(),
                    }
                }
            },
        };
        let misleading = precomputed_joins.unwrap_or_else(|| {
            crate::score::false_joins(cx, self.problem, self.s, &placed.origins, &placed.geometry, wires)
        });
        Entry {
            written_path_error: None,
            annotation_error: None,
            overlaps: placed.overlaps.len()
                + crate::annotation::overlaps(self.problem, self.s, &placed.geometry, &placed.origins)
                    .expect("validated annotation bounds"),
            crowding: crate::score::crowding(cx, self.s, &placed.origins, &placed.geometry.orient, &placed.dropped),
            misleading,
            joins_left: routing.joins_left(),
            layers: objectives,
            code: code.to_vec(),
        }
    }
    pub(crate) fn given(&self, cx: Cx<'_>, mut ev: Evaluated) -> Evaluated {
        if self.line_rank.is_some() && !cx.stopped() {
            let drawn_wires = drawn(cx, self.problem, self.s, &ev.placed.geometry, &ev.routing);
            let (objectives, joins) = match (
                &drawn_wires,
                crate::annotation::bounds(self.problem, &ev.placed.geometry),
                ev.routing.annotation_error,
            ) {
                (Ok(wires), Ok(_), None) => {
                    let (objs, joins) =
                        crate::score::measured_layers_with_joins(cx, self.problem, self.s, &ev.placed, Some(wires));
                    (objs, Some(joins))
                }
                _ => (Vec::new(), None),
            };
            if !cx.stopped() {
                ev.entry = self.objective_entry(
                    cx,
                    &ev.placed,
                    &ev.routing,
                    objectives,
                    drawn_wires.as_ref().ok(),
                    joins,
                    &ev.entry.code,
                );
            }
        }
        ev
    }
    fn active(&self) -> &crate::objectives::Active {
        self.line_rank.as_ref().map_or(&self.s.active, |r| r.active())
    }

    fn coordinates(
        &self,
        cx: Cx<'_>,
        arr: &Arrangement,
        orient: &[Tagged],
        rels: &[Tagged],
        pull: &Pull,
        work: &mut Work,
    ) -> Placed {
        let _ = arr;
        let _phase = crate::profile::span(cx, "tree", "coordinates");
        place_tree(cx, self.problem, self.s, orient, rels, pull, self.options, work)
    }
}

/// Puts `new` beside the item `carrier` within `item`, before it (left of it in a row, above it
/// in a column) or after it; whether `carrier` was found.
fn set_beside(item: &mut Item, carrier: &Item, new: Item, dir: Dir, first: bool) -> bool {
    if item == carrier {
        let old = std::mem::replace(item, Item::Leaf(0));
        *item = Item::List(dir, if first { vec![new, old] } else { vec![old, new] });
        return true;
    }
    match item {
        Item::List(_, items) => items.iter_mut().any(|it| set_beside(it, carrier, new.clone(), dir, first)),
        _ => false,
    }
}

fn mirror(item: &mut Item) {
    if let Item::List(dir, items) = item {
        if *dir == Dir::Row {
            items.reverse();
        }
        for it in items.iter_mut() {
            mirror(it);
        }
    }
}

fn move_item(root: &mut Item, from: &[usize], i: usize, to: &[usize], at: usize, item: Item) -> bool {
    let Some(target) = list_mut(root, to) else { return false };
    if at > target.len() {
        return false;
    }
    target.insert(at, item);
    let mut from = from.to_vec();
    if to.len() < from.len() && from[..to.len()] == to[..] && at <= from[to.len()] {
        from[to.len()] += 1;
    }
    let Some(source) = list_mut(root, &from) else { return false };
    if i >= source.len() {
        return false;
    }
    source.remove(i);
    tidy(root);
    true
}

fn tidy(item: &mut Item) {
    if let Item::List(_, items) = item {
        for it in items.iter_mut() {
            tidy(it);
        }
        items.retain(|it| !matches!(it, Item::List(_, l) if l.is_empty()));
        for it in items.iter_mut() {
            if let Item::List(_, l) = it {
                if l.len() == 1 {
                    *it = l.pop().expect("one item");
                }
            }
        }
    }
}

fn list_paths(item: &Item, prefix: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    if let Item::List(_, items) = item {
        out.push(prefix.clone());
        for (i, it) in items.iter().enumerate() {
            prefix.push(i);
            list_paths(it, prefix, out);
            prefix.pop();
        }
    }
}

fn list_ref<'b>(item: &'b Item, path: &[usize]) -> Option<(Dir, &'b Vec<Item>)> {
    match item {
        Item::List(dir, items) => match path.split_first() {
            None => Some((*dir, items)),
            Some((i, rest)) => list_ref(items.get(*i)?, rest),
        },
        _ => None,
    }
}

fn list_mut<'b>(item: &'b mut Item, path: &[usize]) -> Option<&'b mut Vec<Item>> {
    match item {
        Item::List(_, items) => match path.split_first() {
            None => Some(items),
            Some((i, rest)) => list_mut(items.get_mut(*i)?, rest),
        },
        _ => None,
    }
}

fn lca(walk: &Walk, a: usize, b: usize) -> Option<(usize, Dir, usize, usize)> {
    let (ca, cb) = (walk.chains.get(&a)?, walk.chains.get(&b)?);
    for (i, (x, y)) in ca.iter().zip(cb).enumerate() {
        if x.list != y.list {
            return None;
        }
        if x.index != y.index {
            return Some((i, x.dir, x.index, y.index));
        }
    }
    None
}

fn exposed(chain: &[Step], from: usize, side: Open) -> bool {
    chain.iter().skip(from).all(|st| match (st.dir, side) {
        (Dir::Row, Open::Left) => st.index == 0,
        (Dir::Row, Open::Right) => st.index + 1 == st.len,
        (Dir::Column, Open::Up) => st.index == 0,
        (Dir::Column, Open::Down) => st.index + 1 == st.len,
        _ => true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::{fact, instance, problem_of, Ticks};
    use rnl_runtime::problem::{sig2, ProblemGroup};

    fn problem() -> LevelProblem {
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![
                fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] }),
                fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(0), PointRef::Origin(1)] }),
            ],
        );
        p.version = "0.4".into();
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::MY])];
        p.groups.push(ProblemGroup {
            identity: 0,
            first: true,
            direct: true,
            label: "%pair".into(),
            members: vec![0, 1],
            spacing_x: None,
            spacing_y: None,
        });
        p
    }

    fn options() -> SolverOptions {
        let mut o = SolverOptions::without_time_limit();
        o.objectives = o.with_overrides("objectives=overlaps,crowding,misleading,wire_over_symbol").unwrap().objectives;
        o.safety_seconds = None;
        o
    }

    /// A symmetric pair with facing ports. The two pins are fixed to the devices,
    /// but the distance between the devices may have room to grow.
    fn facing_problem(net: &str, distance: &str) -> LevelProblem {
        let src = format!(
            r#"* Facing labels
* @RNL(type="header") {{ @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-basic", version="0.4"); @USE-PACKAGE(name="rnl-std-semiconductors", version="0.4"); }}
.model nch nmos level=1
.subckt pair {net}
M1 a {net} b b nch
M2 c {net} d d nch
* @RNL {{
*   {{#M1 #M2}} @SET-SYMBOL $NMOS;
*   %pair = {{#M1 #M2}} @GROUP;
*   %mid = (0, _);
*   {{#M1 %mid #M2}} @DISTRIBUTE("left-to-right");
*   #M1 @ORIENT("MY");
*   #M2 @ORIENT("R0");
*   {{#M1 #M2}} @ALIGN("y");
*   #M1 #M2 @DISTANCE("left-to-right", {distance});
*   $IO_PORT_STUB @ATTACH {{#M1:g #M2:g}};
* }}
.ends pair
.end
"#
        );
        let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", &src);
        let doc = rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap();
        doc.problems.into_iter().find(|p| p.title == "pair").unwrap()
    }

    fn facing_pair(net: &str, distance: &str) -> (Q, usize) {
        let p = &facing_problem(net, distance);
        let cx = Cx::default();
        let (_, exact) = crate::driver::solve_exact(cx, p, &options());
        assert_eq!(exact.resolved.kept.len(), p.facts.len());
        let placed = &exact.placed;
        let at = &placed.origins;
        assert_eq!(at[0][0], -&at[1][0]);
        assert_eq!(at[0][1], at[1][1]);
        let collisions = crate::score::texts_on_texts(cx, p, &exact.structure, &placed.geometry, at);
        (&at[1][0] - &at[0][0], collisions)
    }

    #[test]
    fn facing_labels_leave_the_finish_budget_alone_after_search_is_cut() {
        let cx = Cx::default();
        let p = facing_problem("vinn", "min=10");
        let options = options();
        let (_, exact) = crate::driver::solve_exact(cx, &p, &options);
        let tree = Tree::new(cx, &p, &exact.structure, &options);
        let mut work = Work::default();
        let first = tree.first(cx, &mut work);
        let fallback = tree.evaluate_fallback(cx, &first, &mut work);
        let placed = &fallback.placed;
        assert_eq!(crate::score::texts_on_texts(cx, &p, &exact.structure, &placed.geometry, &placed.origins), 1);

        let limit = crate::RunLimit::Work(1_000_000);
        let search = crate::budget::Search::of(limit, 0., Some(0));
        let ((_, report), searched) = cx.with_search(&crate::StoppedClock, limit, None, search, |cx| {
            assert!(!cx.permit(crate::budget::Step::Structure, 1));
            cx.finish();
            assert!(cx.search_cut() && !cx.stopped());
            tree.clear_facing_labels(cx, &first, &exact.candidate, fallback, &mut work)
        });
        assert_eq!(report.work, searched);
    }

    #[test]
    fn facing_ports_make_room_for_their_actual_labels() {
        let (short, hits) = facing_pair("vinn", "min=10");
        assert_eq!(hits, 0);
        assert!(short > int(10));
        let (long, hits) = facing_pair("wide_input_signal", "min=10");
        assert_eq!(hits, 0);
        assert!(long > short);
        assert_eq!(facing_pair("vinn", "min=20"), (int(20), 0));
    }

    #[test]
    fn facing_ports_keep_the_distance_when_the_labels_cannot_fit() {
        assert_eq!(facing_pair("vinn", "exact=10"), (int(10), 1));
        let (gap, hits) = facing_pair("vinn", "min=8, max=10");
        assert!(gap >= int(8) && gap <= int(10));
        assert_eq!(hits, 1);
    }

    #[test]
    fn line_search_does_not_reward_singleton_wrappers_in_ties() {
        let cx = Cx::default();
        let p = problem();
        let options = options();
        let (_, exact) = crate::driver::solve_exact(cx, &p, &options);
        let tree = Tree::new(cx, &p, &exact.structure, &options).with_line_rank();
        let mut arr = tree.first(cx, &mut Work::default());
        let original = tree.code(&arr);
        for dir in [Dir::Row, Dir::Column, Dir::Row] {
            let list = arr.lists[1].take().unwrap();
            arr.lists[1] = Some(Item::List(dir, vec![list]));
            assert_eq!(tree.code(&arr), original);
        }
    }

    /// Inside the lines layout the search hands on, besides the arrangements it stepped through,
    /// the best of those it tried and did not step to, best first by its rank, none it took; the
    /// group-tree layout's own search hands on none.
    #[test]
    fn the_search_inside_the_lines_layout_hands_on_the_best_it_tried() {
        let cx = Cx::default();
        let p = problem();
        let options = options();
        let (_, exact) = crate::driver::solve_exact(cx, &p, &options);
        let tree = Tree::new(cx, &p, &exact.structure, &options).with_line_rank();
        let first = tree.first(cx, &mut Work::default());
        let (complete, _) = tree.evaluate_rounds(cx, &first, 3, &mut Work::default());
        let (best, _, notes, path, tried) =
            tree.search(cx, first.clone(), complete.clone(), 3, true, &mut Work::default(), &Stop::default(), None);
        assert!(!tried.is_empty(), "{notes:?}");
        assert!(tried.len() <= TRIED_KEPT);
        for (i, a) in tried.iter().enumerate() {
            assert!(*a != best && !path.contains(a) && !tried[..i].contains(a));
        }
        let entries: Vec<Entry> =
            tried.iter().map(|a| tree.evaluate_rounds(cx, a, 3, &mut Work::default()).0.entry).collect();
        assert_eq!(crate::score::order(tree.active(), &entries), (0..tried.len()).collect::<Vec<_>>());
        // of the first arrangement's neighbours, those kept rank before every other but the one
        // taken and those stepped through
        let tried: Vec<(Entry, Arrangement)> = tree
            .neighbours(cx, &first)
            .into_iter()
            .map(|m| (tree.evaluate_rounds(cx, &m.1, 3, &mut Work::default()).0.entry, m.1))
            .collect();
        assert!(tried.len() > TRIED_KEPT + 2);
        let (taken, path) = (tried[0].1.clone(), vec![tried[1].1.clone()]);
        let kept = tree.best_tried(&tried, &taken, &path);
        assert_eq!(kept.len(), TRIED_KEPT);
        let entry = |a: &Arrangement| tried.iter().find(|(_, b)| b == a).unwrap().0.clone();
        for (e, a) in &tried {
            if *a == taken || path.contains(a) || kept.contains(a) {
                continue;
            }
            for k in &kept {
                let order = crate::score::order(tree.active(), &[entry(k), e.clone()]);
                assert!(order[0] == 0 || entry(k) == *e, "a better arrangement than one kept was left out");
            }
        }
        let plain = Tree::new(cx, &p, &exact.structure, &options);
        let (complete, _) = plain.evaluate_rounds(cx, &first, 3, &mut Work::default());
        let made = plain.search(cx, first, complete, 3, true, &mut Work::default(), &Stop::default(), None);
        assert!(made.4.is_empty());
    }

    #[test]
    fn move_types_do_not_come_from_user_labels() {
        let cx = Cx::default();
        let mut p = problem();
        let options = options();
        let (_, exact) = crate::driver::solve_exact(cx, &p, &options);
        let before = Tree::new(cx, &p, &exact.structure, &options);
        let first = before.first(cx, &mut Work::default());
        let moves = before.neighbours(cx, &first);
        assert!(moves.iter().any(|m| !m.3));
        let structural: Vec<_> = moves.iter().map(|m| (m.1.clone(), m.2.clone(), m.3)).collect();
        p.groups[0].label = "%x turned y: mirrored".into();
        p.objects[0].label = "#x turned y: mirrored".into();
        let renamed = Tree::new(cx, &p, &exact.structure, &options);
        let moves: Vec<_> = renamed.neighbours(cx, &first).into_iter().map(|m| (m.1, m.2, m.3)).collect();
        assert_eq!(moves, structural);
    }

    /// A column splits the members of an ALIGN on y; the first arrangement's repair puts them
    /// together again by its lists alone.
    #[test]
    fn the_first_arrangement_keeps_aligned_pairs_whole() {
        let cx = Cx::default();
        let p = problem();
        let options = options();
        let (_, exact) = crate::driver::solve_exact(cx, &p, &options);
        let tree = Tree::new(cx, &p, &exact.structure, &options);
        let first = tree.first(cx, &mut Work::default());
        assert!(tree.split_aligns(&first).is_empty());
        let mut split = first.clone();
        split.lists[1] = Some(Item::List(Dir::Column, vec![Item::Leaf(0), Item::Leaf(1)]));
        assert_eq!(tree.split_aligns(&split).len(), 1);
        let (kept, said) = tree.keep_aligns(cx, split.clone());
        assert!(tree.split_aligns(&kept).is_empty());
        assert!(!said.is_empty());
        assert_eq!(kept.values, split.values);
        assert_eq!(tree.keep_aligns(cx, first.clone()), (first, Vec::new()));
    }

    #[test]
    fn exhausted_budget_skips_optional_pin_pairs_and_preserves_facts() {
        let cx = Cx::default();
        let p = problem();
        let options = options();
        let (_, mut exact) = crate::driver::solve_exact(cx, &p, &options);
        exact.structure.connections.drawn.push(crate::structure::Drawn {
            net: "fanout".into(),
            routed: true,
            auto: false,
            points: vec![PointId::Pin(0, 0); 10_000],
        });
        let tree = Tree::new(cx, &p, &exact.structure, &options);
        let first = tree.first(cx, &mut Work::default());
        let ((pull, placed), budget) =
            crate::budget::with(&crate::StoppedClock, crate::RunLimit::Work(0), None, |cx| {
                let pull = tree.ties(cx, &first, &exact.placed.geometry.orient);
                let placed = place_tree(cx, &p, &exact.structure, &[], &[], &pull, &options, &mut Work::default());
                (pull, placed)
            });
        assert_eq!(budget.work, 0);
        assert!(pull.layers.iter().all(Vec::is_empty));
        let mut drawn = vec![rnl_runtime::previous::Drawn { at: [None, None], orient: None }; p.objects.len()];
        for (object, origin) in placed.origins.iter().enumerate() {
            drawn[object] = rnl_runtime::previous::Drawn {
                at: [Some(crate::rational::to_f64(&origin[0])), Some(crate::rational::to_f64(&origin[1]))],
                orient: Some(placed.geometry.orient[object]),
            };
        }
        for &f in &exact.resolved.kept {
            assert_eq!(crate::problem_fact_holds_as_drawn(&p, &drawn, f, 1.00001e-6), Some(true));
        }
    }

    #[test]
    fn seed_runs_tree_refinement_and_keeps_the_original_facts() {
        let p = problem();
        let mut o = options();
        o.run_limit = Some(crate::RunLimit::Seed);
        let solve = || crate::driver::tree_only(|| crate::solve(&p, &o));
        let solved = solve();
        assert_eq!(solved.report.kept.len(), p.facts.len());
        assert!(solved.report.notes.iter().any(|n| n.contains("tree: the search tried")));
        assert!(solved.report.notes.iter().any(|n| n.contains("none of the next ones better")));
        assert_eq!(solved, solve());
    }

    #[test]
    fn an_interrupted_challenger_cannot_replace_a_complete_tree_drawing() {
        let cx = Cx::default();
        let p = problem();
        let mut o = options();
        o.objectives = crate::Objectives::none();
        let resolved = crate::resolve(&p, &o);
        let s = crate::structure::analyse(cx, &p, &resolved, &o, crate::options::CAPS, &mut Work::default());
        let tree = Tree::new(cx, &p, &s, &o);
        let first = tree.first(cx, &mut Work::default());
        let (complete, _) = tree.evaluate_rounds(cx, &first, 0, &mut Work::default());
        let mut evaluated = false;
        for bindings in [false, true] {
            for seconds in [1., 10., 30., 50., 100.] {
                let run = |cx: Cx<'_>| {
                    let mut work = Work::default();
                    let made = tree.search(
                        cx,
                        first.clone(),
                        complete.clone(),
                        3,
                        bindings,
                        &mut work,
                        &Stop::default(),
                        None,
                    );
                    (made, work)
                };
                let ((made, work), report) =
                    crate::budget::with(&Ticks::default(), crate::RunLimit::Time(seconds), None, run);
                evaluated |= work.pivots > 0;
                assert_eq!(report.reason, crate::StopReason::Time);
                if made.0 == first {
                    assert_eq!(made.1.placed.geometry, complete.placed.geometry);
                    assert_eq!(made.1.routing.wires, complete.routing.wires);
                    assert_eq!(made.1.entry, complete.entry);
                } else {
                    // a challenger the search completed before the cutoff, as evaluated without a
                    // limit, and better
                    let (whole, _) = tree.evaluate_rounds(cx, &made.0, 3, &mut Work::default());
                    assert_eq!(whole.entry, made.1.entry, "binding={bindings}, cutoff={seconds}");
                    assert_eq!(whole.placed.geometry, made.1.placed.geometry);
                    let order = crate::score::order(tree.active(), &[complete.entry.clone(), made.1.entry.clone()]);
                    assert_eq!(order[0], 1, "binding={bindings}, cutoff={seconds}");
                }
                let ((replay, _), _) =
                    crate::budget::with(&crate::StoppedClock, crate::RunLimit::Work(report.work), None, run);
                assert_eq!(made.0, replay.0);
                assert_eq!(made.1.placed.geometry, replay.1.placed.geometry);
                assert_eq!(made.1.routing.wires, replay.1.routing.wires);
                assert_eq!(made.1.entry, replay.1.entry);
            }
        }
        assert!(evaluated, "at least one cutoff must be inside challenger placement");
    }

    #[test]
    fn tree_time_cutoffs_replay_as_work_and_preserve_every_kept_fact() {
        let p = problem();
        let record = |solved: &crate::Solved| {
            rnl_runtime::solution::write_record(
                &p,
                &solved.solution,
                crate::AUTHOR,
                &sig2(&p, solved.report.canonical_options.as_ref().unwrap()),
            )
            .record
        };
        for seconds in [0, 1, 10, 50, 100, 250, 500, 1000, 4000] {
            let o = SolverOptions { run_limit: Some(crate::RunLimit::Time(f64::from(seconds))), ..options() };
            let timed = crate::driver::tree_only(|| crate::solve_with_clock(&p, &o, &Ticks::default()));
            let budget = timed.report.budget.unwrap();
            let search_work =
                SolverOptions::parse(timed.report.canonical_options.as_deref().unwrap()).unwrap().search_work;
            let work = SolverOptions { run_limit: Some(crate::RunLimit::Work(budget.work)), search_work, ..o };
            let replay = crate::driver::tree_only(|| crate::solve(&p, &work));
            assert_eq!(record(&timed), record(&replay), "cutoff {seconds}, work {}", budget.work);
            assert_eq!(timed.report.kept, replay.report.kept);
            let mut drawn = vec![rnl_runtime::previous::Drawn { at: [None, None], orient: None }; p.objects.len()];
            for placed in &timed.solution.placements {
                drawn[placed.object] = rnl_runtime::previous::Drawn { at: [placed.x, placed.y], orient: placed.orient };
            }
            for &f in &timed.report.kept {
                assert_eq!(crate::problem_fact_holds_as_drawn(&p, &drawn, f, 1.00001e-6), Some(true));
            }
        }
    }

    #[test]
    fn an_astar_cutoff_during_a_real_binding_keeps_the_incumbent_wires() {
        let cx = Cx::default();
        use rnl_runtime::problem::RouteIntent;
        let mut p = problem();
        p.orient_lists.clear();
        p.facts = vec![
            fact(FactKind::Orient { object: 0, code: Orient::MY }),
            fact(FactKind::Orient { object: 1, code: Orient::R0 }),
            fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(0), PointRef::Origin(1)] }),
            fact(FactKind::Distance {
                axis: Axis::X,
                sense: Sense::Increasing,
                min: Some(30.),
                max: None,
                from: vec![PointRef::Origin(0)],
                to: vec![PointRef::Origin(1)],
            }),
        ];
        p.routes.push(RouteIntent {
            tree: true,
            net: "signal".into(),
            mode: "manhattan".into(),
            style: vec![],
            pins: (0..2).map(|object| PointRef::Pin { object, pin: 0, terminal: "1".into() }).collect(),
            wires: vec![],
        });
        let o = options();
        let resolved = crate::resolve(&p, &o);
        let s = crate::structure::analyse(cx, &p, &resolved, &o, crate::options::CAPS, &mut Work::default());
        let tree = Tree::new(cx, &p, &s, &o);
        let first = tree.first(cx, &mut Work::default());
        let (complete, _) = tree.evaluate_rounds(cx, &first, 0, &mut Work::default());
        assert!(!complete.routing.wires.is_empty());
        let (bound, _) = tree.bind(cx, &first, &complete, &[]).expect("the facing pins form an actual binding");
        assert!(!bound.bound.is_empty());
        let ticks = Ticks::default();
        let (full_work, _) = crate::budget::with(&ticks, crate::RunLimit::Time(f64::MAX), None, |cx| {
            let mut work = Work::default();
            assert!(!Stop::default().reached(cx, &work));
            let (a, _) = tree.bind(cx, &first, &complete, &[]).unwrap();
            tree.evaluate_rounds(cx, &a, 0, &mut work);
            work
        });
        assert!(full_work.astar_expansions > 1);
        let mut caught = false;
        for back in 1..=32 {
            let seconds = ticks.reads().saturating_sub(back) as f64;
            let run = |cx: Cx<'_>| {
                let mut work = Work::default();
                let made = tree.search(cx, first.clone(), complete.clone(), 3, true, &mut work, &Stop::default(), None);
                (made, work)
            };
            let ((made, work), report) =
                crate::budget::with(&Ticks::default(), crate::RunLimit::Time(seconds), None, run);
            if work.astar_expansions == 0 || work.astar_expansions >= full_work.astar_expansions {
                continue;
            }
            assert_eq!(report.reason, crate::StopReason::Time);
            assert_eq!(made.0, first);
            assert_eq!(made.1.placed.geometry, complete.placed.geometry);
            assert_eq!(made.1.routing.wires, complete.routing.wires);
            let ((replayed, replay_work), _) =
                crate::budget::with(&crate::StoppedClock, crate::RunLimit::Work(report.work), None, run);
            assert_eq!(work.astar_expansions, replay_work.astar_expansions);
            assert_eq!(made.0, replayed.0);
            assert_eq!(made.1.placed.geometry, replayed.1.placed.geometry);
            assert_eq!(made.1.routing.wires, replayed.1.routing.wires);
            caught = true;
            break;
        }
        assert!(caught, "must interrupt A* after it starts evaluating the bound challenger");
    }

    #[test]
    fn high_fanout_net_alignment_ties_scale_linearly_and_stop_on_budget() {
        let cx = Cx::default();
        use rnl_runtime::problem::{Axis, FactKind, PointRef, RouteIntent};
        let row_len = 70usize;
        let total = row_len * 2;
        let mut facts = Vec::new();
        for i in 0..total {
            let row = i / row_len;
            let col = i % row_len;
            facts.push(fact(FactKind::Place { at: PointRef::Origin(i), axis: Axis::X, value: (col * 12) as f64 }));
            facts.push(fact(FactKind::Place { at: PointRef::Origin(i), axis: Axis::Y, value: (row * 12) as f64 }));
            facts.push(fact(FactKind::Orient { object: i, code: Orient::R0 }));
        }
        let mut p = problem_of(vec![instance(); total], facts);
        p.version = "0.4".into();
        let bus_pins: Vec<PointRef> =
            (0..total).map(|k| PointRef::Pin { object: k, pin: 0, terminal: "g".into() }).collect();
        p.routes.push(RouteIntent {
            tree: true,
            net: "bus".into(),
            mode: "auto".into(),
            style: Vec::new(),
            wires: Vec::new(),
            pins: bus_pins,
        });
        let options = options();
        let resolved = crate::resolve::resolve(cx, &p, &options, &crate::StoppedClock);
        let s = crate::structure::analyse(cx, &p, &resolved, &options, crate::options::CAPS, &mut Work::default());
        let tree = Tree::new(cx, &p, &s, &options);
        let arr = tree.first(cx, &mut Work::default());
        let (full, full_report) = crate::budget::with(&crate::StoppedClock, crate::RunLimit::Unlimited, None, |cx| {
            tree.ties(cx, &arr, &s.witness.orient)
        });
        let straight = &full.layers[0];
        let align = &full.layers[1];
        // A 140-pin bus across two 70-element rows still generates cross-row alignment ties (no
        // fixed pin-count cap), but scales O(n) rather than emitting a 70x70 = 4,900-tie clique.
        let cross_row_align = align.iter().filter(|t| t.axis == 0).count();
        assert!(cross_row_align >= row_len, "expected O(n) cross-row ties for 140-pin bus, got {cross_row_align}");
        assert!(
            cross_row_align <= row_len * 2,
            "expected O(n) cross-row ties rather than quadratic clique, got {cross_row_align}"
        );
        assert!(
            straight.len() <= total * 4,
            "expected O(n) straight ties on 140-pin routed bus, got {}",
            straight.len()
        );
        // A tighter work budget stops partway through ties() and keeps what it produced so far.
        let cutoff = full_report.work.saturating_sub(100);
        let (partial, part_report) =
            crate::budget::with(&crate::StoppedClock, crate::RunLimit::Work(cutoff), None, |cx| {
                tree.ties(cx, &arr, &s.witness.orient)
            });
        assert_eq!(part_report.reason, crate::StopReason::Work);
        assert!(part_report.work <= cutoff);
        let full_count = full.layers[0].len() + full.layers[1].len();
        let part_count = partial.layers[0].len() + partial.layers[1].len();
        assert!(part_count > 0 && part_count < full_count, "partial={part_count}, full={full_count}");
    }
}

#[cfg(test)]
pub(crate) mod way_tests {
    use super::*;
    use crate::resolve::tests::{fact, instance, problem_of};
    use crate::{SolverOptions, StoppedClock};
    use rnl_runtime::problem::FactKind;

    /// A level whose second object has a listed orientation, R0 or MY, beside a fact that fixes it
    /// R0: MY is ruled out (a drain's direction of low priority beside an authored orientation, as
    /// `$CROSS_COUPLED_PAIR` writes one). The list is no way: it narrows the class of its object,
    /// which the fixed orientation leaves none, so the object is drawn R0 as the witness has it.
    /// The other two objects are a group of their own, which settles first.
    pub(crate) fn ruled_out_way(cx: Cx<'_>) -> (LevelProblem, Structure) {
        let mut p = problem_of(
            vec![instance(); 3],
            vec![
                fact(FactKind::Orient { object: 0, code: Orient::R0 }),
                fact(FactKind::Orient { object: 1, code: Orient::R0 }),
                fact(FactKind::Orient { object: 1, code: Orient::R0 }),
                fact(FactKind::Orient { object: 2, code: Orient::R0 }),
            ],
        );
        p.groups.push(rnl_runtime::problem::ProblemGroup {
            identity: 0,
            first: true,
            direct: true,
            label: "inner".into(),
            members: vec![0, 2],
            spacing_x: None,
            spacing_y: None,
        });
        p.version = "0.4".into();
        p.orient_lists = vec![(1, vec![Orient::R0, Orient::MY])];
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve::resolve(cx, &p, &options, &StoppedClock);
        let s = crate::structure::analyse(cx, &p, &resolved, &options, crate::options::CAPS, &mut Work::default());
        let s = crate::search_choices::for_layout(cx, &s, &mut Work::default());
        assert!(s.open.ways.is_empty());
        assert!(s.open.classes.iter().all(|c| c.members.iter().all(|(m, _)| *m != 1)));
        assert_eq!(s.witness.orient[1], Orient::R0);
        (p, s)
    }

    #[test]
    fn the_tree_takes_no_way_that_a_fixed_orientation_rules_out() {
        let cx = Cx::default();
        let (p, s) = ruled_out_way(cx);
        let options = SolverOptions::without_time_limit();
        let tree = Tree::new(cx, &p, &s, &options);
        let arr = tree.first(cx, &mut Work::default());
        assert!(arr.ways.is_empty());
        let first = ("the first arrangement".to_string(), arr.clone());
        for (what, a) in std::iter::once(first).chain(tree.neighbours(cx, &arr).into_iter().map(|m| (m.0, m.1))) {
            assert_eq!(orientations(&s, &a.values, &a.ways)[1], Orient::R0, "{what}");
        }
    }
}

#[cfg(test)]
mod refinement_tests {
    use super::*;

    #[test]
    fn semantic_coordinate_objects_contribute_without_counting_drawing_metadata_twice() {
        let cx = Cx::default();
        use crate::resolve::tests::{instance, problem_of};
        use rnl_runtime::problem::ObjectKind;
        let mut p = problem_of(vec![instance(); 8], vec![]);
        let work = Work::default();
        let before = Refinement::for_problem(&p, &work, Allowance { ns: 50_000, work: None });
        let mut point = instance();
        point.kind = ObjectKind::Usage;
        point.symbol = None;
        point.orient = None;
        p.objects.extend(std::iter::repeat_n(point.clone(), 64));
        point.kind = ObjectKind::Point;
        p.objects.push(point);
        let after = Refinement::for_problem(&p, &work, Allowance { ns: 50_000, work: None });
        let advanced = Work { pivots: 4, ..Work::default() };
        assert!(!before.reached(cx, &advanced));
        assert!(after.reached(cx, &advanced));

        // Attaching a drawing to an existing coordinate object adds no object.
        p.objects[8].symbol = Some(0);
        p.objects[9].kind = ObjectKind::Annotation;
        let drawn = Refinement::for_problem(&p, &work, Allowance { ns: 50_000, work: None });
        assert_eq!(drawn.pivot_ns, after.pivot_ns);
        assert_eq!(drawn.reached(cx, &advanced), after.reached(cx, &advanced));
    }

    #[test]
    fn tree_refinement_counts_pivots_and_expansions_from_its_start() {
        let cx = Cx::default();
        let mut work = Work { pivots: 20, astar_expansions: 30, ..Work::default() };
        let limit = Refinement::new(8, &work, 6_238);
        assert!(!limit.reached(cx, &work));
        work.pivots += 1; // 4,754 + 157 * 8 = 6,010
        work.astar_expansions += 1;
        assert!(!limit.reached(cx, &work));
        work.astar_expansions += 1;
        assert!(limit.reached(cx, &work));
        assert!(Refinement::new(8, &work, 0).reached(cx, &work));
    }

    #[test]
    fn tree_refinement_saturates_large_estimates() {
        let cx = Cx::default();
        let work = Work::default();
        let limit = Refinement::new(u64::MAX, &work, u64::MAX);
        assert!(!limit.reached(cx, &work));
        assert!(limit.reached(cx, &Work { pivots: 1, ..work }));
    }
}
