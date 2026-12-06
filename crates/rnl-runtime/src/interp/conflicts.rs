//! The hints of a conflict of geometric facts in a level (8.5). A fact
//! discarded in a conflict gives a hint that names every set of facts taken in that has no
//! solution together with it and from which no fact can be left out, each fact by the statement
//! that wrote it (7.6); each statement whose facts are in such a set gets a hint that names the
//! facts discarded because of it. They are given once the geometry of the level is resolved
//! (`phases.rs`), when the facts kept are known.

use std::rc::Rc;

use crate::diag::{codes, Extra, Loc, Severity};
use crate::geom::Orient;

use super::ctx::Ctx;
use super::obj::*;
use super::scene::{Fact, FactData};
use super::Interp;

/// The conflicts found while the geometry of a level is resolved, whose hints
/// name every set of facts taken in that a discarded fact conflicts with (8.5): they are given
/// once the level's geometry is resolved, when the facts kept are known (`report_discards`).
#[derive(Default)]
pub(crate) struct Conflicts {
    coordinates: Vec<(SceneId, Fact, Vec<Vec<Fact>>, bool)>,
    /// The objects and axes whose facts were found in a conflict, `'o'` for the orientation, by
    /// scene, in the order found.
    keys: Vec<(SceneId, ObjId, char)>,
    /// The constraints discarded against fixed coordinates or orientations, by scene: each with
    /// the sets of facts taken in that it conflicts with, and whether the search for these sets
    /// finished.
    constraints: Vec<(SceneId, ObjId, Vec<Vec<Fact>>, bool)>,
}

/// The hints that tell each statement which facts were discarded because of it (8.5), by the place of the statement and the origin it is shown with (7.6): each discarded fact
/// named once, in the order named.
#[derive(Default)]
struct Notes {
    items: Vec<(Loc, String, Vec<String>)>,
}

impl Notes {
    /// `discarded`, named with its place, was discarded because of the statement at `at`.
    fn add(&mut self, at: Option<Loc>, origin: String, discarded: &str) {
        let Some(at) = at else { return };
        match self.items.iter_mut().find(|(l, o, _)| *l == at && *o == origin) {
            Some((_, _, list)) => {
                if !list.iter().any(|d| d == discarded) {
                    list.push(discarded.to_string());
                }
            }
            None => self.items.push((at, origin, vec![discarded.to_string()])),
        }
    }
}

/// What a statement wrote, named by the place of the statement and the origin a diagnostic there
/// shows (7.6), such as `the x of #R1 = 0 at t.sp:9:5 [applying $PAIR (t.sp:12:5)]`.
fn named_at(what: String, at: Option<Loc>, origin: &str) -> String {
    match (at, origin) {
        (None, _) => what,
        (Some(at), "") => format!("{what} at {at}"),
        (Some(at), origin) => format!("{what} at {at} [{origin}]"),
    }
}

/// A set of facts, each by its place in a list of facts.
#[derive(Clone, PartialEq, Eq)]
struct FactSet(Vec<u64>);

impl FactSet {
    /// No fact of a list of `n`.
    fn none(n: usize) -> FactSet {
        FactSet(vec![0; n.div_ceil(64)])
    }

    fn add(&mut self, i: usize) {
        self.0[i / 64] |= 1 << (i % 64);
    }

    fn union(&self, other: &FactSet) -> FactSet {
        FactSet(self.0.iter().zip(&other.0).map(|(a, b)| a | b).collect())
    }

    /// Whether every fact of this set is in `other`.
    fn within(&self, other: &FactSet) -> bool {
        self.0.iter().zip(&other.0).all(|(a, b)| a & !b == 0)
    }

    fn places(&self) -> Vec<usize> {
        let words = self.0.iter().enumerate();
        words.flat_map(|(w, &bits)| (0..64).filter(move |b| bits >> b & 1 == 1).map(move |b| w * 64 + b)).collect()
    }
}

