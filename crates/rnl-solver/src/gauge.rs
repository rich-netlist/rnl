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
//! - **One absolute coordinate on the axis, of a symbol.** It holds wherever the rest is, as every
//!   other fact is relative, so the level is solved without it, as if it were all relative, and the
//!   solution is moved so that it holds exactly. The fact is kept, and nothing else changes: the
//!   coordinate changed by any amount, or written at the place the symbol has without it, gives the
//!   same drawing, moved. The moves are exact rationals, so a coordinate that came in as a short
//!   decimal goes back as one, and when it is off the grid, so is the rest, by as much.
//!   A level whose facts as written fix every object and orientation is kept as two or more are: it
//!   is not searched, and solved without its coordinate it would be.
//! - **Two or more, or one of a text or a point.** They are kept, all moved by the least of them,
//!   and the solution is moved back by as much. The least is taken of those of symbols, by their
//!   origin or a pin, as it is: the symbols the solve places are on the grid of those written, and
//!   moving every coordinate by any amount gives the same drawing, moved. With none of a symbol, the
//!   least is rounded down to the grid (as it is when there is no grid): moving every one of them by
//!   a number of steps of the grid gives the same drawing, moved; moving one by less than a step
//!   may give another. The order the coordinates are written in changes nothing. A lone text or point is kept so,
//!   rather than solved without it: the solve puts symbols on the grid, but not texts or points, so
//!   moving the drawing to such an anchor would take every symbol off the grid, and moving the
//!   anchor alone would take it from where the solve kept the symbols clear of it. Kept, the solve
//!   sees it where it is: the symbols stay on the grid, and only the anchor sits off it when its
//!   coordinate is.
//!
//! An axis is not moved when a coordinate on it would not stay a finite float that is exactly its
//! value moved, as 0.1000000000000001 less -999999.7: it is solved as written, and a drawing moved
//! on it is not the same drawing, moved.
//!
//! **A drawing too far out.** This implementation reads a coordinate at most 1,000,000 units from 0
//! (1.6), and a drawing written beyond it would not be read back. Solved, a drawing may still
//! reach past it, as R2 2·10^5 right of R1 at x 9·10^5. The value is not changed silently (3.7):
//! the absolute coordinates on that axis fail, each with an error that says so, and the level is
//! solved as if they were not written, moved back or solved as written alike ([`held`]). A drawing
//! whose own extent reaches past the limit with no absolute coordinate on that axis is said in an
//! error.
//!
//! **An annotation that shows a coordinate.** A text of an annotation written `${x}` or `${y}` shows
//! the coordinate of its anchor, and is measured with it: in the gauge it would show another, of
//! another width. An axis whose coordinate a text shows is solved as written, and a drawing moved on
//! it is not the same drawing, moved.

use num_traits::Zero;
use rnl_runtime::interp::eval::MOST_COORDINATE_TEXT;
use rnl_runtime::model::AnnotationTextRef;
use rnl_runtime::problem::{Axis, FactKind, LevelProblem, ObjectKind, OrientSlot, PointRef, Position, Slot};
use rnl_runtime::solution::{Solution, WirePoint};

use crate::rational::{from_f64, int, to_f64, Q};
use crate::{Solved, SolverOptions};

/// How far from 0 this implementation lets a coordinate of a drawing be, on either axis (1.6): the
/// limit of written coordinates, as a whole number so the comparison stays exact.
pub(crate) const MOST_COORDINATE: i64 = rnl_runtime::interp::eval::MOST_COORDINATE as i64;
const _: () = assert!(MOST_COORDINATE as f64 == rnl_runtime::interp::eval::MOST_COORDINATE);

/// Whether a coordinate is farther from 0 than [`MOST_COORDINATE`].
pub(crate) fn beyond(q: &Q) -> bool {
    q.abs() > int(MOST_COORDINATE)
}

