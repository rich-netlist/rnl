//! Tests of a solve: small levels built in code, then every level of the cases written for the
//! solver and of the conformance corpus read from the files.

use super::*;
use crate::resolve::tests::{fact, instance, label, point, problem_of};
use crate::Objectives;
use rnl_runtime::geom::Orient;
use rnl_runtime::problem::{Axis, FactKind, PointRef};

#[test]
fn an_empty_level_gives_an_empty_solution_and_says_what_is_done() {
    let mut p = problem_of(Vec::new(), Vec::new());
    p.version = "0.4".into();
    let solved = crate::solve(&p, &SolverOptions::without_time_limit());
    assert_eq!(solved.solution, Solution::default());
    assert_eq!(solved.report.notes[0], LINES_NOTE);
    assert!(solved.report.kept.is_empty() && solved.report.discarded.is_empty());
    assert_eq!(solved, crate::solve(&p, &SolverOptions::without_time_limit()));
}

/// The first note of a report says how the level was solved: by the lines layout, or by the
/// skeleton experiment.
#[test]
fn the_first_note_says_how_the_level_was_solved() {
    let cx = Cx::default();
    let mut p = problem_of(vec![point(), point()], Vec::new());
    p.version = "0.4".into();
    assert_eq!(crate::solve(&p, &SolverOptions::without_time_limit()).report.notes[0], LINES_NOTE);
    let skeleton = solve_skeleton(cx, &p, &SolverOptions::without_time_limit(), &StoppedClock, 1);
    assert_eq!(skeleton.report.notes[0], SKELETON_NOTE);
}

#[test]
fn options_that_make_no_sense_are_noted() {
    let mut options = SolverOptions { grid: Some(0.0), ..SolverOptions::without_time_limit() };
    options.objectives = Objectives::none();
    let mut p = problem_of(Vec::new(), Vec::new());
    p.version = "0.4".into();
    let solved = crate::solve(&p, &options);
    assert!(solved.report.notes.iter().any(|n| n.contains("grid")), "{:?}", solved.report.notes);
}

#[test]
fn every_object_is_placed_where_the_facts_put_it() {
    let mut p = problem_of(
        vec![instance(), point()],
        vec![
            fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 4.0 }),
            fact(FactKind::Orient { object: 0, code: Orient::MY }),
            fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(1), PointRef::Origin(0)] }),
            fact(FactKind::Place { at: PointRef::Origin(1), axis: Axis::Y, value: 2.5 }),
        ],
    );
    p.version = "0.4".into();
    let solved = crate::solve(&p, &SolverOptions::without_time_limit());
    assert_eq!(solved.report.kept, vec![0, 1, 2, 3]);
    // the point, which no fact puts on x, goes with the instance there: the one coordinate on x is
    // the instance's, so the level is drawn alike wherever it puts it
    assert_eq!(
        solved.solution.placements,
        vec![
            Placement { object: 0, x: Some(4.0), y: Some(2.5), orient: Some(Orient::MY) },
            Placement { object: 1, x: Some(4.0), y: Some(2.5), orient: None },
        ]
    );
    assert!(solved.report.work.resolve_nodes > 0);
}

/// A position that the file fixes is given all the same (plan 3.2), and the record writes it for
/// an object it reaches, so that it ranks with the record's priority between two solves (the draft
/// 0.3, 14.8). A point without a name, which the record of a file of 0.2 cannot refer to, is not
/// unsolved where the solution has it where its coordinates put it, a viewer drawing it there all
/// the same, and is where the solver discarded one of them.
#[test]
fn a_position_the_file_fixes_is_given_and_written_where_the_record_reaches_it() {
    use rnl_runtime::problem::{ProblemObject, Reference, Slot};
    let fixed = |value: f64, fact: usize| Slot::Fixed { value, fact };
    let m = ProblemObject { position: Position::Own { x: fixed(-10.0, 2), y: fixed(2.0, 3) }, ..instance() };
    let anonymous = |label: &str, x: Slot, y: Slot| ProblemObject {
        label: label.to_string(),
        reference: Reference::Anonymous,
        position: Position::Own { x, y },
        ..point()
    };
    let n = ProblemObject {
        label: "#N".to_string(),
        reference: Reference::Name("#N".to_string()),
        position: Position::Own { x: fixed(9.0, 6), y: fixed(-10.0, 7) },
        ..instance()
    };
    let mut p = problem_of(
        vec![
            m,
            anonymous("(3, 4)", fixed(3.0, 4), fixed(4.0, 5)),
            n,
            anonymous("(7, 8)", fixed(7.0, 8), fixed(8.0, 9)),
        ],
        vec![
            fact(FactKind::Align { axis: Axis::X, members: vec![PointRef::Origin(2), PointRef::Origin(1)] }),
            fact(FactKind::Align { axis: Axis::X, members: vec![PointRef::Origin(3), PointRef::Origin(0)] }),
            fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: -10.0 }),
            fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::Y, value: 2.0 }),
            fact(FactKind::PointCoordinate { point: 1, axis: Axis::X, value: 3.0 }),
            fact(FactKind::PointCoordinate { point: 1, axis: Axis::Y, value: 4.0 }),
            fact(FactKind::Place { at: PointRef::Origin(2), axis: Axis::X, value: 9.0 }),
            fact(FactKind::Place { at: PointRef::Origin(2), axis: Axis::Y, value: -10.0 }),
            fact(FactKind::PointCoordinate { point: 3, axis: Axis::X, value: 7.0 }),
            fact(FactKind::PointCoordinate { point: 3, axis: Axis::Y, value: 8.0 }),
        ],
    );
    p.version = "0.4".into();
    let solved = crate::solve(&p, &SolverOptions::without_time_limit());
    assert_eq!(solved.report.kept, vec![0, 1, 2, 3, 4, 5, 7, 9]);
    let at: Vec<(usize, Option<(f64, f64)>)> =
        solved.solution.placements.iter().map(|pl| (pl.object, pl.at())).collect();
    assert_eq!(
        at,
        vec![(0, Some((-10.0, 2.0))), (1, Some((3.0, 4.0))), (2, Some((3.0, -10.0))), (3, Some((-10.0, 8.0)))]
    );
    assert!(solved.solution.placements[0].orient.is_some());
    let written = rnl_runtime::solution::write_record(&p, &solved.solution, "t", "h");
    let unsolved: Vec<String> = written.unsolved.iter().map(|u| u.to_string()).collect();
    assert_eq!(unsolved.len(), 1, "{unsolved:?}");
    // its y is where the file fixes it, so only its x is unsolved
    assert!(unsolved[0].starts_with("the x of (7, 8): "), "{unsolved:?}");
    assert!(written.record.contains("#M @PLACE(-10, 2) => @ORIENT("), "{}", written.record);
    assert!(written.record.contains("#N @PLACE(3, -10) => @ORIENT("), "{}", written.record);
}

#[test]
fn a_text_that_an_offset_places_on_one_axis_follows_its_owner_there_only() {
    let cx = Cx::default();
    // the dx of #M::name replaces the x its symbol gives it (13.3): wherever M goes, the text is 3
    // right of it, its y still from the symbol, turned with M; the solution places M only
    let p = problem_of(
        vec![instance(), label(Some(Axis::X)), point()],
        vec![
            fact(FactKind::Offset { text: 1, from: PointRef::Origin(0), axis: Axis::X, value: 3.0 }),
            fact(FactKind::PointCoordinate { point: 2, axis: Axis::X, value: 10.0 }),
            fact(FactKind::PointCoordinate { point: 2, axis: Axis::Y, value: 4.0 }),
            fact(FactKind::Align { axis: Axis::X, members: vec![PointRef::Origin(0), PointRef::Origin(2)] }),
            fact(FactKind::Orient { object: 0, code: Orient::R180 }),
        ],
    );
    let (solved, e) = check_level(cx, "offset", &p);
    assert_eq!(solved.report.kept, vec![0, 1, 2, 3, 4]);
    let g = &e.placed.geometry;
    let at = |r: &PointRef, axis: usize| point_value(&p, g, r, axis, 0).unwrap();
    assert_eq!(at(&PointRef::Origin(0), 0), int(10));
    assert_eq!(at(&PointRef::Origin(1), 0), int(13));
    // R180 turns (1, 1) to (-1, -1)
    assert_eq!(at(&PointRef::Origin(1), 1), at(&PointRef::Origin(0), 1) - int(1));
    // the solution gives the text where it is; the record leaves its x to the offset and its y to
    // the symbol, which still place it there (13.3)
    let text: Vec<&Placement> = solved.solution.placements.iter().filter(|pl| pl.object == 1).collect();
    assert_eq!(text.len(), 1, "{:?}", solved.solution.placements);
    assert_eq!(text[0].x, Some(13.0));
    let written = rnl_runtime::solution::write_record(&p, &solved.solution, "t", "h");
    assert!(written.unsolved.is_empty(), "{:?}", written.unsolved);
    assert!(written.record.contains("#M @PLACE(10, ") && !written.record.contains("#M::name"), "{}", written.record);
}

/// A text whose offset the solver discards (8.5) is where the solver puts it, and the record writes
/// that axis, which replaces the offset there (13.3): a label of its owner's symbol whose `dy` the
/// scene gives, and a text of its own with `dx` and `dy`, which keeps its `dx`.
#[test]
fn a_text_whose_offset_is_discarded_is_written_on_that_axis() {
    let cx = Cx::default();
    use rnl_runtime::problem::{ProblemObject, Reference, Slot};
    let fixed = |value: f64, fact: usize| Slot::Fixed { value, fact };
    let m = ProblemObject { position: Position::Own { x: fixed(0.0, 2), y: fixed(0.0, 3) }, ..instance() };
    let n = ProblemObject {
        label: "#N".to_string(),
        reference: Reference::Name("#N".to_string()),
        position: Position::Own { x: fixed(10.0, 4), y: fixed(10.0, 5) },
        ..instance()
    };
    let name = label(Some(Axis::Y));
    let note = ProblemObject {
        label: "#M::note".to_string(),
        reference: Reference::Name("#M::note".to_string()),
        position: Position::Own { x: Slot::Free, y: Slot::Free },
        ..label(None)
    };
    let p = problem_of(
        vec![m, name, n, note],
        vec![
            fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(1), PointRef::Origin(2)] }),
            fact(FactKind::Align { axis: Axis::Y, members: vec![PointRef::Origin(3), PointRef::Origin(2)] }),
            fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::X, value: 0.0 }),
            fact(FactKind::Place { at: PointRef::Origin(0), axis: Axis::Y, value: 0.0 }),
            fact(FactKind::Place { at: PointRef::Origin(2), axis: Axis::X, value: 10.0 }),
            fact(FactKind::Place { at: PointRef::Origin(2), axis: Axis::Y, value: 10.0 }),
            fact(FactKind::Offset { text: 1, from: PointRef::Origin(0), axis: Axis::Y, value: 2.0 }),
            fact(FactKind::Offset { text: 3, from: PointRef::Origin(0), axis: Axis::X, value: -1.0 }),
            fact(FactKind::Offset { text: 3, from: PointRef::Origin(0), axis: Axis::Y, value: 2.0 }),
        ],
    );
    let (solved, _) = check_level(cx, "discarded offsets", &p);
    let discarded: Vec<usize> = solved.report.discarded.iter().map(|d| d.fact).collect();
    assert_eq!(discarded, vec![6, 8]);
    let written = rnl_runtime::solution::write_record(&p, &solved.solution, "t", "h");
    assert!(written.unsolved.is_empty(), "{:?}", written.unsolved);
    for line in ["#M::name @PLACE(y=10)", "#M::note @PLACE(y=10)"] {
        assert!(written.record.contains(line), "{}", written.record);
    }
    assert!(!written.record.contains("#M::note @PLACE(-1"), "{}", written.record);
}

// ------------------------------------------------------------------------------------ the files

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use num_traits::{One, Zero};
use rnl_runtime::problem::{LevelProblem, ObjectKind};
use rnl_runtime::source::Provider;

use crate::rational::{from_f64, int};
use crate::resolve::point_value;
use crate::search::{orientation_relations, with_relations, Relation, Tagged};
use crate::structure::Role;

/// Files from the disk, as the CLI reads them. The crate itself reads none.
struct Files;

impl Provider for Files {
    fn read(&self, path: &str) -> Option<String> {
        let bytes = std::fs::read(path).ok()?;
        Some(match String::from_utf8(bytes) {
            Ok(s) => s.strip_prefix('\u{feff}').map(String::from).unwrap_or(s),
            Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
        })
    }
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The levels of a file that the solver solves: those of 0.4. A file of a version that the reading
/// does not interpret gives a level of its own version, which is not solved (16.1).
fn problems(path: &Path) -> Vec<LevelProblem> {
    let entry = path.to_string_lossy().replace('\\', "/");
    let mut problems = rnl_view::interpret(&entry, None, &Files, &rnl_runtime::Options::solver())
        .unwrap_or_else(|e| panic!("{entry}: {e}"))
        .problems;
    problems.retain(|p| p.version == "0.4");
    problems
}

/// The netlists of a directory of the repository, by name.
fn netlists(dir: &str, prefix: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(repo().join(dir))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            name.starts_with(prefix) && name.ends_with(".sp")
        })
        .collect();
    out.sort();
    out
}

/// Whether the fact `fact` holds under a placement, exactly: the constants within `tol` (11.7),
/// the equalities between points (ALIGN, DISTRIBUTE) exact, as the model keeps them; an ORIENT or
/// ORIENT-RELATION of a list with any orientation of its list.
fn holds_exactly(p: &LevelProblem, g: &crate::resolve::Geometry, fact: usize, tol: &Q) -> bool {
    let at = |m: &PointRef, axis: Axis| point_value(p, g, m, usize::from(axis == Axis::Y), 0);
    crate::holds::check_problem(p, fact, &at, &|k| Some(g.orient[k]), tol, &Q::zero())
        .unwrap_or_else(|| panic!("no point for {:?}", p.facts[fact].kind))
}

/// Whether the facts kept leave no side to put two symbols apart, with the orientations the
/// solve gave every free class: each of the four sides, touching allowed, is dropped.
fn forced_overlap(cx: Cx<'_>, e: &Exact, a: usize, b: usize) -> bool {
    // with the caps of the implementation, whatever caps the solve had
    let s = &Structure { caps: CAPS, ..e.structure.clone() };
    let ori = &e.placed.geometry.orient;
    let values: Vec<Orient> = s.open.classes.iter().map(|c| ori[c.root]).collect();
    let candidate = crate::search::Candidate { values, ..e.candidate.clone() };
    let base = orientation_relations(s, &candidate);
    let (pa, pb) = (s.model.origin_point[a].unwrap(), s.model.origin_point[b].unwrap());
    let (ba, bb) = (s.box_offset(a, ori[a]).unwrap(), s.box_offset(b, ori[b]).unwrap());
    let one = Q::one;
    let sides = [
        (0, vec![(pb, one()), (pa, -one())], &ba[2] - &bb[0]),
        (0, vec![(pa, one()), (pb, -one())], &bb[2] - &ba[0]),
        (1, vec![(pb, one()), (pa, -one())], &ba[3] - &bb[1]),
        (1, vec![(pa, one()), (pb, -one())], &bb[3] - &ba[1]),
    ];
    sides.into_iter().all(|(axis, terms, c)| {
        let mut rels = base.clone();
        rels.push(Tagged {
            kind: crate::search::RelKind::Separation,
            rel: Relation::Linear { axis, terms, lo: Some(c), hi: None },
        });
        let mut work = crate::Work::default();
        with_relations(cx, s, &rels, &mut work, |_, _, t| !t.kept[t.kept.len() - 1])
    })
}

