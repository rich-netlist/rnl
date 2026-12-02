//! The flow of a solve, its budget and its report (plan 5.9).
//!
//! ```text
//! resolve (8.5) → structure → search → for each candidate: coords
//! → the best `beam` by the estimate: route (13.7) → score
//! → the best by the layered tuple, ties by the canonical code
//! ```
//!
//! Every candidate the search makes is placed by the lexicographic LP (`crate::coords`) and
//! ranked by the estimate of the objectives, the routing objectives measuring the straight
//! connections of each net; the best `beam` of them are routed (`crate::route`) and scored on
//! their wires (`crate::score`), and the best of those is the solution. Overlapping symbols rank
//! first, then what crowds the drawing (gaps between neighbours in a row that the facts kept left
//! out, texts over another symbol), then wires that mislead (wires of different nets that touch, a
//! pin on a wire of another net, a wire through a symbol, 13.2) and then joins left undone, as the
//! solver's own rules rank after every fact and before every objective (8.5, 11.7).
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
//! is attached to (13.3); and a supply, ground or port symbol without a name that no fact kept
//! reaches and that is on no net with a pin that the problem shows, which a viewer leaves
//! unplaced.
//!
//! **Limits.** Only the resolution of 8.5 is timed (the draft 0.3, 8.5): its checks and the
//! search for its minimal conflict groups stop when the time limit of the options is out, on the
//! clock the caller gives (`crate::Clock`); a fact whose check did not finish is discarded
//! undecided, with a warning in the report (7.6), and a fact whose groups were not all found says
//! so (`crate::Discarded::complete`). Everything after it is counted, never timed, so that it is
//! the same on every machine: the search makes at most `candidates`, P0 always among them
//! (`crate::Budget`); the router expands at most `astar_expansions` cells for one net and leaves
//! the rest of the net to flight lines; the witness of the resolution taken as written, the
//! solver's own resolutions of the relations of a candidate and of the rows, and the coordinate LP
//! stop at the caps of the implementation (`crate::options::CAPS`), a relation then dropped or an
//! LP left where the resolution put the candidate. Each falls back to the best found so far, at worst P0, and the report says so.

use std::collections::{BTreeMap, BTreeSet};

use rnl_runtime::geom::Orient;
use rnl_runtime::previous::Previous;
use rnl_runtime::problem::{LevelProblem, Position};
use rnl_runtime::solution::{Placement, Solution};

use crate::coords::{place, Cause, Placed};
use crate::options::{Caps, CAPS};
use crate::rational::{to_f64, Q};
use crate::resolve::Resolved;
use crate::route::{route, style_notes, Failure, Routing};
use crate::score::{crowding, drawn, measured_layers, order, Entry};
use crate::search::{search, Candidate, RelKind};
use crate::structure::{analyse, Role, Structure};
use crate::{Clock, SolveReport, Solved, SolverOptions, StoppedClock, Unrouted};

/// The note of every solve: how this solver solves a level.
pub(crate) const METHOD_NOTE: &str =
    "the facts are resolved (8.5), the candidates of the structure-first search placed \
     by the lexicographic LP and rounded to the grid, the best of them by the estimate routed (13.7), and the best by \
     the layered objectives on their wires taken";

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

/// The note of every respace, in the place of [`METHOD_NOTE`].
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

/// A candidate placed, with how it ranks.
struct Placing {
    candidate: Candidate,
    placed: Placed,
    entry: Entry,
}

/// Solves a level, and gives the exact result with it: the time limit never reached, the caps of
/// the implementation.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn solve_exact(problem: &LevelProblem, options: &SolverOptions) -> (Solved, Exact) {
    solve_exact_with(problem, options, &StoppedClock, CAPS)
}

