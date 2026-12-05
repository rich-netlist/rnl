//! The flow of a solve, its budget and its report (plan 5.9).
//!
//! ```text
//! resolve (8.5) → structure → the lines layout (`crate::lines`), which starts from the group
//! tree (`crate::tree`) → the record's wires, branch points and junctions
//! ```
//!
//! The layout places, routes and scores its drawings of the level and gives the best of them, by
//! the order of `crate::score::order`: overlapping symbols rank first, then what crowds the drawing
//! (gaps between neighbours that the facts kept left out, texts over another symbol), then wires
//! that mislead (wires of different nets that touch, a pin on a wire of another net, a wire through
//! a symbol, 13.2) and then joins left undone, as the solver's own rules rank after every fact and
//! before every objective (8.5, 11.7). A respace ([`respace`]) takes the drawing of a previous
//! result instead, and lays nothing out.
//!
//! **The solution** gives every object with a position of its own its position, a position the
//! file fixes included (plan 3.2), and every object with an orientation its orientation. A text
//! that its owner's symbol places, on the axis that the scene gives it (13.3), has a coordinate of
//! its own there, and the solution gives its position too. The record writes them all (the draft
//! 0.3, 14.8), so that between two solves a statement written after it that conflicts with them
//! is discarded (14.8); `rnl_runtime::solution::write_record` leaves to the file only the axes on
//! which a text follows what it is attached to, where the solution has it there (13.3). But what
//! the solver has nothing to place by is left free ([`left_free`]), and the report says how many:
//! a text attached to a wire or a net, which has no coordinate point, or to anything else the
//! solver has no point for, and that no fact kept reaches, which the viewer places next to what it
//! is attached to (13.3).
//!
//! **Limits.** The solver solves RNL 0.4 levels only. A solve runs in one budget of the run limit
//! of the options (`crate::budget`): resolution, structure, layout and routing all count in it,
//! in work units that are the same on every machine, so that a solve stopped by its work is replayed
//! by it. The router expands at most `astar_expansions` cells for one net and leaves the rest of the
//! net to flight lines; the solver's own resolutions and the coordinate LP stop at the caps of the
//! implementation (`crate::options::CAPS`), a relation then dropped or an LP left where the
//! resolution put the drawing. Each falls back to the best found so far, and the report says so.

use std::collections::BTreeMap;

use rnl_runtime::geom::Orient;
use rnl_runtime::previous::Previous;
use rnl_runtime::problem::{LevelProblem, Position};
use rnl_runtime::solution::{Placement, Solution};

use crate::coords::{Cause, Placed};
use crate::options::{Caps, CAPS};
use crate::rational::{to_f64, Q};
use crate::resolve::Resolved;
use crate::route::{route, Failure, Routing};
use crate::score::{crowding, drawn, measured_layers, Entry};
use crate::search::{Candidate, RelKind};
use crate::structure::{analyse, Structure};
use crate::{Clock, SolveReport, Solved, SolverOptions, StoppedClock, Unrouted};

/// The note of a solve in the line layout, the first of its report: how it solves the level.
pub(crate) const LINES_NOTE: &str = "the facts are resolved (8.5), the groups started from the arrangement of the \
     group tree and settled from the inside out on tables of lines, the nets routed on those lines (13.7) and the \
     drawing compacted, every fact kept holding; the best by the line layout's order taken, compared with the \
     group-tree layout's drawing";

/// The note of a solve by the skeleton experiment of the independent solver
/// ([`crate::experimental`]).
pub(crate) const SKELETON_NOTE: &str = "the facts are resolved (8.5), the groups arranged by the group tree, and the \
     drawing rebuilt from the identities of its lines and compacted axis by axis, its orientations and the topology \
     of its wires kept";

#[cfg(test)]
thread_local! {
    static TREE_ONLY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// For the tests of the group tree on its own: `f`, with the levels it solves laid out by the
/// group tree that the lines layout starts from, and not by the lines layout.
#[cfg(test)]
pub(crate) fn tree_only<R>(f: impl FnOnce() -> R) -> R {
    TREE_ONLY.with(|t| t.set(true));
    let out = f();
    TREE_ONLY.with(|t| t.set(false));
    out
}

#[cfg(test)]
fn tree_alone() -> bool {
    TREE_ONLY.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn tree_alone() -> bool {
    false
}

/// The note that says how a level is solved: that of the lines layout, or of the skeleton
/// experiment where [`solve_exact_mode`] runs it.
fn method_note(skeleton: Option<u8>) -> &'static str {
    if skeleton.is_some() {
        SKELETON_NOTE
    } else {
        LINES_NOTE
    }
}

/// A solve with its exact result, for the tests.
#[derive(Clone, Debug)]
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) struct Exact {
    pub resolved: Resolved,
    pub structure: Structure,
    pub candidate: Candidate,
    pub placed: Placed,
    pub routing: Routing,
    /// The value of each layer of the objectives in force, on the wires.
    pub score: Vec<Q>,
}

