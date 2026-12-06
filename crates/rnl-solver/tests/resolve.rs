//! The resolution of 8.5 on documents read from files: the cases written for the solver
//! (`tests/integration/solver`, T2b and T4) and every case of the conformance corpus
//! (`tests/conformance/cases-0.4/from-0.2`). Each level is read as a solver reads it
//! (`Options::solver()`, the records of the solver left out, 2.8) and resolved; then:
//!
//! - every fact is kept or discarded, once: none contradicts itself (the draft 0.3, 8.5);
//! - every fact kept holds where the witness puts the objects, checked as a viewer checks a
//!   constraint (14.1–14.5, 14.9), in `f64` with the tolerance (11.7);
//! - each fact discarded has all its minimal conflict groups (the draft 0.3, 8.5), but a fact of
//!   priority low, which has its first only unless its hints are asked for (8.5, 7.6), and each
//!   group is made of facts kept before its fact, conflicts with it, and is minimal: the level with
//!   only those facts and the fact discarded discards it again, and without any one of them keeps
//!   them all; the hints by statement are those of the groups of the facts whose hints are given;
//! - a second run gives the same, and the placement of `solve` has no NaN.
//!
//! T4 has a reference resolution (the brief of the solver brainstorm): exactly three facts are
//! discarded, `{#M6 #M7} @ALIGN("x")`, the ALIGN y that the `$MIRROR_PAIR` of M1 and M2 expands
//! to, and the low `{#VIP #VIN} @ALIGN("y")`, each with one minimal group, and the statements of
//! those groups are those of lines 37 to 40 of the file, line 40 only with the hints of the facts
//! of priority low. Corpus 03 discards a low ORDER whose groups cost millions of nodes: by default
//! they are not sought.
//!
//! The solver itself does no file I/O; these tests read the files with `std`.

use std::path::{Path, PathBuf};

use rnl_runtime::geom::Orient;
use rnl_runtime::interp::obj::Priority;
use rnl_runtime::problem::*;
use rnl_runtime::source::Provider;
use rnl_runtime::Options;
use rnl_solver::{resolve, solve, Discarded, Resolved, SolverOptions, Statement};

/// Files from the disk, as the CLI reads them.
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