/// Solves a level with the time limit of the options on `clock`, and the solver's own resolutions,
/// of the rows, of the relations of the candidates and of the coordinate LP, bounded by `caps`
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
    let mut notes = vec![if previous.is_some() { RESPACE_NOTE } else { METHOD_NOTE }.to_string()];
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
    let use_lines = problem.version == "0.4" && skeleton.is_none() && options.settings.layout == crate::Layout::Lines;
    let use_tree = problem.version == "0.4" && (skeleton.is_some() || options.settings.layout != crate::Layout::Rows);
    let mut layout_skeleton = None;
    let structure =
        if problem.version == "0.4" { crate::search_choices::for_layout(&structure, &mut work) } else { structure };
    notes.extend(structure.notes.iter().cloned());
    drop(phase);
    let (candidate, placed, routing, entry) = if let Some(previous) = previous {
        respaced(problem, &structure, previous, options, &mut work, &mut notes)
    } else if use_tree {
        let laid = if use_lines {
            let phase = crate::profile::stage("lines");
            let (laid, description) = crate::lines::lay_out(problem, &structure, options, &mut work);
            drop(phase);
            layout_skeleton = Some(description);
            laid
        } else if let Some(rounds) = skeleton {
            crate::skeleton::lay_out(problem, &structure, options, &mut work, rounds)
        } else {
            let _phase = crate::profile::stage("tree");
            crate::tree::lay_out(problem, &structure, options, &mut work, &crate::tree::Stop::default())
        };
        notes.extend(laid.notes);
        crate::budget::best(cost(&laid.entry));
        (laid.candidate, laid.placed, laid.routing, laid.entry)
    } else {
        let phase = crate::profile::stage("search");
        let candidates = search(problem, &structure, options, &mut work);
        drop(phase);
        let mut all: Vec<Placing> = Vec::new();
        for (candidate_id, c) in candidates.into_iter().enumerate() {
            if !crate::budget::permit_size(
                crate::budget::Step::Placement,
                crate::annotation::with_estimated_work(problem.objects.len(), problem),
            ) && !all.is_empty()
            {
                break;
            }
            let phase = crate::profile::stage("coords");
            crate::profile::set("candidate_id", candidate_id as u64);
            let placed = place(problem, &structure, &c, options, &mut work);
            drop(phase);
            if crate::budget::stopped() && !all.is_empty() {
                break;
            }
            let phase = crate::profile::stage("score");
            let written = drawn(problem, &structure, &placed.geometry, &Routing::default());
            let annotation = crate::annotation::bounds(problem, &placed.geometry);
            let entry = match (written, annotation) {
                (Ok(written), Ok(_)) => Entry {
                    annotation_error: None,
                    written_path_error: None,
                    overlaps: placed.overlaps.len()
                        + crate::annotation::overlaps(problem, &structure, &placed.geometry, &placed.origins)
                            .expect("validated annotation bounds"),
                    crowding: crowding(&structure, &placed.origins, &placed.geometry.orient, &placed.dropped),
                    misleading: crate::score::false_joins(
                        problem,
                        &structure,
                        &placed.origins,
                        &placed.geometry,
                        &written,
                    ),
                    joins_left: 0,
                    layers: measured_layers(problem, &structure, &placed, None),
                    code: c.code(&structure),
                },
                (Err(wire), _) => Entry {
                    annotation_error: None,
                    written_path_error: Some(wire),
                    overlaps: 0,
                    crowding: 0,
                    misleading: 0,
                    joins_left: 0,
                    layers: Vec::new(),
                    code: c.code(&structure),
                },
                (Ok(_), Err(error)) => Entry {
                    annotation_error: Some(error),
                    written_path_error: None,
                    overlaps: 0,
                    crowding: 0,
                    misleading: 0,
                    joins_left: 0,
                    layers: Vec::new(),
                    code: c.code(&structure),
                },
            };
            if crate::budget::stopped() && !all.is_empty() {
                drop(phase);
                break;
            }
            all.push(Placing { candidate: c, placed, entry });
            drop(phase);
        }
        let placed_count = all.len();
        // the best `beam` by the estimate are routed and scored on their wires (plan 5.8)
        let phase = crate::profile::stage("score");
        let estimated: Vec<Entry> = all.iter().map(|c| c.entry.clone()).collect();
        let ranked = order(&structure.active, &estimated);
        let beam = options.beam.max(1);
        let mut finals: Vec<(usize, Routing, Entry)> = Vec::new();
        let mut best_so_far: Option<Entry> = None;
        drop(phase);
        for &i in ranked
            .iter()
            .filter(|&&i| all[i].entry.written_path_error.is_none() && all[i].entry.annotation_error.is_none())
            .take(beam)
        {
            if !crate::budget::permit_size(
                crate::budget::Step::Route,
                crate::annotation::with_estimated_work(problem.routes.len(), problem),
            ) && !finals.is_empty()
            {
                break;
            }
            let p = &all[i];
            let phase = crate::profile::stage("route");
            crate::profile::set("candidate_id", i as u64);
            let routing = route(problem, &structure, &p.placed.geometry, &p.placed.origins, options, &mut work);
            crate::profile::add("wires", routing.wires.len() as u64);
            drop(phase);
            if crate::budget::stopped() && !finals.is_empty() {
                break;
            }
            let phase = crate::profile::stage("score");
            let Ok(wires) = drawn(problem, &structure, &p.placed.geometry, &routing) else { continue };
            let score = measured_layers(problem, &structure, &p.placed, Some(&wires));
            let entry = Entry {
                misleading: crate::score::false_joins(
                    problem,
                    &structure,
                    &p.placed.origins,
                    &p.placed.geometry,
                    &wires,
                ),
                joins_left: routing.joins_left(),
                layers: score,
                ..p.entry.clone()
            };
            if crate::budget::stopped() && !finals.is_empty() {
                drop(phase);
                break;
            }
            if best_so_far
                .as_ref()
                .is_none_or(|b: &Entry| order(&structure.active, &[b.clone(), entry.clone()])[0] == 1)
            {
                crate::budget::best(cost(&entry));
                best_so_far = Some(entry.clone());
            }
            finals.push((i, routing, entry));
            drop(phase);
        }
        let phase = crate::profile::stage("score");
        if finals.is_empty() {
            // Keep one unscoreable candidate solely to return a fatal diagnostic, never route it.
            let i = ranked[0];
            finals.push((
                i,
                Routing {
                    written_path_error: all[i].entry.written_path_error,
                    annotation_error: all[i].entry.annotation_error,
                    ..Routing::default()
                },
                all[i].entry.clone(),
            ));
        }
        let entries: Vec<Entry> = finals.iter().map(|(_, _, e)| e.clone()).collect();
        let best = order(&structure.active, &entries)[0];
        let mut seen: BTreeSet<_> = all.iter().map(|p| p.entry.code.clone()).collect();
        let (taken, mut routing, mut entry) = finals.swap_remove(best);
        let Placing { mut candidate, mut placed, .. } = all.swap_remove(taken);
        drop(phase);
        notes.push(format!(
            "{} placed and {} routed; the one taken comes from {}",
            count(placed_count, "candidate"),
            entries.len(),
            if candidate.origin == "P0" { "P0, the order of the netlist" } else { "the beam search" }
        ));
        if entry.written_path_error.is_none()
            && entry.annotation_error.is_none()
            && problem.version == "0.4"
            && crate::budget::continues_rows()
        {
            let mut start = candidate.clone();
            let troubled = |routing: &Routing, placed: &Placed| {
                let wires =
                    drawn(problem, &structure, &placed.geometry, routing).expect("selected candidate validated");
                crate::score::trouble(&structure, &placed.origins, &placed.geometry.orient, &wires)
            };
            let mut rank = troubled(&routing, &placed);
            let mut radius = 0;
            let mut refined = 0;
            'search: loop {
                radius += 1;
                let mut skip = 0;
                let mut none = true;
                loop {
                    if !crate::budget::permit(crate::budget::Step::Candidate, structure.elements.len()) {
                        break 'search;
                    }
                    let (batch, more, any) = crate::search::neighbours(
                        problem,
                        &structure,
                        options,
                        &mut work,
                        &start,
                        radius,
                        skip,
                        Some(&rank),
                    );
                    none &= !any;
                    for c in batch {
                        if !seen.insert(c.code(&structure)) {
                            continue;
                        }
                        if !crate::budget::permit_size(
                            crate::budget::Step::Placement,
                            crate::annotation::with_estimated_work(structure.objects.len(), problem),
                        ) {
                            break 'search;
                        }
                        let p = place(problem, &structure, &c, options, &mut work);
                        let r = route(problem, &structure, &p.geometry, &p.origins, options, &mut work);
                        if crate::budget::stopped() {
                            break 'search;
                        }
                        let Ok(wires) = drawn(problem, &structure, &p.geometry, &r) else { continue };
                        if crate::annotation::bounds(problem, &p.geometry).is_err() {
                            continue;
                        }
                        let next = Entry {
                            written_path_error: None,
                            annotation_error: None,
                            layers: measured_layers(problem, &structure, &p, Some(&wires)),
                            code: c.code(&structure),
                            overlaps: p.overlaps.len()
                                + crate::annotation::overlaps(problem, &structure, &p.geometry, &p.origins)
                                    .expect("validated annotation bounds"),
                            crowding: crowding(&structure, &p.origins, &p.geometry.orient, &p.dropped),
                            misleading: crate::score::false_joins(problem, &structure, &p.origins, &p.geometry, &wires),
                            joins_left: r.joins_left(),
                        };
                        if crate::budget::stopped() {
                            break 'search;
                        }
                        refined += 1;
                        if order(&structure.active, &[entry.clone(), next.clone()])[0] == 1 {
                            (candidate, placed, routing, entry) = (c, p, r, next);
                            crate::budget::best(cost(&entry));
                            start = candidate.clone();
                            rank = troubled(&routing, &placed);
                            radius = 0;
                            continue 'search;
                        }
                    }
                    if !more {
                        break;
                    }
                    skip += crate::search::BATCH;
                }
                if none {
                    break;
                }
            }
            notes.push(format!("row search: {refined} additional candidates placed and routed"));
        }
        (candidate, placed, routing, entry)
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
    let (routing, wire_routes, junctions) =
        if problem.version == "0.4" && entry.written_path_error.is_none() && entry.annotation_error.is_none() {
            let routing = crate::lines::written::branch_at_points(problem, &placed.geometry, routing);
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
    for o in &placed.overlaps {
        let why = match o.cause {
            Cause::Facts => "the facts kept, with the orientations taken, leave no side to put them apart",
            Cause::Others => "the symbols put apart before them leave no side for them",
            Cause::Rounds => "the rounds of putting symbols apart ran out before their turn",
            Cause::Budget => "a cap of work ran out before they were put apart",
        };
        notes.push(format!("{} and {} overlap: {why}", problem.objects[o.a].label, problem.objects[o.b].label));
    }
    if !problem.routes.is_empty() {
        notes.extend(style_notes(problem));
        let mut nets: Vec<usize> = routing.wires.iter().map(|w| w.route).collect();
        nets.sort_unstable();
        nets.dedup();
        if problem.version == "0.4" || problem.routes.iter().any(|route| route.tree) {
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
        } else {
            notes.push(format!(
                "{} and {} routed for the ROUTEs of {}, {} expanded",
                count(routing.wires.len(), "wire"),
                count(routing.branches.len(), "branch point"),
                count(nets.len(), "net"),
                count(usize::try_from(routing.expansions).unwrap_or(usize::MAX), "cell")
            ));
        }
    }
    if !routing.forced.is_empty() {
        notes.push(format!(
            "{} ROUTE trees joined through obstacles after bounded routing: {}",
            routing.forced.len(),
            routing.forced.iter().map(|n| format!("&{n}")).collect::<Vec<_>>().join(", ")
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
    let (mut texts, mut symbols) = (0, 0);
    for (k, o) in problem.objects.iter().enumerate() {
        let orient: Option<Orient> = o.orient.is_some().then(|| placed.geometry.orient[k]);
        match &o.position {
            // a text attached to what the solver has no point for, a wire, a net, a graphic or a
            // terminal without a pin, named or not, and a supply, ground or port symbol without a
            // name on no net that the problem shows, that no fact kept reaches: neither its
            // position nor its orientation is decided (13.3, 11.1)
            Position::Own { .. } if left_free(&structure, k) => {
                if structure.objects[k].role == Role::Text {
                    texts += 1;
                } else {
                    symbols += 1;
                }
            }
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
    if texts > 0 {
        let is = if texts == 1 { "is" } else { "are" };
        notes.push(format!(
            "{} that no fact kept reaches {is} left free, attached to a wire, a net or anything else the solver has no \
             point for: the viewer places such a text next to what it is attached to (13.3)",
            count(texts, "text")
        ));
    }
    if symbols > 0 {
        let is = if symbols == 1 { "is" } else { "are" };
        notes.push(format!(
            "{} without a name that no fact kept reaches {is} left free, a supply, ground or port symbol on no net \
             with a pin that the problem shows, as no ROUTE or wire written draws one: the solver has no pin to put it \
             beside, and a viewer leaves it unplaced (11.1)",
            count(symbols, "symbol")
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
        inert_objectives: structure.active.inert.clone(),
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
/// attached to (13.3); and a supply, ground or port symbol without a name that no fact kept
/// reaches and that is on no net with a pin of an element that the problem shows, so that the
/// search has no pin to put it beside, which a viewer leaves unplaced, as a record of 0.2 did. A
/// text that a fact kept reaches is the solver's to place, at its anchor on the axis that no fact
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
    let candidate = Candidate {
        values,
        ways: vec![0; s.open.ways.len()],
        rows: Vec::new(),
        apart: Vec::new(),
        even: false,
        columns: false,
        origin: "previous",
    };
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
