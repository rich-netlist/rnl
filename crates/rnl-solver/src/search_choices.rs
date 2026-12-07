//! Search coordinates for authored orientation alternatives. These classes describe a
//! candidate, not the facts: placement always retains the original full predicates.

use crate::budget::Cx;
use crate::model::OrientEffect;
use crate::orient::OrientClasses;
use crate::structure::{FreeClass, Structure};
use rnl_runtime::geom::Orient;
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Way {
    pub fact: usize,
    pub count: usize,
    pub taken: usize,
}

/// An absolute pin-direction predicate restricts one object's orientation. Expose its
/// equivalent finite alternatives to layout search without rewriting the retained fact.
fn absolute_pin_codes(effect: &OrientEffect) -> Option<(usize, Vec<Orient>)> {
    let OrientEffect::Pins { from, to: None, .. } = effect else { return None };
    Some((from.object, Orient::ALL.into_iter().filter(|&o| effect.predicate_holds(|_| o)).collect()))
}

/// Choose one authored alternative as a search preference, leaving the original unit intact.
pub(crate) fn effect(effect: &OrientEffect, value: usize) -> OrientEffect {
    if let Some((object, codes)) = absolute_pin_codes(effect) {
        return codes.get(value).map_or(OrientEffect::None, |&code| OrientEffect::Fix { object, code });
    }
    match effect {
        OrientEffect::FixOneOf { object, codes } => {
            codes.get(value).map_or(OrientEffect::None, |code| OrientEffect::Fix { object: *object, code: *code })
        }
        OrientEffect::RelateOneOf { from, to, relations } => {
            relations.get(value).map_or(OrientEffect::None, |relation| OrientEffect::Relate {
                from: from.clone(),
                to: to.clone(),
                relation: *relation,
            })
        }
        _ => OrientEffect::None,
    }
}