pub(crate) fn solve(problem: &LevelProblem, options: &SolverOptions, clock: &dyn Clock) -> Solved {
    solve_exact_with(problem, options, clock, CAPS).0
}

pub(crate) fn solve_skeleton(problem: &LevelProblem, options: &SolverOptions, clock: &dyn Clock, rounds: u8) -> Solved {
    solve_exact_mode(problem, options, clock, CAPS, Some(rounds), None).0
}

/// What a respace starts from, and why it is refused, when it is.
pub(crate) struct Respace<'a> {
    pub previous: &'a Previous,
    pub refused: std::cell::RefCell<Option<String>>,
}

impl Respace<'_> {
    /// The first reason stands.
    fn refuse(&self, why: String) {
        self.refused.borrow_mut().get_or_insert(why);
    }
}

/// The note of every respace, in the place of the layout's ([`method_note`]).
pub(crate) const RESPACE_NOTE: &str = "the facts are resolved (8.5), each object put where the record of the solver \
     has it and turned as it turns it, the wires routed again (13.7), and the drawing spaced; no candidate is searched";

/// The level as its previous result has it, spaced again ([`crate::respace_with_clock`]). A run
/// that its limit stops is refused, as its drawing is not the one the settings ask for.
pub(crate) fn respace(
    problem: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    from: &Respace<'_>,
) -> Solved {
    let solved = solve_exact_mode(problem, options, clock, CAPS, None, Some(from)).0;
    if crate::budget::stopped() {
        from.refuse(
            "the limit of the run stopped it before the drawing was routed and spaced; give it a higher limit".into(),
        );
    }
    solved
}

/// A count and its noun, singular for one: `count(1, "wire")` is "1 wire", `count(2, "wire")` "2
/// wires".
pub(crate) fn count(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("1 {noun}")
    } else {
        format!("{n} {noun}s")
    }
}

/// Solves a level, and gives the exact result with it: the time limit never reached, the caps of
/// the implementation.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn solve_exact(problem: &LevelProblem, options: &SolverOptions) -> (Solved, Exact) {
    solve_exact_with(problem, options, &StoppedClock, CAPS)
}

/// Solves a level with the time limit of the options on `clock`, and the solver's own resolutions,
/// of the relations of the candidates and of the coordinate LP, bounded by `caps`
/// (other caps only in the tests; the witness taken as written in the resolution always has
/// `CAPS`), and gives the exact result with it.
pub(crate) fn solve_exact_with(
    problem: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    caps: Caps,
) -> (Solved, Exact) {
    solve_exact_mode(problem, options, clock, caps, None, None)
}

