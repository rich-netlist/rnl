//! Properties of solves on generated levels: what a level's absolute coordinates and the order of
//! its statements may change, and what they may not, and what a work limit bounds.
//!
//! The levels are made from a fixed xorshift sequence, so every run solves the same ones: a row of
//! resistors and capacitors in an ORDER, some of them PLACEd on each axis, sometimes a text at a
//! point, and sometimes a title that no fact places, which the solve puts where the resolution does.
//!
//! - **Moving every absolute coordinate by one amount moves the drawing alone** (the gauge,
//!   `gauge.rs`), whatever the amount, as at least one of each axis is of a symbol: every placement,
//!   branch point and bend is moved by it, and the same facts are kept, discarded and failed.
//! - **The order the PLACEs are written in changes nothing** when none of them is discarded: the
//!   same drawing, and facts of the same labels kept.
//! - **A work limit bounds the work reported, and the work reported replays the solve.**

use rnl_runtime::problem::LevelProblem;
use rnl_runtime::solution::{Solution, WirePoint};
use rnl_runtime::source::MemoryProvider;
use rnl_runtime::Options;
use rnl_solver::{solve, RunLimit, Solved, SolverOptions};

/// A fixed xorshift sequence.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

/// A level as the generator makes it: its elements, their places on each axis and an optional text
/// at a point, written as statements in `order`.
struct Level {
    elements: Vec<&'static str>,
    /// The PLACEs: an element, and its x and y, either of which may be left free.
    places: Vec<(usize, Option<f64>, Option<f64>)>,
    note: Option<(f64, f64)>,
    title: bool,
}

impl Level {
    fn generate(rng: &mut Rng) -> Level {
        let n = 2 + rng.below(3) as usize;
        let elements: Vec<&'static str> = (0..n)
            .map(|i| if rng.below(3) == 0 { ["C1", "C2", "C3", "C4"][i] } else { ["R1", "R2", "R3", "R4"][i] })
            .collect();
        // left to right as the ORDER has them, far enough apart for every symbol, so that no PLACE
        // conflicts with it; one element always placed on both axes, so that each axis has a
        // coordinate of a symbol
        let mut places = Vec::new();
        let mut x = 0.0;
        for i in 0..n {
            x += 12.0 + rng.below(16) as f64;
            let y = rng.below(5) as f64 - 2.0;
            match (i, rng.below(3)) {
                (0, _) => places.push((i, Some(x), Some(y))),
                (_, 0) => places.push((i, Some(x), None)),
                (_, 1) => places.push((i, None, Some(y))),
                _ => {}
            }
        }
        let note = (rng.below(2) == 0).then(|| (rng.below(40) as f64 - 10.0 + 0.5, 12.0 + rng.below(4) as f64));
        let title = rng.below(2) == 0;
        Level { elements, places, note, title }
    }

    /// The netlist, its absolute coordinates moved by `(dx, dy)` and its PLACEs written in `order`.
    fn text(&self, (dx, dy): (f64, f64), order: &[usize]) -> String {
        let mut netlist = String::from(
            "* g\n* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }\n",
        );
        for (i, e) in self.elements.iter().enumerate() {
            let value = if e.starts_with('C') { "1p" } else { "1k" };
            // the last to ground, a symbol of its own that the solve places
            let to = if i + 1 == self.elements.len() { "0".to_string() } else { format!("n{}", i + 1) };
            netlist.push_str(&format!("{e} n{i} {to} {value}\n"));
        }
        let names: Vec<String> = self.elements.iter().map(|e| format!("#{e}")).collect();
        let mut body = vec![format!("{{{}}} @ORDER(\"left-to-right\")", names.join(" "))];
        for &k in order {
            let (i, x, y) = self.places[k];
            let at = |v: Option<f64>, d: f64| v.map_or_else(|| "_".to_string(), |v| format!("{}", v + d));
            body.push(format!("{} @PLACE({}, {})", names[i], at(x, dx), at(y, dy)));
        }
        if let Some((x, y)) = self.note {
            body.push(format!("({}, {}) @TEXT(\"a note\")", x + dx, y + dy));
        }
        if self.title {
            body.push("(_, _) @TEXT(\"a title\")".to_string());
        }
        netlist.push_str("* @RNL {\n");
        for s in &body {
            netlist.push_str(&format!("*   {s};\n"));
        }
        netlist.push_str("* }\n.end\n");
        netlist
    }

    fn written(&self) -> Vec<usize> {
        (0..self.places.len()).collect()
    }
}