/// How a level was taken: per axis, the amount its absolute coordinates were moved by, and the
/// symbol of its one absolute coordinate solved without it, with that coordinate.
#[derive(Debug, Default)]
pub(crate) struct Gauge {
    shift: [Option<Q>; 2],
    anchor: [Option<(usize, Q)>; 2],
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

/// Whether the absolute coordinate `f` is of a symbol, by its origin or a pin: not of a text, a
/// point or the centre of a set, which the solve does not put on the grid.
fn of_symbol(p: &LevelProblem, f: usize) -> bool {
    match &p.facts[f].kind {
        FactKind::Place { at: PointRef::Origin(k), .. } => {
            !matches!(p.objects[*k].kind, ObjectKind::Text | ObjectKind::Point)
        }
        FactKind::Place {
            at: PointRef::Pin { .. } | PointRef::SymbolPin { .. } | PointRef::PinPosition { .. },
            ..
        } => true,
        _ => false,
    }
}

/// The level `p` as if the absolute coordinate `f` on `axis` were not written. A fact of one member
/// holds wherever it is: it stands in the fact's place, so that the facts keep their order and their
/// numbers.
fn unwritten(p: &mut LevelProblem, f: usize, axis: Axis) {
    let member = match &p.facts[f].kind {
        FactKind::Place { at, .. } => at.clone(),
        FactKind::PointCoordinate { point, .. } => PointRef::Origin(*point),
        _ => return,
    };
    p.facts[f].kind = FactKind::Align { axis, members: vec![member] };
    slots_on(p, axis, |_, slot| {
        if matches!(slot, Slot::Fixed { fact, .. } if *fact == f) {
            *slot = Slot::Free;
        }
    });
}

/// The level in its gauge, and how to move its solution back; None when it has no absolute
/// coordinate that moves anything. With `single` false, an axis of one absolute coordinate keeps
/// it, moved as two or more are.
pub(crate) fn of(problem: &LevelProblem, options: &SolverOptions, single: bool) -> Option<(LevelProblem, Gauge)> {
    let grid = options.for_problem(problem).0.grid.and_then(from_f64).filter(|g| *g > Q::zero());
    let mut p: Option<LevelProblem> = None;
    let mut gauge = Gauge::default();
    // a level whose facts as written fix the position of everything placed of its own and every
    // orientation is not searched (`crate::fixed`); solved without its one coordinate it would be
    let fixed = problem.objects.iter().all(|o| {
        let placed = match &o.position {
            Position::Own { x, y } => matches!(x, Slot::Fixed { .. }) && matches!(y, Slot::Fixed { .. }),
            _ => true,
        };
        placed && !matches!(o.orient, Some(OrientSlot::Free))
    });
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
        if single && absolute.len() == 1 && !fixed {
            // a text or a point keeps its coordinate, as two or more do
            let symbol = |k: usize| !matches!(problem.objects[k].kind, ObjectKind::Text | ObjectKind::Point);
            if let Some(k) = anchored(problem, first, axis).filter(|&k| symbol(k)) {
                unwritten(p.get_or_insert_with(|| problem.clone()), first, axis);
                gauge.anchor[a] = Some((k, value));
                continue;
            }
        }
        // by the least coordinate, whatever the order the facts are written in; of the symbols, as it
        // is, so that a symbol the solve places is on the grid of those written; of texts and points
        // alone, rounded down to the grid, so that the symbols are on the grid itself
        let Some(values) = absolute
            .iter()
            .map(|&f| on(&problem.facts[f].kind, axis).and_then(from_f64).map(|v| (v, of_symbol(problem, f))))
            .collect::<Option<Vec<(Q, bool)>>>()
        else {
            continue;
        };
        let least = |symbols: bool| {
            values.iter().filter(|(_, s)| *s || !symbols).map(|(v, _)| v).fold(None, |m: Option<&Q>, v| match m {
                Some(m) if m <= v => Some(m),
                _ => Some(v),
            })
        };
        let shift = match (least(true), least(false), &grid) {
            (Some(v), ..) => v.clone(),
            (None, Some(v), Some(g)) => (v / g).floor() * g,
            (None, Some(v), None) => v.clone(),
            (None, None, _) => continue,
        };
        if shift.is_zero() {
            continue;
        }
        // a coordinate that the shift does not keep exactly, as 0.1000000000000001 less -999999.7,
        // would be solved somewhere else, and its fact given up: the axis keeps its coordinates as
        // they are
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

/// What became of a solution moved back from the gauge.
#[derive(Debug)]
pub(crate) enum Restored {
    /// Moved back, every coordinate held within the tolerance.
    Done,
    /// The solution does not place the object of a coordinate solved without it on its axis, so
    /// that it cannot be made to hold: the level is then solved again with the coordinate kept.
    Unplaced,
    /// Per axis, a coordinate that, moved back, is beyond [`MOST_COORDINATE`], the first found:
    /// the solution is left as it is, and the level is solved as if the absolute coordinates on
    /// that axis were not written ([`failing_far`]).
    Far([Option<Q>; 2]),
}

/// Calls `each` with every coordinate of the drawing of `solved`, and its axis; with `report`, of
/// its report too, the tables and lines of its skeleton.
fn coordinates(solved: &mut Solved, report: bool, mut each: impl FnMut(&mut f64, usize)) {
    let Solution { placements, branches, wires, wire_routes, .. } = &mut solved.solution;
    for pl in placements {
        if let Some(x) = &mut pl.x {
            each(x, 0);
        }
        if let Some(y) = &mut pl.y {
            each(y, 1);
        }
    }
    for b in branches {
        each(&mut b.at.0, 0);
        each(&mut b.at.1, 1);
    }
    for points in wires.iter_mut().map(|w| &mut w.points).chain(wire_routes.iter_mut().map(|w| &mut w.points)) {
        for p in points {
            if let WirePoint::Bend(pt) = p {
                each(&mut pt.0, 0);
                each(&mut pt.1, 1);
            }
        }
    }
    if let Some(skeleton) = solved.report.skeleton.as_mut().filter(|_| report) {
        for t in &mut skeleton.tables {
            t.xs.iter_mut().for_each(|x| each(x, 0));
            t.ys.iter_mut().for_each(|y| each(y, 1));
        }
        for l in &mut skeleton.lines {
            each(&mut l.at, usize::from(l.axis));
        }
    }
}

impl Gauge {
    /// Moves the solution, and the coordinates of its report, back from the gauge, when every
    /// coordinate moved back is within [`MOST_COORDINATE`] of the origin.
    pub(crate) fn restore(&self, solved: &mut Solved) -> Restored {
        let mut by: [Option<Q>; 2] = self.shift.clone();
        for (a, anchor) in self.anchor.iter().enumerate() {
            let Some((k, value)) = anchor else { continue };
            let at = solved.solution.placements.iter().find(|pl| pl.object == *k).and_then(|pl| [pl.x, pl.y][a]);
            let Some(at) = at.and_then(from_f64) else { return Restored::Unplaced };
            by[a] = Some(value - &at);
        }
        let by = by.map(|d| d.filter(|d| !d.is_zero()));
        if by.iter().all(Option::is_none) {
            return Restored::Done;
        }
        let mut far: [Option<Q>; 2] = [None, None];
        // the skeleton is a report of how the level was laid out, not the drawing: its tables may
        // be cut between columns at any fraction
        coordinates(solved, false, |v, a| {
            if let (Some(d), Some(q), None) = (&by[a], from_f64(*v), &far[a]) {
                let back = q + d;
                if beyond(&back) {
                    far[a] = Some(back);
                }
            }
        });
        if far.iter().any(Option::is_some) {
            return Restored::Far(far);
        }
        coordinates(solved, true, |v, a| {
            if let (Some(d), Some(q)) = (&by[a], from_f64(*v)) {
                *v = to_f64(&(q + d));
            }
        });
        Restored::Done
    }
}

/// `solved`, the level solved, when no coordinate of its drawing is beyond [`MOST_COORDINATE`] on
/// an axis that an absolute coordinate fixes; otherwise the level solved by `solve` without the
/// absolute coordinates of those axes ([`failing_far`]). Solved again, it has none on them, so it
/// is not failed again. A coordinate beyond the limit on an axis that none fixes is the extent of
/// the drawing itself: it is written all the same, with an error that says how many there are and
/// the first of them.
pub(crate) fn held(problem: &LevelProblem, mut solved: Solved, solve: impl FnOnce(&LevelProblem) -> Solved) -> Solved {
    let fixed = [Axis::X, Axis::Y].map(|axis| problem.facts.iter().any(|f| on(&f.kind, axis).is_some()));
    let mut far: [Option<Q>; 2] = [None, None];
    let mut extent = 0usize;
    let mut first: Option<(usize, f64)> = None;
    coordinates(&mut solved, false, |v, a| {
        let Some(q) = from_f64(*v).filter(beyond) else { return };
        if !fixed[a] {
            extent += 1;
            first.get_or_insert((a, *v));
        } else if far[a].is_none() {
            far[a] = Some(q);
        }
    });
    if far.iter().any(Option::is_some) {
        return failing_far(problem, &far, solve);
    }
    if let Some((a, v)) = first {
        // the object it places, when it is not a point of a wire
        let of = solved
            .solution
            .placements
            .iter()
            .find(|pl| [pl.x, pl.y][a] == Some(v))
            .and_then(|pl| problem.objects.get(pl.object))
            .map_or(String::new(), |o| format!(" of {}", o.label));
        let lie = if extent == 1 { "lies" } else { "lie" };
        solved.report.errors.push(format!(
            "{} of the drawing {lie} past this implementation's limit of {MOST_COORDINATE_TEXT} units from 0, the first \
             the {}{of} at {v} (1.6)",
            crate::driver::count(extent, "coordinate"),
            ["x", "y"][a]
        ));
    }
    solved
}

/// The level solved by `solve` as if its absolute coordinates on each axis of `far` were not
/// written: each fails, with an error that says the coordinate of `far` on its axis is beyond
/// [`MOST_COORDINATE`] (1.6), in `failed` and its error in `errors` in the order of the facts.
pub(crate) fn failing_far(
    problem: &LevelProblem,
    far: &[Option<Q>; 2],
    solve: impl FnOnce(&LevelProblem) -> Solved,
) -> Solved {
    let mut p = problem.clone();
    let mut failing = Vec::new();
    for (a, axis) in [(0usize, Axis::X), (1, Axis::Y)] {
        let Some(value) = &far[a] else { continue };
        for f in (0..problem.facts.len()).filter(|&f| on(&problem.facts[f].kind, axis).is_some()) {
            unwritten(&mut p, f, axis);
            failing.push((f, a, value));
        }
    }
    let mut solved = solve(&p);
    failing.sort_by_key(|&(f, ..)| f);
    let report = &mut solved.report;
    for (f, a, value) in failing {
        report.kept.retain(|&k| k != f);
        let at = report.failed.partition_point(|&g| g < f);
        report.failed.insert(at, f);
        report.errors.insert(
            at,
            format!(
                "the fact {} fails: kept, it would put a coordinate of the drawing at {} = {}, past this \
                 implementation's limit of {MOST_COORDINATE_TEXT} units from 0 (1.6); the level is solved as if it were \
                 not written",
                crate::resolve::fact_name(problem, f),
                ["x", "y"][a],
                to_f64(value)
            ),
        );
    }
    solved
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
        // the point is kept where it is written, and the symbols on the grid: only the point and
        // its text are off it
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
    fn moving_a_text_as_the_one_coordinate_by_steps_of_the_grid_moves_the_drawing_alone() {
        let (p, first) = solved(";\n*   %title @PLACE(0.5, 0.25)");
        let (_, other) = solved(";\n*   %title @PLACE(7.5, -2.75)");
        let title = p
            .facts
            .iter()
            .find_map(|f| match f.kind {
                rnl_runtime::problem::FactKind::Place { at: rnl_runtime::problem::PointRef::Origin(k), .. } => Some(k),
                _ => None,
            })
            .expect("the place of the title");
        assert_eq!(p.objects[title].kind, rnl_runtime::problem::ObjectKind::Text);
        assert_eq!(at(&first, title), (0.5, 0.25));
        assert_eq!(other.solution, moved(&first.solution, (7.0, -3.0)));
        assert_eq!(other.report.kept, first.report.kept);
    }

    #[test]
    fn nudging_a_point_as_the_one_coordinate_by_a_fraction_keeps_it_and_the_symbols_on_the_grid() {
        // a nudge of less than a step of the grid may draw the level otherwise; the point is where it
        // is written, and the symbols on the grid
        let (p, other) = solved(";\n*   (0.625, 0.375) @TEXT(\"a note\")");
        assert_eq!(at(&other, the_point(&p)), (0.625, 0.375));
        for label in ["#R1", "#R2", "#C1"] {
            assert!(on_the_grid(at(&other, object(&p, label))), "{label} at {:?}", at(&other, object(&p, label)));
        }
    }

    #[test]
    fn a_point_off_the_grid_as_the_one_coordinate_is_kept_clear_of_the_symbols() {
        // an annotation at a point off the grid of 10, a symbol placed on x only: the solve keeps
        // the symbol clear of the annotation where the annotation is drawn
        let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nR1 a b 1k\n* @RNL {\n\
                    * @SOLVER-CONFIG(grid=10);\n\
                    * $C = @DEFINE-SYMBOL(box=[-8,-3,8,3]) { @RECTANGLE {(-8,-3) (8,3)} };\n\
                    * $T = @DEFINE-SYMBOL { @RECTANGLE {(-8,-4) (8,4)} };\n\
                    * #R1 @SET-SYMBOL $C; #R1 @ORIENT(\"R0\"); #R1 @PLACE(x=0);\n\
                    * %p = (0,3.75); %a = %p @ANNOTATION $T;\n* }\n.end\n";
        let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", text);
        let p = rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap().problems.remove(0);
        let s = solve(&p, &SolverOptions::without_time_limit());
        let (_, y) = at(&s, object(&p, "#R1"));
        // the annotation spans y -0.25 to 7.75, the symbol 3 either side of its own y
        assert!(y - 3.0 >= 7.75 || y + 3.0 <= -0.25, "R1 at y {y}");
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
    fn a_point_as_the_one_coordinate_is_kept_as_two_or_more_are() {
        // with a wire through it or none: nothing is solved without it, and a shift of none, its
        // value floored to the grid, leaves the level as it is
        for extra in [";\n*   %p = (0.5, 0.25);\n*   &b @WIRE {#R1:2 %p #R2:1}", ";\n*   (0.5, 0.25) @TEXT(\"a note\")"]
        {
            let p = level(extra);
            if let Some((gauged, gauge)) = super::of(&p, &SolverOptions::without_time_limit(), true) {
                assert!(gauge.anchor.iter().all(Option::is_none), "{extra}");
                assert_eq!(gauged.facts.len(), p.facts.len());
            }
        }
    }

    #[test]
    fn moving_every_absolute_coordinate_by_steps_of_the_grid_moves_the_drawing_alone() {
        let (_, first) = solved(";\n*   #R1 @PLACE(3, 1);\n*   #C1 @PLACE(17, 2)");
        let (_, other) = solved(";\n*   #R1 @PLACE(10, -2);\n*   #C1 @PLACE(24, -1)");
        assert_eq!(other.solution, moved(&first.solution, (7.0, -3.0)));
        assert_eq!(other.report.kept, first.report.kept);
    }

    #[test]
    fn the_order_of_the_absolute_coordinates_changes_nothing() {
        // the facts of the later statement come first: either way the level is moved by the least
        let (_, one) = solved(";\n*   #R1 @PLACE(0, 0);\n*   #C1 @PLACE(20, 0)");
        let (_, other) = solved(";\n*   #C1 @PLACE(20, 0);\n*   #R1 @PLACE(0, 0)");
        assert_eq!(other.solution, one.solution);
        // and of texts and points alone, by the least rounded down to the grid
        let (_, one) = solved(";\n*   (0.5, 0.25) @TEXT(\"a note\");\n*   (9.5, 3.25) @TEXT(\"b note\")");
        let (_, other) = solved(";\n*   (9.5, 3.25) @TEXT(\"b note\");\n*   (0.5, 0.25) @TEXT(\"a note\")");
        let placed = |s: &Solved| {
            // the two points are numbered in the order they are written
            let mut at: Vec<_> =
                s.solution.placements.iter().map(|pl| format!("{:?}", (pl.x, pl.y, pl.orient))).collect();
            at.sort();
            at
        };
        assert_eq!(placed(&other), placed(&one));
    }

    #[test]
    fn moving_every_absolute_coordinate_of_symbols_by_any_amount_moves_the_drawing_alone() {
        // the symbols the solve places take the grid of those written: by half a step, all of them
        let (_, first) = solved(";\n*   #R1 @PLACE(0, 0);\n*   #C1 @PLACE(20, 0)");
        for (dx, dy) in [(0.5, 0.0), (-7.25, 0.5), (3.0, -2.0)] {
            let (_, other) = solved(&format!(";\n*   #R1 @PLACE({dx}, {dy});\n*   #C1 @PLACE({}, {dy})", 20.0 + dx));
            assert_eq!(other.solution, moved(&first.solution, (dx, dy)), "by ({dx}, {dy})");
            assert_eq!(other.report.kept, first.report.kept);
        }
    }

    /// A clock that each reading moves on by a second.
    struct Ticks(std::cell::Cell<u64>);
    impl crate::Clock for Ticks {
        fn elapsed(&self) -> f64 {
            let n = self.0.get();
            self.0.set(n + 1);
            n as f64
        }
    }

    #[test]
    fn a_level_solved_without_its_coordinate_and_stopped_by_the_clock_is_replayed_alike() {
        // one absolute coordinate, a symbol's: solved without it, however early the clock stops the
        // solve, as the symbol is placed first; the replay by its options gives the same drawing
        let p = level(";\n*   #R1 @PLACE(3, 1)");
        for seconds in 0..40 {
            let options =
                SolverOptions { run_limit: Some(crate::RunLimit::Time(seconds as f64)), ..SolverOptions::default() };
            let timed = crate::solve_with_clock(&p, &options, &Ticks(std::cell::Cell::new(0)));
            let canonical = timed.report.canonical_options.clone().expect("canonical options");
            let replay = SolverOptions::parse(&canonical).expect("the canonical options parse");
            let again = crate::solve_with_clock(&p, &replay, &crate::StoppedClock);
            assert_eq!(timed.solution, again.solution, "{seconds} s");
            assert_eq!(again.report.canonical_options.as_deref(), Some(canonical.as_str()), "{seconds} s");
        }
    }

    #[test]
    fn a_level_its_facts_fix_as_written_is_not_searched() {
        let text = "* t\n* @RNL(type=\"header\") { @VERSION(\"0.4\") }\nR1 a b 1k\n\
                    * @RNL { #R1 @PLACE(10, 20) => @ORIENT(\"R0\") }\n.end\n";
        let files = rnl_runtime::source::MemoryProvider::new().with("t.sp", text);
        let p = rnl_view::interpret("t.sp", None, &files, &rnl_runtime::Options::solver()).unwrap().problems.remove(0);
        let options = SolverOptions::without_time_limit();
        let s = crate::driver::tree_only(|| solve(&p, &options));
        assert!(s.report.notes.iter().any(|n| n == crate::tree::FIXED_NOTE), "{:?}", s.report.notes);
        assert_eq!(at(&s, object(&p, "#R1")), (10.0, 20.0));
    }

    /// A clock that counts its readings, which stand still.
    struct Counted(std::cell::Cell<u64>);
    impl crate::Clock for Counted {
        fn elapsed(&self) -> f64 {
            self.0.set(self.0.get() + 1);
            0.0
        }
    }

    #[test]
    fn a_fatal_error_in_the_gauge_is_given_without_solving_again() {
        // an annotation whose anchor the runtime could not map is fatal to the level, in the gauge
        // or not: the solve that finds it is the only one, which reads the clock as often as the
        // solve of the same level with no absolute coordinate, which is not gauged
        let readings = |extra: &str| {
            let mut p = level(&format!(
                ";\n*   $T = @DEFINE-SYMBOL {{ @RECTANGLE {{(0,0) (1,1)}} }};\n*   %q = (_, _);\n\
                 *   %a = %q @ANNOTATION $T{extra}"
            ));
            assert_eq!(p.annotations.len(), 1);
            p.annotations[0].object = None;
            let clock = Counted(std::cell::Cell::new(0));
            let s = crate::solve_with_clock(&p, &SolverOptions::without_time_limit(), &clock);
            assert!(s.report.fatal_annotation.is_some(), "{extra}");
            clock.0.get()
        };
        let (gauged, once) = (readings(";\n*   #R1 @PLACE(0, 0)"), readings(""));
        assert!(gauged * 2 < once * 3, "{gauged} readings of the clock, against {once} for one solve");
    }

    /// The facts of `p` that give an absolute coordinate on x.
    fn on_x(p: &LevelProblem) -> Vec<usize> {
        (0..p.facts.len()).filter(|&f| super::on(&p.facts[f].kind, rnl_runtime::problem::Axis::X).is_some()).collect()
    }

    #[test]
    fn a_drawing_too_far_out_fails_its_one_absolute_coordinate() {
        // R1 at x 999999 puts R2 and C1, right of it, past this implementation's limit of 1,000,000
        // units from 0 (1.6): the coordinate fails, and the level is drawn as if it were not
        // written
        let p = level(";\n*   #R1 @PLACE(999999, 0)");
        let s = solve(&p, &SolverOptions::without_time_limit());
        let x = on_x(&p);
        assert_eq!(x.len(), 1);
        assert_eq!(s.report.failed, x);
        assert!(!s.report.kept.contains(&x[0]));
        assert_eq!(s.report.errors.len(), 1, "{:?}", s.report.errors);
        assert!(
            s.report.errors[0].contains("past this implementation's limit of 1,000,000 units from 0")
                && s.report.errors[0].contains("(1.6)")
        );
        let (_, without) = solved(";\n*   #R1 @PLACE(y=0)");
        assert_eq!(s.solution, without.solution);
        // where every coordinate is within the limit, the drawing is moved there
        let (_, near) = solved(";\n*   #R1 @PLACE(900000, 0)");
        let (x0, _) = at(&without, object(&p, "#R1"));
        assert_eq!(near.solution, moved(&without.solution, (900000.0 - x0, 0.0)));
        assert!(near.report.failed.is_empty() && near.report.errors.is_empty(), "{:?}", near.report.errors);
    }

    #[test]
    fn a_drawing_too_far_out_fails_every_absolute_coordinate_of_the_axis() {
        // two coordinates on x, each within the limit, put C1, right of both, beyond it
        let p = level(";\n*   #R1 @PLACE(999000, 0);\n*   #R2 @PLACE(999998, 0)");
        let s = solve(&p, &SolverOptions::without_time_limit());
        let x = on_x(&p);
        assert_eq!(x.len(), 2);
        assert_eq!(s.report.failed, x);
        assert_eq!(s.report.errors.len(), 2, "{:?}", s.report.errors);
        assert!(s
            .report
            .errors
            .iter()
            .all(|e| e.contains("past this implementation's limit of 1,000,000 units from 0") && e.contains("(1.6)")));
        assert!(x.iter().all(|f| !s.report.kept.contains(f)));
        let (_, without) = solved(";\n*   #R1 @PLACE(y=0);\n*   #R2 @PLACE(y=0)");
        assert_eq!(s.solution, without.solution);
    }

    #[test]
    fn a_drawing_that_its_distances_put_too_far_out_fails_its_absolute_coordinate() {
        // R1 at 0 and C1 1.2 10^6 right of it: the PLACE of R1 fails, and the level, solved again
        // without it, is laid out around the origin, within the limit
        let p = level(
            ";\n*   #R1 @PLACE(0, 0);\n*   #R1 #R2 @DISTANCE(\"left-to-right\", exact=600000);\n\
             *   #R2 #C1 @DISTANCE(\"left-to-right\", exact=600000)",
        );
        let s = solve(&p, &SolverOptions::without_time_limit());
        assert!(s.report.discarded.is_empty(), "{:?}", s.report.discarded);
        assert_eq!(s.report.failed, on_x(&p));
        assert_eq!(s.report.errors.len(), 1, "{:?}", s.report.errors);
        assert!(
            s.report.errors[0].contains("x = 1200000, past this implementation's limit of 1,000,000 units from 0")
                && s.report.errors[0].contains("(1.6)")
        );
        let (x1, _) = at(&s, object(&p, "#R1"));
        let (x3, _) = at(&s, object(&p, "#C1"));
        assert!(x3 - x1 == 1_200_000.0 && x1.abs().max(x3.abs()) <= 1e6, "{x1} {x3}");
    }

    #[test]
    fn a_drawing_too_far_out_with_no_absolute_coordinate_says_so() {
        // with no absolute coordinate on x, the extent of the drawing itself is too far out: it is
        // written as it is, with an error
        let (p, s) = solved("");
        assert!(on_x(&p).is_empty());
        let far = Solved { solution: moved(&s.solution, (2e6, 0.0)), report: s.report.clone() };
        let held = super::held(&p, far.clone(), |_| unreachable!("no absolute coordinate to fail"));
        assert_eq!(held.solution, far.solution);
        assert_eq!(held.report.errors.len(), 1, "{:?}", held.report.errors);
        assert!(
            held.report.errors[0]
                .contains("coordinates of the drawing lie past this implementation's limit of 1,000,000 units from 0")
                && held.report.errors[0].contains("the first the x of ")
                && held.report.errors[0].contains("(1.6)"),
            "{:?}",
            held.report.errors
        );
        // within the limit, nothing is said
        let near = Solved { solution: moved(&s.solution, (9e5, 0.0)), report: s.report.clone() };
        assert!(super::held(&p, near, |_| unreachable!()).report.errors.is_empty());
    }

    #[test]
    fn an_axis_that_its_shift_would_round_is_not_moved() {
        // 0.1000000000000001 less the least, -999999.7, is not a float: x keeps its coordinates as
        // written, and y, all 0, moves nothing; 0.1 less -999999.7 is
        let opts = SolverOptions::without_time_limit();
        let p = level(";\n*   #R1 @PLACE(-999999.7, 0);\n*   #R2 @PLACE(0.1000000000000001, 0)");
        assert!(super::of(&p, &opts, true).is_none());
        let p = level(";\n*   #R1 @PLACE(-999999.7, 0);\n*   #R2 @PLACE(0.1, 0)");
        assert!(super::of(&p, &opts, true).is_some());
    }
}