fn solve_exact_mode(
    problem: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    caps: Caps,
    skeleton: Option<u8>,
    previous: Option<&Respace<'_>>,
) -> (Solved, Exact) {
    let note = if previous.is_some() { RESPACE_NOTE } else { method_note(skeleton) };
    let mut notes = vec![note.to_string()];
    if let Err(e) = options.validate() {
        notes.push(format!("the options are not valid: {e}"));
    }
    notes.push(format!(
        "the level `{}` has {}, {} and {}",
        problem.title,
        count(problem.objects.len(), "object"),
        count(problem.facts.len(), "fact"),
        count(problem.routes.len(), "ROUTE")
    ));
    let phase = crate::profile::stage("resolve");
    let resolved = crate::resolve::resolve(problem, options, clock);
    drop(phase);
    notes.extend(resolved.notes.iter().cloned());
    let mut work = resolved.work;
    let phase = crate::profile::stage("structure");
    let structure = analyse(problem, &resolved, options, caps, &mut work);
    let mut layout_skeleton = None;
    let structure = crate::search_choices::for_layout(&structure, &mut work);
    notes.extend(structure.notes.iter().cloned());
    drop(phase);
    let (candidate, placed, routing, entry) = if let Some(previous) = previous {
        respaced(problem, &structure, previous, options, &mut work, &mut notes)
    } else {
        // the layout, as `method_note` says it
        let laid = if let Some(rounds) = skeleton {
            crate::skeleton::lay_out(problem, &structure, options, &mut work, rounds)
        } else if tree_alone() {
            crate::tree::lay_out(problem, &structure, options, &mut work, &crate::tree::Stop::default())
        } else {
            let phase = crate::profile::stage("lines");
            let (laid, description) = crate::lines::lay_out(problem, &structure, options, &mut work);
            drop(phase);
            layout_skeleton = Some(description);
            laid
        };
        notes.extend(laid.notes);
        crate::budget::best(cost(&laid.entry));
        (laid.candidate, laid.placed, laid.routing, laid.entry)
    };
    // A level never comes out unrouted where it has nets to route: when the budget ran out before
    // the router of the drawing taken could start, no cell is expanded and every net is joined
    // through the obstacles as a router that failed joins it (`Routing::forced`); the drawing is then
    // routed past the limit, which only the safety limit stops (a time limit has none: the router's
    // caps bound it there), its work left out of the work reported (`budget::past_limit`).
    let (routing, mut entry) = if crate::budget::stopped()
        && entry.written_path_error.is_none()
        && entry.annotation_error.is_none()
        && routing.expansions == 0
        && !routing.forced.is_empty()
    {
        let (routed, past, safety) = crate::budget::past_limit(|| {
            route(problem, &structure, &placed.geometry, &placed.origins, options, &mut work)
        });
        if routed.expansions == 0 {
            (routing, entry)
        } else {
            notes.push(format!(
            "the limit was reached before the level's nets were routed: they are routed past it, {past} work units \
             more, which the work reported leaves out{}",
            if safety { "; the safety limit stopped that routing" } else { "" }
            ));
            let entry = crate::lines::engine::entry(problem, &structure, &placed, &routed, &entry.code);
            (routed, entry)
        }
    } else {
        (routing, entry)
    };
    // Materialize the chosen drawing for writeback, including authored auto-wire bends.
    // This deterministic output conversion also runs after search has reached its limit.
    let (routing, wire_routes, junctions) = if entry.written_path_error.is_none() && entry.annotation_error.is_none() {
        let routing = crate::lines::written::branch_at_points(problem, &placed.geometry, routing, options.tolerance);
        crate::lines::written::finish(problem, &placed.geometry, routing)
    } else {
        (routing, Vec::new(), Vec::new())
    };
    entry.written_path_error = entry.written_path_error.or(routing.written_path_error);
    entry.annotation_error = entry.annotation_error.or(routing.annotation_error);
    if entry.written_path_error.is_some() || entry.annotation_error.is_some() {
        entry.layers.clear();
    }
    let score = entry.layers.clone();
    if !placed.optimised {
        notes.push(if crate::budget::stopped() {
            "the coordinate LP did not run to its end, the limit of the solve reached: the objects are where the \
             resolution of the candidate put them"
                .to_string()
        } else {
            "the coordinate LP reached its cap on pivots: the objects are where the resolution of the candidate put \
             them"
                .to_string()
        });
    }
    let mut dropped: BTreeMap<RelKind, usize> = BTreeMap::new();
    for k in &placed.dropped {
        *dropped.entry(*k).or_default() += 1;
    }
    if !dropped.is_empty() {
        let list: Vec<String> = dropped.iter().map(|(k, n)| format!("{n} {}", k.name())).collect();
        notes.push(if placed.undecided {
            format!(
                "a cap of work ran out while the layout taken was placed, and some of the solver's own \
                 relations were left out, not all for a conflict with the facts: {}",
                list.join(", ")
            )
        } else {
            format!(
                "the facts kept leave out some of the solver's own relations of the layout taken: {}",
                list.join(", ")
            )
        });
    }
    // the causes of the overlaps of a drawing that the lines layout made are asked of the drawing
    // taken alone, after its search: their work is counted apart, so that the run replays by the
    // work it reports, and said here; the safety limit and the caps of work bound it
    let mut placed = placed;
    let mut asked_work = crate::Work::default();
    let (asked, units, safety) = crate::budget::apart(|| {
        crate::coords::ask_causes(&structure, &mut placed, &crate::coords::grid_of(options), &mut asked_work)
    });
    if asked > 0 {
        notes.push(format!(
            "the causes of {} asked of the drawing taken: {} resolve nodes and {} pivots, {units} work units, \
             which the work reported leaves out{}",
            count(asked, "overlap"),
            asked_work.resolve_nodes,
            asked_work.pivots,
            if safety { "; the safety limit stopped that" } else { "" }
        ));
    }
    for o in &placed.overlaps {
        let why = match o.cause {
            Cause::Facts => "the facts kept, with the orientations taken, leave no side to put them apart",
            Cause::Others => "the symbols put apart before them leave no side for them",
            Cause::Rounds => "the rounds of putting symbols apart ran out before their turn",
            Cause::Budget | Cause::Unasked => "a cap of work ran out before they were put apart",
        };
        notes.push(format!("{} and {} overlap: {why}", problem.objects[o.a].label, problem.objects[o.b].label));
    }
    if !problem.routes.is_empty() {
        let mut nets: Vec<usize> = routing.wires.iter().map(|w| w.route).collect();
        nets.sort_unstable();
        nets.dedup();
        let mut names: Vec<_> = nets.iter().map(|&index| &problem.routes[index].net).collect();
        names.sort_unstable();
        names.dedup();
        notes.push(format!(
            "{} and {} routed for {} on {}, {} expanded",
            count(routing.wires.len(), "wire"),
            count(routing.branches.len(), "branch point"),
            count(nets.len(), "routing tree"),
            count(names.len(), "net"),
            count(usize::try_from(routing.expansions).unwrap_or(usize::MAX), "cell")
        ));
    }
    // each net joined through obstacles, which the ranking counts as left in the parts the search
    // left it in (`Routing::joins_left`)
    for f in &routing.forced {
        notes.push(format!(
            "the ROUTE of &{} is joined through obstacles, its wires drawn across what is in the way: the search left \
             it in {} parts, as {}",
            f.net,
            f.parts,
            f.failure.reason()
        ));
    }
    let mut unrouted = Vec::new();
    for l in &routing.left {
        notes.push(format!(
            "the ROUTE of &{} is left in {} parts, which a viewer draws flight lines between: {}",
            l.net,
            l.parts,
            l.failure.reason()
        ));
        unrouted.push(Unrouted {
            route: l.route,
            net: l.net.clone(),
            parts: l.parts,
            budget: l.failure == Failure::Budget,
        });
    }
    let mut placements = Vec::new();
    let mut texts = 0;
    for (k, o) in problem.objects.iter().enumerate() {
        let orient: Option<Orient> = o.orient.is_some().then(|| placed.geometry.orient[k]);
        match &o.position {
            // a text attached to what the solver has no point for, a wire, a net, a graphic or a
            // terminal without a pin, named or not, that no fact kept reaches: neither its
            // position nor its orientation is decided (13.3, 11.1)
            Position::Own { .. } if left_free(&structure, k) => texts += 1,
            // every position of its own, those the file fixes too (plan 3.2)
            Position::Own { .. } => {
                let [x, y] = &placed.geometry.origin[k];
                placements.push(Placement { object: k, x: Some(to_f64(x)), y: Some(to_f64(y)), orient })
            }
            // drawn at the point of its main object: only its orientation is the solver's (12.1)
            Position::At(_) if orient.is_some() => placements.push(Placement { object: k, x: None, y: None, orient }),
            // a text that its owner's symbol places has a coordinate of its own on the axis that
            // the scene gives it (13.3): where it is, which the record writes on that axis unless
            // its offset still places it there
            Position::InSymbol { replaced: Some(_), .. } => {
                let [x, y] = &placed.origins[k];
                placements.push(Placement { object: k, x: Some(to_f64(x)), y: Some(to_f64(y)), orient: None })
            }
            // a text placed by its symbol alone goes with its owner (13.3)
            Position::At(_) | Position::InSymbol { .. } => {}
        }
    }
    // a coordinate that no float holds within the tolerance, as 2^53 + 1, is not changed silently
    // (3.7): in the gauge it is not reached (`gauge::failing_far`); solved as written, it is said,
    // the first of them with their number
    let tolerance = crate::rational::from_f64(options.tolerance).unwrap_or_else(<Q as num_traits::Zero>::zero);
    let unheld = |q: &Q| {
        let held = to_f64(q);
        !(held.is_finite() && crate::rational::from_f64(held).is_some_and(|h| (h - q).abs() <= tolerance))
    };
    let far: Vec<(usize, usize, &Q)> = problem
        .objects
        .iter()
        .enumerate()
        .filter_map(|(k, o)| match &o.position {
            Position::Own { .. } if !left_free(&structure, k) => Some((k, &placed.geometry.origin[k])),
            Position::InSymbol { replaced: Some(_), .. } => Some((k, &placed.origins[k])),
            _ => None,
        })
        .flat_map(|(k, at)| (0..2).map(move |a| (k, a, &at[a])))
        .filter(|(_, _, q)| unheld(q))
        .collect();
    let far_error = far.first().map(|&(k, a, q)| {
        format!(
            "{} of the drawing cannot be held within the tolerance, the first the {} of {}, {q}, written {} (a \
             limit of the implementation, 3.7)",
            count(far.len(), "coordinate"),
            ["x", "y"][a],
            problem.objects[k].label,
            to_f64(q)
        )
    });
    if texts > 0 {
        let is = if texts == 1 { "is" } else { "are" };
        notes.push(format!(
            "{} that no fact kept reaches {is} left free, attached to a wire, a net or anything else the solver has no \
             point for: the viewer places such a text next to what it is attached to (13.3)",
            count(texts, "text")
        ));
    }
    // the other groups of the facts of priority low, when asked for, once the level is laid out
    // and outside its budget, in as much work again as the level took: asking for them changes
    // nothing the solve keeps or places
    let mut resolved = resolved;
    let allowance = crate::budget::active().then(crate::budget::consumed);
    crate::resolve::seek_low_groups(problem, options, clock, &mut resolved, allowance);
    let report = SolveReport {
        fatal_written_wire: entry.written_path_error,
        fatal_annotation: entry.annotation_error.map(|error| error.index),
        skeleton: layout_skeleton,
        budget: None,
        canonical_options: None,
        kept: resolved.kept.clone(),
        discarded: resolved.discarded.clone(),
        failed: resolved.failed.clone(),
        statements: resolved.statements.clone(),
        // of the objectives given: the group-tree layers are the solver's own
        inert_objectives: structure
            .active
            .inert
            .iter()
            .filter(|s| crate::OBJECTIVES.iter().any(|n| s.starts_with(&format!("{n} "))))
            .cloned()
            .collect(),
        unrouted,
        work,
        errors: {
            let mut errors = resolved.errors.clone();
            if let Some(wire) = entry.written_path_error {
                errors
                    .push(format!("written wire [{wire}] has unevaluable auto geometry; solve cannot be written back"));
            }
            if let Some(error) = entry.annotation_error {
                let name = &problem.annotations[error.index].view.object_id;
                errors.push(format!(
                    "annotation {name:?} [{}]: {}; solve cannot be written back",
                    error.index,
                    error.reason.message()
                ));
            }
            errors.extend(far_error);
            errors
        },
        warnings: resolved.warnings.clone(),
        notes,
    };
    let solution = if report.fatal_written_wire.is_some() || report.fatal_annotation.is_some() {
        Solution::default()
    } else {
        Solution {
            placements,
            branches: routing.branches.clone(),
            junctions,
            wires: routing.wires.clone(),
            wire_routes,
        }
    };
    let solved = Solved { solution, report };
    (solved, Exact { resolved, structure, candidate, placed, routing, score })
}

