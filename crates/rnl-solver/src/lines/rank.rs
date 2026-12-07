//! Tree-stage ranking for line layout: retained facts that must hold, false joins, the facts of
//! low priority, validity rules, then wire quality.

use crate::budget::Cx;
use std::cell::RefCell;

use num_traits::Zero;
use rnl_runtime::interp::obj::Priority;
use rnl_runtime::problem::{Axis, LevelProblem, PointRef};

use crate::coords::Placed;
use crate::objectives::{Active, ActiveLayer};
use crate::rational::{int, Q};
use crate::resolve::point_value;
use crate::route::Routing;
use crate::score::Entry;
use crate::structure::Structure;
use crate::SolverOptions;

pub(crate) struct Rank {
    active: Active,
    rules: Vec<usize>,
    annotations: bool,
    /// The layers after the rules, as `lines_order` gives them ([`super::quality::Ranking`]).
    ranking: super::quality::Ranking,
    seen: RefCell<(Vec<(Q, Q)>, usize)>,
}

/// The layers of the objectives in force that hold the lines layout's rules.
pub(super) fn rule_layers(s: &Structure) -> Vec<usize> {
    let valid = crate::config::LINES_OBJECTIVES;
    (0..s.active.layers.len()).filter(|&i| s.active.layers[i].items.iter().any(|(o, _)| valid.contains(o))).collect()
}

impl Rank {
    pub(crate) fn new(s: &Structure, options: &SolverOptions) -> Rank {
        let rules = rule_layers(s);
        let annotations = !s.annotation_views.is_empty();
        let ranking = super::quality::Ranking::of(options);
        let n = 4 + 2 * usize::from(annotations) + rules.len() + ranking.layers.len();
        let layers = (0..n).map(|_| ActiveLayer { items: Vec::new(), tolerance: Q::zero() }).collect();
        Rank {
            active: Active { layers, inert: Vec::new() },
            rules,
            annotations,
            ranking,
            seen: RefCell::new((Vec::new(), 0)),
        }
    }