fn summary(p: &LevelProblem, solved: &Solved, e: &Exact) -> String {
    let mut lines = vec![format!(
        "{}: {} objects, kept {}/{} facts, candidate {}, score {:?}, {} candidates, {} pivots",
        p.title,
        p.objects.len(),
        solved.report.kept.len(),
        p.facts.len(),
        e.candidate.origin,
        e.score.iter().map(crate::rational::fmt).collect::<Vec<_>>(),
        solved.report.work.candidates,
        solved.report.work.pivots
    )];
    for pl in &solved.solution.placements {
        let o = &p.objects[pl.object];
        if matches!(o.kind, ObjectKind::Text) {
            continue;
        }
        lines.push(format!("  {:>24} {:?} {:?}", o.label, pl.at(), pl.orient.map(|x| x.as_str())));
    }
    for n in &solved.report.notes[1..] {
        lines.push(format!("  note: {n}"));
    }
    for n in &solved.report.inert_objectives {
        lines.push(format!("  inert: {n}"));
    }
    for w in &solved.solution.wires {
        let points: Vec<String> = w
            .points
            .iter()
            .map(|q| match q {
                rnl_runtime::solution::WirePoint::Anchor(PointRef::Pin { object, terminal, .. }) => {
                    format!("{}:{terminal}", p.objects[*object].label)
                }
                rnl_runtime::solution::WirePoint::Anchor(a) => format!("{a:?}"),
                rnl_runtime::solution::WirePoint::Branch(b) => format!("branch {b}"),
                rnl_runtime::solution::WirePoint::Bend((x, y)) => format!("({x}, {y})"),
            })
            .collect();
        lines.push(format!("  wire &{}: {}", p.routes[w.route].net, points.join(" ")));
    }
    lines.join("\n")
}

/// Whether the report says that the ROUTE tree of `net` was joined through obstacles.
fn sol_notes_forced(solved: &Solved, net: &str) -> bool {
    solved.report.notes.iter().any(|n| n.contains("joined through obstacles") && n.contains(&format!("&{net}")))
}

/// The wires of the ROUTEs (13.7, 13.2): each from a pin of its net, a point of a wire written on
/// it or a branch point, to another, its bends between, as the exact paths have them; along the
/// axes and through no symbol's box; every branch point the end of a wire routed, where three ways
/// or more meet, a written wire through it counting two, or two on a pin or a point, one of them
/// the wire of length 0 to it, either way round, with a junction; every net one
/// tree but those the report leaves in parts, in as many as it says. The wires are kept out of
/// the boxes of the symbols but where `check_boxes` is false or the report says their tree was
/// joined through obstacles after bounded routing.
fn check_wires_boxes(p: &LevelProblem, solved: &Solved, e: &Exact, what: &str, check_boxes: bool) {
    use rnl_runtime::solution::WirePoint;
    let s = &e.structure;
    let g = &e.placed.geometry;
    let sol = &solved.solution;
    let r = &e.routing;
    assert_eq!((&sol.wires, &sol.branches), (&r.wires, &r.branches), "{what}");
    assert_eq!(r.paths.len(), sol.wires.len(), "{what}");
    let at = |q: &PointRef| [point_value(p, g, q, 0, 0).unwrap(), point_value(p, g, q, 1, 0).unwrap()];
    let boxes: Vec<(usize, [Q; 4])> =
        s.components().filter_map(|k| Some((k, s.box_at(&e.placed.origins, &g.orient, k)?))).collect();
    let mut ends_at = vec![0usize; sol.branches.len()];
    let mut on_anchor = vec![false; sol.branches.len()];
    for (w, path) in sol.wires.iter().zip(&r.paths) {
        // a wire of length 0 between a branch point and the pin it is on, either way round
        if let [WirePoint::Branch(b), WirePoint::Anchor(_)] | [WirePoint::Anchor(_), WirePoint::Branch(b)] =
            w.points.as_slice()
        {
            on_anchor[*b] |= path.len() == 2 && path[0] == path[1];
        }
        let what = format!("{what}: {w:?}");
        let net = &p.routes[w.route].net;
        assert_eq!(p.routes.iter().position(|x| x.net == *net), Some(w.route), "{what}: the first ROUTE of its net");
        let routes: Vec<&rnl_runtime::problem::RouteIntent> = p.routes.iter().filter(|x| x.net == *net).collect();
        let n = w.points.len();
        assert!(n >= 2 && path.len() == n, "{what}");
        for (i, q) in w.points.iter().enumerate() {
            let end = i == 0 || i == n - 1;
            match q {
                WirePoint::Anchor(a) => {
                    assert!(end, "{what}");
                    let pin = routes.iter().any(|x| x.pins.contains(a));
                    let written = routes.iter().flat_map(|x| &x.wires).any(|&k| p.wires[k].anchors.contains(a));
                    assert!(pin || written, "{what}: {a:?} is not a point of the net");
                    assert_eq!(at(a), path[i], "{what}");
                }
                WirePoint::Branch(b) => {
                    assert!(end, "{what}");
                    ends_at[*b] += 1;
                    let xy = sol.branches[*b].at;
                    assert_eq!(
                        (from_f64(xy.0).unwrap(), from_f64(xy.1).unwrap()),
                        (path[i][0].clone(), path[i][1].clone())
                    );
                }
                WirePoint::Bend(xy) => {
                    assert!(!end && xy.0.is_finite() && xy.1.is_finite(), "{what}");
                    assert_eq!(*xy, (crate::rational::to_f64(&path[i][0]), crate::rational::to_f64(&path[i][1])));
                }
            }
        }
        // a pin strictly inside its own box may lead out through it
        let inside_own = |k: usize, b: &[Q; 4]| {
            [&w.points[0], &w.points[n - 1]].iter().any(|q| match q {
                WirePoint::Anchor(a @ PointRef::Pin { object, .. }) if *object == k => {
                    let xy = at(a);
                    b[0] < xy[0] && xy[0] < b[2] && b[1] < xy[1] && xy[1] < b[3]
                }
                _ => false,
            })
        };
        // a tree that bounded routing could not join is joined through obstacles, which the report says
        let forced = r.forced.iter().any(|f| f.net == p.routes[w.route].net);
        assert!(!forced || sol_notes_forced(solved, &p.routes[w.route].net), "{what}");
        for seg in path.windows(2) {
            assert!(seg[0][0] == seg[1][0] || seg[0][1] == seg[1][1], "{what}: not along an axis");
            for (k, b) in &boxes {
                assert!(
                    !check_boxes || forced || !crate::route::meets_inside(b, &seg[0], &seg[1]) || inside_own(*k, b),
                    "{what}: through the box of {}",
                    p.objects[*k].label
                );
            }
        }
    }
    // a written wire through a branch point is two of its ways, one that ends there one
    let mut ways = ends_at.clone();
    for route in &sol.wire_routes {
        let n = route.points.len();
        for (i, q) in route.points.iter().enumerate() {
            if let WirePoint::Branch(b) = q {
                ways[*b] += if i == 0 || i + 1 == n { 1 } else { 2 };
            }
        }
    }
    for (b, n) in ways.iter().enumerate() {
        assert!(
            ends_at[b] > 0 && (*n >= 3 || (*n == 2 && on_anchor[b])) && sol.branches[b].junction,
            "{what}: branch point {b} ends {} wires routed and meets {n} ways",
            ends_at[b]
        );
    }
    // no T without a junction: a pin at which a wire routed ends ends no other wire of its net,
    // routed or written, and a point ends fewer than three; a wire of length 0, from a branch point
    // on a pin or from a point written there, is the junction's, or no wire at all: it ends nothing
    let mut ends: Vec<(&String, &PointRef, usize)> = Vec::new();
    for (w, path) in sol.wires.iter().zip(&r.paths) {
        if path.len() == 2 && path[0] == path[1] {
            continue;
        }
        let net = &p.routes[w.route].net;
        for q in [&w.points[0], &w.points[w.points.len() - 1]] {
            if let WirePoint::Anchor(a) = q {
                match ends.iter_mut().find(|(n, b, _)| *n == net && *b == a) {
                    Some(e) => e.2 += 1,
                    None => ends.push((net, a, 1)),
                }
            }
        }
    }
    for (net, a, routed) in ends {
        let mut wires: Vec<usize> = p.routes.iter().filter(|x| x.net == *net).flat_map(|x| x.wires.clone()).collect();
        wires.sort_unstable();
        wires.dedup();
        let mut written = 0;
        for k in wires {
            let anchors = &p.wires[k].anchors;
            for (i, b) in anchors.iter().enumerate() {
                if b == a {
                    written += if i == 0 || i == anchors.len() - 1 { 1 } else { 2 };
                }
            }
        }
        let lead = usize::from(matches!(a, PointRef::Pin { .. }));
        assert!(lead + routed + written < 3, "{what}: {a:?} ends {routed} wires routed and {written} written");
    }
    for x in sol.branches.iter().map(|b| b.at) {
        assert!(x.0.is_finite() && x.1.is_finite(), "{what}");
    }
    // every net one tree, but those left in parts
    let mut nets: Vec<&String> = p.routes.iter().map(|x| &x.net).collect();
    nets.dedup();
    nets.sort();
    nets.dedup();
    for net in nets {
        let mut parent: BTreeMap<(u8, usize, usize), (u8, usize, usize)> = BTreeMap::new();
        fn find(
            parent: &mut BTreeMap<(u8, usize, usize), (u8, usize, usize)>,
            k: (u8, usize, usize),
        ) -> (u8, usize, usize) {
            let mut k = k;
            while let Some(&up) = parent.get(&k) {
                if up == k {
                    break;
                }
                k = up;
            }
            parent.entry(k).or_insert(k);
            k
        }
        let key = |q: &PointRef| match q {
            PointRef::Pin { object, pin, .. } | PointRef::SymbolPin { object, pin, .. } => Some((0u8, *object, *pin)),
            PointRef::Origin(k) if p.objects[*k].kind == ObjectKind::Point => Some((1, *k, 0)),
            _ => None,
        };
        let unite = |parent: &mut BTreeMap<_, _>, a: (u8, usize, usize), b: (u8, usize, usize)| {
            let (ra, rb) = (find(parent, a), find(parent, b));
            if ra != rb {
                parent.insert(ra.max(rb), ra.min(rb));
            }
        };
        let mut points: Vec<(u8, usize, usize)> = Vec::new();
        for x in p.routes.iter().filter(|x| x.net == *net) {
            points.extend(x.pins.iter().filter_map(key));
            for &k in &x.wires {
                let ends: Vec<_> = p.wires[k].anchors.iter().filter_map(key).collect();
                points.extend(ends.iter().copied());
                for pair in ends.windows(2) {
                    unite(&mut parent, pair[0], pair[1]);
                }
            }
        }
        points.sort_unstable();
        points.dedup();
        for w in sol.wires.iter().filter(|w| p.routes[w.route].net == *net) {
            let end = |q: &WirePoint| match q {
                WirePoint::Anchor(a) => key(a),
                WirePoint::Branch(b) => Some((2, *b, 0)),
                WirePoint::Bend(_) => None,
            };
            let (a, b) = (end(&w.points[0]).unwrap(), end(&w.points[w.points.len() - 1]).unwrap());
            unite(&mut parent, a, b);
        }
        // a written wire of the net joins the branch points its route passes too
        for route in
            sol.wire_routes.iter().filter(|r| p.routes.iter().any(|x| x.net == *net && x.wires.contains(&r.wire)))
        {
            let on: Vec<_> = route
                .points
                .iter()
                .filter_map(|q| match q {
                    WirePoint::Anchor(a) => key(a),
                    WirePoint::Branch(b) => Some((2, *b, 0)),
                    WirePoint::Bend(_) => None,
                })
                .collect();
            for pair in on.windows(2) {
                unite(&mut parent, pair[0], pair[1]);
            }
        }
        let mut roots: Vec<_> = points.iter().map(|q| find(&mut parent, *q)).collect();
        roots.sort_unstable();
        roots.dedup();
        let left = solved.report.unrouted.iter().find(|u| u.net == *net);
        if points.len() < 2 {
            assert!(left.is_none(), "{what}: &{net}");
            continue;
        }
        match left {
            None => assert_eq!(roots.len(), 1, "{what}: &{net} is not one tree"),
            Some(u) => assert_eq!(roots.len(), u.parts, "{what}: &{net}"),
        }
    }
}

/// Solves a level and checks it (see the tests below).
fn check_level(cx: Cx<'_>, file: &str, p: &LevelProblem) -> (Solved, Exact) {
    check_with(cx, file, p, &SolverOptions::without_time_limit())
}

/// Solves a level with some options and checks it.
fn check_with(cx: Cx<'_>, file: &str, p: &LevelProblem, options: &SolverOptions) -> (Solved, Exact) {
    check_capped(cx, file, p, options, &StoppedClock, CAPS)
}

/// [`solve_exact_with`], within the limit of the options, or [`crate::TEST_WORK`] when they give
/// none, unless a limit runs already.
fn solve_bounded(
    cx: Cx<'_>,
    p: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    caps: Caps,
) -> (Solved, Exact) {
    if cx.current_limit().is_none() {
        let limit = options.run_limit.unwrap_or(crate::RunLimit::Work(crate::TEST_WORK));
        crate::budget::with(clock, limit, None, |cx| solve_exact_with(cx, p, options, clock, caps)).0
    } else {
        solve_exact_with(cx, p, options, clock, caps)
    }
}

/// Solves a level with some options, the time limit on `clock` and the solver's own resolutions
/// within `caps`, and checks it.
fn check_capped(
    cx: Cx<'_>,
    file: &str,
    p: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    caps: Caps,
) -> (Solved, Exact) {
    check_capped_boxes(cx, file, p, options, clock, caps, true)
}