/// Of the sets of facts found to conflict, those from which no fact can be left out, each by the
/// places of its facts: the smallest first and, of one size, in the order of their places.
fn minimal(found: Vec<FactSet>) -> Vec<Vec<usize>> {
    let mut found: Vec<(Vec<usize>, FactSet)> = found.into_iter().map(|f| (f.places(), f)).collect();
    found.sort_by(|a, b| (a.0.len(), &a.0).cmp(&(b.0.len(), &b.0)));
    found.dedup_by(|a, b| a.0 == b.0);
    let mut kept: Vec<(Vec<usize>, FactSet)> = Vec::new();
    for (places, set) in found {
        if !kept.iter().any(|(_, k)| k.within(&set)) {
            kept.push((places, set));
        }
    }
    kept.into_iter().map(|(places, _)| places).collect()
}

/// The sets of facts with which the members of a constraint conflict, from the facts that fix
/// each member, `fixing`, and whether the constraint holds while the facts of a set keep their
/// values, `holds`, which fails for a set whenever it fails for a smaller one. A failure shows
/// in `most` members at most, whatever the others do, so each set from which no fact can be left
/// out is the facts of at most `most` members: groups of members are tried, the facts of a group
/// that fails are kept, and a group is not grown past a failure.
fn conflicting(fixing: &[FactSet], most: usize, holds: &dyn Fn(&FactSet) -> bool, found: &mut Vec<FactSet>) {
    fn grow(
        fixing: &[FactSet],
        from: usize,
        facts: &FactSet,
        left: usize,
        holds: &dyn Fn(&FactSet) -> bool,
        found: &mut Vec<FactSet>,
    ) {
        for (i, member) in fixing.iter().enumerate().skip(from) {
            let facts = facts.union(member);
            if !holds(&facts) {
                found.push(facts);
            } else if left > 1 {
                grow(fixing, i + 1, &facts, left - 1, holds, found);
            }
        }
    }
    if let Some(first) = fixing.first() {
        grow(fixing, 0, &FactSet::none(first.0.len() * 64), most, holds, found);
    }
}

/// The sets of lists of orientations taken in with which a list `own` has no orientation in
/// common, from the orientations of `own` that each list taken in leaves out, `excluded`: those
/// sets of lists that leave out every orientation of `own`, and from which no list can be left
/// out. Each is found by taking, for the first orientation of `own` not yet left out, each list
/// that leaves it out, so a set holds at most as many lists as `own` has orientations, eight.
fn covering(own: &[Orient], excluded: &[Vec<Orient>]) -> Vec<Vec<usize>> {
    fn take(own: &[Orient], excluded: &[Vec<Orient>], chosen: &mut Vec<usize>, found: &mut Vec<FactSet>) {
        let Some(open) = own.iter().find(|&o| !chosen.iter().any(|&i| excluded[i].contains(o))) else {
            let mut set = FactSet::none(excluded.len());
            chosen.iter().for_each(|&i| set.add(i));
            found.push(set);
            return;
        };
        for (i, out) in excluded.iter().enumerate() {
            if !out.contains(open) || chosen.contains(&i) {
                continue;
            }
            chosen.push(i);
            // each list of a set from which none can be left out leaves out an orientation that no
            // other list of it does
            let needed = chosen
                .iter()
                .all(|&j| excluded[j].iter().any(|o| chosen.iter().all(|&k| k == j || !excluded[k].contains(o))));
            if needed {
                take(own, excluded, chosen, found);
            }
            chosen.pop();
        }
    }
    let mut found = Vec::new();
    take(own, excluded, &mut Vec::new(), &mut found);
    minimal(found)
}