fn level(text: &str) -> LevelProblem {
    let files = MemoryProvider::new().with("/w/g.sp", text);
    let mut problems = rnl_view::interpret("/w/g.sp", None, &files, &Options::solver())
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
        .problems;
    assert_eq!(problems.len(), 1, "{text}");
    problems.remove(0)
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

/// What became of the facts, by index.
fn facts(s: &Solved) -> (Vec<usize>, Vec<usize>, Vec<usize>) {
    (s.report.kept.clone(), s.report.discarded.iter().map(|d| d.fact).collect(), s.report.failed.clone())
}

#[test]
fn moving_every_absolute_coordinate_by_one_amount_moves_the_drawing_alone() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let options = SolverOptions::without_time_limit();
    for case in 0..10 {
        let g = Level::generate(&mut rng);
        let text = g.text((0.0, 0.0), &g.written());
        let first = solve(&level(&text), &options);
        assert!(first.report.errors.is_empty(), "case {case}: {:?}\n{text}", first.report.errors);
        // whole steps of the grid, half and quarter steps, and both at once
        for d in [(7.0, -3.0), (0.5, 0.0), (-2.25, 10.75), (1000.0, 0.5)] {
            let other = solve(&level(&g.text(d, &g.written())), &options);
            assert_eq!(other.solution, moved(&first.solution, d), "case {case} moved by {d:?}\n{text}");
            assert_eq!(facts(&other), facts(&first), "case {case} moved by {d:?}\n{text}");
        }
    }
}

#[test]
fn the_order_the_places_are_written_in_changes_nothing() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let options = SolverOptions::without_time_limit();
    for case in 0..10 {
        let g = Level::generate(&mut rng);
        let written = g.written();
        let text = g.text((0.0, 0.0), &written);
        let p = level(&text);
        let first = solve(&p, &options);
        assert!(first.report.discarded.is_empty(), "case {case}: {:?}\n{text}", first.report.discarded);
        let labels = |p: &LevelProblem, s: &Solved| {
            let mut l: Vec<String> = s.report.kept.iter().map(|&f| p.facts[f].label.clone()).collect();
            l.sort();
            l
        };
        let mut reversed = written.clone();
        reversed.reverse();
        let mut rotated = written.clone();
        rotated.rotate_left(1);
        for order in [reversed, rotated] {
            let other_text = g.text((0.0, 0.0), &order);
            let q = level(&other_text);
            let other = solve(&q, &options);
            assert_eq!(other.solution, first.solution, "case {case}, PLACEs in the order {order:?}\n{other_text}");
            assert_eq!(labels(&q, &other), labels(&p, &first), "case {case}, PLACEs in the order {order:?}");
        }
    }
}

/// A limit of work bounds the whole work of a level, its search and the finish of its drawing
/// both; replayed by the canonical options it reports, its limit the work done and its search
/// ending where it ended, the level is solved alike, with the same work and the same record written
/// byte for byte.
#[test]
fn a_work_limit_bounds_the_work_and_the_work_replays_the_solve() {
    let mut rng = Rng(0xd1b5_4a32_d192_ed03);
    for case in 0..6 {
        let g = Level::generate(&mut rng);
        let text = g.text((0.0, 0.0), &g.written());
        let p = level(&text);
        let whole = solve(&p, &SolverOptions::without_time_limit()).report.budget.expect("a budget").work;
        for limit in [whole / 10, whole / 3, whole, whole * 2] {
            let limit = limit.max(1);
            let options =
                SolverOptions { run_limit: Some(RunLimit::Work(limit)), ..SolverOptions::without_time_limit() };
            let s = solve(&p, &options);
            let budget = s.report.budget.expect("a budget");
            assert!(budget.work <= limit, "case {case}: {} work against a limit of {limit}\n{text}", budget.work);
            // as a file records it: the canonical options of the report, its limit the work done
            let canonical = s.report.canonical_options.as_deref().expect("canonical options");
            let again = SolverOptions::parse(canonical).unwrap_or_else(|e| panic!("{e}: {canonical}"));
            assert_eq!(again.run_limit, Some(RunLimit::Work(budget.work)), "{canonical}");
            assert!(again.search_work.is_some_and(|w| w <= budget.work), "{canonical}");
            let replayed = solve(&p, &again);
            assert_eq!(
                replayed.solution, s.solution,
                "case {case}, limit {limit}: the replay by {} differs",
                budget.work
            );
            assert_eq!(facts(&replayed), facts(&s), "case {case}, limit {limit}");
            assert_eq!(replayed.report.budget.map(|b| b.work), Some(budget.work), "case {case}, limit {limit}");
            let written = |x: &Solved| rnl_runtime::solution::write_record(&p, &x.solution, "test", "").record;
            assert_eq!(written(&replayed), written(&s), "case {case}, limit {limit}");
        }
    }
}