/// [`check_capped`], the wires kept out of the boxes of the symbols but where `boxes` is false.
fn check_capped_boxes(
    cx: Cx<'_>,
    file: &str,
    p: &LevelProblem,
    options: &SolverOptions,
    clock: &dyn Clock,
    caps: Caps,
    boxes: bool,
) -> (Solved, Exact) {
    let options = options.clone();
    let (solved, e) = solve_bounded(cx, p, &options, clock, caps);
    let what = format!("{file} / {}", p.title);
    // a fact discarded undecided, and only such a fact, has its warning (7.6)
    assert_eq!(solved.report.warnings, e.resolved.warnings, "{what}");
    let undecided = solved.report.discarded.iter().filter(|d| d.undecided).count();
    assert_eq!(solved.report.warnings.len(), undecided, "{what}: {:?}", solved.report.warnings);
    // a fact that contradicts itself, and only such a fact, fails with its error (the draft 0.3,
    // 8.5; 7.6)
    assert_eq!((&solved.report.failed, &solved.report.errors), (&e.resolved.failed, &e.resolved.errors), "{what}");
    assert_eq!(solved.report.errors.len(), solved.report.failed.len(), "{what}: {:?}", solved.report.errors);
    // every fact kept holds where the objects are, exactly, before they become f64
    let tol = if e.resolved.as_written { Q::zero() } else { from_f64(options.tolerance).unwrap() };
    for &f in &solved.report.kept {
        assert!(
            holds_exactly(p, &e.placed.geometry, f, &tol),
            "{what}: fact {f} kept but violated: {:?}\n{}",
            p.facts[f],
            summary(p, &solved, &e)
        );
    }
    // no two instances overlap unless the facts make them, or the cap of pivots ran out, or a limit
    // of work too small for any finish of the drawing stopped its placing (`budget::finish`)
    let tight = caps.pivots < CAPS.pivots || matches!(options.run_limit, Some(crate::RunLimit::Work(n)) if n <= 1_000);
    for o in &e.placed.overlaps {
        let (a, b) = (o.a, o.b);
        let instance = |k: usize| matches!(p.objects[k].kind, ObjectKind::Instance | ObjectKind::Bundle);
        if tight && o.cause == crate::coords::Cause::Budget {
            continue;
        }
        if instance(a) && instance(b) {
            assert_eq!(o.cause, crate::coords::Cause::Facts, "{what}: {o:?}\n{}", summary(p, &solved, &e));
            assert!(
                forced_overlap(cx, &e, a, b),
                "{what}: {} and {} overlap, and the facts allow them apart\n{}",
                p.objects[a].label,
                p.objects[b].label,
                summary(p, &solved, &e)
            );
        }
    }
    // the same again, and nothing that RNL cannot write
    assert_eq!(solved, solve_bounded(cx, p, &options, clock, caps).0, "{what}: not deterministic");
    for pl in &solved.solution.placements {
        if let Some((x, y)) = pl.at() {
            assert!(x.is_finite() && y.is_finite(), "{what}: {pl:?}");
        }
    }
    // every object with a position of its own placed, those the file fixes too (plan 3.2), but what
    // the solver leaves free (13.3, 11.1), and every text that its symbol places on one axis only,
    // where it is (13.3); and every orientation given, but to what is left free
    for (k, o) in p.objects.iter().enumerate() {
        let pl: Vec<&Placement> = solved.solution.placements.iter().filter(|pl| pl.object == k).collect();
        assert!(pl.len() <= 1, "{what}: {pl:?}");
        let at = pl.first().and_then(|pl| pl.at());
        let orient = pl.first().and_then(|pl| pl.orient);
        let own = match o.position {
            Position::Own { .. } => !left_free(&e.structure, k),
            Position::InSymbol { replaced: Some(_), .. } => true,
            _ => false,
        };
        assert_eq!(at.is_some(), own, "{what}: {} {pl:?}", o.label);
        if let (Some((x, y)), Position::InSymbol { .. }) = (at, &o.position) {
            let origin = &e.placed.origins[k];
            assert_eq!((from_f64(x).as_ref(), from_f64(y).as_ref()), (Some(&origin[0]), Some(&origin[1])), "{what}");
        }
        let oriented =
            o.orient.is_some() && !matches!(o.position, Position::InSymbol { .. }) && !left_free(&e.structure, k);
        assert_eq!(orient.is_some(), oriented, "{what}: {} {pl:?}", o.label);
    }
    check_wires_boxes(p, &solved, &e, &what, boxes);
    (solved, e)
}

#[test]
fn every_case_of_the_solver_is_placed_keeping_every_fact_kept() {
    let cx = Cx::default();
    let files = netlists("tests/integration/solver", "T");
    assert!(files.len() >= 2, "{files:?}");
    let mut routed = 0;
    for f in files {
        for p in problems(&f) {
            let (solved, e) = check_level(cx, &f.to_string_lossy(), &p);
            eprintln!("{}", summary(&p, &solved, &e));
            // every ROUTE of the cases written for the solver is routed whole
            assert!(solved.report.unrouted.is_empty(), "{}: {:?}", p.title, solved.report.unrouted);
            if !p.routes.is_empty() {
                assert!(!solved.solution.wires.is_empty(), "{}", p.title);
                routed += 1;
            }
        }
    }
    assert!(routed >= 2, "{routed}");
}

/// A budget too small for anything still gives a solution that RNL can write: every object placed
/// and oriented, every fact kept holding, the wires made valid and the rest reported, the same
/// twice. The solver's own resolutions, of the relations of the drawings and of the coordinate LP,
/// have caps of two nodes and 30 pivots, and the router 12 expansions for a net; a net that it
/// leaves in parts is reported.
#[test]
fn a_tiny_budget_still_gives_a_valid_solution() {
    let cx = Cx::default();
    let options = SolverOptions::without_time_limit().with_overrides("budget=astar_expansions:12").unwrap();
    let caps = Caps { nodes: 2, pivots: 30 };
    for f in netlists("tests/integration/solver", "T") {
        for p in problems(&f) {
            let (solved, _) = check_capped_boxes(cx, &f.to_string_lossy(), &p, &options, &StoppedClock, caps, true);
            for u in &solved.report.unrouted {
                assert!(u.parts >= 2, "{}: {u:?}", p.title);
                assert!(solved.report.notes.iter().any(|n| n.contains(&format!("&{} is left in", u.net))));
            }
        }
    }
}

/// A resolution that runs out of the work of the solve (8.5), which the limit of a level of 0.4
/// covers whole (17), still gives a solution that RNL can write, every fact kept holding, a
/// warning for each fact left undecided, the same twice; with no work at all, and with a little.
#[test]
fn a_resolution_out_of_work_still_gives_a_valid_solution() {
    let cx = Cx::default();
    let mut undecided = 0;
    for work in [0, 1_000] {
        let options =
            SolverOptions { run_limit: Some(crate::RunLimit::Work(work)), ..SolverOptions::without_time_limit() };
        for f in netlists("tests/integration/solver", "T") {
            for p in problems(&f) {
                let what = format!("{} within {work}", f.to_string_lossy());
                let (solved, _) = check_capped(cx, &what, &p, &options, &StoppedClock, CAPS);
                undecided += solved.report.warnings.len();
            }
        }
    }
    assert!(undecided > 0, "no work leaves some fact undecided");
}

#[test]
fn every_case_of_the_corpus_is_placed_keeping_every_fact_kept() {
    let cx = Cx::default();
    let files = netlists("tests/conformance/cases-0.4/from-0.2", "");
    assert!(files.len() >= 20, "{files:?}");
    for f in files {
        for p in problems(&f) {
            let (solved, e) = check_level(cx, &f.to_string_lossy(), &p);
            eprintln!("{}", summary(&p, &solved, &e));
        }
    }
}

/// The wires written, which their mode draws between the points the placement moves (13.1), do
/// not mislead where a candidate can avoid it (13.2; `crate::score::misleading`): in the RC
/// low-pass filter of the corpus, `&in` and `&out` were drawn on one line through R1, over the
/// pin of V1, when the order of candidates did not count it; now no wire touches one of another
/// net, runs over a pin of another net or through a symbol. The same for the common-source stage,
/// whose `&bias` ran through the symbols of Vdd and Vb, and for their equivalents.
#[test]
fn wires_written_do_not_touch_other_nets_or_run_through_symbols() {
    let cx = Cx::default();
    for file in [
        "tests/conformance/cases-0.4/from-0.2/01-rc-lowpass.sp",
        "tests/conformance/cases-0.4/from-0.2/02-cs-amplifier.sp",
        "tests/conformance/equivalence-0.4/rc-lowpass.sp",
        "tests/conformance/equivalence-0.4/cs-amplifier.sp",
    ] {
        for p in problems(&repo().join(file)) {
            let (solved, e) = check_level(cx, file, &p);
            let wires = crate::score::drawn(cx, &p, &e.structure, &e.placed.geometry, &e.routing).unwrap();
            assert!(!wires.paths.is_empty(), "{file}");
            let n = crate::score::misleading(cx, &p, &e.structure, &e.placed.origins, &e.placed.geometry, &wires);
            assert_eq!(n, 0, "{file}: {n} places where the wires mislead\n{}", summary(&p, &solved, &e));
        }
    }
}

fn object(p: &LevelProblem, label: &str) -> usize {
    p.objects.iter().position(|o| o.label == label).unwrap_or_else(|| panic!("no object {label}"))
}

/// The options change what is searched and how it is ranked, never what holds: with no objective,
/// without a grid, with few expansions for the router, every fact kept still holds exactly, and a
/// solve is still the same twice. Each solve has a limit of work, so that it is
/// quick and the same on every run.
#[test]
fn options_change_the_search_and_never_the_facts() {
    let cx = Cx::default();
    let ps = problems(&repo().join("tests/integration/solver-0.4/ota5t.scs"));
    let limited = |text: &str| SolverOptions {
        run_limit: Some(crate::RunLimit::Work(20_000_000)),
        ..SolverOptions::without_time_limit().with_overrides(text).unwrap()
    };
    for text in
        ["objectives=none", "grid=none", "budget=astar_expansions:100", "grid=0.5;objectives=misleading,overlaps"]
    {
        let options = limited(text);
        for p in &ps {
            let (solved, e) = solve_bounded(cx, p, &options, &StoppedClock, CAPS);
            let tol = if e.resolved.as_written { Q::zero() } else { from_f64(options.tolerance).unwrap() };
            for &f in &solved.report.kept {
                assert!(holds_exactly(p, &e.placed.geometry, f, &tol), "{text}: {} fact {f}", p.title);
            }
            assert_eq!(solved, solve_bounded(cx, p, &options, &StoppedClock, CAPS).0, "{text}: {}", p.title);
            if options.grid.is_none() {
                continue;
            }
            // what the facts leave free is on the grid
            let g = from_f64(options.grid.unwrap()).unwrap();
            for &k in &e.structure.elements {
                for v in &e.placed.geometry.origin[k] {
                    assert!((v / &g).is_integer(), "{text}: {} {} at {v}", p.title, p.objects[k].label);
                }
            }
        }
    }
    // with no objective, the inert ones are not reported either: nothing is configured
    let solved = crate::solve(&ps[0], &limited("objectives=none"));
    assert!(solved.report.inert_objectives.is_empty());
}

/// What the facts leave free is on the grid also when the work runs out. It is not yet: with the
/// grid at 0.5 and a work of 4·10^7, the Lines drawing of ota5t, stopped before it moves the ends
/// of bent wires, leaves `%p_out` at x 21.3. Other work limits stop there too (5 and 6·10^7 before
/// the simplex charged only what a step touches), so it is not the limit itself.
#[test]
#[ignore = "known bug: a Lines drawing stopped by its work can leave an origin off the grid"]
fn a_drawing_stopped_by_its_work_keeps_what_is_free_on_the_grid() {
    let cx = Cx::default();
    let options = SolverOptions {
        run_limit: Some(crate::RunLimit::Work(40_000_000)),
        ..SolverOptions::without_time_limit().with_overrides("grid=0.5;objectives=misleading,overlaps").unwrap()
    };
    let g = from_f64(0.5).unwrap();
    for p in &problems(&repo().join("tests/integration/solver-0.4/ota5t.scs")) {
        let (_, e) = solve_bounded(cx, p, &options, &StoppedClock, CAPS);
        for &k in &e.structure.elements {
            for v in &e.placed.geometry.origin[k] {
                assert!((v / &g).is_integer(), "{} {} at {v}", p.title, p.objects[k].label);
            }
        }
    }
}

/// Tolerances on the layers make "equal" not transitive (0 ≈ 0.6 t ≈ 1.2 t, yet 0 < 1.2 t): the
/// candidates are still ranked in a well-defined order, the same twice, and every fact kept holds.
#[test]
fn layers_with_tolerances_rank_the_candidates_in_a_well_defined_order() {
    let cx = Cx::default();
    let texts = [
        "objectives=crowding~2,overlaps~1,misleading~3,wire_over_symbol~1",
        "objectives=crowding+misleading*2~4,overlaps+wire_over_symbol~0.5",
    ];
    for (i, text) in texts.into_iter().enumerate() {
        let options = SolverOptions::without_time_limit().with_overrides(text).unwrap();
        for f in netlists("tests/integration/solver", "T") {
            for p in problems(&f) {
                let (solved, e) = solve_bounded(cx, &p, &options, &StoppedClock, CAPS);
                let tol = if e.resolved.as_written { Q::zero() } else { from_f64(options.tolerance).unwrap() };
                for &k in &solved.report.kept {
                    assert!(holds_exactly(&p, &e.placed.geometry, k, &tol), "{text}: {} fact {k}", p.title);
                }
                // the same twice, for the first; the second only once, to keep the test short. It is
                // solved again within the same work: `crate::solve` would take a limit of its own
                if i == 0 {
                    let again = solve_bounded(cx, &p, &options, &StoppedClock, CAPS).0;
                    assert_eq!(solved, again, "{text}: {}", p.title);
                }
            }
        }
    }
}

/// Two resistors that the facts put at one point.
fn two_symbols_the_facts_put_at_one_point() -> LevelProblem {
    problems_of(&netlist(&format!(
        "R1 a b 1k\nR2 b c 1k\n* @RNL {{ {{#R1 #R2}} @ALIGN(\"x\"); {{#R1 #R2}} @ALIGN(\"y\"); {ROUTE_ALL} }}\n"
    )))
    .remove(0)
}

/// A note on two symbols that overlap says so.
#[test]
fn an_overlap_is_noted() {
    let cx = Cx::default();
    let p = two_symbols_the_facts_put_at_one_point();
    let (solved, e) = solve_bounded(cx, &p, &SolverOptions::without_time_limit(), &StoppedClock, CAPS);
    let [r1, r2] = ["#R1", "#R2"].map(|l| object(&p, l));
    assert!(e.placed.overlaps.iter().any(|o| (o.a, o.b) == (r1.min(r2), r1.max(r2))), "{:?}", e.placed.overlaps);
    assert!(solved.report.notes.iter().any(|n| n.contains(" overlap: ")), "{:?}", solved.report.notes);
}

/// The cause of an overlap that the facts force is the facts. It is asked of the drawing taken, in
/// its finish, its work counted with the rest, so that the run, replayed by the settings it
/// reports, makes the same drawing with the same work.
#[test]
fn an_overlap_the_facts_force_has_the_facts_for_its_cause() {
    let cx = Cx::default();
    let p = two_symbols_the_facts_put_at_one_point();
    let (_, e) = solve_bounded(cx, &p, &SolverOptions::without_time_limit(), &StoppedClock, CAPS);
    let [r1, r2] = ["#R1", "#R2"].map(|l| object(&p, l));
    let overlap = e.placed.overlaps.iter().find(|o| (o.a, o.b) == (r1.min(r2), r1.max(r2)));
    assert_eq!(overlap.map(|o| o.cause), Some(crate::coords::Cause::Facts), "{:?}", e.placed.overlaps);
    let options =
        SolverOptions { run_limit: Some(crate::RunLimit::Work(1 << 40)), time_limit: None, ..SolverOptions::default() };
    let whole = crate::solve(&p, &options);
    assert!(!whole.report.notes.iter().any(|n| n.contains("leaves out")), "{:#?}", whole.report.notes);
    let replay = SolverOptions::parse(whole.report.canonical_options.as_deref().unwrap()).unwrap();
    assert!(replay.search_work.is_some(), "{replay:?}");
    let again = crate::solve(&p, &replay);
    assert_eq!(again.solution, whole.solution);
    assert_eq!(again.report.budget.map(|b| b.work), whole.report.budget.map(|b| b.work));
    // the same notes, but the last, which says the limit
    let said = |s: &Solved| s.report.notes.iter().filter(|n| !n.starts_with("budget: ")).cloned().collect::<Vec<_>>();
    assert_eq!(said(&again), said(&whole));
}

