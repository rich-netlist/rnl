//! The translation gauge of a level: where its absolute coordinates put it moves the drawing, and
//! changes nothing else.
//!
//! The facts of a level are relative, but for the coordinates a PLACE or a point gives
//! (`FactKind::Place`, `FactKind::PointCoordinate`). Every other fact holds as well when the whole
//! drawing is moved. The solve reads numbers that do not: the witness of the resolution is a
//! feasible point, not one moved with the absolute coordinates, and the candidates start from it.
//! So a level whose only absolute coordinate changed could be drawn otherwise, not only moved.
//!
//! The solve therefore takes the level in a gauge of its own, axis by axis, and moves the solution
//! back:
//!
//! - **One absolute coordinate on the axis.** It holds wherever the rest is, as every other fact is
//!   relative, so the level is solved without it, as if it were all relative, and the solution is
//!   moved so that it holds exactly. The fact is kept, and nothing else changes: the coordinate
//!   changed, or written at the place the object has without it, gives the same drawing, moved.
//! - **Two or more.** They hold together only as they are written, so they are kept, all moved by
//!   the first one's value rounded down to the grid (its value when there is no grid). Moving
//!   every one of them by a number of steps of the grid gives the same drawing, moved.
//!
//! The moves are exact rationals, so a coordinate that came in as a short decimal goes back as one.
//! The drawing moves with the coordinate: when it is off the grid, so is the rest, by as much.
//!
//! **A text or a point as the one coordinate.** The solve puts symbols on the grid, but not texts
//! or points, so the place a solve without it gives such an anchor may be off the grid, and moving
//! the drawing by the whole difference would take every symbol off it. The drawing moves back by
//! the difference rounded to whole steps of the grid instead, and the anchor alone, with the texts
//! written at it, by the rest: the drawing stays on the grid, and only the anchor sits off it when
//! its coordinate is. That holds only where no other fact reaches the anchor on the axis, as one
//! that relates it to the rest would then break, and no wire, ROUTE or net passes it, whose segments
//! would no longer meet it square; there, the coordinate is kept, as two or more are.
//!
//! **An annotation that shows a coordinate.** A text of an annotation written `${x}` or `${y}` shows
//! the coordinate of its anchor, and is measured with it: in the gauge it would show another, of
//! another width. An axis whose coordinate a text shows is solved as written, and a drawing moved on
//! it is not the same drawing, moved.

use num_traits::Zero;
use rnl_runtime::model::AnnotationTextRef;
use rnl_runtime::problem::{Axis, FactKind, Filler, LevelProblem, ObjectKind, PointRef, Position, Slot};
use rnl_runtime::solution::{Solution, WirePoint};

use crate::rational::{from_f64, to_f64, Q};
use crate::{Solved, SolverOptions};

/// How a level was taken: per axis, the amount its absolute coordinates were moved by, and the
/// object of its one absolute coordinate solved without it, with that coordinate.
#[derive(Debug, Default)]
pub(crate) struct Gauge {
    shift: [Option<Q>; 2],
    anchor: [Option<(usize, Q)>; 2],
    /// Per axis, for an anchor that is a text or a point: what moves with it by the rest of the
    /// difference, the anchor and the texts written at it; with the grid the drawing moves by.
    loose: [Option<(Vec<usize>, Q)>; 2],
}

fn on(kind: &FactKind, axis: Axis) -> Option<f64> {
    match kind {
        FactKind::Place { axis: a, value, .. } | FactKind::PointCoordinate { axis: a, value, .. } if *a == axis => {
            Some(*value)
        }
        _ => None,
    }
}

/// The slots of the objects of `p` on `axis`, those of a position of its own and the axis a text
/// replaces of its symbol's.
fn slots_on(p: &mut LevelProblem, axis: Axis, mut each: impl FnMut(usize, &mut Slot)) {
    for (k, o) in p.objects.iter_mut().enumerate() {
        match &mut o.position {
            Position::Own { x, y } => each(k, if axis == Axis::X { x } else { y }),
            Position::InSymbol { replaced: Some((a, slot)), .. } if *a == axis => each(k, slot),
            _ => {}
        }
    }
}

