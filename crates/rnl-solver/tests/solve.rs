//! Solves of levels of 0.4 through the public interface only, as a tool that solves does it. A
//! solve written back and read again (standard 2.8, 13.2, 13.7, chapter 17) is checked by the tests
//! of `rnl solve`, which places the dots of the branch points that a level of 0.4 writes back.

use rnl_runtime::problem::LevelProblem;
use rnl_runtime::solution::WirePoint;
use rnl_runtime::source::{MemoryProvider, Provider};
use rnl_runtime::Options;
use rnl_solver::{solve, SolverOptions};

fn problems(entry: &str, files: &dyn Provider) -> Vec<LevelProblem> {
    rnl_view::interpret(entry, None, files, &Options::solver()).unwrap_or_else(|e| panic!("{entry}: {e}")).problems
}

/// Two trees of one net, as two structures make them: routed apart by default, each joined by the
/// net's name, and as one with `join_trees`, every pin of the net in one connected drawing, each
/// wire given back by the first tree of its net. A tree of another net after them keeps its own
/// index, as the problem has it.
#[test]
fn join_trees_routes_the_trees_of_a_net_as_one() {
    let text = r#"* two trees
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }
.subckt two a b
R1 a n 1k
R2 n b 1k
R3 a n 1k
R4 n b 1k
R5 a m 1k
R6 m b 1k
* @RNL {
*   {#R1:2 #R2:1} @ROUTE-OBJECT;
*   {#R3:2 #R4:1} @ROUTE-OBJECT;
*   {#R5:2 #R6:1} @ROUTE-OBJECT;
* }
.ends
"#;
    let files = MemoryProvider::new().with("/w/two.sp", text);
    let p = problems("/w/two.sp", &files).into_iter().find(|p| p.title == "two").unwrap();
    assert_eq!(p.routes.iter().map(|r| r.net.as_str()).collect::<Vec<_>>(), ["n", "n", "m"]);
    // the parts the wires join the pins into, by their counts of pins
    let parts = |solved: &rnl_solver::Solved| {
        let mut part: Vec<std::collections::BTreeSet<String>> = Vec::new();
        for w in &solved.solution.wires {
            let mut ends: std::collections::BTreeSet<String> = w
                .points
                .iter()
                .filter_map(|q| match q {
                    WirePoint::Anchor(a) => Some(format!("{a:?}")),
                    WirePoint::Branch(b) => Some(format!("branch {b}")),
                    WirePoint::Bend(_) => None,
                })
                .collect();
            part.retain(|s| {
                let apart = s.is_disjoint(&ends);
                if !apart {
                    ends.extend(s.iter().cloned());
                }
                apart
            });
            part.push(ends);
        }
        let mut sizes: Vec<usize> =
            part.iter().map(|s| s.iter().filter(|k| !k.starts_with("branch")).count()).collect();
        sizes.sort_unstable();
        sizes
    };
    // to the seed of the line layout, which is quick; its skeleton is given back as the wires are
    // (`join_tests` in the crate)
    let options = SolverOptions::default().with_config(r#"limit="seed""#).unwrap();
    let apart = solve(&p, &options);
    assert!(apart.report.unrouted.is_empty(), "{:?}", apart.report.unrouted);
    assert_eq!(parts(&apart), [2, 2, 2], "{:?}", apart.solution.wires);
    let joined = solve(&p, &options.with_config("join_trees=true").unwrap());
    assert!(joined.report.unrouted.is_empty(), "{:?}", joined.report.unrouted);
    assert_eq!(parts(&joined), [2, 4], "{:?}", joined.solution.wires);
    // each wire by the first tree of its net in the problem: 0 for n, 2 for m
    let mut routes: Vec<usize> = joined.solution.wires.iter().map(|w| w.route).collect();
    routes.sort_unstable();
    routes.dedup();
    assert_eq!(routes, [0, 2], "{:?}", joined.solution.wires);
    let note = "join_trees: the 3 trees of the ROUTEs routed as 2, one for each net";
    assert!(joined.report.notes.iter().any(|n| n == note), "{:?}", joined.report.notes);
    assert!(joined.report.canonical_options.as_deref().is_some_and(|c| c.contains(";join_trees=true")));
}

/// A level whose search is stopped while it tries a group both stretched in bands and dissolved,
/// between the two: the solutions the bands made are held in the trial, the best among them, and
/// were lost, so that the level panicked, its best not made at a node. They are kept, and the level
/// is drawn. Two groups of two rows, their rows aligned across in the crossing order, try both.
/// The standard fill is dropped, so that what it adds to the ports and nets does not move the stop.
#[test]
fn a_search_stopped_between_bands_and_dissolved_keeps_what_the_bands_made() {
    let text = r#"* bands
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4"); @USE-PACKAGE(name="rnl-std-fill") {} }
.subckt bands vdd vss x y
R1 vdd g0c0r1 1k
R2 g0c0r1 vss 1k
R3 vdd g0c1r1 1k
R4 g0c1r1 vss 1k
R5 g0c0r1 g0c1r1 1k
R6 vdd g1c0r1 1k
R7 g1c0r1 vss 1k
R8 vdd g1c1r1 1k
R9 g1c1r1 vss 1k
R10 g1c0r1 g1c1r1 1k
R11 g0c1r1 g1c0r1 1k
* @RNL(author="model") {
*   {#R1::p #R2::p} @ALIGN("x");
*   {#R1 #R2} @ORDER("top-to-bottom");
*   {#R3::p #R4::p} @ALIGN("x");
*   {#R3 #R4} @ORDER("top-to-bottom");
*   {#R1 #R3} @ALIGN("y");
*   {#R2 #R4} @ALIGN("y");
*   {#R1 #R3 #R2 #R4 #R5} @GROUP;
*   {#R6::p #R7::p} @ALIGN("x");
*   {#R6 #R7} @ORDER("top-to-bottom");
*   {#R8::p #R9::p} @ALIGN("x");
*   {#R8 #R9} @ORDER("top-to-bottom");
*   {#R6 #R8} @ALIGN("y");
*   {#R7 #R9} @ALIGN("y");
*   {#R6 #R8 #R7 #R9 #R10} @GROUP;
*   #R3 #R6 @DISTANCE("left-to-right", min=12);
*   {#R3 #R7} @ALIGN("y");
*   {#R4 #R6} @ALIGN("y");
*   {&g0c0r1 &g0c1r1 &g1c0r1 &g1c1r1} @ROUTE-NET;
* }
.ends
"#;
    let files = MemoryProvider::new().with("/w/bands.sp", text);
    let p = problems("/w/bands.sp", &files).into_iter().find(|p| p.title == "bands").unwrap();
    // inside the first trial of the group dissolved, before it placed anything: another solver moves
    // the window, and it is found again from the work at which the level first tries both (here
    // about 127000000) to the last at which it has a batch of each half only (about
    // 141000000); this is its middle, so that a small change of the work before it keeps the stop inside. The group-tree
    // start of the lines layout refines as it did when the window was first found, before its
    // allowance was a share of the limit. The window was found with the line layout's order of then,
    // which it is given, and with the search given the whole limit, as it was before a share of it
    // was kept for the finish of the drawing (`finish_reserve`)
    let mut options = SolverOptions::default()
        .with_config(
            r#"limit="work", work=134000000, tree_work=false, finish_reserve=0, lines_order="current,crossings_and_bends,mirror_pairs,dots_near_pins,length,symbol_lines+wire_lines,area""#,
        )
        .unwrap();
    // the objectives the window was found with: crowding, the last default layer, ranks the
    // arrangements otherwise and moves it
    assert_eq!(options.objectives.layers.pop().map(|l| l.items[0].0.clone()).as_deref(), Some("crowding"));
    let solved = solve(&p, &options);
    let notes = solved.report.notes.join("\n");
    assert!(notes.contains("tried both stretched in bands and dissolved"), "{notes}");
    // stopped in the window: the group dissolved placed nothing, and the level has a batch of each
    // half only, where a stop after it has more
    assert!(notes.contains("in 2 batches over 2 settings of what is in it"), "{notes}");
    assert!(solved.report.errors.is_empty(), "{:?}", solved.report.errors);
    assert!(!solved.solution.placements.is_empty(), "{notes}");
}

/// A level with no ROUTE whose facts kept fix the position and the orientation of every component is
/// laid out as its first arrangement has it, with no arrangement searched; with ROUTEs, or with one
/// component left free, the search runs as before. With no ROUTE, each pin's net is named by a label
/// stub, whose label the facts place too.
#[test]
fn a_level_its_facts_fix_with_no_route_takes_its_first_arrangement() {
    let text = |c1: &str, routes: bool| {
        let nets = if routes {
            ["{#R1:2 #R2:1} @ROUTE-OBJECT;", "{#R1:1 #C1:1} @ROUTE-OBJECT;", "{#R2:2 #C1:2} @ROUTE-OBJECT;"]
                .map(String::from)
                .to_vec()
        } else {
            [
                ("R1", "p", -2, 0, 0),
                ("R1", "n", 2, 0, 180),
                ("R2", "p", 10, 0, 0),
                ("R2", "n", 14, 0, 180),
                ("C1", "p", 6, 10, 270),
                ("C1", "n", 6, 6, 90),
            ]
            .into_iter()
            .map(|(c, pin, x, y, r)| {
                let stub = format!("%l_{c}_{pin} = $NET_LABEL_STUB @ATTACH #{c}::{pin};");
                format!("{stub}\n*   %l_{c}_{pin}::l @PLACE({x}, {y}) => @ORIENT(\"R{r}\");")
            })
            .collect()
        };
        let routes = nets.join("\n*   ");
        format!(
            r#"* fixed
* @RNL(type="header") {{ @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }}
R1 1 2 1k
R2 2 3 1k
C1 1 3 1p
* @RNL {{
*   #R1 @PLACE(0, 0) => @ORIENT("R90");
*   #R2 @PLACE(12, 0) => @ORIENT("R90");
*   {c1}
*   {routes}
* }}
"#
        )
    };
    let note = "no arrangement is searched";
    let options = SolverOptions::default().with_config(r#"limit="seed""#).unwrap();
    let fixed = r#"#C1 @PLACE(6, 8) => @ORIENT("R0");"#;
    let free = r#"#C1 @ORIENT("R0");"#;
    for (c1, routes, searched) in [(fixed, false, false), (fixed, true, true), (free, false, true)] {
        let files = MemoryProvider::new().with("/w/fixed.sp", &text(c1, routes));
        let p = problems("/w/fixed.sp", &files).into_iter().next().unwrap();
        let solved = solve(&p, &options);
        let notes = solved.report.notes.join("\n");
        assert_eq!(!notes.contains(note), searched, "{c1} {routes}: {notes}");
        let wires = if routes { 3 } else { 0 };
        assert_eq!(solved.solution.wires.len(), wires, "{c1} {routes}: the ROUTEs are routed");
        if c1 == fixed {
            let at = |k: usize| solved.solution.placements.iter().find(|pl| pl.object == k).and_then(|pl| pl.at());
            let place = |label: &str| p.objects.iter().position(|o| o.label == label).unwrap();
            assert_eq!(at(place("#R2")), Some((12.0, 0.0)));
            assert_eq!(at(place("#C1")), Some((6.0, 8.0)));
        }
    }
}

struct StepClock {
    step: f64,
    limit: f64,
    reads: std::cell::Cell<u64>,
    reads_after_limit: std::cell::Cell<u64>,
}

impl StepClock {
    fn new(step: f64, limit: f64) -> Self {
        Self { step, limit, reads: std::cell::Cell::new(0), reads_after_limit: std::cell::Cell::new(0) }
    }

    fn reads(&self) -> u64 {
        self.reads.get()
    }

    fn reads_after_limit(&self) -> u64 {
        self.reads_after_limit.get()
    }
}

impl rnl_solver::Clock for StepClock {
    fn elapsed(&self) -> f64 {
        let n = self.reads.get();
        let now = n as f64 * self.step;
        self.reads.set(n + 1);
        if now >= self.limit {
            self.reads_after_limit.set(self.reads_after_limit.get() + 1);
        }
        now
    }
}

fn assert_kept_facts_hold(p: &LevelProblem, solved: &rnl_solver::Solved) {
    let mut drawn = vec![rnl_runtime::previous::Drawn { at: [None, None], orient: None }; p.objects.len()];
    for placed in &solved.solution.placements {
        drawn[placed.object] = rnl_runtime::previous::Drawn { at: [placed.x, placed.y], orient: placed.orient };
    }
    for &f in &solved.report.kept {
        assert_eq!(
            rnl_solver::problem_fact_holds_as_drawn(p, &drawn, f, 1.00001e-6),
            Some(true),
            "kept fact {f} failed on drawn solution"
        );
    }
}

fn placed_grid_netlist(n: usize, unplaced_every: usize, conflicts: usize) -> String {
    let cols = (n as f64).sqrt().ceil() as usize;
    let mut lines = vec![
        format!("* Grid of {n} resistors"),
        r#"* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }"#.to_string(),
    ];
    for i in 0..n {
        lines.push(format!("R{i} n{i} n{} 1k", (i + 1) % n));
    }
    lines.push("* @RNL {".to_string());
    let mut stmts = Vec::new();
    for i in 0..n {
        if unplaced_every > 0 && i % unplaced_every == 0 {
            continue;
        }
        let row = i / cols;
        let col = if row.is_multiple_of(2) { i % cols } else { cols - 1 - (i % cols) };
        stmts.push(format!(r#"#R{i} @PLACE({}, {}) => @ORIENT("R0")"#, col * 12, row * 10));
    }
    for i in 0..conflicts {
        let a = i % n;
        let b = (i + 7) % n;
        if i % 2 == 0 {
            stmts.push(format!(r#"{{#R{a} #R{b}}} @ALIGN("y")"#));
        } else {
            stmts.push(format!(r#"#R{a} #R{b} @DISTANCE("x", min=20)"#));
        }
    }
    for i in 0..n {
        let j = (i + 1) % n;
        stmts.push(format!("&n{j} @WIRE {{#R{i}::n #R{j}::p}}"));
    }
    let last = stmts.len().saturating_sub(1);
    for (idx, s) in stmts.into_iter().enumerate() {
        let sep = if idx < last { ";" } else { "" };
        lines.push(format!("*   {s}{sep}"));
    }
    lines.push("* }".to_string());
    lines.push(".end".to_string());
    lines.join("\n") + "\n"
}

fn shared_net_mos_netlist(n: usize, unplaced_every: usize) -> String {
    let cols = (n as f64).sqrt().ceil() as usize;
    let mut lines = vec![
        format!("* Grid of {n} MOSFETs sharing ground net 0"),
        r#"* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }"#.to_string(),
        ".model nch nmos level=1 vto=0.5".to_string(),
    ];
    for i in 0..n {
        lines.push(format!("M{i} n{} n{i} 0 0 nch W=2u L=0.5u", (i + 1) % n));
    }
    lines.push("* @RNL {".to_string());
    let mut stmts = Vec::new();
    for i in 0..n {
        if unplaced_every > 0 && i % unplaced_every == 0 {
            continue;
        }
        let row = i / cols;
        let col = if row.is_multiple_of(2) { i % cols } else { cols - 1 - (i % cols) };
        stmts.push(format!(r#"#M{i} @PLACE({}, {}) => @ORIENT("R0")"#, col * 14, row * 12));
    }
    for i in 0..n {
        let j = (i + 1) % n;
        stmts.push(format!("&n{j} @WIRE {{#M{i}::d #M{j}::g}}"));
    }
    let last = stmts.len().saturating_sub(1);
    for (idx, s) in stmts.into_iter().enumerate() {
        let sep = if idx < last { ";" } else { "" };
        lines.push(format!("*   {s}{sep}"));
    }
    lines.push("* }".to_string());
    lines.push(".end".to_string());
    lines.join("\n") + "\n"
}

/// Regression test for #1024: a large placed 0.4 level stops deterministically on both a
/// stepping clock (in `structure` and in `tree`) and a matching work budget, keeping valid
/// placements, every kept fact, and reading the clock only a bounded number of times after limit.
#[test]
fn large_placed_grid_stops_on_time_and_work_limits() {
    let n = 800;
    let text = placed_grid_netlist(n, 0, 0);
    let files = MemoryProvider::new().with("/w/grid800.sp", &text);
    let p = problems("/w/grid800.sp", &files).into_iter().next().unwrap();
    let options = SolverOptions::default().with_config(r#"limit="time",seconds=10"#).unwrap();
    // Stop inside `structure` (~7_100 readings) and inside `tree` (~18_000 readings).
    for step in [10.0 / 7_100.0, 10.0 / 18_000.0] {
        let clock = StepClock::new(step, 10.0);
        let solved = rnl_solver::solve_with_clock(&p, &options, &clock);
        assert!(solved.report.errors.is_empty(), "{:?}", solved.report.errors);
        assert_eq!(solved.report.kept.len(), p.facts.len());
        let budget = solved.report.budget.unwrap();
        assert_eq!(budget.reason, rnl_solver::StopReason::Time, "{:?}", solved.report.notes);
        assert!(!solved.solution.placements.is_empty());
        assert_kept_facts_hold(&p, &solved);
        assert!(
            clock.reads_after_limit() <= 16,
            "step={step}: clock read {} times after limit (total {})",
            clock.reads_after_limit(),
            clock.reads()
        );

        let work_cfg = format!(r#"limit="work",work={}"#, budget.work);
        let work_opts = SolverOptions::default().with_config(&work_cfg).unwrap();
        let replayed = rnl_solver::solve(&p, &work_opts);
        assert!(replayed.report.errors.is_empty(), "{:?}", replayed.report.errors);
        let rep_budget = replayed.report.budget.unwrap();
        assert_eq!(rep_budget.reason, rnl_solver::StopReason::Work);
        assert!(rep_budget.work <= budget.work);
        assert_eq!(replayed.solution.placements, solved.solution.placements);
        assert_kept_facts_hold(&p, &replayed);
    }
}

/// Regression test for #1024: a large partially placed level with conflicting constraints and a
/// large shared-net MOSFET level both stop deterministically on a stepping clock and on a work
/// budget, preserving valid placements and every kept fact.
#[test]
fn large_partially_placed_and_shared_net_levels_stop_on_time_and_work_limits() {
    let text = placed_grid_netlist(600, 10, 200);
    let files = MemoryProvider::new().with("/w/partial600.sp", &text);
    let p = problems("/w/partial600.sp", &files).into_iter().next().unwrap();
    let options = SolverOptions::default().with_config(r#"limit="time",seconds=1"#).unwrap();
    let clock = StepClock::new(1.0 / 12_000.0, 1.0);
    let solved = rnl_solver::solve_with_clock(&p, &options, &clock);
    assert!(solved.report.errors.is_empty(), "{:?}", solved.report.errors);
    let budget = solved.report.budget.unwrap();
    assert_eq!(budget.reason, rnl_solver::StopReason::Time, "{:?}", solved.report.notes);
    assert!(!solved.solution.placements.is_empty());
    assert!(!solved.report.kept.is_empty());
    assert_kept_facts_hold(&p, &solved);
    assert!(clock.reads_after_limit() <= 16, "clock read {} times after limit", clock.reads_after_limit());

    let work_opts = SolverOptions::default().with_config(&format!(r#"limit="work",work={}"#, budget.work)).unwrap();
    let replayed = rnl_solver::solve(&p, &work_opts);
    assert!(replayed.report.errors.is_empty(), "{:?}", replayed.report.errors);
    assert_eq!(replayed.report.budget.unwrap().reason, rnl_solver::StopReason::Work);
    assert!(!replayed.solution.placements.is_empty());
    assert_kept_facts_hold(&p, &replayed);

    let mos = shared_net_mos_netlist(400, 10);
    let files = MemoryProvider::new().with("/w/mos400.sp", &mos);
    let p = problems("/w/mos400.sp", &files).into_iter().next().unwrap();
    let options = SolverOptions::default().with_config(r#"limit="time",seconds=2"#).unwrap();
    let clock = StepClock::new(2.0 / 10_000.0, 2.0);
    let solved = rnl_solver::solve_with_clock(&p, &options, &clock);
    assert!(solved.report.errors.is_empty(), "{:?}", solved.report.errors);
    let budget = solved.report.budget.unwrap();
    assert_eq!(budget.reason, rnl_solver::StopReason::Time, "{:?}", solved.report.notes);
    assert!(!solved.solution.placements.is_empty());
    assert!(!solved.report.kept.is_empty());
    assert_kept_facts_hold(&p, &solved);
    assert!(clock.reads_after_limit() <= 16, "clock read {} times after limit", clock.reads_after_limit());

    let work_opts = SolverOptions::default().with_config(&format!(r#"limit="work",work={}"#, budget.work)).unwrap();
    let replayed = rnl_solver::solve(&p, &work_opts);
    assert!(replayed.report.errors.is_empty(), "{:?}", replayed.report.errors);
    assert_eq!(replayed.report.budget.unwrap().reason, rnl_solver::StopReason::Work);
    assert!(!replayed.solution.placements.is_empty());
    assert_kept_facts_hold(&p, &replayed);
}