/// Whether the solution leaves the position and the orientation of object `k` free, as what the
/// solver has nothing to place by and no part of the drawing it makes
/// (`crate::structure::ObjectInfo::left_free`): a text with a position of its own that no fact kept
/// reaches, attached to what has no coordinate point, a wire or a net ("Wires and nets have no
/// coordinate point", 13.3), or to anything else that the solver has no point for, such as a
/// terminal without a pin or a graphic, named or not, which the viewer places next to what it is
/// attached to (13.3). A text that a fact kept reaches is the solver's to place, at its anchor on the axis that no fact
/// reaches (`crate::structure::Anchor`); so is a text attached to a point or to an object with a
/// coordinate point, at it or beside it, as the viewer puts it (13.3), and a point `(_, _)` that
/// nothing else places (11.1).
pub(crate) fn left_free(s: &Structure, k: usize) -> bool {
    s.objects.get(k).is_some_and(|o| o.left_free)
}

/// The layout of a previous result, from its record: each object where the record puts it and
/// turned as it turns it, the others where the resolution's witness has them; routed again, then
/// spaced to the options' spacing with its line identities and wire topology kept
/// (`crate::skeleton::space`). Nothing is searched: the candidate is the record's orientations.
/// A record that does not keep a fact the resolution kept is refused: it is not this solver's
/// drawing of the level, such as after an edit to the record itself.
fn respaced(
    problem: &LevelProblem,
    s: &Structure,
    from: &Respace<'_>,
    options: &SolverOptions,
    work: &mut crate::Work,
    notes: &mut Vec<String>,
) -> (Candidate, Placed, Routing, Entry) {
    crate::budget::enter("respace");
    let mut geometry = s.witness.clone();
    for p in &from.previous.placements {
        for (axis, value) in [p.x, p.y].into_iter().enumerate() {
            if let Some(q) = value.and_then(crate::rational::from_f64) {
                geometry.origin[p.object][axis] = q;
            }
        }
        if let Some(orient) = p.orient {
            geometry.orient[p.object] = orient;
        }
    }
    let placed = Placed {
        origins: s.origins(problem, &geometry),
        geometry,
        dropped: Vec::new(),
        overlaps: Vec::new(),
        optimised: true,
        undecided: false,
    };
    let broken = s
        .kept
        .iter()
        .filter(|&&f| {
            let g = &placed.geometry;
            let tol = if s.model.exact.contains(&f) { Q::default() } else { s.model.tol.clone() };
            let at = |point: &rnl_runtime::problem::PointRef, axis| {
                crate::resolve::point_value(problem, g, point, crate::model::ax(axis), 0)
            };
            let ori = |k: usize| g.orient.get(k).copied();
            crate::holds::check_problem(problem, f, &at, &ori, &tol, &Q::default()) != Some(true)
        })
        .count();
    if broken > 0 {
        from.refuse(format!(
            "the record of the solver does not keep {} of the level, as after an edit to the record; solve the level \
             again",
            count(broken, "fact")
        ));
    }
    let routing = route(problem, s, &placed.geometry, &placed.origins, options, work);
    let spacing = options.settings.spacing.map(i64::from);
    let spaced = crate::skeleton::space::space(problem, s, &placed, &routing, spacing, options, work);
    notes.extend(spaced.notes);
    let moved = (0..placed.geometry.origin.len())
        .filter(|&k| placed.geometry.origin[k] != spaced.placed.geometry.origin[k])
        .count();
    notes.push(format!(
        "respaced from the previous result: {} moved for spacing_x={}, spacing_y={}; nothing searched",
        count(moved, "object"),
        spacing[0],
        spacing[1]
    ));
    let (placed, routing) = (spaced.placed, spaced.routing);
    let entry = match drawn(problem, s, &placed.geometry, &routing) {
        Ok(wires) => Entry {
            annotation_error: crate::annotation::bounds(problem, &placed.geometry).err(),
            written_path_error: None,
            overlaps: placed.overlaps.len(),
            crowding: crowding(s, &placed.origins, &placed.geometry.orient, &placed.dropped),
            misleading: crate::score::false_joins(problem, s, &placed.origins, &placed.geometry, &wires),
            joins_left: routing.joins_left(),
            layers: measured_layers(problem, s, &placed, Some(&wires)),
            code: Vec::new(),
        },
        Err(wire) => Entry {
            annotation_error: None,
            written_path_error: Some(wire),
            overlaps: 0,
            crowding: 0,
            misleading: 0,
            joins_left: 0,
            layers: Vec::new(),
            code: Vec::new(),
        },
    };
    crate::budget::best(cost(&entry));
    // the orientation of each free class, read off its root as the record turns it
    let values = s
        .open
        .classes
        .iter()
        .map(|class| {
            let label = class.members.iter().find(|(m, _)| *m == class.root).map_or(Orient::R0, |(_, l)| *l);
            Orient::ALL.into_iter().find(|v| v.then(label) == placed.geometry.orient[class.root]).unwrap_or(Orient::R0)
        })
        .collect();
    let candidate = Candidate { values, ways: vec![0; s.open.ways.len()], rows: Vec::new(), origin: "previous" };
    (candidate, placed, routing, entry)
}

/// What the progress observer is shown of a candidate's rank: the counts the order compares
/// first, then the layers of the objective. Lower is better; only comparisons mean anything.
fn cost(e: &Entry) -> Vec<f64> {
    [e.overlaps, e.crowding, e.misleading, e.joins_left]
        .into_iter()
        .map(|n| n as f64)
        .chain(e.layers.iter().map(crate::rational::to_f64))
        .collect()
}

#[cfg(test)]
mod tests;