pub(crate) fn take(classes: &mut OrientClasses, effect: &OrientEffect, fact: usize) -> Result<(), Vec<usize>> {
    match effect {
        OrientEffect::Fix { object, code } => classes.fix(*object, *code, fact),
        OrientEffect::Relate { from, to, relation } => {
            if from.is_empty() || to.is_empty() {
                return Ok(());
            }
            for side in [from, to] {
                for pair in side.windows(2) {
                    classes.relate(pair[0], pair[1], Orient::R0, fact)?;
                }
            }
            if let (Some(a), Some(b)) = (from.first(), to.first()) {
                classes.relate(*a, *b, *relation, fact)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// The candidate's classes in fact order. Set-to-set lists retain each pair's witnessed
/// relation; their alternatives remain predicates in the placement resolver.
pub(crate) fn classes(s: &Structure, ways: &[Way], values: &[usize]) -> Option<OrientClasses> {
    classes_of(s, ways, values)
}

fn classes_of(s: &Structure, ways: &[Way], values: &[usize]) -> Option<OrientClasses> {
    let mut classes = OrientClasses::new(s.objects.len());
    for &f in &s.kept {
        let original = &s.model.units[f].orient;
        if let Some((i, w)) = ways.iter().enumerate().find(|(_, w)| w.fact == f) {
            take(&mut classes, &effect(original, values.get(i).copied().unwrap_or(w.taken)), f).ok()?;
            continue;
        }
        if absolute_pin_codes(original).is_some() {
            continue;
        }
        match original {
            OrientEffect::FixOneOf { .. } => {}
            OrientEffect::RelateOneOf { from, to, relations } => {
                for &a in from {
                    for &b in to {
                        let relation =
                            relations.iter().find(|r| s.witness.orient[a].then(**r) == s.witness.orient[b])?;
                        classes.relate(a, b, *relation, f).ok()?;
                    }
                }
            }
            _ => take(&mut classes, original, f).ok()?,
        }
    }
    Some(classes)
}

/// The ways as given where the kept facts allow them. A way they rule out, such as the
/// alternative of a listed orientation that a fixed orientation contradicts, has no classes
/// ([`classes`]): a candidate with it would be drawn as the witness has it, and a search could
/// list no orientation from it. Such ways go back to the witness's, and the others keep their
/// values as far as they agree.
pub(crate) fn consistent_ways(s: &Structure, ways: &[usize]) -> Vec<usize> {
    if classes(s, &s.open.ways, ways).is_some() {
        return ways.to_vec();
    }
    let mut out: Vec<usize> = s.open.ways.iter().map(|w| w.taken).collect();
    if classes(s, &s.open.ways, &out).is_none() {
        return ways.to_vec();
    }
    for (i, &v) in ways.iter().enumerate().take(out.len()) {
        let before = out[i];
        out[i] = v;
        if classes(s, &s.open.ways, &out).is_none() {
            out[i] = before;
        }
    }
    out
}

/// A private view for layout search. The model and its verified witness are unchanged.
pub(crate) fn for_layout(cx: Cx<'_>, s: &Structure, work: &mut crate::Work) -> Structure {
    let mut out = s.clone();
    if cx.stopped() {
        return out;
    }
    out.open.search_classes = true;
    let Some(classes) = classes(s, &[], &[]) else { return out };
    let mut by_root: BTreeMap<usize, Vec<(usize, Orient)>> = BTreeMap::new();
    for (k, o) in s.objects.iter().enumerate().filter(|(_, o)| o.oriented) {
        let _ = o;
        let (root, label) = classes.find(k);
        if classes.fixed(root).is_none() {
            by_root.entry(root).or_default().push((k, label));
        }
    }
    // an ORIENT list or an absolute pin direction on a member narrows the values of its class's
    // root, by the member's relation to the root that `relations` gives; a class one value is left
    // to is drawn as the witness has it, as a fixed one
    let free: std::collections::BTreeSet<usize> = by_root.keys().copied().collect();
    let narrow = |relations: &OrientClasses| {
        let mut allowed: BTreeMap<usize, Vec<Orient>> = BTreeMap::new();
        for &f in &s.kept {
            let original = &s.model.units[f].orient;
            let (object, codes) = match original {
                OrientEffect::FixOneOf { object, codes } => (*object, codes.clone()),
                _ => match absolute_pin_codes(original) {
                    Some(x) => x,
                    None => continue,
                },
            };
            let (root, _) = classes.find(object);
            if !free.contains(&root) {
                continue;
            }
            let ((_, to_object), (_, to_root)) = (relations.find(object), relations.find(root));
            let these: Vec<Orient> =
                codes.iter().map(|c| c.then(crate::orient::inverse(to_object)).then(to_root)).collect();
            let now = allowed.entry(root).or_insert_with(|| Orient::ALL.to_vec());
            now.retain(|v| these.contains(v));
        }
        allowed
    };
    let mut allowed = narrow(&classes);
    let narrowed = allowed.clone();
    out.open.classes = by_root
        .into_iter()
        .filter_map(|(root, members)| {
            let mut values = allowed.remove(&root).unwrap_or_else(|| Orient::ALL.to_vec());
            if values.len() <= 1 {
                return None;
            }
            let witness = s.witness.orient[root];
            values.sort_by_key(|v| *v != witness);
            Some(FreeClass { root, members, allowed: values })
        })
        .collect();
    out.open.rebuild_class_index(out.objects.len());
    out.open.ways = s
        .kept
        .iter()
        .filter_map(|&fact| {
            let (count, taken) = match &s.model.units[fact].orient {
                OrientEffect::RelateOneOf { from, to, relations } => {
                    let ([a], [b]) = (from.as_slice(), to.as_slice()) else { return None };
                    let ((ra, ga), (rb, gb)) = (classes.find(*a), classes.find(*b));
                    if ra != rb || classes.fixed(ra).is_some() {
                        return None;
                    }
                    (relations.len(), relations.iter().position(|v| ga.then(*v) == gb)?)
                }
                _ => return None,
            };
            Some(Way { fact, count, taken })
        })
        // a listed relation whose other values relate the members of a narrowed class otherwise
        // would let it take a value a list rules out: it is drawn as the witness relates it. One
        // that contradicts the others alone may agree with them changed with it, round a cycle of
        // relations: on a narrowed class it is drawn as the witness relates it too
        .filter(|w| {
            let narrowed_class = match &s.model.units[w.fact].orient {
                OrientEffect::RelateOneOf { from, .. } => narrowed.contains_key(&classes.find(from[0]).0),
                _ => false,
            };
            (0..w.count).filter(|&v| v != w.taken).all(|v| match classes_of(s, std::slice::from_ref(w), &[v]) {
                Some(c) => narrow(&c) == narrowed,
                None => !narrowed_class,
            })
        })
        .collect();
    // Fitting proofs refer to the original hard classes. A merged search class must be
    // checked as a whole by placement; reusing one member's proof would filter valid moves.
    out.fitting.clear();
    let (fitting, stopped) = crate::structure::fitting_values(cx, &out, work);
    out.fitting = fitting;
    if stopped {
        out.notes.push(
            "current-direction checks for layout classes reached their work limit; unchecked values remain available"
                .into(),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::{fact, instance, problem_of};
    use crate::search::{orientation_relations, with_relations, Candidate};
    use crate::{SolverOptions, Work};
    use rnl_runtime::problem::FactKind;

    fn structure(cx: Cx<'_>, p: &rnl_runtime::problem::LevelProblem) -> Structure {
        let options = SolverOptions::without_time_limit();
        let resolved = crate::resolve::resolve(cx, p, &options, &crate::StoppedClock);
        crate::structure::analyse(cx, p, &resolved, &options, crate::options::CAPS, &mut Work::default())
    }

    fn candidate(values: Vec<Orient>, ways: Vec<usize>) -> Candidate {
        Candidate { values, ways, rows: vec![], origin: "tree" }
    }

    #[test]
    fn relation_choices_turn_both_members_without_rewriting_the_fact() {
        let cx = Cx::default();
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] })],
        );
        p.version = "0.4".into();
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::MY])];
        let original = structure(cx, &p);
        assert_eq!(original.open.classes.len(), 2);
        let s = for_layout(cx, &original, &mut Work::default());
        assert_eq!(s.open.classes.len(), 1);
        assert_eq!(s.model.units, original.model.units);
        assert_eq!(s.witness, original.witness);
        for value in Orient::ALL {
            for (way, relation) in [Orient::R0, Orient::MY].into_iter().enumerate() {
                let c = candidate(vec![value], vec![way]);
                let proposed = c.orientations(&s);
                assert_eq!(proposed[1], proposed[0].then(relation));
                with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |resolver, _, taken| {
                    assert!(taken.kept.iter().all(|k| *k));
                    assert!(resolver.holds(0));
                    assert_eq!(resolver.geometry().orient, proposed);
                });
            }
        }
    }

    #[test]
    fn an_empty_relation_side_does_not_join_search_classes() {
        let cx = Cx::default();
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0, 1], to: vec![] })],
        );
        p.version = "0.4".into();
        let original = structure(cx, &p);
        let s = for_layout(cx, &original, &mut Work::default());
        assert_eq!(s.open.classes.len(), 2);
        assert!(classes(&s, &[], &[]).is_some());
    }

    /// Two ORIENT lists on one object narrow its class to the values both allow, the witness's
    /// first; lists that leave one value open no class, and the object is drawn as the witness has it.
    #[test]
    fn orientation_lists_narrow_one_class_to_the_values_all_allow() {
        let cx = Cx::default();
        let mut p = problem_of(
            vec![instance()],
            vec![
                fact(FactKind::Orient { object: 0, code: Orient::R0 }),
                fact(FactKind::Orient { object: 0, code: Orient::R0 }),
            ],
        );
        p.version = "0.4".into();
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::R90, Orient::MY]), (1, vec![Orient::R0, Orient::MY])];
        let s = for_layout(cx, &structure(cx, &p), &mut Work::default());
        assert!(s.open.ways.is_empty());
        assert_eq!(s.open.classes.len(), 1);
        let allowed = &s.open.classes[0].allowed;
        assert_eq!(allowed.len(), 2);
        assert!(allowed.contains(&Orient::R0) && allowed.contains(&Orient::MY));
        assert_eq!(allowed[0], s.witness.orient[0]);
        for v in allowed.clone() {
            let c = candidate(vec![v], vec![]);
            with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |resolver, _, taken| {
                assert!(taken.kept.iter().all(|k| *k));
                assert!(resolver.holds(0) && resolver.holds(1));
                assert_eq!(resolver.geometry().orient[0], v);
            });
        }
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::R90]), (1, vec![Orient::R0, Orient::MY])];
        let s = for_layout(cx, &structure(cx, &p), &mut Work::default());
        assert!(s.open.classes.is_empty() && s.open.ways.is_empty());
        assert_eq!(s.witness.orient[0], Orient::R0);
    }

    /// A listed relation stays a way of the search only where its values leave the list on its
    /// class as it is: a list on the root narrows the root whatever the relation, and a list on the
    /// other member, which another relation would turn to a value it rules out, takes the way.
    #[test]
    fn a_listed_relation_is_a_way_only_where_it_keeps_the_class_within_its_list() {
        let cx = Cx::default();
        for listed in [0, 1] {
            let mut p = problem_of(
                vec![instance(), instance()],
                vec![
                    fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] }),
                    fact(FactKind::Orient { object: listed, code: Orient::R0 }),
                ],
            );
            p.version = "0.4".into();
            p.orient_lists = vec![(0, vec![Orient::R0, Orient::MY]), (1, vec![Orient::R0, Orient::R90])];
            let s = for_layout(cx, &structure(cx, &p), &mut Work::default());
            assert_eq!(s.open.classes.len(), 1, "listed={listed}");
            let class = s.open.classes[0].clone();
            assert_eq!(class.allowed.len(), 2, "listed={listed}");
            assert_eq!(s.open.ways.len(), usize::from(class.root == listed), "listed={listed}");
            for v in class.allowed.clone() {
                for way in 0..s.open.ways.first().map_or(1, |w| w.count) {
                    let ways = if s.open.ways.is_empty() { vec![] } else { vec![way] };
                    let c = candidate(vec![v], ways);
                    with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |r, _, taken| {
                        assert!(taken.kept.iter().all(|k| *k), "listed={listed} v={v:?} way={way}");
                        assert!(r.holds(0) && r.holds(1));
                        assert!(p.orient_lists[1].1.contains(&r.geometry().orient[listed]));
                    });
                }
            }
        }
    }

    /// Two listed relations between the same members contradict each other changed alone and
    /// agree changed together: on a class a list narrows, neither is a way, and the search keeps
    /// the listed member within its list.
    #[test]
    fn listed_relations_round_a_cycle_are_no_ways_on_a_narrowed_class() {
        let cx = Cx::default();
        let relation = || fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] });
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![relation(), relation(), fact(FactKind::Orient { object: 1, code: Orient::R0 })],
        );
        p.version = "0.4".into();
        p.orient_lists = vec![
            (0, vec![Orient::R0, Orient::MY]),
            (1, vec![Orient::R0, Orient::MY]),
            (2, vec![Orient::R0, Orient::R90]),
        ];
        let s = for_layout(cx, &structure(cx, &p), &mut Work::default());
        assert!(s.open.ways.is_empty());
        assert_eq!(s.open.classes.len(), 1);
        let mut q = problem_of(vec![instance(), instance()], vec![relation(), relation()]);
        q.version = "0.4".into();
        q.orient_lists = p.orient_lists[..2].to_vec();
        let s = for_layout(cx, &structure(cx, &q), &mut Work::default());
        assert_eq!(s.open.ways.len(), 2);
    }

    #[test]
    fn fixed_list_choices_survive_rejected_preferences_and_budget_exhaustion() {
        let cx = Cx::default();
        let mut p = problem_of(vec![instance()], vec![fact(FactKind::Orient { object: 0, code: Orient::R0 })]);
        p.version = "0.4".into();
        p.orient_lists = vec![(0, vec![Orient::R0, Orient::R90])];
        let original = structure(cx, &p);
        let s = for_layout(cx, &original, &mut Work::default());
        assert!(s.open.ways.is_empty());
        assert_eq!(s.open.classes.len(), 1);
        assert!(s.open.classes[0].allows(Orient::R90));
        let c = candidate(vec![Orient::R90], vec![]);
        with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |resolver, _, taken| {
            assert!(taken.kept.iter().all(|k| *k));
            assert_eq!(resolver.geometry().orient[0], Orient::R90);
            assert!(resolver.holds(0));
        });
        let mut capped = s.clone();
        capped.caps.nodes = 0;
        with_relations(cx, &capped, &orientation_relations(&capped, &c), &mut Work::default(), |resolver, _, taken| {
            assert!(taken.undecided);
            assert!(resolver.holds(0));
        });
        crate::budget::with(&crate::StoppedClock, crate::RunLimit::Work(0), None, |cx| {
            with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |resolver, _, _| {
                assert!(resolver.holds(0));
                assert!(p.orient_lists[0].1.contains(&resolver.geometry().orient[0]));
            });
        });
    }

    #[test]
    fn absolute_pin_directions_narrow_a_class_without_rewriting_the_predicate() {
        let cx = Cx::default();
        use rnl_runtime::problem::DirectedPin;
        let mut p = problem_of(
            vec![instance(), instance()],
            vec![
                fact(FactKind::PinOrient {
                    pin: DirectedPin { object: 0, pin: 2, direction: 270 },
                    codes: vec![Orient::R0],
                }),
                fact(FactKind::OrientRelation { relation: Orient::R0, from: vec![0], to: vec![1] }),
            ],
        );
        p.version = "0.4".into();
        let original = structure(cx, &p);
        let s = for_layout(cx, &original, &mut Work::default());
        assert_eq!(s.model.units, original.model.units);
        assert_eq!(s.witness, original.witness);
        assert!(s.open.ways.is_empty());
        assert_eq!(s.open.classes.len(), 1);
        let allowed = s.open.classes[0].allowed.clone();
        assert_eq!(allowed.len(), 2);
        let mut tried = Vec::new();
        for value in allowed.clone() {
            let c = candidate(vec![value], vec![]);
            let proposed = c.orientations(&s);
            assert_eq!(proposed[0], proposed[1]);
            with_relations(cx, &s, &orientation_relations(&s, &c), &mut Work::default(), |r, _, taken| {
                assert!(taken.kept.iter().all(|k| *k));
                assert!(r.holds(0) && r.holds(1));
                assert_eq!(r.geometry().orient, proposed);
            });
            tried.push(proposed[0]);
        }
        assert_ne!(tried[0], tried[1]);
        let mut capped = s.clone();
        capped.caps.nodes = 0;
        with_relations(
            cx,
            &capped,
            &orientation_relations(&capped, &candidate(vec![allowed[1]], vec![])),
            &mut Work::default(),
            |r, _, _| {
                assert!(r.holds(0) && r.holds(1));
            },
        );
    }
}