    pub(crate) fn active(&self) -> &Active {
        &self.active
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn entry(
        &self,
        cx: Cx<'_>,
        problem: &LevelProblem,
        s: &Structure,
        options: &SolverOptions,
        placed: &Placed,
        routing: &Routing,
        objectives: Vec<Q>,
        code: &[u32],
    ) -> Entry {
        self.entry_with_joins(cx, problem, s, options, placed, routing, objectives, None, code)
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn entry_with_joins(
        &self,
        cx: Cx<'_>,
        problem: &LevelProblem,
        s: &Structure,
        options: &SolverOptions,
        placed: &Placed,
        routing: &Routing,
        objectives: Vec<Q>,
        precomputed_joins: Option<usize>,
        code: &[u32],
    ) -> Entry {
        let interrupted_entry = || {
            let n = 4 + 2 * usize::from(self.annotations) + self.rules.len() + self.ranking.layers.len();
            Entry {
                written_path_error: routing.written_path_error,
                annotation_error: routing.annotation_error,
                overlaps: 0,
                crowding: 0,
                misleading: 0,
                joins_left: 0,
                layers: vec![int(i64::MAX); n],
                code: code.to_vec(),
            }
        };
        if cx.stopped() {
            return interrupted_entry();
        }
        let g = &placed.geometry;
        let tol = crate::rational::from_f64(options.tolerance).unwrap_or_else(Q::zero);
        let at = |m: &PointRef, axis: Axis| point_value(problem, g, m, usize::from(axis == Axis::Y), 0);
        let ori = |k: usize| g.orient.get(k).copied();
        let mut broken: Vec<usize> = Vec::new();
        for &f in &s.kept {
            if !cx.permit(crate::budget::Step::Structure, 1) {
                return interrupted_entry();
            }
            if crate::holds::check_problem(problem, f, &at, &ori, &tol, &tol) != Some(true) {
                broken.push(f);
            }
        }
        let low = broken.iter().filter(|&&f| problem.facts[f].priority == Priority::Low).count();
        // a drawing that reads as connected where it is not is wrong: it ranks after the facts that
        // must hold and before those of low priority, which a fill writes as a preference
        let joins = match precomputed_joins {
            Some(j) => j,
            None => crate::score::drawn(cx, problem, s, g, routing)
                .map_or(0, |wires| crate::score::false_joins(cx, problem, s, &placed.origins, g, &wires)),
        };
        if cx.stopped() {
            return interrupted_entry();
        }
        let mut layers: Vec<Q> = vec![int((broken.len() - low) as i64), int(joins as i64), int(low as i64)];
        layers.push(int(routing.joins_left() as i64));
        if self.annotations {
            let (overlaps, hits) = super::quality::annotation_cost(cx, problem, s, placed, routing)
                .expect("validated annotation geometry");
            layers.extend([int(overlaps as i64), int(hits as i64)]);
        }
        // the unified key: the line-layout order, its crossings and bends weighed by the one pair,
        // with the configured rules between the annotations and its marks
        let l = super::quality::lab_measure(cx, problem, s, placed, routing, &self.ranking, None);
        if !l.interrupted {
            layers.extend(self.rules.iter().map(|&i| objectives.get(i).cloned().unwrap_or_else(Q::zero)));
        }
        if !l.interrupted {
            let mut seen = self.seen.borrow_mut();
            if seen.0.is_empty() {
                seen.0 = layers.iter().map(|v| (v.clone(), v.clone())).collect();
            }
            for (r, v) in seen.0.iter_mut().zip(&layers) {
                if *v < r.0 {
                    r.0 = v.clone();
                }
                if *v > r.1 {
                    r.1 = v.clone();
                }
            }
            seen.1 += 1;
        }
        if l.interrupted {
            layers.extend((0..self.rules.len() + self.ranking.layers.len()).map(|_| int(i64::MAX)));
        } else {
            layers.extend(l.quality().iter().cloned());
        }
        Entry {
            written_path_error: routing.written_path_error,
            annotation_error: routing.annotation_error,
            overlaps: 0,
            crowding: 0,
            misleading: 0,
            joins_left: 0,
            layers,
            code: code.to_vec(),
        }
    }

    pub(crate) fn note(&self, s: &Structure) -> String {
        let seen = self.seen.borrow();
        let mut leading =
            vec!["facts broken".to_string(), "false joins".into(), "low facts broken".into(), "joins left".into()];
        if self.annotations {
            leading.extend(["annotation overlaps".into(), "wires through annotations".into()]);
        }
        let names = leading.into_iter().chain(
            self.rules
                .iter()
                .map(|&i| s.active.layers[i].items.iter().map(|(o, _)| o.name()).collect::<Vec<_>>().join("+")),
        );
        let said: Vec<String> = names
            .zip(&seen.0)
            .map(|(name, (lo, hi))| format!("{name} {}–{}", crate::rational::fmt(lo), crate::rational::fmt(hi)))
            .collect();
        format!(
            "tree: inside the lines layout, {} ranked by the solver's own rules, then the line-layout order: {}",
            crate::driver::count(seen.1, "arrangement"),
            said.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::tests::fact;
    use rnl_runtime::geom::Orient;
    use rnl_runtime::problem::FactKind;

    #[test]
    fn tree_ranking_uses_full_retained_orientation_lists() {
        let cx = Cx::default();
        let (mut p, mut s, placed, routing) = super::super::reads::tests::fixture(cx);
        let chosen = placed.geometry.orient[0];
        let other = Orient::ALL.into_iter().find(|o| *o != chosen).unwrap();
        p.facts = vec![fact(FactKind::Orient { object: 0, code: other })];
        p.orient_lists = vec![(0, vec![other, chosen])];
        s.kept = vec![0];
        let options = SolverOptions::without_time_limit();
        let rank = Rank::new(&s, &options);
        let layers = vec![int(0); s.active.layers.len()];
        let good = rank.entry(cx, &p, &s, &options, &placed, &routing, layers.clone(), &[]);
        assert_eq!(good.layers[0], int(0));
        p.orient_lists[0].1.pop();
        let bad = rank.entry(cx, &p, &s, &options, &placed, &routing, layers, &[]);
        assert_eq!(bad.layers[0], int(1));
        assert_eq!(crate::score::order(rank.active(), &[bad, good]), [1, 0]);
    }

    /// The tree's rank inside the lines layout takes the layers of `lines_order` after its rules:
    /// as many, with the values the line layout's own order gives a drawing.
    #[test]
    fn the_tree_ranks_by_the_layers_of_lines_order() {
        let cx = Cx::default();
        let (p, s, placed, routing) = super::super::reads::tests::fixture(cx);
        let objectives = vec![int(0); s.active.layers.len()];
        for text in ["", "lines_order=length", "lines_order=area+length*2,current", "lines_order=none"] {
            let options = SolverOptions::without_time_limit().with_overrides(text).unwrap();
            let rank = Rank::new(&s, &options);
            let ranking = super::super::quality::Ranking::of(&options);
            let lead = 4 + 2 * usize::from(rank.annotations) + rank.rules.len();
            assert_eq!(rank.active().layers.len(), lead + ranking.layers.len(), "{text}");
            let e = rank.entry(cx, &p, &s, &options, &placed, &routing, objectives.clone(), &[]);
            let l = super::super::quality::lab_order(cx, &p, &s, &placed, &routing, &ranking, None);
            assert_eq!(e.layers[lead..], *l.quality(), "{text}");
        }
    }

    #[test]
    fn tree_results_restore_normal_objectives_after_internal_line_ranking() {
        let cx = Cx::default();
        let (p, s, _, _) = super::super::reads::tests::fixture(cx);
        let options = SolverOptions::without_time_limit();
        let normal = crate::tree::Tree::new(cx, &p, &s, &options);
        let ranked = crate::tree::Tree::new(cx, &p, &s, &options).with_line_rank();
        let arr = normal.first(cx, &mut crate::Work::default());
        let (expected, _) = normal.evaluate_rounds(cx, &arr, 0, &mut crate::Work::default());
        let (internal, _) = ranked.evaluate_rounds(cx, &arr, 0, &mut crate::Work::default());
        let actual = ranked.given(cx, internal);
        assert_eq!(actual.placed, expected.placed);
        assert_eq!(actual.routing, expected.routing);
        assert_eq!(actual.entry, expected.entry);
    }
}