/// The object whose own coordinate on `axis` the fact `f` gives, as a solution places it.
fn anchored(p: &LevelProblem, f: usize, axis: Axis) -> Option<usize> {
    let k = match &p.facts[f].kind {
        FactKind::Place { at: PointRef::Origin(k), .. } => *k,
        FactKind::PointCoordinate { point, .. } => *point,
        _ => return None,
    };
    match &p.objects.get(k)?.position {
        Position::Own { .. } => Some(k),
        Position::InSymbol { replaced: Some((a, _)), .. } if *a == axis => Some(k),
        _ => None,
    }
}

/// Whether `r` names the object `k`, by its origin or one of its pins, or in a set.
fn names(r: &PointRef, k: usize) -> bool {
    match r {
        PointRef::Origin(o) => *o == k,
        PointRef::Pin { object, .. } | PointRef::SymbolPin { object, .. } | PointRef::PinPosition { object, .. } => {
            *object == k
        }
        PointRef::Centre(members) => members.iter().any(|m| names(m, k)),
    }
}

/// Whether the fact `kind` reaches the object `k` on `axis`: names it among the points it relates
/// there. A table relates its points on both axes; an orientation, on none.
fn reaches(kind: &FactKind, k: usize, axis: Axis) -> bool {
    let any = |refs: &[PointRef]| refs.iter().any(|r| names(r, k));
    match kind {
        FactKind::Place { at, axis: a, .. } => *a == axis && names(at, k),
        FactKind::PointCoordinate { point, axis: a, .. } => *a == axis && *point == k,
        FactKind::Offset { text, from, axis: a, .. } => *a == axis && (*text == k || names(from, k)),
        FactKind::Align { axis: a, members } | FactKind::Order { axis: a, members, .. } => *a == axis && any(members),
        FactKind::Distribute { axis: a, members, .. } => *a == axis && any(members),
        FactKind::Distance { axis: a, from, to, .. } => *a == axis && (any(from) || any(to)),
        FactKind::Table { rows, .. } => rows.points().into_iter().any(|r| names(r, k)),
        FactKind::Orient { .. }
        | FactKind::PinOrient { .. }
        | FactKind::PinOrientRelation { .. }
        | FactKind::OrientRelation { .. } => false,
    }
}

/// For the one absolute coordinate `f` on `axis`, of the object `k`: when `k` is a text or a point
/// that no other fact reaches on the axis, what moves with it by the rest of the difference, `k`
/// and the texts written at it. None for a symbol, for an anchor that another fact reaches, and for
/// one that a wire, a ROUTE or a net reaches, on either axis: the segments of a wire that end at
/// the point would no longer meet it square if it moved alone.
fn loose(p: &LevelProblem, f: usize, k: usize, axis: Axis) -> Option<Vec<usize>> {
    if !matches!(p.objects[k].kind, ObjectKind::Text | ObjectKind::Point) {
        return None;
    }
    let texts = |k: usize| {
        (0..p.objects.len()).filter(move |&t| {
            p.objects[t].text.as_ref().is_some_and(|x| matches!(x.attach, Filler::Object(o) if o == k))
        })
    };
    let moving: Vec<usize> = std::iter::once(k).chain(texts(k)).collect();
    let tied = (0..p.facts.len()).any(|g| g != f && moving.iter().any(|&m| reaches(&p.facts[g].kind, m, axis)));
    let named = |refs: &[PointRef]| refs.iter().any(|r| moving.iter().any(|&m| names(r, m)));
    let wired = p.wires.iter().any(|w| named(&w.anchors))
        || p.routes.iter().any(|r| named(&r.pins))
        || p.nets.iter().any(|n| named(&n.pins));
    (!tied && !wired).then_some(moving)
}