fn problems(path: &Path) -> Vec<LevelProblem> {
    let entry = path.to_string_lossy().replace('\\', "/");
    rnl_view::interpret(&entry, None, &Files, &Options::solver()).unwrap_or_else(|e| panic!("{entry}: {e}")).problems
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

/// The facts a fact may hold as: an ORIENT or ORIENT-RELATION written with a list holds with any
/// orientation of it ([`LevelProblem::orient_lists`]), which its kind gives the first of.
fn alternatives(p: &LevelProblem, k: usize) -> Vec<FactKind> {
    let kind = &p.facts[k].kind;
    let Some((_, codes)) = p.orient_lists.iter().find(|(i, _)| *i == k) else {
        return vec![kind.clone()];
    };
    codes
        .iter()
        .map(|&c| match kind {
            FactKind::Orient { object, .. } => FactKind::Orient { object: *object, code: c },
            FactKind::OrientRelation { from, to, .. } => {
                FactKind::OrientRelation { relation: c, from: from.clone(), to: to.clone() }
            }
            other => other.clone(),
        })
        .collect()
}

/// Whether the witness satisfies a fact, as a viewer checks a constraint: in `f64`, a difference
/// within `tol` counting as none (11.7).
fn holds(p: &LevelProblem, r: &Resolved, kind: &FactKind, tol: f64) -> bool {
    let at = |m: &PointRef, axis: Axis| {
        let (x, y) = r.point(p, m).unwrap_or_else(|| panic!("no point for {m:?}"));
        if axis == Axis::X {
            x
        } else {
            y
        }
    };
    let ori = |k: usize| r.orientation(k).unwrap_or(Orient::R0);
    match kind {
        FactKind::Place { at: m, axis, value } => (at(m, *axis) - value).abs() <= tol,
        FactKind::PointCoordinate { point, axis, value } => (at(&PointRef::Origin(*point), *axis) - value).abs() <= tol,
        FactKind::Offset { text, from, axis, value } => {
            (at(&PointRef::Origin(*text), *axis) - at(from, *axis) - value).abs() <= tol
        }
        FactKind::Orient { object, code } => ori(*object) == *code,
        FactKind::PinOrient { pin, codes } => pin.faces(ori(pin.object), codes),
        FactKind::PinOrientRelation { from, to, relations } => {
            from.relates(ori(from.object), *to, ori(to.object), relations)
        }
        FactKind::OrientRelation { relation, from, to } => {
            let (Some(a), Some(b)) = (from.first(), to.first()) else { return true };
            from.iter().all(|k| ori(*k) == ori(*a))
                && to.iter().all(|k| ori(*k) == ori(*b))
                && ori(*b) == ori(*a).then(*relation)
        }
        FactKind::Align { axis, members } => {
            let v: Vec<f64> = members.iter().map(|m| at(m, *axis)).collect();
            v.iter().all(|x| (x - v[0]).abs() <= tol)
        }
        FactKind::Table { axis, rows } => rows.orders(*axis).iter().all(|(axis, from, to)| {
            let gap = if *axis == Axis::X { at(to, *axis) - at(from, *axis) } else { at(from, *axis) - at(to, *axis) };
            gap >= 1.0 - tol
        }),
        FactKind::Order { axis, sense, members } => {
            let v: Vec<f64> = members.iter().map(|m| at(m, *axis)).collect();
            let inc = v.windows(2).all(|w| w[1] - w[0] >= 1.0 - tol);
            let dec = v.windows(2).all(|w| w[0] - w[1] >= 1.0 - tol);
            match sense {
                Sense::Increasing => inc,
                Sense::Decreasing => dec,
                Sense::Either => inc || dec,
            }
        }
        FactKind::Distribute { axis, members, .. } => {
            let v: Vec<f64> = members.iter().map(|m| at(m, *axis)).collect();
            v.len() < 3 || v.windows(2).all(|w| ((w[1] - w[0]) - (v[1] - v[0])).abs() <= tol)
        }
        FactKind::Distance { axis, sense, min, max, from, to } => {
            let extent = |ms: &[PointRef]| {
                let v: Vec<f64> = ms.iter().map(|m| at(m, *axis)).collect();
                (v.iter().cloned().fold(f64::MAX, f64::min), v.iter().cloned().fold(f64::MIN, f64::max))
            };
            if from.is_empty() || to.is_empty() {
                return true;
            }
            let (a, b) = (extent(from), extent(to));
            let d = match sense {
                Sense::Increasing => b.0 - a.1,
                Sense::Decreasing => a.0 - b.1,
                Sense::Either => (b.0 - a.1).max(a.0 - b.1),
            };
            min.is_none_or(|m| d >= m - tol) && max.is_none_or(|m| d <= m + tol)
        }
    }
}

/// The level with only some of its facts, in the order given, and what refers to a fact by its
/// index numbered as they are: the lists of codes of an ORIENT go with their facts, and a slot
/// that a fact fixes is fixed, as the problem gives it, by the first of these facts that writes
/// that coordinate of the object or its orientation, or is free.
fn with_facts(p: &LevelProblem, facts: &[usize]) -> LevelProblem {
    let mut q = LevelProblem { facts: facts.iter().map(|&f| p.facts[f].clone()).collect(), ..p.clone() };
    q.orient_lists = facts
        .iter()
        .enumerate()
        .filter_map(|(i, &f)| p.orient_lists.iter().find(|(g, _)| *g == f).map(|(_, codes)| (i, codes.clone())))
        .collect();
    let coord = |k: usize, axis: Axis| {
        q.facts.iter().enumerate().find_map(|(i, f)| match f.kind {
            FactKind::Place { at: PointRef::Origin(o), axis: a, value }
            | FactKind::PointCoordinate { point: o, axis: a, value }
                if o == k && a == axis =>
            {
                Some(Slot::Fixed { value, fact: i })
            }
            _ => None,
        })
    };
    let orient = |k: usize| {
        q.facts.iter().enumerate().find_map(|(i, f)| match f.kind {
            FactKind::Orient { object, code } if object == k => Some(OrientSlot::Fixed { code, fact: i }),
            _ => None,
        })
    };
    let refixed = |k: usize, axis: Axis, slot: &Slot| match slot {
        Slot::Fixed { .. } => coord(k, axis).unwrap_or(Slot::Free),
        Slot::Free => Slot::Free,
    };
    let objects: Vec<ProblemObject> = q
        .objects
        .iter()
        .enumerate()
        .map(|(k, o)| {
            let mut o = o.clone();
            match &mut o.position {
                Position::Own { x, y } => {
                    *x = refixed(k, Axis::X, x);
                    *y = refixed(k, Axis::Y, y);
                }
                Position::InSymbol { replaced: Some((axis, slot)), .. } => *slot = refixed(k, *axis, slot),
                Position::InSymbol { replaced: None, .. } | Position::At(_) => {}
            }
            if let Some(OrientSlot::Fixed { .. }) = o.orient {
                o.orient = Some(orient(k).unwrap_or(OrientSlot::Free));
            }
            o
        })
        .collect();
    q.objects = objects;
    q
}

/// Resolves a level and checks everything the module says.
fn check_level(file: &str, p: &LevelProblem) -> Resolved {
    check_with(file, p, &SolverOptions::without_time_limit())
}

/// Resolves a level with some options and checks everything the module says.
fn check_with(file: &str, p: &LevelProblem, options: &SolverOptions) -> Resolved {
    let options = options.clone();
    let r = resolve(p, &options);
    let what = format!("{file} / {}", p.title);
    let mut all: Vec<usize> = r.kept.iter().copied().chain(r.discarded.iter().map(|d| d.fact)).collect();
    all.sort_unstable();
    assert_eq!(all, (0..p.facts.len()).collect::<Vec<_>>(), "{what}");
    // no fact of the cases contradicts itself (the draft 0.3, 8.5)
    assert!(r.failed.is_empty() && r.errors.is_empty(), "{what}: {:?}", r.errors);
    // the witness is exact; converting it to f64 may cross the edge of the tolerance by rounding
    let tol = options.tolerance + 1e-9;
    for &f in &r.kept {
        let held = alternatives(p, f).iter().any(|kind| holds(p, &r, kind, tol));
        assert!(held, "{what}: fact {f} kept but violated: {:?}", p.facts[f]);
    }
    // a fact of priority low has its first group only, unless its hints are asked for (8.5, 7.6)
    let hinted = |d: &Discarded| options.hints_for_low || p.facts[d.fact].priority != Priority::Low;
    for d in &r.discarded {
        if hinted(d) {
            assert!(!d.undecided && d.complete && !d.groups.is_empty(), "{what}: {d:?}");
        } else {
            assert!(!d.undecided && !d.complete && d.groups.len() == 1, "{what}: {d:?}");
        }
        assert!(d.groups.windows(2).all(|w| w[0] < w[1]), "{what}: {d:?} not sorted");
        for group in &d.groups {
            assert!(group.windows(2).all(|w| w[0] < w[1]), "{what}: {d:?} not sorted");
            assert!(group.iter().all(|c| *c < d.fact && r.kept.contains(c)), "{what}: {d:?}");
            let set: Vec<usize> = group.iter().copied().chain([d.fact]).collect();
            let sub = resolve(&with_facts(p, &set), &options);
            assert_eq!(sub.kept.len(), set.len() - 1, "{what}: {group:?} of {d:?} does not conflict alone: {sub:?}");
            for c in group {
                let rest: Vec<usize> = set.iter().copied().filter(|x| x != c).collect();
                let sub = resolve(&with_facts(p, &rest), &options);
                assert!(sub.discarded.is_empty(), "{what}: {group:?} of {d:?} is not minimal without {c}");
            }
        }
    }
    // and a note says so
    let noted = r.notes.iter().any(|n| n.contains(" are listed only with --report "));
    assert_eq!(noted, r.discarded.iter().any(|d| !hinted(d)), "{what}: {:?}", r.notes);
    // the hints by statement: each statement of a fact in a group, with the facts discarded
    // because of it
    let mut named: Vec<(usize, usize)> = Vec::new();
    for (s, hint) in &r.statements {
        for &k in &hint.facts {
            assert_eq!(&Statement::of(p, k), s, "{what}");
            for &f in &hint.discarded {
                if r.discarded.iter().any(|d| d.fact == f && d.in_groups().contains(&k)) {
                    named.push((k, f));
                }
            }
        }
    }
    named.sort_unstable();
    let mut pairs: Vec<(usize, usize)> = r
        .discarded
        .iter()
        .filter(|d| hinted(d))
        .flat_map(|d| d.in_groups().into_iter().map(move |k| (k, d.fact)))
        .collect();
    pairs.sort_unstable();
    assert_eq!(named, pairs, "{what}: {:?}", r.statements);
    assert_eq!(r, resolve(p, &options), "{what}: not deterministic");
    // a level of 0.4 within a fixed work: its lines layout searches on as long as nothing stops it;
    // with no safety limit, which a debug build on a slow machine may reach before the work
    let solved = if p.version == "0.4" {
        let within = SolverOptions {
            run_limit: Some(rnl_solver::RunLimit::Work(rnl_solver::TEST_WORK)),
            safety_seconds: None,
            ..options.clone()
        };
        solve(p, &within)
    } else {
        solve(p, &options)
    };
    assert_eq!(solved.report.kept, r.kept);
    for pl in &solved.solution.placements {
        if let Some((x, y)) = pl.at() {
            assert!(x.is_finite() && y.is_finite(), "{what}: {pl:?}");
        }
    }
    r
}

fn summary(p: &LevelProblem, r: &Resolved) -> String {
    let d: Vec<String> =
        r.discarded.iter().map(|d| format!("{} {} ⟂ {:?}", d.fact, p.facts[d.fact].label, d.groups)).collect();
    format!(
        "{}: {} facts, kept {}, discarded [{}], {} nodes, {} pivots",
        p.title,
        p.facts.len(),
        r.kept.len(),
        d.join("; "),
        r.work.resolve_nodes,
        r.work.pivots
    )
}

#[test]
fn every_case_of_the_solver_resolves() {
    let files = netlists("tests/integration/solver", "T");
    assert!(files.len() >= 2, "{files:?}");
    for f in files {
        for p in problems(&f) {
            let r = check_level(&f.to_string_lossy(), &p);
            eprintln!("{}", summary(&p, &r));
        }
    }
}

/// [`with_facts`] gives a level with all its facts as the problem has it, and with some of them,
/// lists and slots that name the facts kept by their new index: the groups checked above resolve
/// the facts they name, not others whose index those took.
#[test]
fn a_level_with_some_of_its_facts_numbers_what_names_them_anew() {
    let mut files = netlists("tests/integration/solver", "T");
    files.extend(netlists("tests/integration/solver-0.4", ""));
    files.extend(netlists("tests/conformance/cases-0.4/from-0.2", ""));
    let (mut lists, mut slots) = (0, 0);
    for f in files {
        for p in problems(&f) {
            let what = format!("{} / {}", f.to_string_lossy(), p.title);
            let all: Vec<usize> = (0..p.facts.len()).collect();
            assert_eq!(with_facts(&p, &all), p, "{what}");
            // without the first fact, and without every other one
            for rest in [all.iter().copied().skip(1).collect::<Vec<_>>(), all.iter().copied().step_by(2).collect()] {
                let q = with_facts(&p, &rest);
                for (i, codes) in &q.orient_lists {
                    assert!(p.orient_lists.contains(&(rest[*i], codes.clone())), "{what}");
                    lists += 1;
                }
                let listed = p.orient_lists.iter().filter(|(f, _)| rest.contains(f)).count();
                assert_eq!(q.orient_lists.len(), listed, "{what}");
                for (k, o) in q.objects.iter().enumerate() {
                    let mut fixed: Vec<(Axis, &Slot)> = Vec::new();
                    match &o.position {
                        Position::Own { x, y } => fixed.extend([(Axis::X, x), (Axis::Y, y)]),
                        Position::InSymbol { replaced: Some((axis, slot)), .. } => fixed.push((*axis, slot)),
                        _ => {}
                    }
                    for (axis, slot) in fixed {
                        if let Slot::Fixed { value, fact } = slot {
                            let writes = match q.facts[*fact].kind {
                                FactKind::Place { at: PointRef::Origin(j), axis: a, value: v }
                                | FactKind::PointCoordinate { point: j, axis: a, value: v } => {
                                    (j, a, v) == (k, axis, *value)
                                }
                                _ => false,
                            };
                            assert!(writes, "{what}: {} on {axis:?} by {:?}", o.label, q.facts[*fact]);
                            slots += 1;
                        }
                    }
                    if let Some(OrientSlot::Fixed { code, fact }) = &o.orient {
                        let writes = matches!(q.facts[*fact].kind, FactKind::Orient { object, code: c } if object == k && c == *code);
                        assert!(writes, "{what}: {} by {:?}", o.label, q.facts[*fact]);
                        slots += 1;
                    }
                }
            }
        }
    }
    assert!(lists > 0 && slots > 0, "{lists} lists, {slots} slots");
}

#[test]
fn every_case_of_the_corpus_resolves() {
    let files = netlists("tests/conformance/cases-0.4/from-0.2", "");
    assert!(files.len() >= 20, "{files:?}");
    for f in files {
        for p in problems(&f) {
            let r = check_level(&f.to_string_lossy(), &p);
            eprintln!("{}", summary(&p, &r));
        }
    }
}

#[test]
fn the_groups_of_the_low_fact_of_corpus_03_are_not_sought_by_default() {
    // corpus 03 discards one fact of priority low, the DISTRIBUTE of a structure of the standard
    // series. Its hints may be left out (8.5; 7.6): by default the resolution of the level costs a
    // few hundred nodes, as before every group was sought
    let ps = problems(&repo().join("tests/conformance/cases-0.4/from-0.2/03-five-transistor-ota.sp"));
    let p = &ps[0];
    let r = check_level("03", p);
    let low: Vec<&Discarded> = r.discarded.iter().filter(|d| p.facts[d.fact].priority == Priority::Low).collect();
    assert_eq!(low.len(), 1, "{}", summary(p, &r));
    assert!(matches!(p.facts[low[0].fact].kind, FactKind::Distribute { .. }), "{:?}", p.facts[low[0].fact]);
    assert!(r.work.resolve_nodes < 10_000, "{}", summary(p, &r));
}

#[test]
fn with_its_hints_asked_for_the_low_fact_of_corpus_03_keeps_what_it_kept() {
    // the enumeration of the minimal groups on the one large case of the corpus, which `rnl solve
    // --report` runs (hints_for_low): in 0.4 the resolution seeks the other groups with as much
    // work again as it took itself, within which the groups of 03 are not all found; the facts
    // kept are those kept without the hints, which give the same first group (8.5)
    let ps = problems(&repo().join("tests/conformance/cases-0.4/from-0.2/03-five-transistor-ota.sp"));
    let p = &ps[0];
    let r = resolve(p, &SolverOptions { hints_for_low: true, ..SolverOptions::without_time_limit() });
    let low: Vec<&Discarded> = r.discarded.iter().filter(|d| p.facts[d.fact].priority == Priority::Low).collect();
    assert_eq!(low.len(), 1, "{}", summary(p, &r));
    assert!(matches!(p.facts[low[0].fact].kind, FactKind::Distribute { .. }), "{:?}", p.facts[low[0].fact]);
    let first = resolve(p, &SolverOptions::without_time_limit());
    assert_eq!(r.kept, first.kept);
    let d = first.discarded.iter().find(|d| d.fact == low[0].fact).unwrap();
    assert_eq!(d.groups.first(), low[0].groups.first());
    assert!(!d.complete);
}

fn object(p: &LevelProblem, label: &str) -> usize {
    p.objects.iter().position(|o| o.label == label).unwrap_or_else(|| panic!("no object {label}"))
}

#[test]
fn t4_resolves_as_the_reference_says() {
    let ps = problems(&repo().join("tests/integration/solver/T4-miller-conflicts.sp"));
    assert_eq!(ps.len(), 1);
    let p = &ps[0];
    let r = check_level("T4", p);
    let origin = |label: &str| PointRef::Origin(object(p, label));
    let find = |what: &str, pred: &dyn Fn(&ProblemFact) -> bool| -> usize {
        let found: Vec<usize> = (0..p.facts.len()).filter(|&f| pred(&p.facts[f])).collect();
        assert_eq!(found.len(), 1, "{what}: {found:?}");
        found[0]
    };
    let align = |axis: Axis, members: Vec<PointRef>| FactKind::Align { axis, members };
    // {#M6 #M7} @ALIGN("x")
    let m6_m7 = find("ALIGN x of M6 and M7", &|f| f.kind == align(Axis::X, vec![origin("#M6"), origin("#M7")]));
    // {#M1 #M2} @ALIGN("y"), of priority normal, and the low ALIGN y of the $MIRRORED_LAYOUT of M1
    // and M2 about M5, of the two and the usage's own point
    let mirror = find("ALIGN y of M1 and M2", &|f| {
        f.kind == align(Axis::Y, vec![origin("#M1"), origin("#M2")]) && f.priority == Priority::Normal
    });
    let layout = find("low ALIGN y of the mirrored layout of M1 and M2", &|f| {
        matches!(&f.kind, FactKind::Align { axis: Axis::Y, members }
            if members.len() == 3 && members[..2] == [origin("#M1"), origin("#M2")])
            && f.chain.iter().any(|&u| p.usages[u].definition == "$MIRRORED_LAYOUT")
    });
    // {#VIP #VIN} @ALIGN("y", priority="low")
    let inputs = find("low ALIGN y of VIP and VIN", &|f| {
        f.kind == align(Axis::Y, vec![origin("#VIP"), origin("#VIN")]) && f.priority == Priority::Low
    });
    let discarded: Vec<usize> = r.discarded.iter().map(|d| d.fact).collect();
    let mut expected = vec![m6_m7, mirror, inputs, layout];
    expected.sort_unstable();
    assert_eq!(discarded, expected, "{}", summary(p, &r));
    // and what each conflicts with: one minimal group each, every group it has (the draft 0.3, 8.5)
    let groups = |f: usize| r.discarded.iter().find(|d| d.fact == f).unwrap().groups.clone();
    let distance_m6_m7 = find("DISTANCE x of M6 and M7", &|f| {
        matches!(&f.kind, FactKind::Distance { axis: Axis::X, sense: Sense::Increasing, min: Some(m), from, to, .. }
            if *m == 2.0 && *from == vec![origin("#M6")] && *to == vec![origin("#M7")])
    });
    assert_eq!(groups(m6_m7), [vec![distance_m6_m7]]);
    let place = |label: &str, value: f64| {
        find("PLACE y", &|f| f.kind == FactKind::Place { at: origin(label), axis: Axis::Y, value })
    };
    let (m1_y, m2_y) = (place("#M1", 0.0), place("#M2", 3.0));
    assert_eq!(groups(mirror), [vec![m1_y, m2_y]]);
    assert_eq!(groups(layout), [vec![m1_y, m2_y]]);
    let vip_vin = find("DISTANCE y of VIP and VIN", &|f| {
        matches!(&f.kind, FactKind::Distance { axis: Axis::Y, sense: Sense::Increasing, min: Some(a), max: Some(b), .. }
            if *a == 6.0 && *b == 6.0)
    });
    assert_eq!(groups(inputs), [vec![vip_vin]]);
    // the hints by statement name the statements of lines 48 to 51 of the file, each with the facts
    // discarded because of it; the low facts only with the hints of the facts of priority low, and
    // line 51, which only a low fact loses, only then (8.5, 7.6)
    let hints = |r: &Resolved| -> Vec<(String, u32, Vec<usize>, Vec<usize>)> {
        r.statements
            .iter()
            .map(|(s, h)| {
                let file = s.file.rsplit('/').next().unwrap_or_default().to_string();
                (file, s.line, h.facts.clone(), h.discarded.clone())
            })
            .collect()
    };
    let at = |line: u32, fact: usize, discarded: &[usize]| {
        ("T4-miller-conflicts.sp".to_string(), line, vec![fact], discarded.to_vec())
    };
    assert_eq!(hints(&r), [at(48, m1_y, &[mirror]), at(49, m2_y, &[mirror]), at(50, distance_m6_m7, &[m6_m7])]);
    assert!(r.statements.keys().all(|s| s.chain.is_empty() && s.point.is_none()), "{:?}", r.statements);
    // by default the low facts have their first group, which is all they have, without knowing it,
    // and a note says why; with their hints asked for, the lists are known to be complete, and line
    // 51 is named; nothing else changes
    for low in [inputs, layout] {
        let low = r.discarded.iter().find(|d| d.fact == low).unwrap();
        assert!(!low.complete, "{low:?}");
    }
    let (first, second) = (inputs.min(layout), inputs.max(layout));
    let note = format!("[{first}] and [{second}] have their first group only, and are in no hint by statement");
    assert!(
        r.notes.iter().any(|n| n.contains(" are listed only with --report ") && n.ends_with(&note)),
        "{:?}",
        r.notes
    );
    let all = check_with("T4", p, &SolverOptions { hints_for_low: true, ..SolverOptions::without_time_limit() });
    assert!(all.discarded.iter().all(|d| d.complete), "{:?}", all.discarded);
    let same = |r: &Resolved| r.discarded.iter().map(|d| (d.fact, d.groups.clone())).collect::<Vec<_>>();
    assert_eq!(same(&all), same(&r));
    let mut both = vec![mirror, layout];
    both.sort_unstable();
    assert_eq!(
        hints(&all),
        [at(48, m1_y, &both), at(49, m2_y, &both), at(50, distance_m6_m7, &[m6_m7]), at(51, vip_vin, &[inputs])]
    );
    assert!(all.notes.is_empty(), "{:?}", all.notes);
    assert_eq!((&all.kept, all.position(object(p, "#M2"))), (&r.kept, r.position(object(p, "#M2"))));
    // the rest is kept: the witness has M1 at the origin, M2 at y = 3, mirrored
    let (m1, m2) = (object(p, "#M1"), object(p, "#M2"));
    assert_eq!(r.position(m1), Some((0.0, 0.0)));
    assert_eq!(r.position(m2).map(|(_, y)| y), Some(3.0));
    assert_eq!(r.orientation(m2), r.orientation(m1).map(|o| o.then(Orient::MY)));
}