impl Interp<'_> {
    pub(super) fn note_coordinate_conflict(&mut self, s: SceneId, f: Fact, sets: Vec<Vec<Fact>>, complete: bool) {
        self.conflicts.coordinates.push((s, f, sets, complete));
    }

    /// A fact lost in a conflict as the coordinates and orientations of a level
    /// are picked: its object and axis are weighed again once the pick is done.
    pub(super) fn note_conflict(&mut self, s: SceneId, f: &Fact) {
        let key = match f.data {
            FactData::Coord(axis, _) => (s, f.target, axis),
            _ => (s, f.target, 'o'),
        };
        if !self.conflicts.keys.contains(&key) {
            self.conflicts.keys.push(key);
        }
    }

    /// A constraint discarded against fixed coordinates or
    /// orientations (`check_constraints`), with the sets of facts it conflicts with.
    pub(super) fn note_discarded(
        &mut self,
        s: SceneId,
        c: ObjId,
        cd: &ConstraintData,
        members: &[ObjId],
        involved: &[Fact],
    ) {
        let (sets, complete) = self.constraint_sets(s, cd, members, involved);
        self.conflicts.constraints.push((s, c, sets, complete));
    }

    /// Where a fact is written, with the origin it is shown with (7.6): the place of its
    /// statement, or, for the coordinates of a point, where the point is written.
    fn fact_site(&self, f: &Fact) -> (Option<Loc>, String) {
        if let Some(c) = &f.ctx {
            return (self.rec_loc(c.rec, f.off), c.origin.to_string());
        }
        let made = self.birth_of.get(&f.target).map(|&i| &self.births[i]);
        match made.and_then(|b| b.stmt.map(|st| (st.rec, b.off))) {
            Some((rec, off)) => (self.rec_loc(rec, off), String::new()),
            None => (None, String::new()),
        }
    }

    /// A fact named by the statement that wrote it (8.5), with its origin as a diagnostic shows it
    /// (7.6).
    fn fact_named(&self, f: &Fact) -> String {
        let (at, origin) = self.fact_site(f);
        named_at(self.fact_text(f), at, &origin)
    }

    /// Whether two facts of one object and axis, or of its orientation, contradict each other, as
    /// the pick of the fact kept compares them: coordinates beyond the tolerance (8.5, 11.7).
    fn contradicts(&self, a: &Fact, b: &Fact) -> bool {
        match (&a.data, &b.data) {
            (FactData::Coord(_, x), FactData::Coord(_, y)) => (x - y).abs() > self.tol,
            (FactData::Orient(x), FactData::Orient(y)) => x != y,
            _ => false,
        }
    }

    /// The hints of the facts discarded in a level, once its geometry is resolved
    /// (8.5). The toolkit does not solve. Of the facts of one object on one axis, or of its
    /// orientation, it keeps the one first in the order of 8.5, and takes in with it those that do
    /// not contradict it; each of the others is discarded, and the sets of facts taken in that have
    /// no solution together with it are the kept facts that contradict it, one fact each. Sets
    /// that go through constraints are not looked for: that would take a solver. A constraint
    /// discarded against fixed coordinates or orientations names the sets found when it was
    /// weighed. Then each statement whose facts are in these sets is told which facts were
    /// discarded because of it. Discarding a `"low"` fact is expected and gives no hint (7.6).
    pub(super) fn report_discards(&mut self, s: SceneId) {
        let mut notes = Notes::default();
        let (coordinates, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.conflicts.coordinates).into_iter().partition(|c| c.0 == s);
        self.conflicts.coordinates = rest;
        for (_, f, sets, complete) in coordinates {
            if self.fact_priority(s, &f) == Priority::Low {
                continue;
            }
            self.scenes[s].dropped += 1;
            if let Some(c) = &f.ctx {
                self.note_failed_at(c.rec, f.off, true);
            }
            self.discard_hint(&f.ctx, f.off, &self.fact_text(&f), &sets, complete, &mut notes);
        }
        let (keys, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.conflicts.keys).into_iter().partition(|k| k.0 == s);
        self.conflicts.keys = rest;
        for (_, o, axis) in keys {
            // the fact kept, and the facts weighed on the object and axis in the order they were made
            let sc = &self.scenes[s];
            let (best, weighed): (Option<usize>, Vec<(usize, Fact)>) = if axis == 'o' {
                let ks = sc.orient_live.iter().filter(|&&k| sc.orient[k].target == o);
                (sc.ori_best.get(&o).map(|b| b.2), ks.map(|&k| (k, sc.orient[k].clone())).collect())
            } else {
                let ks = sc.at_by_target.get(&o).into_iter().flatten().filter(|&&k| {
                    sc.at_live.binary_search(&k).is_ok() && matches!(sc.at[k].data, FactData::Coord(a, _) if a == axis)
                });
                (sc.at_best.get(&(o, axis)).map(|b| b.2), ks.map(|&k| (k, sc.at[k].clone())).collect())
            };
            if axis == 'o' && !self.scenes[s].orient_codes.is_empty() {
                // The list is a single fact. Reconstruct 8.5 intersections, and only
                // report a drop if all alternatives are excluded by higher-ranked facts.
                let mut ordered = weighed;
                ordered.sort_by(|(a, x), (b, y)| {
                    (self.fact_priority(s, y) as u8, y.order(), *b).cmp(&(
                        self.fact_priority(s, x) as u8,
                        x.order(),
                        *a,
                    ))
                });
                let orient_codes = self.scenes[s].orient_codes.clone();
                let values = |k: usize, fact: &Fact| -> Vec<Orient> {
                    let FactData::Orient(code) = fact.data else { return Vec::new() };
                    orient_codes.get(&k).cloned().unwrap_or_else(|| vec![code])
                };
                let mut taken: Vec<(usize, Fact)> = Vec::new();
                let mut allowed: Option<Vec<Orient>> = None;
                for (k, f) in ordered {
                    if self.fact_priority(s, &f) == Priority::Disabled {
                        continue;
                    }
                    let own = values(k, &f);
                    let next = match &allowed {
                        None => own.clone(),
                        Some(current) => current.iter().copied().filter(|c| own.contains(c)).collect(),
                    };
                    if !next.is_empty() {
                        allowed = Some(next);
                        taken.push((k, f));
                        continue;
                    }
                    if self.fact_priority(s, &f) == Priority::Low || f.ctx.is_none() {
                        continue;
                    }
                    // the orientations of the list discarded that each list taken in leaves out
                    let excluded: Vec<Vec<Orient>> = taken
                        .iter()
                        .map(|(k, t)| {
                            let other = values(*k, t);
                            own.iter().copied().filter(|c| !other.contains(c)).collect()
                        })
                        .collect();
                    let sets: Vec<Vec<(usize, Fact)>> = covering(&own, &excluded)
                        .into_iter()
                        .map(|set| set.into_iter().map(|i| taken[i].clone()).collect())
                        .collect();
                    self.scenes[s].dropped += 1;
                    if let Some(c) = &f.ctx {
                        self.note_failed_at(c.rec, f.off, true);
                    }
                    self.discard_orientation_hint(s, k, &f, &sets, &mut notes);
                }
                continue;
            }
            let Some(best) = best else { continue };
            let Some(kept) = weighed.iter().find(|(k, _)| *k == best).map(|(_, f)| f.clone()) else { continue };
            let mut taken = vec![kept.clone()];
            let mut discarded = Vec::new();
            for (k, f) in weighed {
                if k == best || self.fact_priority(s, &f) == Priority::Disabled {
                    continue;
                }
                if self.contradicts(&f, &kept) {
                    discarded.push(f);
                } else {
                    taken.push(f);
                }
            }
            for f in discarded {
                if self.fact_priority(s, &f) == Priority::Low || f.ctx.is_none() {
                    continue;
                }
                self.scenes[s].dropped += 1;
                if let Some(c) = &f.ctx {
                    self.note_failed_at(c.rec, f.off, true);
                }
                let sets: Vec<Vec<Fact>> =
                    taken.iter().filter(|k| self.contradicts(&f, k)).map(|k| vec![k.clone()]).collect();
                let what = self.fact_text(&f);
                self.discard_hint(&f.ctx, f.off, &what, &sets, true, &mut notes);
            }
        }
        let (constraints, rest): (Vec<_>, Vec<_>) =
            std::mem::take(&mut self.conflicts.constraints).into_iter().partition(|c| c.0 == s);
        self.conflicts.constraints = rest;
        for (_, c, sets, complete) in constraints {
            let ObjData::Constraint(cd) = self.o(c).clone() else { continue };
            let what = self.label(c);
            self.discard_hint(&cd.site, cd.off, &what, &sets, complete, &mut notes);
        }
        // the statements by their places
        notes.items.sort_by(|a, b| (&a.0, &a.1).cmp(&(&b.0, &b.1)));
        for (at, origin, discarded) in notes.items {
            self.sink.add(
                Severity::Hint,
                codes::CONFLICT_STATEMENT_CAUSED_DISCARDS,
                format!(
                    "facts discarded in the order of 8.5 because of this statement: {} (8.5)",
                    discarded.join("; ")
                ),
                Some(at),
                Extra { cause: None, origin, in_package: String::new() },
            );
        }
    }

    /// The hint of a fact discarded in a level (8.5), at the statement that wrote
    /// it: every set of facts taken in that has no solution together with it, each fact by the
    /// statement that wrote it. Each statement in these sets is noted in `notes`.
    fn discard_hint(
        &mut self,
        site: &Option<Rc<Ctx>>,
        off: usize,
        what: &str,
        sets: &[Vec<Fact>],
        complete: bool,
        notes: &mut Notes,
    ) {
        let named: Vec<String> = sets
            .iter()
            .map(|set| {
                let facts: Vec<String> = set.iter().map(|f| self.fact_named(f)).collect();
                match facts.as_slice() {
                    [one] => one.clone(),
                    [rest @ .., last] => format!("{} and {last} together", rest.join(", ")),
                    [] => String::new(),
                }
            })
            .collect();
        let (code, mut msg) = if named.is_empty() {
            (
                codes::CONFLICT_FACT_DISCARDED,
                format!("{what} conflicts with the facts taken in and is discarded in the order of 8.5"),
            )
        } else {
            (
                codes::CONFLICT_FACT_DISCARDED_WITH_SETS,
                format!(
                    "{what} is discarded in the order of 8.5: it has no solution with {}",
                    named.join(", nor with ")
                ),
            )
        };
        if !complete {
            msg.push_str("; not every such set could be found, so this list may not be complete");
        }
        let (at, origin) = match site {
            Some(c) => (self.rec_loc(c.rec, off), c.origin.to_string()),
            None => (None, String::new()),
        };
        // shown like the document's own, as the later phases' diagnostics are (7.6)
        let extra = Extra { cause: None, origin: origin.clone(), in_package: String::new() };
        self.sink.add(Severity::Hint, code, format!("{msg} (8.5)"), at.clone(), extra);
        let discarded = named_at(what.to_string(), at, &origin);
        for f in sets.iter().flatten() {
            let (at, origin) = self.fact_site(f);
            notes.add(at, origin, &discarded);
        }
    }

    /// Name one orientation fact using its stable index in this scene; scalar wording
    /// remains the historical `fact_text` wording.
    fn orientation_fact_text(&self, s: SceneId, index: usize, fact: &Fact) -> String {
        match self.scenes[s].orient_codes.get(&index) {
            Some(codes) => format!(
                "the orientation [{}] of {}",
                codes.iter().copied().map(Orient::as_str).collect::<Vec<_>>().join(", "),
                self.label(fact.target)
            ),
            None => self.fact_text(fact),
        }
    }

    /// The indexed variant of discard_hint retains each list's identity when naming
    /// both the dropped statement and each member of its minimal conflict sets.
    fn discard_orientation_hint(
        &mut self,
        s: SceneId,
        index: usize,
        fact: &Fact,
        sets: &[Vec<(usize, Fact)>],
        notes: &mut Notes,
    ) {
        let what = self.orientation_fact_text(s, index, fact);
        let named: Vec<String> = sets
            .iter()
            .map(|set| {
                let facts: Vec<String> = set
                    .iter()
                    .map(|(i, f)| {
                        let (at, origin) = self.fact_site(f);
                        named_at(self.orientation_fact_text(s, *i, f), at, &origin)
                    })
                    .collect();
                match facts.as_slice() {
                    [one] => one.clone(),
                    [rest @ .., last] => format!("{} and {last} together", rest.join(", ")),
                    [] => String::new(),
                }
            })
            .collect();
        let (code, msg) = if named.is_empty() {
            (
                codes::CONFLICT_FACT_DISCARDED,
                format!("{what} conflicts with the facts taken in and is discarded in the order of 8.5"),
            )
        } else {
            (
                codes::CONFLICT_FACT_DISCARDED_WITH_SETS,
                format!(
                    "{what} is discarded in the order of 8.5: it has no solution with {}",
                    named.join(", nor with ")
                ),
            )
        };
        let (at, origin) = self.fact_site(fact);
        let extra = Extra { cause: None, origin: origin.clone(), in_package: String::new() };
        self.sink.add(Severity::Hint, code, format!("{msg} (8.5)"), at.clone(), extra);
        let discarded = named_at(what, at, &origin);
        for (_, f) in sets.iter().flatten() {
            let (at, origin) = self.fact_site(f);
            notes.add(at, origin, &discarded);
        }
    }

    /// The sets of facts taken in that a constraint conflicts with, for its hint in a level (8.5),
    /// when fixed coordinates violate it (fixed orientations, for
    /// ORIENT-RELATION) that all come before it in the order of 8.5. Of the kept facts that place
    /// its members on its axis, or orient them, a set is named when the constraint has no solution
    /// while the facts of the set keep their values and the members they do not fix are free, and
    /// when no fact can be left out of it; a member that no such fact fixes stays where it is
    /// drawn. All the sets are found, the smallest first (`conflicting`). When nothing is found
    /// that a fact could be left out of, the facts are named as one set, and the search is
    /// reported as not finished.
    fn constraint_sets(
        &mut self,
        s: SceneId,
        cd: &ConstraintData,
        members: &[ObjId],
        involved: &[Fact],
    ) -> (Vec<Vec<Fact>>, bool) {
        if cd.kind == ConstraintKind::Table {
            // Both axes and nested items belong to one fact. The solver identifies its
            // conflicting units; this single-axis preview search cannot enumerate them.
            return (Vec::new(), false);
        }
        let relation = cd.kind == ConstraintKind::OrientRelation;
        if relation && cd.args.iter().any(|object| self.is_pin_direction_input(*object)) {
            // Direction alternatives need the solver's orientation search, not the preview's
            // fixed whole-object orientation subset checker.
            return (Vec::new(), false);
        }
        // A relative coordinate can violate a constraint even without any absolute anchor.
        // Finding its minimal groups needs the solver; do not mislabel a coordinate path as
        // the complete conflict. The exported facts retain all their ranks for that resolution.
        if !relation && involved.iter().any(|f| matches!(f.data, FactData::RelativeCoord(..))) {
            return (Vec::new(), false);
        }
        let axis = cd.params.axis.unwrap_or('x');
        // the facts that fix the members, by index in `at`, or in `orient` for ORIENT-RELATION;
        // a member is fixed by the facts at its places in `units`
        let mut units: Vec<usize> = Vec::new();
        let mut unit = |it: &Self, m: ObjId| -> Option<usize> {
            let k = if relation {
                it.scenes[s].ori_best.get(&m).map(|b| b.2)
            } else {
                let target = match it.o(m) {
                    ObjData::Term { owner, .. } => *owner,
                    _ => m,
                };
                it.scenes[s].at_best.get(&(target, axis)).map(|b| b.2)
            };
            let k = k?;
            Some(units.iter().position(|&u| u == k).unwrap_or_else(|| {
                units.push(k);
                units.len() - 1
            }))
        };
        // the members, each with its coordinate on the axis, or its orientation, and the places
        // of the facts that fix it
        let mut items: Vec<(f64, Vec<usize>)> = Vec::new();
        let mut sides: Vec<Vec<(f64, Vec<usize>)>> = Vec::new();
        let mut oriented: Vec<Vec<(Option<Orient>, Vec<usize>)>> = Vec::new();
        if matches!(cd.kind, ConstraintKind::Distance | ConstraintKind::OrientRelation) {
            for &a in &cd.args {
                let side = if self.is_set(a) { self.flatten(s, a, 7, None) } else { vec![a] };
                let (mut coords, mut codes) = (Vec::new(), Vec::new());
                for m in side {
                    if relation {
                        let code = self.scenes[s].ori.get(&m).copied();
                        codes.push((code, unit(self, m).into_iter().collect()));
                    } else {
                        let v = self.point_of(s, m).map_or(0.0, |p| if axis == 'x' { p.0 } else { p.1 });
                        coords.push((v, unit(self, m).into_iter().collect()));
                    }
                }
                sides.push(coords);
                oriented.push(codes);
            }
        } else {
            for &m in members {
                let at = if self.is_set(m) { self.set_center(s, m) } else { self.point_of(s, m) };
                let v = at.map_or(0.0, |p| if axis == 'x' { p.0 } else { p.1 });
                let places = self.leaves(s, &[m]).into_iter().filter_map(|l| unit(self, l)).collect();
                items.push((v, places));
            }
        }
        let n = units.len();
        let fixing = |places: &[usize]| {
            let mut set = FactSet::none(n);
            places.iter().for_each(|&i| set.add(i));
            set
        };
        let items: Vec<(f64, FactSet)> = items.into_iter().map(|(v, p)| (v, fixing(&p))).collect();
        let sides: Vec<Vec<(f64, FactSet)>> =
            sides.into_iter().map(|side| side.into_iter().map(|(v, p)| (v, fixing(&p))).collect()).collect();
        let oriented: Vec<Vec<(Option<Orient>, FactSet)>> =
            oriented.into_iter().map(|side| side.into_iter().map(|(o, p)| (o, fixing(&p))).collect()).collect();
        let tol = self.tol;
        // whether the constraint can hold while the facts of `set` keep their values: as
        // `satisfied` checks it, with the members that these facts do not fix free
        let holds = |set: &FactSet| -> bool {
            let fixed = |bits: &FactSet| bits.within(set);
            match cd.kind {
                ConstraintKind::Table => unreachable!("TABLE uses the solver conflict search"),
                ConstraintKind::Align => {
                    let mut vals = items.iter().filter(|it| fixed(&it.1)).map(|it| it.0);
                    let Some(first) = vals.next() else { return true };
                    let (lo, hi) = vals.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
                    hi - lo <= tol
                }
                ConstraintKind::Order | ConstraintKind::Distribute => {
                    // the members fixed, by their places in the order
                    let at: Vec<(f64, f64)> = items
                        .iter()
                        .enumerate()
                        .filter(|(_, it)| fixed(&it.1))
                        .map(|(i, it)| (i as f64, it.0))
                        .collect();
                    if cd.kind == ConstraintKind::Order {
                        // neighbours differ by one unit at least (14.3), so members with free
                        // members between them by as many units as they are places apart
                        let inc = at.windows(2).all(|w| w[1].1 - w[0].1 >= (w[1].0 - w[0].0) * (1.0 - tol));
                        let dec = at.windows(2).all(|w| w[0].1 - w[1].1 >= (w[1].0 - w[0].0) * (1.0 - tol));
                        match cd.params.sense {
                            Some("increasing") => inc,
                            Some("decreasing") => dec,
                            _ => inc || dec,
                        }
                    } else {
                        // one step between neighbours (14.4): the mean steps between the members
                        // fixed are the same
                        let mut steps = at.windows(2).map(|w| (w[1].1 - w[0].1) / (w[1].0 - w[0].0));
                        // with a sense, the members follow one
                        // another in it as for ORDER (14.4)
                        let ordered = match cd.params.sense {
                            Some("increasing") => {
                                at.windows(2).all(|w| w[1].1 - w[0].1 >= (w[1].0 - w[0].0) * (1.0 - tol))
                            }
                            Some("decreasing") => {
                                at.windows(2).all(|w| w[0].1 - w[1].1 >= (w[1].0 - w[0].0) * (1.0 - tol))
                            }
                            _ => true,
                        };
                        let Some(first) = steps.next() else { return ordered };
                        let (lo, hi) = steps.fold((first, first), |(lo, hi), v| (lo.min(v), hi.max(v)));
                        ordered && (items.len() < 3 || hi - lo <= tol)
                    }
                }
                ConstraintKind::Distance => {
                    // the extent of each side from its members fixed (14.5), which a free member
                    // can widen: the sides can come closer, not farther apart
                    let extent = |side: &[(f64, FactSet)]| {
                        let mut range: Option<(f64, f64)> = None;
                        let mut free = false;
                        for &(v, ref bits) in side {
                            if fixed(bits) {
                                range = Some(range.map_or((v, v), |(lo, hi)| (lo.min(v), hi.max(v))));
                            } else {
                                free = true;
                            }
                        }
                        (range, free)
                    };
                    let (Some(a), Some(b)) = (sides.first(), sides.get(1)) else { return true };
                    let ((Some(ra), free_a), (Some(rb), free_b)) = (extent(a), extent(b)) else { return true };
                    let d = match cd.params.sense {
                        Some("increasing") => rb.0 - ra.1,
                        Some("decreasing") => ra.0 - rb.1,
                        _ => (rb.0 - ra.1).max(ra.0 - rb.1),
                    };
                    cd.params.min.is_none_or(|lo| d >= lo - tol)
                        && (free_a || free_b || cd.params.max.is_none_or(|hi| d <= hi + tol))
                }
                ConstraintKind::OrientRelation => {
                    // one orientation on each side, the second the first turned by the relation (14.9)
                    let mut codes = Vec::new();
                    for side in &oriented {
                        let mut code = None;
                        for &(o, ref bits) in side {
                            let Some(o) = o.filter(|_| fixed(bits)) else { continue };
                            if code.is_some_and(|c| c != o) {
                                return false;
                            }
                            code = Some(o);
                        }
                        codes.push(code);
                    }
                    // of a list of relations, one is to hold (14.9)
                    let relations = cd.params.relations();
                    match (codes.first().copied().flatten(), codes.get(1).copied().flatten()) {
                        (Some(a), Some(b)) if !relations.is_empty() => relations.iter().any(|rel| b == a.then(*rel)),
                        _ => true,
                    }
                }
            }
        };
        let none = FactSet::none(n);
        let mut found = Vec::new();
        // it does not hold where the members are drawn: no fact can be left out of none
        let drawn = !holds(&none);
        if !drawn {
            // the members, each by the facts that fix it, once each, those that no fact fixes aside
            let mut members: Vec<FactSet> = Vec::new();
            for (_, set) in items.iter().chain(sides.iter().flatten()) {
                if *set != none && !members.contains(set) {
                    members.push(set.clone());
                }
            }
            for (_, set) in oriented.iter().flatten() {
                if *set != none && !members.contains(set) {
                    members.push(set.clone());
                }
            }
            // how many members show a failure at most: two that ALIGN, an ORDER in a sense, a
            // DISTANCE kept at least apart or ORIENT-RELATION cannot hold together; the two steps
            // of DISTRIBUTE that differ the most, between four members at most; for an ORDER in
            // either sense, two members out of order each way
            let sense = matches!(cd.params.sense, Some("increasing" | "decreasing"));
            let most = match cd.kind {
                ConstraintKind::Distribute => 4,
                ConstraintKind::Order if !sense => 4,
                _ => 2,
            };
            conflicting(&members, most, &holds, &mut found);
            if cd.kind == ConstraintKind::Distance {
                // a DISTANCE kept at most apart fails only once every member is fixed, since a
                // free member can widen its side
                let every = members.iter().fold(none.clone(), |all, m| all.union(m));
                if !holds(&every) {
                    found.push(every);
                }
            }
        }
        let fact =
            |it: &Self, k: usize| if relation { it.scenes[s].orient[k].clone() } else { it.scenes[s].at[k].clone() };
        let mut sets: Vec<Vec<Fact>> = Vec::new();
        if !drawn {
            for set in minimal(found) {
                sets.push(set.into_iter().map(|i| fact(self, units[i])).collect());
            }
        }
        if sets.is_empty() {
            // nothing that a fact can be left out of: the facts as one set
            let all = if n == 0 { involved.to_vec() } else { units.iter().map(|&k| fact(self, k)).collect() };
            return (vec![all], false);
        }
        (sets, true)
    }
}