/// The level in its gauge, and how to move its solution back; None when it has no absolute
/// coordinate that moves anything. With `single` false, an axis of one absolute coordinate keeps
/// it, moved as two or more are.
pub(crate) fn of(problem: &LevelProblem, options: &SolverOptions, single: bool) -> Option<(LevelProblem, Gauge)> {
    let grid = options.for_problem(problem).0.grid.and_then(from_f64).filter(|g| *g > Q::zero());
    let mut p: Option<LevelProblem> = None;
    let mut gauge = Gauge::default();
    for (a, axis) in [(0usize, Axis::X), (1, Axis::Y)] {
        // a text of an annotation that shows a coordinate on the axis, `${x}` or `${y}`, is measured
        // with the value it shows: solved in the gauge, it would show another, of another width,
        // so the axis keeps its coordinates as they are
        let shown = if axis == Axis::X { AnnotationTextRef::X } else { AnnotationTextRef::Y };
        if problem.annotations.iter().any(|a| a.view.graphics.iter().any(|g| g.text_refs.contains(&shown))) {
            continue;
        }
        let absolute: Vec<usize> =
            (0..problem.facts.len()).filter(|&f| on(&problem.facts[f].kind, axis).is_some()).collect();
        let Some(&first) = absolute.first() else { continue };
        let Some(value) = on(&problem.facts[first].kind, axis).and_then(from_f64) else { continue };
        if single && absolute.len() == 1 {
            // a text or a point that another fact reaches on the axis keeps its coordinate
            let kept = |k: usize| {
                matches!(problem.objects[k].kind, ObjectKind::Text | ObjectKind::Point)
                    && loose(problem, first, k, axis).is_none()
            };
            if let Some(k) = anchored(problem, first, axis).filter(|&k| !kept(k)) {
                let p = p.get_or_insert_with(|| problem.clone());
                // A fact of one member holds wherever it is: it stands in the fact's place, so that
                // the facts keep their order and their numbers.
                p.facts[first].kind = FactKind::Align { axis, members: vec![PointRef::Origin(k)] };
                slots_on(p, axis, |_, slot| {
                    if matches!(slot, Slot::Fixed { fact, .. } if *fact == first) {
                        *slot = Slot::Free;
                    }
                });
                if let (Some(moving), Some(g)) = (loose(problem, first, k, axis), &grid) {
                    gauge.loose[a] = Some((moving, g.clone()));
                }
                gauge.anchor[a] = Some((k, value));
                continue;
            }
        }
        let shift = match &grid {
            Some(g) => (&value / g).floor() * g,
            None => value,
        };
        if shift.is_zero() {
            continue;
        }
        // a coordinate that the shift does not keep exactly, as 0.1 less 1e16, or carries past the
        // range of a float, as 1e308 less -1e308, would be solved somewhere else, and its fact
        // given up: the axis keeps its coordinates as they are
        let exact = |v: f64| {
            from_f64(v).is_some_and(|q| {
                let d = q - &shift;
                let moved = to_f64(&d);
                moved.is_finite() && from_f64(moved).is_some_and(|back| back == d)
            })
        };
        let fixed = problem.objects.iter().filter_map(|o| match &o.position {
            Position::Own { x, y } => Some(if axis == Axis::X { x } else { y }),
            Position::InSymbol { replaced: Some((a, slot)), .. } if *a == axis => Some(slot),
            _ => None,
        });
        let slots = fixed.filter_map(|slot| match slot {
            Slot::Fixed { value, fact } if absolute.contains(fact) => Some(*value),
            _ => None,
        });
        if !absolute.iter().filter_map(|&f| on(&problem.facts[f].kind, axis)).chain(slots).all(exact) {
            continue;
        }
        let p = p.get_or_insert_with(|| problem.clone());
        let moved = |v: &mut f64| {
            if let Some(q) = from_f64(*v) {
                *v = to_f64(&(q - &shift));
            }
        };
        for &f in &absolute {
            match &mut p.facts[f].kind {
                FactKind::Place { value, .. } | FactKind::PointCoordinate { value, .. } => moved(value),
                _ => {}
            }
        }
        slots_on(p, axis, |_, slot| {
            if let Slot::Fixed { value, fact } = slot {
                if absolute.contains(fact) {
                    moved(value);
                }
            }
        });
        gauge.shift[a] = Some(shift);
    }
    p.map(|p| (p, gauge))
}