// ------------------------------------------------------------------------ netlists given as text

/// Every group of a fact of priority low discarded, asked for (`hints_for_low`, which `rnl solve
/// --report` sets), is sought after the level is laid out and outside its budget: the solve keeps,
/// places and routes what it would without them, in the same work; only the report has the groups.
#[test]
fn the_groups_of_low_facts_asked_for_change_nothing_solved() {
    let text =
        "* ex\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
                R1 a b 1k\nR2 b c 1k\nR3 c a 1k\n\
                * @RNL { #R1 #R2 @DISTANCE(\"left-to-right\", exact=8); #R1 #R3 @DISTANCE(\"left-to-right\", exact=4); \
                #R3 #R2 @DISTANCE(\"left-to-right\", exact=4); \
                #R1 #R2 @DISTANCE(\"left-to-right\", exact=12, priority=\"low\"); # @SELECT-NET => @ROUTE-NET }\n.end\n";
    let p = problems_of(text).into_iter().next().unwrap();
    let solve = |hints_for_low: bool, limit: crate::RunLimit| {
        let options =
            SolverOptions { run_limit: Some(limit), time_limit: None, hints_for_low, ..SolverOptions::default() };
        crate::solve(&p, &options)
    };
    let (without, with) = (solve(false, crate::RunLimit::Unlimited), solve(true, crate::RunLimit::Unlimited));
    let low = |s: &Solved| {
        assert_eq!(s.report.discarded.len(), 1, "{:?}", s.report.discarded);
        s.report.discarded[0].clone()
    };
    assert_eq!(low(&without).groups.len(), 1);
    let all = low(&with);
    assert!(all.complete && all.groups.len() == 2, "{all:?}");
    assert_eq!(with.solution, without.solution);
    assert_eq!(with.report.kept, without.report.kept);
    assert_eq!(with.report.budget.map(|b| b.work), without.report.budget.map(|b| b.work));
    assert!(without.report.notes.iter().any(|n| n.contains("listed only with --report")));
    assert!(!with.report.notes.iter().any(|n| n.contains("listed only with --report")));
    // a limit of work that stops the level stops it where it would without them
    let whole = solve(false, crate::RunLimit::Work(1 << 40)).report.budget.unwrap().work;
    let stops = |limit: crate::RunLimit| solve(false, limit).report.budget.unwrap().reason == crate::StopReason::Work;
    let half = (1..20).map(|k| crate::RunLimit::Work(whole >> k)).find(|&l| stops(l)).unwrap();
    let (cut, cut_with) = (solve(false, half), solve(true, half));
    assert_eq!(cut_with.solution, cut.solution);
    assert_eq!(cut_with.report.budget, cut.report.budget);
    assert_eq!(cut_with.report.budget.map(|b| b.reason), Some(crate::StopReason::Work));
}

/// The header record of a file of 0.4 that uses the whole standard collection.
const HEADER_04: &str =
    "* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n";

/// Every net drawn as wires but the ground, supply and bias nets, which the fill of the standard
/// package keeps unrouted at priority high (13.7).
const ROUTE_ALL: &str = "# @SELECT-NET => @ROUTE-NET";

/// The levels of a netlist given as text, read as the CLI reads a file.
fn problems_of(text: &str) -> Vec<LevelProblem> {
    let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", text);
    rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap().problems
}

/// Solves the one level of a netlist given as text, checked as the cases of the files are.
fn solve_text(cx: Cx<'_>, text: &str) -> (LevelProblem, Solved, Exact) {
    solve_text_with(cx, text, &SolverOptions::without_time_limit())
}

/// [`solve_text`] with some options.
fn solve_text_with(cx: Cx<'_>, text: &str, options: &SolverOptions) -> (LevelProblem, Solved, Exact) {
    let ps = problems_of(text);
    assert_eq!(ps.len(), 1, "{text}");
    let p = ps.into_iter().next().unwrap();
    let (solved, e) = check_with(cx, "text", &p, options);
    (p, solved, e)
}

/// A lower bound whose constant is off the grid: the free coordinate goes to the grid point past it,
/// not to the nearer one, which the bound does not allow.
#[test]
fn a_bound_off_the_grid_puts_what_it_moves_on_the_next_grid_point() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(cx,
        "* g1\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\nR2 a b 1k\n\
         * @RNL { #R1 @PLACE(0, 0); #R1 #R2 @DISTANCE(\"left-to-right\", min=7.4); {#R1 #R2} @ALIGN(\"y\") }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let [r1, r2] = ["#R1", "#R2"].map(|l| object(&p, l));
    let at = &e.placed.geometry.origin;
    assert_eq!(at[r1], [int(0), int(0)], "{what}");
    assert!(at[r2][0].is_integer() && at[r2][0] >= crate::rational::frac(37, 5), "{what}");
    assert!(at[r2][1].is_integer(), "{what}");
    // the same with points, which go on the grid after the symbols
    let (p, solved, e) = solve_text(cx,
        "* g2\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\n\
         * @RNL { %a = (0, 0); %b = (_, _); %a %b @DISTANCE(\"left-to-right\", min=0.4) }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let b = object(&p, "%b");
    let at = &e.placed.geometry.origin;
    assert!(at[b][0].is_integer() && at[b][0] >= crate::rational::frac(2, 5), "{what}");
    for k in &e.structure.elements {
        assert!(at[*k][0].is_integer() && at[*k][1].is_integer(), "{what}");
    }
}

/// A symbol with a text a half unit off the grid from it: the symbol is on the grid, and the text,
/// which its offset makes follow, is off it.
#[test]
fn a_text_with_an_offset_off_the_grid_leaves_its_symbol_on_the_grid() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(cx,
        "* h1\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\nR2 b c 1k\n\
         * @RNL { #R1 @TEXT(\"x\", key=\"code\", dx=-2, dy=3.5); #R2 @TEXT(\"y\", key=\"code\", dx=0.5, dy=-1.5) }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let at = &e.placed.geometry.origin;
    for &k in &e.structure.elements {
        assert!(at[k][0].is_integer() && at[k][1].is_integer(), "{what}: {}", p.objects[k].label);
    }
    let texts: Vec<usize> = (0..p.objects.len())
        .filter(|&k| {
            matches!(p.objects[k].kind, ObjectKind::Text) && matches!(p.objects[k].position, Position::Own { .. })
        })
        .collect();
    assert_eq!(texts.len(), 2, "{what}");
    assert!(texts.iter().all(|&t| !at[t][1].is_integer()), "{what}");
}

/// An ORDER on x is a row (plan 5.4), even when a neighbour of one of its members sits at another
/// height.
#[test]
fn an_order_on_x_is_one_row() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(cx,
        "* o1\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\nR2 c d 1k\nR3 e f 1k\nR4 g h 1k\nR5 c k 1k\n\
         * @RNL {\n\
         *   {#R1 #R2 #R3 #R4} @ORDER(\"left-to-right\");\n\
         *   #R1 #R5 @DISTANCE(\"bottom-to-top\", min=5);\n\
         *   # @SELECT-NET => @ROUTE-NET\n\
         * }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let [r1, r2, r3, r4, r5] = ["#R1", "#R2", "#R3", "#R4", "#R5"].map(|l| object(&p, l));
    assert!(e.structure.rows.contains(&vec![r1, r2, r3, r4]), "{what}: {:?}", e.structure.rows);
    let y = |k: usize| e.placed.origins[k][1].clone();
    assert!(y(r1) == y(r2) && y(r2) == y(r3) && y(r3) == y(r4), "{what}");
    assert!(y(r5) >= y(r1) + int(5), "{what}");
}

/// An ALIGN on x is a column: its members go in rows of their own, one above the other, not side by
/// side in one row, where the gaps of the row could not hold.
#[test]
fn an_align_on_x_is_a_column() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(cx,
        "* c1\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\nR1 a b 1k\nR2 b c 1k\nR3 c d 1k\n\
         * @RNL { {#R1 #R2} @ALIGN(\"x\"); # @SELECT-NET => @ROUTE-NET }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let [r1, r2] = ["#R1", "#R2"].map(|l| object(&p, l));
    assert!(!e.structure.rows.iter().any(|row| row.contains(&r1) && row.contains(&r2)), "{what}");
    assert!(e.placed.overlaps.is_empty(), "{what}");
    assert!(!e.placed.dropped.contains(&crate::search::RelKind::Gap), "{what}: {:?}", e.placed.dropped);
}

/// Groups whose parts or union are the same set as another group (synthesis 3.5): each set is one
/// block of the tree, and the solve places every element, keeping every fact.
#[test]
fn groups_that_make_the_same_set_twice_are_solved() {
    let cx = Cx::default();
    let chain = "R1 a b 1k\nR2 b c 1k\nR3 c d 1k\nR4 d e 1k\nR5 f g 1k\n";
    for (groups, options) in [
        // the first part of the union of %b and %c is %a
        ("%a = {#R1 #R2} @GROUP; %b = {#R1 #R2 #R3} @GROUP; %c = {#R3 #R4} @GROUP", "objectives=none"),
        ("%a = {#R1 #R2} @GROUP; %b = {#R1 #R2 #R3} @GROUP; %c = {#R3 #R4} @GROUP", ""),
        // the union of %g2 and %g1 is %g0, inside %top
        (
            "%top = {#R1 #R2 #R3 #R4 #R5} @GROUP; %g0 = {#R1 #R2 #R3 #R4} @GROUP; %g2 = {#R3 #R4} @GROUP; \
             %g1 = {#R1 #R2 #R3} @GROUP",
            "",
        ),
        // a group written after the union that is one of its two groups again
        ("%b = {#R1 #R2 #R3} @GROUP; %c = {#R3 #R4} @GROUP; %d = {#R1 #R2 #R3} @GROUP", ""),
    ] {
        let text = format!(
            "* d\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }}\n{chain}* @RNL {{ {groups}; # @SELECT-NET => @ROUTE-NET }}\n.end\n"
        );
        let ps = problems_of(&text);
        let options = SolverOptions::without_time_limit().with_overrides(options).unwrap();
        let (_, e) = check_with(cx, "groups", &ps[0], &options);
        let tree = &e.structure.tree;
        let sets: Vec<&Vec<usize>> = tree.nodes[1..].iter().map(|n| &n.members).collect();
        for (i, a) in sets.iter().enumerate() {
            assert!(!sets[i + 1..].contains(a), "{groups}: {:?}", tree.nodes);
        }
    }
}

/// Groups and a fact drawn at random over a chain of five resistors: one level in five is solved
/// and checked as the files are (`check_with`).
#[test]
fn groups_and_facts_drawn_at_random_are_solved() {
    let cx = Cx::default();
    let mut rng = crate::structure::tests::Lcg(0x9e37_79b9_7f4a_7c15);
    let chain = "R1 a b 1k\nR2 b c 1k\nR3 c d 1k\nR4 d e 1k\nR5 e f 1k\n";
    // the first pass of the layout only, which a limit of seed keeps to, so that the levels are
    // quick
    let options = SolverOptions { run_limit: Some(crate::RunLimit::Seed), ..SolverOptions::without_time_limit() };
    for i in 0..100 {
        let mut lines: Vec<String> = rng
            .groups(5)
            .iter()
            .enumerate()
            .filter(|(_, g)| !g.is_empty())
            .map(|(j, g)| {
                let members: Vec<String> = g.iter().map(|k| format!("#R{}", k + 1)).collect();
                format!("%g{j} = {{{}}} @GROUP", members.join(" "))
            })
            .collect();
        let (a, b) = (rng.below(5) + 1, rng.below(5) + 1);
        let fact = match rng.below(6) {
            0 => format!("#R{a} #R{b} @DISTANCE(\"left-to-right\", min=3)"),
            1 => format!("{{#R{a} #R{b}}} @ALIGN(\"y\")"),
            2 => format!("{{#R{a} #R{b}}} @ALIGN(\"x\")"),
            3 => format!("{{#R{a} #R{b}}} @ORDER(\"right-to-left\")"),
            4 => format!("{{#R{a} #R{b}}} @ORDER(\"left-to-right\")"),
            _ => String::new(),
        };
        if a != b && !fact.is_empty() {
            lines.push(fact);
        }
        lines.push("# @SELECT-NET => @ROUTE-NET".to_string());
        let text = format!(
            "* f\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }}\n{chain}* @RNL {{ {} }}\n.end\n",
            lines.join("; ")
        );
        if i % 5 == 0 {
            let ps = problems_of(&text);
            check_with(cx, &text, &ps[0], &options);
        }
    }
}

/// A netlist given as the body of a file of 0.4 that uses the whole standard collection.
fn netlist(body: &str) -> String {
    format!("* t\n{HEADER_04}{body}.end\n")
}

/// Solves the one level of a netlist given as text with some options, checked as the cases of the
/// files are, and asserts that every ROUTE is routed whole.
fn routed_whole(cx: Cx<'_>, body: &str, options: &str) -> (LevelProblem, Solved, Exact) {
    let ps = problems_of(&netlist(body));
    assert_eq!(ps.len(), 1, "{body}");
    let p = ps.into_iter().next().unwrap();
    let (solved, e) = check_with(cx, body, &p, &SolverOptions::without_time_limit().with_overrides(options).unwrap());
    assert!(
        solved.report.unrouted.is_empty(),
        "{body} / {options}: {:?}\n{}",
        solved.report.unrouted,
        summary(&p, &solved, &e)
    );
    (p, solved, e)
}

/// Pins of two nets face to face across a gap of 2 between neighbours, where both lead to one node
/// (rows keep such pins of two nets routed three apart now, but facts may put them closer): the net
/// routed second leaves its pin along the edge of its symbol, and every net is one tree, with and
/// without the objectives (review of S4).
#[test]
fn pins_of_two_nets_face_to_face_in_a_row_are_both_routed() {
    let cx = Cx::default();
    for body in [
        "R1 a b 1k\nR2 a b 1k\nR3 a c 1k\n* @RNL { {&a &b} @ROUTE-NET }\n",
        "R1 a b 1k\nR2 b c 1k\nR3 c a 1k\n* @RNL { #R1 #R2 @DISTANCE(\"left-to-right\", min=4, max=4); # @SELECT-NET => @ROUTE-NET }\n",
        "R1 hub x 1k\nR2 hub x 1k\nR3 hub x 1k\nR4 hub x 1k\nR5 hub x 1k\nR6 hub x 1k\nR7 x b 1k\nR8 hub d 1k\n\
         * @RNL { # @SELECT-NET => @ROUTE-NET }\n",
        "R1 a b 1k\nR2 b c 1k\nR3 c d 1k\nR4 d e 1k\n* @RNL { %f = (_, _); &b @WIRE {#R1:2 %f}; # @SELECT-NET => @ROUTE-NET }\n",
    ] {
        for options in ["", "objectives=none"] {
            let (p, solved, _) = routed_whole(cx, body, options);
            assert!(!solved.solution.wires.is_empty(), "{}", p.title);
        }
    }
}

/// A ROUTE-NET on a supply and a ground net that carry the standard package's stubs, at priority
/// high, as the fill keeps them unrouted otherwise (13.7, 10.5): the stubs' wires are part of the
/// trees, and each net is one tree, joined from pins whose own way their stub takes along the
/// edges of their symbols; so too a ground drawn right at a pin alone (12.1) (review of S4). The
/// stubs are written, as the fill gives none to the pins of a tree (10.2).
#[test]
fn supply_and_ground_nets_with_stubs_are_routed() {
    let cx = Cx::default();
    let circuit = "V1 vdd 0 1\nR1 vdd out 1k\nC1 out 0 1n\nR2 out 0 1k\n";
    for (rnl, nets) in [
        (
            "&vdd @ADD-TO $SUPPLY_NET_SET; $SUPPLY_STUB @ATTACH #R1:1; $GROUND_STUB @ATTACH #R2:2; \
             # @SELECT-NET => @ROUTE-NET(priority=\"high\")",
            vec!["vdd", "0", "out"],
        ),
        ("$GROUND_STUB @ATTACH #C1:2; &0 @ROUTE-NET(priority=\"high\")", vec!["0"]),
    ] {
        let body = format!("{circuit}* @RNL {{ {rnl} }}\n");
        let (p, solved, _) = routed_whole(cx, &body, "");
        for net in nets {
            let wires = solved.solution.wires.iter().filter(|w| p.routes[w.route].net == net).count();
            assert!(wires > 0, "{rnl}: &{net}");
        }
        // the stubs are there, and their wires are written on the nets routed
        assert!(p.routes.iter().any(|r| !r.wires.is_empty()), "{rnl}");
    }
}

/// A symbol placed far from the rest no longer makes the lattice too large (review of S4).
#[test]
fn symbols_placed_far_apart_are_routed() {
    let cx = Cx::default();
    let (_, solved, _) = routed_whole(
        cx,
        "R1 a b 1k\nR2 a b 1k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(25000, 0); # @SELECT-NET => @ROUTE-NET }\n",
        "",
    );
    assert_eq!(solved.solution.wires.len(), 2);
}

/// Two ROUTE-NETs of one net with different styles: they are one tree, with the style of the first
/// (13.7), which the reading gives and says; the solver routes it and notes nothing of the styles.
/// The counts of the notes are singular for one.
#[test]
fn routes_of_one_net_with_different_styles_are_noted() {
    let cx = Cx::default();
    let (p, solved, _) =
        routed_whole(cx, "R1 a b 1k\nR2 a b 1k\n* @RNL { &b @ROUTE-NET(linestyle=\"dashed\"); &b @ROUTE-NET }\n", "");
    assert_eq!(p.routes.len(), 1);
    assert!(format!("{:?}", p.routes[0].style).contains("dashed"), "{:?}", p.routes[0].style);
    assert!(solved.solution.wires.iter().all(|w| w.route == 0));
    assert!(!solved.report.notes.iter().any(|n| n.contains("give different styles")), "{:?}", solved.report.notes);
    assert!(
        solved
            .report
            .notes
            .iter()
            .any(|n| n.starts_with("1 wire and 0 branch points routed for 1 routing tree on 1 net, ")),
        "{:?}",
        solved.report.notes
    );
    for rnl in
        ["&b @ROUTE-NET(linestyle=\"dashed\"); &b @ROUTE-NET(linestyle=\"dashed\")", "&b @ROUTE-NET; &b @ROUTE-NET"]
    {
        let (_, solved, _) = routed_whole(cx, &format!("R1 a b 1k\nR2 a b 1k\n* @RNL {{ {rnl} }}\n"), "");
        assert!(!solved.report.notes.iter().any(|n| n.contains("give different styles")), "{rnl}");
    }
    assert_eq!(
        (count(0, "net"), count(1, "net"), count(2, "branch point")),
        ("0 nets".into(), "1 net".into(), "2 branch points".into())
    );
}

/// Without objectives the candidates differ, and every ROUTE of T2b and T4 is still routed whole (T4
/// left two nets in parts before leads along the edges of symbols; review of S4).
#[test]
fn every_case_of_the_solver_is_routed_whole_without_objectives() {
    let cx = Cx::default();
    let options = SolverOptions::without_time_limit().with_overrides("objectives=none").unwrap();
    for f in netlists("tests/integration/solver", "T") {
        for p in problems(&f) {
            let (solved, _) = check_with(cx, &f.to_string_lossy(), &p, &options);
            assert!(solved.report.unrouted.is_empty(), "{}: {:?}", p.title, solved.report.unrouted);
        }
    }
}

// ------------------------------------------------------- the quality review of the first drawings

/// The ends of the wires routed that leave a pin against its exit (9.2.4), each said with its net
/// and its pin: a wire from a pin whose first step of some length is not the pin's own way, as a
/// lead along the edge of its symbol is (`crate::route`).
fn violated_exits(p: &LevelProblem, solved: &Solved, e: &Exact) -> Vec<String> {
    use rnl_runtime::solution::WirePoint;
    let (s, ori) = (&e.structure, &e.placed.geometry.orient);
    let mut out = Vec::new();
    for (w, path) in solved.solution.wires.iter().zip(&e.routing.paths) {
        let backwards: Vec<[Q; 2]> = path.iter().rev().cloned().collect();
        for (end, path) in [(w.points.first(), path), (w.points.last(), &backwards)] {
            let Some(WirePoint::Anchor(PointRef::Pin { object, pin, terminal })) = end else {
                continue;
            };
            let Some((x, y)) = s.exit(*object, *pin, ori[*object]) else {
                continue;
            };
            let Some(start) = path.first() else { continue };
            let Some(next) = path.iter().find(|q| *q != start) else {
                continue;
            };
            let way = ((&next[0] - &start[0]).signum(), (&next[1] - &start[1]).signum());
            if way != (int(x), int(y)) {
                let label = &p.objects[*object].label;
                out.push(format!("{} at {label}:{terminal}, its exit ({x}, {y}): {path:?}", p.routes[w.route].net));
            }
        }
    }
    out
}

/// The level with a title of a netlist in a directory of the repository, solved and checked.
fn level_in(cx: Cx<'_>, dir: &str, file: &str, title: &str) -> (LevelProblem, Solved, Exact) {
    let ps = problems(&repo().join(dir).join(file));
    let p = ps.into_iter().find(|p| p.title == title).unwrap_or_else(|| panic!("{file}: no level {title}"));
    let (solved, e) = check_level(cx, file, &p);
    (p, solved, e)
}

/// No wire routed for the cases of the solver leaves a pin against its exit (9.2.4). The compacted
/// tail of the row of a ladder (T6, a case of 0.2 since removed) put pins of two nets face to face
/// two apart, R2B5's of b5 and R2B7's of b7, RS6's of n6 and RS5's of n5, their leads ending on one
/// node, which neither net then keeps: b5 left R2B5 and n5 left RS5 along the edges of their
/// symbols. Such pins are three apart now (review of phase 1 of
/// the quality review). T4 is left out: &tail leaves M1's source, at the corner of its box,
/// sideways to the branch point beside it, as the router prices a violated exit as a bend.
#[test]
fn wires_routed_for_the_cases_of_the_solver_leave_each_pin_its_own_way() {
    let cx = Cx::default();
    for file in netlists("tests/integration/solver", "T") {
        if file.ends_with("T4-miller-conflicts.sp") {
            continue;
        }
        for p in problems(&file) {
            let (solved, e) = check_level(cx, &file.to_string_lossy(), &p);
            let bad = violated_exits(&p, &solved, &e);
            assert!(bad.is_empty(), "{}: {bad:#?}\n{}", p.title, summary(&p, &solved, &e));
        }
    }
}

/// A pin that leaves up and one that leaves sideways towards it, neighbours: the router joins them
/// by an L, the sideways one above the other's lead; a wire written that its mode draws straight
/// keeps them on one height, or one above the other, so that it is not oblique; one written
/// vertical first from the pin that leaves up is an L too (quality review SE-1; 13.1). The
/// orientations that make the pins leave so are written, as the standard series 0.4 fixes none,
/// and so is the mode `straight`, as a wire written without one is `auto` (13.1).
#[test]
fn neighbours_are_held_as_the_wire_between_them_is_drawn() {
    let cx = Cx::default();
    let body = |statement: &str| {
        format!(
            "V1 a 0 1
R1 a b 1k
* @RNL {{ {{#V1 #R1}} @ORDER(\"left-to-right\", priority=\"low\"); #V1 @ORIENT(\"R0\"); #R1 @ORIENT(\"R90\"); \
             {statement} }}
"
        )
    };
    for (statement, l) in [
        ("&a @ROUTE-NET", true),
        ("&a @WIRE(mode=\"straight\") {#V1:1 #R1:1}", false),
        ("&a @WIRE(mode=\"vertical-horizontal\") {#V1:1 #R1:1}", true),
    ] {
        let (p, solved, e) = routed_whole(cx, &body(statement), "");
        let what = format!(
            "{statement}
{}",
            summary(&p, &solved, &e)
        );
        let s = &e.structure;
        let pin = |label: &str| {
            let k = object(&p, label);
            let j = s.pins(k).iter().position(|pi| pi.terminals.iter().any(|t| t == "p")).unwrap();
            (
                s.exit(k, j, e.placed.geometry.orient[k]),
                s.pin_at(&e.placed.origins, &e.placed.geometry.orient, k, j).unwrap(),
            )
        };
        let ((up, source), (left, resistor)) = (pin("#V1"), pin("#R1"));
        assert_eq!((up, left), (Some((0, 1)), Some((-1, 0))), "{what}");
        if l {
            assert!(resistor[1] > source[1], "{what}");
        } else {
            // on one height, or one above the other: not oblique
            assert!(resistor[1] == source[1] || resistor[0] == source[0], "{what}");
        }
        assert!(e.placed.dropped.is_empty(), "{what}: {:?}", e.placed.dropped);
    }
}

/// The places where a wire routed crosses the lead of a stub of another net, from the pin it hangs
/// from to its symbol's pin, strictly inside both, each said with the nets and the stub's host.
fn stub_leads_crossed(p: &LevelProblem, solved: &Solved, e: &Exact) -> Vec<String> {
    let (s, at, ori) = (&e.structure, &e.placed.origins, &e.placed.geometry.orient);
    let net_names = |k: usize| -> Vec<&str> {
        s.connections
            .nets_of
            .get(&(k, 0))
            .map_or(Vec::new(), |v| v.iter().map(|&n| s.connections.nets[n].name.as_str()).collect())
    };
    let inside = |v: &Q, a: &Q, b: &Q| (v > a && v < b) || (v > b && v < a);
    let mut out = Vec::new();
    for (j, info) in s.objects.iter().enumerate() {
        let Some(stub) = &info.stub else { continue };
        let (Some(top), Some(end)) = (s.pin_at(at, ori, stub.host.0, stub.host.1), s.pin_at(at, ori, j, 0)) else {
            continue;
        };
        // a lead runs up or down from its pin
        if top[0] != end[0] {
            continue;
        }
        let nets = net_names(j);
        for (w, path) in solved.solution.wires.iter().zip(&e.routing.paths) {
            let net = &p.routes[w.route].net;
            if nets.contains(&net.as_str()) {
                continue;
            }
            for seg in path.windows(2) {
                let (a, b) = (&seg[0], &seg[1]);
                if a[1] == b[1] && inside(&top[0], &a[0], &b[0]) && inside(&a[1], &top[1], &end[1]) {
                    let host = &p.objects[stub.host.0].label;
                    out.push(format!("{net} over the lead of {nets:?} from {host} at ({}, {})", top[0], a[1]));
                }
            }
        }
    }
    out
}

/// A wire routed between two rows crosses no lead of a stub hanging from the upper one: the rows
/// stay apart as wholes over its span (`crate::search::row_pairs`). Pair by pair alone, M5 and M7
/// rose beside the ground of VIP in T4, and &vb, which leaves VB upwards on the left of the upper
/// row, ran across that ground's lead to their gates (review of phase 2 of the quality review).
/// T4 is left out: its two sources are one column,
/// %src, and &inp from the lower one runs up across the lead of the upper one's ground, a crossing
/// of the arrangement that the crossings count, not the rows drawn together that this guards.
#[test]
fn a_wire_between_two_rows_crosses_no_lead_of_a_stub() {
    let cx = Cx::default();
    let files = netlists("tests/integration/solver", "T")
        .into_iter()
        .chain(netlists("tests/conformance/cases-0.4/from-0.2", ""));
    for file in files {
        if file.ends_with("T4-miller-conflicts.sp") {
            continue;
        }
        for p in problems(&file) {
            let (solved, e) = check_level(cx, &file.to_string_lossy(), &p);
            let crossed = stub_leads_crossed(&p, &solved, &e);
            assert!(crossed.is_empty(), "{}: {crossed:#?}\n{}", p.title, summary(&p, &solved, &e));
        }
    }
}

/// A supply made in a usage of one role attached to a terminal, whatever its name, hangs from that
/// terminal's pin as the facts of the usage say, as a usage pinned to it: with a bound on how far
/// above alone, the solver's gap above and beyond the pin the way it leaves when it leaves sideways; with
/// the two pins aligned on x too, right above it; at one rise and aligned (an ALIGN on x and a
/// DISTANCE on y whose least and most are one), right above it at that rise. The usage is written
/// here, so that the test reads no stub of the standard package.
#[test]
fn a_stub_held_at_one_rise_hangs_from_its_pin() {
    let cx = Cx::default();
    let solve = |facts: &str| {
        let text = format!(
            "* ex\n* @RNL(type=\"header\") {{ @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }}\n\
             .model pch pmos level=1\nM1 out in vdd vdd pch\n\
             * @RNL {{ $UP = @DEFINE(roles=[[\"t\", \"pin\"]], parameters=[[\"gap\", 3]]) {{ %s = $SUPPLY @ATTACH ?t::net; \
             ?t::net @WIRE {{?t %s::pin}}; {facts} }}; $UP @ATTACH #M1:s }}\n.end\n"
        );
        let p = problems_of(&text).into_iter().next().unwrap();
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve(&p, &options);
        let s = crate::structure::analyse(cx, &p, &resolved, &options, CAPS, &mut crate::Work::default());
        let m1 = p.objects.iter().position(|o| o.label == "#M1").unwrap();
        let stubs: Vec<usize> = (0..p.objects.len()).filter(|&k| s.objects[k].stub.is_some()).collect();
        assert_eq!(stubs.len(), 1, "{facts}");
        let k = stubs[0];
        let stub = s.objects[k].stub.clone().unwrap();
        assert_eq!((s.objects[k].role, stub.host.0), (Role::Pinned, m1), "{facts}");
        (stub.rise, stub.run)
    };
    let bound = "?t %s::pin @DISTANCE(\"bottom-to-top\", max=?gap, priority=\"low\")";
    let aligned = "{?t %s::pin} @ALIGN(\"x\", priority=\"low\")";
    let exact = "?t %s::pin @DISTANCE(\"bottom-to-top\", exact=?gap, priority=\"low\")";
    // the gap of the usage, 3, is more than the solver's own: it hangs that much above
    let gap = int(crate::search::ATTACH_GAP);
    let (rise, run) = solve(bound);
    assert!(rise == gap && run == gap, "{rise} {run}");
    let (rise, run) = solve(&format!("{bound}; {aligned}"));
    assert!(rise == gap && run.is_zero(), "{rise} {run}");
    let (rise, run) = solve(&format!("{exact}; {aligned}"));
    assert!(rise == int(3) && run.is_zero(), "{rise} {run}");
}

/// The structure of the level with a title of a case of the solver, not solved.
fn case_structure(cx: Cx<'_>, file: &str, title: &str) -> (LevelProblem, Structure) {
    let ps = problems(&repo().join("tests/integration/solver").join(file));
    let p = ps.into_iter().find(|p| p.title == title).unwrap_or_else(|| panic!("{file}: no level {title}"));
    let options = SolverOptions::without_time_limit();
    let resolved = crate::resolve(&p, &options);
    let s = crate::structure::analyse(cx, &p, &resolved, &options, CAPS, &mut crate::Work::default());
    (p, s)
}

/// What a candidate with even rows spaces evenly (quality review SE-3): the members of a group,
/// those that a DISTRIBUTE or a mirror pair joins, and those of one kind and one role, such as the
/// legs of a ladder; never a row as such, a chain of a `$SIGNAL_FLOW` (`$FLOW` before 0.4) or the elements in no group, which
/// are no scope of the objectives measured within groups either.
#[test]
fn only_groups_pairs_and_elements_of_one_role_are_spaced_evenly() {
    let cx = Cx::default();
    let labels = |p: &LevelProblem, set: &[usize]| -> Vec<String> {
        let mut v: Vec<String> = set.iter().map(|&k| p.objects[k].label.clone()).collect();
        v.sort();
        v
    };
    let names = |prefix: &str, bits: std::ops::Range<usize>| -> Vec<String> {
        let mut v: Vec<String> = bits.map(|i| format!("#{prefix}{i}")).collect();
        v.sort();
        v
    };
    // the R-2R ladder, in no group: the legs of 2R, the bit sources and the series arm with the
    // termination RT, each a set of its own; not a row, nor a leg with its source, as the
    // branches of the file put them
    let p = problems(&repo().join("tests/integration/solver-0.4/r2r-dac4.sp")).remove(0);
    let options = SolverOptions::without_time_limit();
    let resolved = crate::resolve(&p, &options);
    let s = crate::structure::analyse(cx, &p, &resolved, &options, CAPS, &mut crate::Work::default());
    let sets: Vec<Vec<String>> = s.even_sets.iter().map(|set| labels(&p, set)).collect();
    assert_eq!(sets.len(), 3, "{sets:?}");
    let (legs, sources) = (names("R2B", 0..4), names("VB", 0..4));
    assert!(sets.contains(&legs), "{legs:?} in {sets:?}");
    assert!(sets.contains(&sources), "{sources:?} in {sets:?}");
    let series = sets.iter().find(|set| **set != legs && **set != sources).unwrap();
    assert!(names("RS", 1..4).iter().all(|r| series.contains(r)), "{series:?}");
    assert!(!series.iter().any(|k| legs.contains(k) || sources.contains(k)), "{series:?}");
    assert!(s.scopes.is_empty());
    // T4: the two stages, and no set of the two halves of a mirror pair alone; the sources, a group
    // of two, are a scope but no set
    let (p, s) = case_structure(cx, "T4-miller-conflicts.sp", "T4-miller-conflicts.sp");
    let sets: Vec<Vec<String>> = s.even_sets.iter().map(|set| labels(&p, set)).collect();
    assert_eq!(sets, vec![labels(&p, &p.groups[0].members), labels(&p, &p.groups[1].members)]);
    assert_eq!(s.scopes.len(), 3);
}

/// The texts are as wide as the renderer lays them out, with a margin, not 0.6 of their size a
/// character (quality review ST-7): the value of T2's source, 72.62 pixels at 14 a unit, 5.19
/// wide, was taken 6.6 wide. A text of a symbol turned with its owner reads upright, as the
/// renderer keeps it: its anchor turns, and a baseline stays below the glyphs, where a box turned
/// whole lay mirrored across it (review of phase 2 of the quality review: the names and values of
/// T6's legs and RS6, turned R270).
#[test]
fn modern_text_solver_contains_rendered_bounds() {
    use rnl_runtime::problem::{Filler, TextInfo};
    for size in [1.0, 1e12, 1e100] {
        for angle in [0.0, 30.0, 90.0, 180.0, 270.0, -45.0] {
            for turn in Orient::ALL {
                for fix_rotate in [false, true] {
                    for upright in [false, true] {
                        let t = TextInfo {
                            attach: Filler::Other(String::new()),
                            key: None,
                            lines: rnl_runtime::markup::parse("ABC"),
                            halign: "start".into(),
                            valign: "baseline".into(),
                            rotate: angle,
                            fix_rotate,
                            upright,
                            baseline_mirrors: true,
                            column_position: None,
                            style: vec![("size".into(), rnl_runtime::interp::obj::Lit::Num(size))],
                        };
                        let b = crate::structure::text_box(&t, &(int(0), int(0)), turn).unwrap();
                        let (_, render) = rnl_render::modern_text(
                            (0.0, 0.0),
                            t.lines.clone(),
                            &t.halign,
                            &t.valign,
                            angle,
                            &t.style.iter().cloned().collect(),
                            turn,
                            fix_rotate,
                            upright,
                            14.0,
                        );
                        let solver = b.map(|q| crate::rational::to_f64(&q));
                        assert!(solver[0] <= render[0] && solver[1] <= render[1]);
                        assert!(solver[2] >= render[2] && solver[3] >= render[3]);
                    }
                }
            }
        }
    }
}

#[test]
fn modern_text_keeps_the_run_end_clearance_of_legacy_text() {
    use rnl_runtime::problem::{Filler, TextInfo};
    for size in [0.25, 0.5, 1.0, 2.0] {
        for (turn, rotate, fixed, along) in [
            (Orient::R0, 0.0, false, 0),
            (Orient::MY, 0.0, false, 0),
            (Orient::R90, 0.0, false, 1),
            (Orient::R270, 90.0, false, 0),
            (Orient::MX, 90.0, false, 1),
            (Orient::R90, 0.0, true, 0),
            (Orient::R90, 90.0, true, 1),
        ] {
            let mut text = TextInfo {
                attach: Filler::Other(String::new()),
                key: None,
                lines: rnl_runtime::markup::parse("WideW"),
                halign: "start".into(),
                valign: "baseline".into(),
                rotate,
                fix_rotate: fixed,
                upright: true,
                baseline_mirrors: false,
                column_position: None,
                style: vec![("size".into(), rnl_runtime::interp::obj::Lit::Num(size))],
            };
            let at = (int(2), int(3));
            let legacy = crate::structure::text_box(&text, &at, turn).unwrap();
            text.baseline_mirrors = true;
            let modern = crate::structure::text_box(&text, &at, turn).unwrap();
            assert!(
                &modern[along + 2] - &modern[along] >= &legacy[along + 2] - &legacy[along],
                "size={size}, turn={turn:?}, rotate={rotate}, fixed={fixed}: {legacy:?} -> {modern:?}"
            );
            for side in &modern {
                assert_eq!(
                    &(side * int(100)).floor(),
                    &(side * int(100)),
                    "size={size}: {modern:?} is off a hundredth"
                );
            }
        }
    }
}

#[test]
fn a_text_is_as_wide_as_it_is_drawn() {
    use rnl_runtime::problem::{Filler, TextInfo};
    let text = |s: &str, halign: &str, rotate: f64| TextInfo {
        attach: Filler::Other(String::new()),
        key: None,
        lines: rnl_runtime::markup::parse(s),
        halign: halign.to_string(),
        valign: "baseline".to_string(),
        rotate,
        fix_rotate: false,
        upright: true,
        baseline_mirrors: false,
        column_position: None,
        style: Vec::new(),
    };
    let text_box =
        |t: &TextInfo, at: (i64, i64), turn: Orient| crate::structure::text_box(t, &(int(at.0), int(at.1)), turn);
    let b = text_box(&text("DC 0.6 AC 1", "start", 0.0), (0, 0), Orient::R0).unwrap();
    let w = &b[2] - &b[0];
    assert!(w > from_f64(5.19).unwrap() && w < from_f64(5.5).unwrap(), "{b:?}");
    // the baseline 0.8 of the size below the top, 0.4 above the bottom
    assert_eq!((b[1].clone(), b[3].clone()), (from_f64(-0.4).unwrap(), from_f64(0.8).unwrap()));
    // ending at the anchor, and turned a quarter about it: along y, below the anchor
    let b = text_box(&text("DC 0.6 AC 1", "end", 90.0), (1, 2), Orient::R0).unwrap();
    let q = |v: f64| from_f64(v).unwrap();
    assert_eq!([&b[0], &b[2], &b[3]], [&q(0.2), &q(1.4), &q(2.1)], "{b:?}");
    assert_eq!(&b[3] - &b[1], w);
    // its owner turned R270: the anchor at (2, -1), the text reading up to it from below, as it
    // would read down, the tops of its glyphs on the left, 0.8 left of the anchor and 0.4 right of
    // it (a box turned whole had them 0.4 left and 0.8 right)
    let b = text_box(&text("DC 0.6 AC 1", "start", 0.0), (1, 2), Orient::R270).unwrap();
    assert_eq!([&b[0], &b[2], &b[3]], [&q(1.2), &q(2.4), &q(-0.9)], "{b:?}");
    assert_eq!(&b[3] - &b[1], w);
    // mirrored upside down: the anchor at (1, -2), the glyphs still above their baseline
    let b = text_box(&text("DC 0.6 AC 1", "start", 0.0), (1, 2), Orient::MX).unwrap();
    assert_eq!([&b[0], &b[1], &b[3]], [&q(0.9), &q(-2.4), &q(-1.2)], "{b:?}");
    assert_eq!(&b[2] - &b[0], w);
    // a text hanging from its anchor by its top stands on it by its bottom, mirrored so
    let mut top = text("DC 0.6 AC 1", "start", 0.0);
    top.valign = "top".to_string();
    let (upright, mirrored) =
        (text_box(&top, (0, 0), Orient::R0).unwrap(), text_box(&top, (0, 0), Orient::MX).unwrap());
    let middle = |b: &[Q; 4]| &b[1] + &b[3];
    assert!(middle(&upright) < Q::zero() && middle(&mirrored) > Q::zero(), "{upright:?} {mirrored:?}");
    assert!(text_box(&text("", "start", 0.0), (0, 0), Orient::R0).is_none());
}

/// A text that offsets place from an element's origin on both axes is part of the element's box
/// (`Structure::offset_labels`): corpus 06's codes, `@TEXT(..., dx, dy)` on each instance, clear
/// of each other and of the symbols. Compacted without them, the code of R8 lay over that of D1
/// (review of phase 2 of the quality review).
#[test]
fn texts_that_offsets_place_are_kept_clear() {
    let cx = Cx::default();
    let (p, solved, e) = level_in(cx, "tests/conformance/cases-0.4/from-0.2", "06-symbols.sp", "06-symbols.sp");
    let what = summary(&p, &solved, &e);
    let (s, at, ori) = (&e.structure, &e.placed.origins, &e.placed.geometry.orient);
    let placed = |k: usize, b: &[Q; 4]| [&at[k][0] + &b[0], &at[k][1] + &b[1], &at[k][0] + &b[2], &at[k][1] + &b[3]];
    let texts: Vec<(usize, [Q; 4])> =
        s.offset_labels.iter().flat_map(|(&k, boxes)| boxes.iter().map(move |b| (k, placed(k, b)))).collect();
    assert!(texts.len() >= 10, "{what}");
    let meet = |a: &[Q; 4], b: &[Q; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    for (i, (k, a)) in texts.iter().enumerate() {
        for (j, b) in &texts[i + 1..] {
            assert!(k == j || !meet(a, b), "{} {}: {what}", p.objects[*k].label, p.objects[*j].label);
        }
        for j in s.components().filter(|j| j != k) {
            let Some(b) = s.box_at(at, ori, j) else {
                continue;
            };
            assert!(!meet(a, &b), "{} {}: {what}", p.objects[*k].label, p.objects[j].label);
        }
    }
}

// -------------------------------------------------- what the solver places, and what it leaves free

use rnl_runtime::problem::{Filler, Reference};

use crate::model::{ax, PointId};

/// Every netlist of the cases of the solver and of the conformance corpus, `.sp` and `.scs`: T2b
/// and T4, the cases first written for 0.2 and for 0.3, and the pairs of equivalent netlists.
fn every_netlist() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for dir in [
        "tests/integration/solver",
        "tests/conformance/cases-0.4/from-0.2",
        "tests/conformance/cases-0.4/from-0.3",
        "tests/conformance/equivalence-0.4",
    ] {
        let mut files: Vec<PathBuf> = std::fs::read_dir(repo().join(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|x| x == "sp" || x == "scs"))
            .collect();
        files.sort();
        out.extend(files);
    }
    out
}

/// Whether the LP decides each object's coordinate on each axis, by object: false where it is
/// left where the witness of the resolution happens to be. The LP's first three layers, the facts
/// kept, the links of pins and texts to their objects, the wires, the relations of the candidate
/// `c` taken, with the orientations `ori`, and the anchors of texts all bound differences of
/// coordinates only, so a set of objects that they join on an axis can move as one along it,
/// unless it holds an element, which the search places in its rows, or a fact kept that fixes a
/// coordinate (a PLACE, or a coordinate of a point, 11.1). Otherwise only layer 4, the distance
/// to where the resolution put it, holds it, and its coordinates there are where the witness
/// happens to be, such as 0 for what nothing reaches; the repair of overlaps only pushes it out of
/// the way of the symbols placed, and is not counted. Such is a point `(_, _)` in no wire on an
/// axis that no fact reaches, and a supply, ground or port symbol that no fact reaches and that
/// the candidate puts beside no pin; a text attached to a wire or a net that no fact reaches would
/// be but for its anchor.
fn grounded(problem: &LevelProblem, s: &Structure, c: &Candidate) -> Vec<[bool; 2]> {
    let n = problem.objects.len();
    // the objects, then one node for what is held: a union-find on each axis
    let mut parent: [Vec<usize>; 2] = [(0..=n).collect(), (0..=n).collect()];
    fn root(parent: &mut [usize], mut k: usize) -> usize {
        while parent[k] != k {
            parent[k] = parent[parent[k]];
            k = parent[k];
        }
        k
    }
    let mut join = |axis: usize, a: usize, b: usize| {
        let (ra, rb) = (root(&mut parent[axis], a), root(&mut parent[axis], b));
        if ra != rb {
            parent[axis][ra.max(rb)] = ra.min(rb);
        }
    };
    let held = n;
    let object_of = |p: &PointId| match p {
        PointId::Origin(k) | PointId::Pin(k, _) | PointId::PinPosition(k, _) | PointId::Text(k) => Some(*k),
        PointId::Centre(_) => None,
    };
    // the elements, in the rows of the candidate
    for &k in c.rows.iter().flatten() {
        join(0, k, held);
        join(1, k, held);
    }
    // the group-tree and line layouts, which have no rows, place every element themselves
    if c.rows.is_empty() {
        for k in s.components() {
            join(0, k, held);
            join(1, k, held);
        }
    }
    for (k, o) in problem.objects.iter().enumerate() {
        match &o.position {
            // drawn at the point of its main object (12.1)
            Position::At(_) => {
                if let Some(j) = s.model.origin_point[k].as_ref().and_then(object_of) {
                    join(0, k, j);
                    join(1, k, j);
                }
            }
            // a point of its owner on the axes that its symbol gives (13.3)
            Position::InSymbol { owner, .. } => {
                for axis in [Axis::X, Axis::Y] {
                    if o.position.from_symbol(axis) {
                        join(ax(axis), k, *owner);
                    }
                }
            }
            Position::Own { .. } => {}
        }
    }
    for &f in &s.kept {
        let (Some(unit), Some(fact)) = (s.model.units.get(f), problem.facts.get(f)) else {
            continue;
        };
        let fixes = match &fact.kind {
            FactKind::Place { axis, .. } | FactKind::PointCoordinate { axis, .. } => Some(ax(*axis)),
            _ => None,
        };
        for (axis, touched) in unit.touched.iter().enumerate() {
            let objects: Vec<usize> = touched.iter().filter_map(object_of).collect();
            for w in objects.windows(2) {
                join(axis, w[0], w[1]);
            }
            if let (Some(&first), true) = (objects.first(), fixes == Some(axis)) {
                join(axis, first, held);
            }
        }
    }
    for d in &s.connections.drawn {
        let objects: Vec<usize> = d.points.iter().filter_map(object_of).collect();
        for w in objects.windows(2) {
            join(0, w[0], w[1]);
            join(1, w[0], w[1]);
        }
    }
    for (k, a) in &s.anchors {
        for &(j, _) in &a.from {
            join(0, *k, j);
            join(1, *k, j);
        }
    }
    let ground = [root(&mut parent[0], held), root(&mut parent[1], held)];
    (0..n).map(|k| [root(&mut parent[0], k) == ground[0], root(&mut parent[1], k) == ground[1]]).collect()
}

/// The texts of a level: on the wire `%w` and on the net `&b`, which no fact reaches, and `%l` on
/// the wire, whose y an ALIGN with R2 gives.
const TEXTS_ON_WIRES: &str = concat!(
    "R1 a b 1k\n",
    "R2 b c 1k\n",
    "* @RNL {\n",
    "*   %w = &b @WIRE {#R1:2 #R2:1};\n",
    "*   %w @TEXT(\"on the wire\");\n",
    "*   &b @TEXT(\"on the net\");\n",
    "*   %l = %w @TEXT(\"aligned\");\n",
    "*   {%l #R2} @ALIGN(\"y\")\n",
    "* }\n",
);

/// A text attached to a wire or a net, which has no coordinate point (13.3), and that no fact
/// reaches, is left free: the viewer places it next to what it is attached to, and the report
/// says so. Placed, the LP would have left it where the witness of the resolution is, such as the
/// origin. A text on the wire whose y a fact gives is placed, its x where the viewer puts a label
/// of the wire, in the middle of its two points, which no fact reaches and the grid does not move.
#[test]
fn a_text_on_a_wire_or_a_net_that_no_fact_reaches_is_left_to_the_viewer() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(cx, &netlist(TEXTS_ON_WIRES));
    let attached = |unnamed: fn(&Filler) -> bool| {
        let found = p.objects.iter().position(|o| {
            o.reference != Reference::Name("%l".into()) && o.text.as_ref().is_some_and(|t| unnamed(&t.attach))
        });
        found.unwrap()
    };
    let placed = |k: usize| solved.solution.placements.iter().find(|pl| pl.object == k).and_then(|pl| pl.at());
    let on_wire = attached(|f| matches!(f, Filler::Wire(_)));
    let on_net = attached(|f| matches!(f, Filler::Net(n) if n == "b"));
    for k in [on_wire, on_net] {
        assert!(left_free(&e.structure, k), "{}", p.objects[k].label);
        assert_eq!(placed(k), None, "{}", p.objects[k].label);
    }
    assert!(
        solved.report.notes.iter().any(|n| n.starts_with("2 texts that no fact kept reaches are left free")),
        "{:#?}",
        solved.report.notes
    );
    let l = p.objects.iter().position(|o| o.reference == Reference::Name("%l".into())).unwrap();
    assert!(!left_free(&e.structure, l));
    assert_eq!(e.structure.objects[l].fact_axes, [false, true]);
    assert_eq!(grounded(&p, &e.structure, &e.candidate)[l], [true, true]);
    let (x, y) = placed(l).expect("the aligned text is placed");
    assert_eq!(y, to_f64(&e.placed.origins[object(&p, "#R2")][1]));
    // in the middle of the wire's two points, the pins of R1 and R2, on x
    let pin_x = |r: &PointRef| {
        let PointRef::Pin { object, pin, .. } = r else { panic!("{r:?}") };
        let at = e.structure.pin_offset(*object, *pin, e.placed.geometry.orient[*object]).unwrap();
        &e.placed.origins[*object][0] + &at[0]
    };
    let middle = (pin_x(&p.wires[0].anchors[0]) + pin_x(&p.wires[0].anchors[1])) / int(2);
    assert_eq!(from_f64(x), Some(middle), "{x}");
}

/// Nothing is placed where only the witness of the resolution puts it, in every case of the
/// solver and of the corpus of 0.4, `.sp` and `.scs`: every object the solution places is held on
/// each axis by a fact kept, a relation of the candidate taken, a component that the layout places
/// or what it is attached to ([`grounded`]), but for the points `(_, _)` and the usages without a
/// symbol, which are not drawn. A level of 0.4 tells no supply, ground or port symbol: each is a
/// component, which its layout places. What the solver leaves free is the bus label of corpus 09,
/// on a wire (13.3); the solution gives it no position, and nothing that the candidate puts beside
/// a pin is left free.
#[test]
fn nothing_is_placed_where_only_the_witness_puts_it() {
    let cx = Cx::default();
    let mut left = Vec::new();
    for f in every_netlist() {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        for p in problems(&f) {
            let (solved, e) = solve_bounded(cx, &p, &SolverOptions::without_time_limit(), &StoppedClock, CAPS);
            let g = grounded(&p, &e.structure, &e.candidate);
            for pl in solved.solution.placements.iter().filter(|pl| pl.at().is_some()) {
                let o = &p.objects[pl.object];
                let free: Vec<usize> = (0..2).filter(|&a| !g[pl.object][a]).collect();
                // a point is not drawn, nor a usage without a symbol, whose own point only stands
                // for its members (14.1)
                let drawn = o.kind != ObjectKind::Point && !(o.kind == ObjectKind::Usage && o.symbol.is_none());
                assert!(free.is_empty() || !drawn, "{name} / {}: {} on {free:?}", p.title, o.label);
            }
            for k in (0..p.objects.len()).filter(|&k| left_free(&e.structure, k)) {
                left.push(format!("{name} / {}: {}", p.title, p.objects[k].label));
                assert!(solved.solution.placements.iter().all(|pl| pl.object != k), "{name} / {}", p.title);
            }
        }
    }
    assert_eq!(left, ["09-buses-and-bundles.sp / 09-buses-and-bundles.sp: a text"]);
}

/// Where the texts of the symbols are drawn (13.3): each text that its owner's symbol places, its
/// box as wide as it is laid out (`crate::structure::text_box`) about the owner's origin and turned
/// with it, with its owner.
fn symbol_texts(p: &LevelProblem, e: &Exact) -> Vec<(usize, [Q; 4])> {
    let (at, ori) = (&e.placed.origins, &e.placed.geometry.orient);
    let mut out = Vec::new();
    for o in &p.objects {
        let (Position::InSymbol { owner, local, replaced: None }, Some(t)) = (&o.position, &o.text) else {
            continue;
        };
        let local = (from_f64(local.0).unwrap(), from_f64(local.1).unwrap());
        let Some(b) = crate::structure::text_box(t, &local, ori[*owner]) else {
            continue;
        };
        let a = &at[*owner];
        out.push((*owner, [&a[0] + &b[0], &a[1] + &b[1], &a[0] + &b[2], &a[1] + &b[3]]));
    }
    out
}

/// The members of a DISTRIBUTE from left to right stay in its order, so that its even steps keep
/// the gaps between neighbours, and no text is drawn over another symbol (review of phase 2 of the
/// quality review). Without groups, area picks the candidate; a swap of neighbours
/// broke the order of the DISTRIBUTE, its row taken as [C4 R2 R3 R1 VIN], and the resolution
/// dropped a gap: R1, R2, R3 and C4 two apart, R2's `100meg` over R1's body (S2). A random sweep
/// found the same of `{#R1 #V2 #R0} @DISTRIBUTE("x")`, V2's `SIN(0 1 1meg)` over R0's body.
#[test]
fn the_members_of_a_distribute_keep_its_order_and_their_texts_clear() {
    let cx = Cx::default();
    let s2 = "VIN in 0 DC 1\nR1 in 0 1\nR2 in 0 100meg\nR3 in 0 4.7k\nC4 in 0 10p\n\
              * @RNL { {#R1 #R2 #R3 #C4} @DISTRIBUTE(\"left-to-right\"); {#R1 #R2 #R3 #C4} @ALIGN(\"y\"); # @SELECT-NET => @ROUTE-NET }\n";
    let sweep = "R0 a 0 1k\nR1 a b 1k\nV2 b 0 SIN(0 1 1meg)\n\
                 * @RNL { {#R1 #V2 #R0} @DISTRIBUTE(\"left-to-right\"); # @SELECT-NET => @ROUTE-NET }\n";
    for (body, members) in [(s2, &["#R1", "#R2", "#R3", "#C4"][..]), (sweep, &["#R1", "#V2", "#R0"][..])] {
        let (p, solved, e) = solve_text(cx, &netlist(body));
        let what = summary(&p, &solved, &e);
        assert!(!e.placed.dropped.contains(&crate::search::RelKind::Gap), "{:?}\n{what}", e.placed.dropped);
        // in the order of the DISTRIBUTE, apart
        let xs: Vec<&Q> = members.iter().map(|m| &e.placed.origins[object(&p, m)][0]).collect();
        assert!(xs.windows(2).all(|w| w[0] < w[1]), "{xs:?}\n{what}");
        // no text over another symbol: as the solver counts them, and each text as it is drawn
        let (s, at, ori) = (&e.structure, &e.placed.origins, &e.placed.geometry.orient);
        assert_eq!(crate::score::texts_over(cx, s, at, ori), 0, "{what}");
        let texts = symbol_texts(&p, &e);
        assert!(texts.len() >= 2 * members.len(), "{texts:?}\n{what}");
        let meet = |a: &[Q; 4], b: &[Q; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
        // a stub and its host go together
        let host = |k: usize| s.objects[k].stub.as_ref().map(|stub| stub.host.0);
        for &(k, ref t) in &texts {
            for j in s.components().filter(|&j| j != k && host(j) != Some(k) && host(k) != Some(j)) {
                let Some(b) = s.box_at(at, ori, j) else {
                    continue;
                };
                assert!(!meet(t, &b), "{} over {}: {what}", p.objects[k].label, p.objects[j].label);
            }
        }
    }
}

/// Where every pin of every component is drawn, by the component and the pin.
fn component_pins(e: &Exact) -> Vec<((usize, usize), [Q; 2])> {
    let (s, at, ori) = (&e.structure, &e.placed.origins, &e.placed.geometry.orient);
    let mut out = Vec::new();
    for k in s.components() {
        out.extend((0..s.pins(k).len()).filter_map(|pin| Some(((k, pin), s.pin_at(at, ori, k, pin)?))));
    }
    out
}

/// Whether two solves of one netlist draw every pin of every component at the same place, up to a
/// shift and, with `mirror`, a mirror about an upright line.
fn pins_alike(a: &Exact, b: &Exact, mirror: bool) -> bool {
    let (pa, pb) = (component_pins(a), component_pins(b));
    if pa.len() != pb.len() || pa.iter().zip(&pb).any(|(x, y)| x.0 != y.0) {
        return false;
    }
    let x = |p: &[Q; 2], q: &[Q; 2]| if mirror { &p[0] + &q[0] } else { &q[0] - &p[0] };
    let Some(((_, p0), (_, q0))) = pa.first().zip(pb.first()) else {
        return true;
    };
    let (dx, dy) = (x(p0, q0), &q0[1] - &p0[1]);
    pa.iter().zip(&pb).all(|((_, p), (_, q))| x(p, q) == dx && &q[1] - &p[1] == dy)
}

/// A DISTRIBUTE written the other way round with the opposite direction means the same (14.4),
/// and gives the same drawing, or its mirror (review of the fix of phase 2: where the witness puts
/// all the members at one x, their order was taken as written, and drove the first plan, the
/// barycentre rounds and the swaps; S2 written `{#C4 #R3 #R2 #R1}` was drawn with its parts
/// turned, two crossings and wires half as long again, and a sweep case's step grew from 8 to 19).
/// So does a DISTRIBUTE of two members, which is an ORDER.
#[test]
fn a_distribute_written_the_other_way_round_is_drawn_alike() {
    let cx = Cx::default();
    let s2 = "VIN in 0 DC 1\nR1 in 0 1\nR2 in 0 100meg\nR3 in 0 4.7k\nC4 in 0 10p\n\
              * @RNL { {#R1 #R2 #R3 #C4} @DISTRIBUTE(\"left-to-right\"); {#R1 #R2 #R3 #C4} @ALIGN(\"y\"); # @SELECT-NET => @ROUTE-NET }\n";
    let sweep = "R0 a 0 1k\nR1 a b 1k\nV2 b 0 SIN(0 1 1meg)\n\
                 * @RNL { {#R1 #V2 #R0} @DISTRIBUTE(\"left-to-right\"); # @SELECT-NET => @ROUTE-NET }\n";
    let grouped = "V0 n1 n2 DC 0 AC 1\nR1 n2 n1 4.7k\nV2 n1 0 DC 1\nV3 n2 0 PULSE(0 1 0 1n 1n 5n 10n)\n\
                   * @RNL { %g1 = {#V0 #V3 #R1} @GROUP; {#V3 #R1 #V0} @DISTRIBUTE(\"left-to-right\"); {#V2 #R1} @ALIGN(\"y\"); \
                   # @SELECT-NET => @ROUTE-NET }\n";
    let two = "VIN a 0 DC 1\nR1 a b 1k\nR2 b 0 100meg\nC3 b 0 10p\n\
               * @RNL { {#R1 #R2} @DISTRIBUTE(\"left-to-right\"); {#VIN #R1 #R2 #C3} @ALIGN(\"y\"); # @SELECT-NET => @ROUTE-NET }\n";
    let cases = [
        (s2, "{#R1 #R2 #R3 #C4} @DISTRIBUTE(LR)", "{#C4 #R3 #R2 #R1} @DISTRIBUTE(RL)"),
        (sweep, "{#R1 #V2 #R0} @DISTRIBUTE(LR)", "{#R0 #V2 #R1} @DISTRIBUTE(RL)"),
        (grouped, "{#V3 #R1 #V0} @DISTRIBUTE(LR)", "{#V0 #R1 #V3} @DISTRIBUTE(RL)"),
        (two, "{#R1 #R2} @DISTRIBUTE(LR)", "{#R2 #R1} @DISTRIBUTE(RL)"),
    ]
    .map(|(body, written, reversed)| {
        let direction = |t: &str| t.replace("(LR)", "(\"left-to-right\")").replace("(RL)", "(\"right-to-left\")");
        (body, direction(written), direction(reversed))
    });
    for (body, written, reversed) in cases {
        assert!(body.contains(&written), "{body}");
        let (p, solved, e) = solve_text(cx, &netlist(body));
        let (q, again, f) = solve_text(cx, &netlist(&body.replacen(&written, &reversed, 1)));
        let (what, other) = (summary(&p, &solved, &e), summary(&q, &again, &f));
        assert!(pins_alike(&e, &f, false) || pins_alike(&e, &f, true), "{written}:\n{what}\n{reversed}:\n{other}");
        assert_eq!(e.placed.dropped, f.placed.dropped, "{what}\n{other}");
    }
}

// ------------------------------------------------------------------------ supply, ground and ports by their drawing

/// A common-source stage of a PMOS load and an NMOS driver, with the supply net marked so that the
/// fill of the standard package hangs stubs from the pins on the supply and the ground.
fn stage() -> String {
    format!(
        "* cs\n{HEADER_04}.model nch nmos level=1\n.model pch pmos level=1\n\
         M1 out in vdd vdd pch\nM2 out in 0 0 nch\n\
         * @RNL {{\n\
         *   &vdd @ADD-TO $SUPPLY_NET_SET;\n\
         *   {ROUTE_ALL}\n\
         * }}\n.end\n"
    )
}

/// A stub's texts and its host's count among the texts over texts of a 0.4 level, as `rnl check`
/// counts them (RNL7012): a stub with texts, moved so that its first text lies on its host's
/// first, adds its pairs with its host to the count; they were left out, as the pair of a stub and
/// its host is for the texts over symbols, and the solver drew such a text over another unseen.
#[test]
fn a_stub_text_over_its_host_text_counts_among_the_texts_over_texts() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(
        cx,
        "* cs\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
         .model nch nmos level=1\n.model pch pmos level=1\nM1 out in vdd vdd pch\nM2 out in 0 0 nch\n\
         * @RNL { &vdd @ADD-TO $SUPPLY_NET_SET }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let (s, g) = (&e.structure, &e.placed.geometry);
    let texts = |k: usize| s.text_offsets_each(&p, g, k);
    // a stub: the object of a usage made in one that attaches to a pin, the host's
    let stub_host = |k: usize| {
        let parent = &p.usages[p.usages.get(p.objects[k].usage?)?.parent?];
        parent.roles.iter().flat_map(|r| &r.members).find_map(|m| match m {
            rnl_runtime::problem::Filler::Terminal { object, .. }
            | rnl_runtime::problem::Filler::Pin { object, .. } => Some(*object),
            _ => None,
        })
    };
    let (k, host) = (0..s.objects.len())
        .find_map(|k| {
            let host = stub_host(k)?;
            (!texts(k).is_empty() && !texts(host).is_empty()).then_some((k, host))
        })
        .unwrap_or_else(|| {
            let stubs: Vec<String> = (0..s.objects.len())
                .filter_map(|k| {
                    let host = stub_host(k)?;
                    Some(format!(
                        "{} {} on {} {}",
                        p.objects[k].label,
                        texts(k).len(),
                        p.objects[host].label,
                        texts(host).len()
                    ))
                })
                .collect();
            panic!("no stub with texts on a host with texts: {stubs:?} {what}")
        });
    let (bk, bh) = (texts(k)[0].clone(), texts(host)[0].clone());
    let mut at = e.placed.origins.clone();
    at[k] = [&at[host][0] + &bh[0] - &bk[0], &at[host][1] + &bh[1] - &bk[1]];
    let placed = |j: usize, at: &[[Q; 2]]| -> Vec<[Q; 4]> {
        let o = &at[j];
        texts(j).iter().map(|b| [&o[0] + &b[0], &o[1] + &b[1], &o[0] + &b[2], &o[1] + &b[3]]).collect()
    };
    let meet = |a: &[Q; 4], b: &[Q; 4]| a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
    // the pairs of the stub's texts with those of `j`, the stub placed by `at`
    let pairs = |at: &[[Q; 2]], j: usize| -> usize {
        let theirs = placed(j, at);
        placed(k, at).iter().map(|a| theirs.iter().filter(|b| meet(a, b)).count()).sum()
    };
    let drawn = |j: usize| j != k && !s.objects[j].left_free;
    let with_host = pairs(&at, host);
    let others: usize = (0..s.objects.len()).filter(|&j| drawn(j) && j != host).map(|j| pairs(&at, j)).sum();
    assert!(with_host >= 1 && others == 0, "{with_host} with the host, {others} with the others: {what}");
    // the stub away from every other text: the count without its pairs
    let mut away = at.clone();
    away[k] = [&at[host][0] + int(1000), at[host][1].clone()];
    let left: usize = (0..s.objects.len()).filter(|&j| drawn(j)).map(|j| pairs(&away, j)).sum();
    assert_eq!(left, 0, "{what}");
    let (on, off) =
        (crate::score::texts_on_texts(cx, &p, s, g, &at), crate::score::texts_on_texts(cx, &p, s, g, &away));
    assert_eq!(on, off + with_host, "{what}");
}

/// The texts over texts of a 0.4 level take each text a symbol places in a box of its own, as
/// `rnl check` measures them (RNL7012), and those boxes are the ones the solver joins into the box
/// of the symbol's texts that it keeps clear of its neighbours: in every orientation, the boxes of
/// `symbol_texts` join to the box of `labels`, one for each text, and an object's texts counted one
/// by one are those of `text_offsets` with that one box taken apart.
#[test]
fn the_texts_over_texts_take_each_text_of_a_symbol_on_its_own() {
    let cx = Cx::default();
    let (p, solved, e) = solve_text(
        cx,
        "* cs\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\") }\n\
         .model nch nmos level=1\n.model pch pmos level=1\nM1 out in vdd vdd pch\nM2 out in 0 0 nch\n\
         R1 out 0 10k\nC1 out 0 1p\n* @RNL { &vdd @ADD-TO $SUPPLY_NET_SET }\n.end\n",
    );
    let what = summary(&p, &solved, &e);
    let (s, g) = (&e.structure, &e.placed.geometry);
    assert_eq!(s.symbol_texts.keys().collect::<Vec<_>>(), s.labels.keys().collect::<Vec<_>>(), "{what}");
    let mut apart = 0;
    for (&k, turns) in &s.symbol_texts {
        assert_eq!(turns.len(), Orient::ALL.len(), "{what}");
        for (i, (texts, joined)) in turns.iter().zip(&s.labels[&k]).enumerate() {
            let join = texts
                .iter()
                .cloned()
                .reduce(|a, b| {
                    [
                        a[0].clone().min(b[0].clone()),
                        a[1].clone().min(b[1].clone()),
                        a[2].clone().max(b[2].clone()),
                        a[3].clone().max(b[3].clone()),
                    ]
                })
                .unwrap_or_else(|| panic!("{} has no texts in orientation {i}: {what}", p.objects[k].label));
            assert_eq!(&join, joined, "{} in orientation {i}: {what}", p.objects[k].label);
        }
        let (each, one) = (s.text_offsets_each(&p, g, k), s.text_offsets(&p, g, k));
        let turn = usize::from(crate::orient::index(g.orient[k]));
        let n = turns[turn].len();
        assert_eq!((each.len(), &each[..n], &each[n..]), (one.len() - 1 + n, &turns[turn][..], &one[1..]), "{what}");
        apart += usize::from(n > 1);
    }
    assert!(apart > 0, "no symbol with two texts or more: {what}");
}

/// The stubs of the fill of the standard package (`$GROUND_STUB`, `$SUPPLY_STUB`, 10.5) hang from
/// their pins: the grounds below theirs on M2, the supplies above theirs on M1, not as elements of
/// their own; with the currents of the stage (15.2), the current direction is in force, and the
/// current depth puts the PMOS above the NMOS, each upright (the review of the solver's drawings of
/// 0.3, 2026-10-24: every ground was an element of the bottom row, and the transistors lay any way).
#[test]
fn the_stubs_of_the_fill_hang_from_their_pins() {
    let cx = Cx::default();
    let text = stage().replace(
        "&vdd @ADD-TO $SUPPLY_NET_SET;",
        "&vdd @ADD-TO $SUPPLY_NET_SET; {#M1:s #M2:d} @CURRENT(\"in\"); {#M1:d #M2:s} @CURRENT(\"out\");",
    );
    let (p, solved, e) = solve_text(cx, &text);
    let what = summary(&p, &solved, &e);
    let s = &e.structure;
    let [m1, m2] = ["#M1", "#M2"].map(|l| object(&p, l));
    assert!(!solved.report.inert_objectives.iter().any(|i| i.starts_with("current_direction")), "{what}");
    let stubs: Vec<usize> = (0..s.objects.len()).filter(|&k| s.objects[k].stub.is_some()).collect();
    assert!(stubs.len() >= 2, "{what}");
    for &k in &stubs {
        let stub = s.objects[k].stub.as_ref().unwrap();
        assert!(stub.host.0 == m1 || stub.host.0 == m2, "{what}");
        // the supply is on M1 only, the ground on M2 only
        assert_eq!(stub.rise.is_positive(), stub.host.0 == m1, "{}: {what}", p.objects[k].label);
    }
    assert!(stubs.iter().any(|&k| s.objects[k].stub.as_ref().unwrap().host.0 == m2), "{what}");
    assert_eq!(s.elements, vec![m1, m2], "{what}");
    let depth = s.depth.as_ref().unwrap_or_else(|| panic!("no current depth: {what}"));
    assert_eq!((depth[m1], depth[m2]), (Some(0), Some(1)), "{what}");
    let at = &e.placed.origins;
    assert!(at[m1][1] > at[m2][1], "{what}");
    // each source towards its rail: the PMOS's up, the NMOS's down
    let pin = |k: usize, terminal: &str| {
        let i = s.pins(k).iter().position(|q| q.terminals.iter().any(|t| t == terminal)).unwrap();
        s.pin_at(at, &e.placed.geometry.orient, k, i).unwrap()
    };
    assert!(pin(m1, "s")[1] > pin(m1, "d")[1] && pin(m2, "s")[1] < pin(m2, "d")[1], "{what}");
}

#[test]
fn fixed_rotation_text_boxes_move_the_anchor_without_turning_the_extent() {
    use rnl_runtime::problem::{Filler, TextInfo};
    for rotate in [0.0, 90.0, 180.0, 270.0] {
        let text = TextInfo {
            attach: Filler::Other(String::new()),
            key: None,
            lines: rnl_runtime::markup::parse("asymmetric ink"),
            halign: "end".into(),
            valign: "top".into(),
            rotate,
            fix_rotate: true,
            upright: true,
            baseline_mirrors: false,
            column_position: None,
            style: Vec::new(),
        };
        for turn in Orient::ALL {
            let at = turn.apply((2.0, 3.0));
            let want =
                crate::structure::text_box(&text, &(from_f64(at.0).unwrap(), from_f64(at.1).unwrap()), Orient::R0);
            let got = crate::structure::text_box(&text, &(int(2), int(3)), turn);
            assert_eq!(got, want, "{turn:?} rotate={rotate}");
        }
    }
}

#[test]
fn mirrored_baselines_use_the_same_box_side_in_the_solver() {
    use rnl_runtime::problem::{Filler, TextInfo};
    let mut text = TextInfo {
        attach: Filler::Other(String::new()),
        key: None,
        lines: rnl_runtime::markup::parse("ABC"),
        halign: "start".into(),
        valign: "baseline".into(),
        rotate: 0.0,
        fix_rotate: false,
        upright: true,
        baseline_mirrors: true,
        column_position: None,
        style: Vec::new(),
    };
    let upright = crate::structure::text_box(&text, &(int(0), int(0)), Orient::R0).unwrap();
    let reflected = crate::structure::text_box(&text, &(int(0), int(0)), Orient::MX).unwrap();
    assert!(&upright[1] + &upright[3] > int(0));
    assert!(&reflected[1] + &reflected[3] < int(0));
    assert_eq!(&upright[2] - &upright[0], &reflected[2] - &reflected[0]);
    text.baseline_mirrors = false;
    // Released files retain their own glyph-height collision estimate; modern text
    // uses the complete transformed font box. Compare the legacy orientations to
    // each other so this still verifies that legacy baselines do not flip sides.
    let legacy_upright = crate::structure::text_box(&text, &(int(0), int(0)), Orient::R0).unwrap();
    assert_eq!(crate::structure::text_box(&text, &(int(0), int(0)), Orient::MX).unwrap(), legacy_upright);
}

#[test]
fn modern_fixed_text_boxes_follow_the_owner_side() {
    use rnl_runtime::problem::{Filler, TextInfo};
    let text = TextInfo {
        attach: Filler::Other(String::new()),
        key: None,
        lines: rnl_runtime::markup::parse("outside"),
        halign: "middle".into(),
        valign: "bottom".into(),
        rotate: 0.0,
        fix_rotate: true,
        upright: true,
        baseline_mirrors: true,
        column_position: None,
        style: Vec::new(),
    };
    for (turn, h, v) in [
        (Orient::R0, "middle", "bottom"),
        (Orient::R90, "end", "middle"),
        (Orient::R180, "middle", "top"),
        (Orient::R270, "start", "middle"),
        (Orient::MY, "middle", "bottom"),
        (Orient::MX, "middle", "top"),
        (Orient::MYR90, "end", "middle"),
        (Orient::MXR90, "start", "middle"),
    ] {
        let mut control = text.clone();
        control.halign = h.into();
        control.valign = v.into();
        let at = turn.apply((2.0, 3.0));
        let expected =
            crate::structure::text_box(&control, &(from_f64(at.0).unwrap(), from_f64(at.1).unwrap()), Orient::R0);
        let actual = crate::structure::text_box(&text, &(int(2), int(3)), turn);
        assert_eq!(actual, expected, "{turn:?}");
    }
}

#[test]
fn modern_fixed_quarter_turn_mirrors_the_box_in_scene_axes() {
    use rnl_runtime::problem::{Filler, TextInfo};
    let text = TextInfo {
        attach: Filler::Other(String::new()),
        key: None,
        lines: rnl_runtime::markup::parse("side"),
        halign: "middle".into(),
        valign: "bottom".into(),
        rotate: 90.0,
        fix_rotate: true,
        upright: true,
        baseline_mirrors: true,
        column_position: None,
        style: Vec::new(),
    };
    let mut control = text.clone();
    control.valign = "top".into();
    assert_eq!(
        crate::structure::text_box(&text, &(int(0), int(2)), Orient::MY),
        crate::structure::text_box(&control, &(int(0), int(2)), Orient::R0),
    );
}