impl Gauge {
    /// Moves the solution, and the coordinates of its report, back from the gauge. False when the
    /// solution does not place the object of a coordinate solved without it on its axis, so that
    /// it cannot be made to hold: the level is then solved again with the coordinate kept.
    pub(crate) fn restore(&self, solved: &mut Solved) -> bool {
        let mut by: [Option<Q>; 2] = self.shift.clone();
        // the rest of the difference that a text or point anchor moves by, alone, with what moves with it
        let mut rest: [Option<(&[usize], Q)>; 2] = [None, None];
        for (a, anchor) in self.anchor.iter().enumerate() {
            let Some((k, value)) = anchor else { continue };
            let at = solved.solution.placements.iter().find(|pl| pl.object == *k).and_then(|pl| [pl.x, pl.y][a]);
            let Some(at) = at.and_then(from_f64) else { return false };
            let d = value - &at;
            match &self.loose[a] {
                Some((moving, grid)) => {
                    // whole steps of the grid, the nearest, halves up
                    let steps = (&d / grid + Q::new(1.into(), 2.into())).floor() * grid;
                    rest[a] = Some((moving, &d - &steps));
                    by[a] = Some(steps);
                }
                None => by[a] = Some(d),
            }
        }
        let by = by.map(|d| d.filter(|d| !d.is_zero()));
        let rest = rest.map(|r| r.filter(|(_, d)| !d.is_zero()));
        if by.iter().all(Option::is_none) && rest.iter().all(Option::is_none) {
            return true;
        }
        let moved = |v: &mut f64, a: usize| {
            if let (Some(d), Some(q)) = (&by[a], from_f64(*v)) {
                *v = to_f64(&(q + d));
            }
        };
        let Solution { placements, branches, wires, wire_routes, .. } = &mut solved.solution;
        for pl in placements {
            if let Some(x) = &mut pl.x {
                moved(x, 0);
            }
            if let Some(y) = &mut pl.y {
                moved(y, 1);
            }
            for (a, r) in rest.iter().enumerate() {
                let Some((moving, d)) = r else { continue };
                let v = if a == 0 { &mut pl.x } else { &mut pl.y };
                if let (true, Some(v)) = (moving.contains(&pl.object), v.as_mut()) {
                    if let Some(q) = from_f64(*v) {
                        *v = to_f64(&(q + d));
                    }
                }
            }
        }
        for b in branches {
            moved(&mut b.at.0, 0);
            moved(&mut b.at.1, 1);
        }
        for points in wires.iter_mut().map(|w| &mut w.points).chain(wire_routes.iter_mut().map(|w| &mut w.points)) {
            for p in points {
                if let WirePoint::Bend(pt) = p {
                    moved(&mut pt.0, 0);
                    moved(&mut pt.1, 1);
                }
            }
        }
        if let Some(skeleton) = &mut solved.report.skeleton {
            for t in &mut skeleton.tables {
                t.xs.iter_mut().for_each(|x| moved(x, 0));
                t.ys.iter_mut().for_each(|y| moved(y, 1));
            }
            for l in &mut skeleton.lines {
                moved(&mut l.at, usize::from(l.axis));
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use rnl_runtime::problem::LevelProblem;
    use rnl_runtime::solution::{Solution, WirePoint};

    use crate::{solve, Solved, SolverOptions};

    /// A level of two resistors and a capacitor in a row and a title that no fact places, which a
    /// solve leaves where the resolution puts it; `extra` goes at the end of its record.
    fn level(extra: &str) -> LevelProblem {
        let text = format!(
            "* t\n* @RNL(type=\"header\") {{ @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }}\n\
             R1 a b 1k\nR2 b c 1k\nC1 c 0 1p\n\
             * @RNL {{\n*   {{#R1 #R2 #C1}} @ORDER(\"left-to-right\");\n*   (_, _) @TEXT(\"a title\") => %title{extra}\n* }}\n.end\n"
        );
        let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", &text);
        let mut problems = rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap().problems;
        assert_eq!(problems.len(), 1);
        problems.remove(0)
    }

    fn solved(extra: &str) -> (LevelProblem, Solved) {
        let p = level(extra);
        let solved = solve(&p, &SolverOptions::without_time_limit());
        assert!(solved.report.discarded.is_empty(), "{:?}", solved.report.discarded);
        (p, solved)
    }

    fn object(p: &LevelProblem, label: &str) -> usize {
        p.objects.iter().position(|o| o.label == label).unwrap_or_else(|| panic!("no {label}"))
    }

    fn at(s: &Solved, k: usize) -> (f64, f64) {
        let pl = s.solution.placements.iter().find(|pl| pl.object == k).expect("placed");
        (pl.x.expect("x"), pl.y.expect("y"))
    }

    /// The solution with everything it places moved by `(dx, dy)`.
    fn moved(s: &Solution, (dx, dy): (f64, f64)) -> Solution {
        let mut s = s.clone();
        for pl in &mut s.placements {
            pl.x = pl.x.map(|x| x + dx);
            pl.y = pl.y.map(|y| y + dy);
        }
        for b in &mut s.branches {
            b.at = (b.at.0 + dx, b.at.1 + dy);
        }
        for points in s.wires.iter_mut().map(|w| &mut w.points).chain(s.wire_routes.iter_mut().map(|w| &mut w.points)) {
            for p in points {
                if let WirePoint::Bend(pt) = p {
                    *pt = (pt.0 + dx, pt.1 + dy);
                }
            }
        }
        s
    }

    #[test]
    fn moving_the_one_absolute_coordinate_moves_the_drawing_and_changes_nothing_else() {
        let (p, first) = solved(";\n*   #R1 @PLACE(0, 0)");
        let r1 = object(&p, "#R1");
        assert_eq!(at(&first, r1), (0.0, 0.0));
        // off the grid too: the drawing moves with the coordinate, off the grid by as much
        for (x, y) in [(24.0, 0.0), (30.0, 6.0), (-11.0, 3.0), (0.5, 0.0)] {
            let (_, other) = solved(&format!(";\n*   #R1 @PLACE({x}, {y})"));
            assert_eq!(at(&other, r1), (x, y));
            assert_eq!(other.solution, moved(&first.solution, (x, y)), "R1 at ({x}, {y})");
            assert_eq!(other.report.kept, first.report.kept);
        }
    }

    #[test]
    fn a_coordinate_written_where_the_solve_puts_the_object_changes_nothing() {
        let (p, free) = solved("");
        let (x, y) = at(&free, object(&p, "#R1"));
        let (_, written) = solved(&format!(";\n*   #R1 @PLACE({x}, {y})"));
        assert_eq!(written.solution, free.solution);
    }

    /// The point that the one absolute coordinate of `p` on each axis is written in.
    fn the_point(p: &LevelProblem) -> usize {
        p.facts
            .iter()
            .find_map(|f| match f.kind {
                rnl_runtime::problem::FactKind::PointCoordinate { point, .. } => Some(point),
                _ => None,
            })
            .expect("a point with a coordinate")
    }

    /// The text written at the object `k`.
    fn text_at(p: &LevelProblem, k: usize) -> usize {
        use rnl_runtime::problem::Filler;
        (0..p.objects.len())
            .find(|&t| p.objects[t].text.as_ref().is_some_and(|x| matches!(x.attach, Filler::Object(o) if o == k)))
            .expect("a text at the point")
    }

    fn on_the_grid((x, y): (f64, f64)) -> bool {
        x.fract() == 0.0 && y.fract() == 0.0
    }

    #[test]
    fn a_point_off_the_grid_as_the_one_coordinate_leaves_the_drawing_on_the_grid() {
        // the drawing moves back by whole steps of the grid, the point and its text by the rest:
        // only they are off the grid
        let (p, s) = solved(";\n*   (0.5, 0.25) @TEXT(\"a note\")");
        let point = the_point(&p);
        assert_eq!(at(&s, point), (0.5, 0.25));
        assert_eq!(at(&s, text_at(&p, point)), (0.5, 0.25));
        for label in ["#R1", "#R2", "#C1"] {
            assert!(on_the_grid(at(&s, object(&p, label))), "{label} at {:?}", at(&s, object(&p, label)));
        }
    }

    #[test]
    fn moving_a_point_as_the_one_coordinate_by_steps_of_the_grid_moves_the_drawing_alone() {
        let (_, first) = solved(";\n*   (0.5, 0.25) @TEXT(\"a note\")");
        let (_, other) = solved(";\n*   (7.5, -2.75) @TEXT(\"a note\")");
        assert_eq!(other.solution, moved(&first.solution, (7.0, -3.0)));
    }

    #[test]
    fn nudging_a_point_as_the_one_coordinate_by_a_fraction_keeps_the_drawing() {
        // solved as if relative, whatever the value: the symbols are the same drawing, moved by
        // whole steps of the grid at most, as an editor's drag of the point gives
        let (p, first) = solved(
            ";
*   (0.5, 0.25) @TEXT(\"a note\")",
        );
        let (_, other) = solved(
            ";
*   (0.625, 0.375) @TEXT(\"a note\")",
        );
        let symbols = ["#R1", "#R2", "#C1"].map(|l| object(&p, l));
        let (a, b) = (at(&first, symbols[0]), at(&other, symbols[0]));
        let by = (b.0 - a.0, b.1 - a.1);
        assert!(on_the_grid(by), "{by:?}");
        for k in symbols {
            let (a, b) = (at(&first, k), at(&other, k));
            assert_eq!((b.0 - a.0, b.1 - a.1), by, "{}", p.objects[k].label);
        }
        assert_eq!(at(&other, the_point(&p)), (0.625, 0.375));
    }

    #[test]
    fn a_point_that_another_fact_reaches_keeps_its_coordinate_on_that_axis() {
        // on x the point is aligned with R1: moving it alone would break that, so the coordinate is
        // kept there, and R1 follows it off the grid; on y nothing else reaches it
        let (p, s) = solved(";\n*   %p = (0.5, 0.25);\n*   %p @TEXT(\"a note\");\n*   {#R1 %p} @ALIGN(\"x\")");
        let point = the_point(&p);
        let r1 = at(&s, object(&p, "#R1"));
        assert_eq!(at(&s, point), (0.5, 0.25));
        assert_eq!(r1.0, 0.5);
        assert_eq!(r1.1.fract(), 0.0, "R1 at {r1:?}");
        assert_eq!(at(&s, object(&p, "#C1")).1.fract(), 0.0);
    }

    #[test]
    fn a_point_on_a_wire_as_the_one_coordinate_is_kept_as_two_or_more_are() {
        // the wire of the net b passes the point: it does not move alone, on either axis, and its
        // coordinate is kept, the level shifted by its value floored to the grid (none here)
        let p = level(";\n*   %p = (0.5, 0.25);\n*   &b @WIRE {#R1:2 %p #R2:1}");
        let point = the_point(&p);
        for axis in [rnl_runtime::problem::Axis::X, rnl_runtime::problem::Axis::Y] {
            let f = (0..p.facts.len())
                .find(|&f| matches!(p.facts[f].kind, rnl_runtime::problem::FactKind::PointCoordinate { axis: a, .. } if a == axis))
                .expect("the coordinate");
            assert_eq!(super::loose(&p, f, point, axis), None, "{axis:?}");
        }
        // kept: nothing is solved without it, and a shift of none leaves the level as it is
        if let Some((gauged, gauge)) = super::of(&p, &SolverOptions::without_time_limit(), true) {
            assert!(gauge.anchor.iter().all(Option::is_none) && gauge.loose.iter().all(Option::is_none));
            assert_eq!(gauged.facts.len(), p.facts.len());
        }
    }

    #[test]
    fn moving_every_absolute_coordinate_by_steps_of_the_grid_moves_the_drawing_alone() {
        let (_, first) = solved(";\n*   #R1 @PLACE(3, 1);\n*   #C1 @PLACE(17, 2)");
        let (_, other) = solved(";\n*   #R1 @PLACE(10, -2);\n*   #C1 @PLACE(24, -1)");
        assert_eq!(other.solution, moved(&first.solution, (7.0, -3.0)));
        assert_eq!(other.report.kept, first.report.kept);
    }
}
