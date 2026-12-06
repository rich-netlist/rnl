//! The solver's options: the tolerance (11.7), the grid, the layered objectives, the budget of the
//! router and the time limit of the resolution (the draft 0.3, 8.5), and their canonical text,
//! which the options digest of the hash, `sig2`, covers (chapter 17).
//!
//! The objectives are configured in **layers**: the objectives of a layer add up with their
//! weights, layers rank lexicographically, the first layer first, and a value of a layer within its
//! tolerance of the least value of that layer counts as equal to it. An objective left out is off:
//! it is not computed, does not order candidates and breaks no ties. A solve may be given the
//! objectives by which the lines layout ranks its drawings ([`OBJECTIVES`]), `crowding` by default
//! ([`DEFAULT_LAYERS`]); the group-tree layout it starts from ranks by fixed layers before them
//! ([`TREE_LAYERS`]).
//!
//! [`SolverOptions::canonical`] writes every setting that changes the result in a fixed order,
//! numbers by `fmt_num`, so the same options give the same text, and so the same hash, on every
//! platform. [`SolverOptions::parse`] reads that text back, and [`SolverOptions::with_overrides`]
//! reads some of its settings over other options, as `rnl solve --solver-options` does:
//!
//! ```text
//! tolerance=0.000001;grid=1;objectives=crowding;budget=astar_expansions:200000;time_limit=5
//! ```
//!
//! - `objectives` lists the layers in order, separated by `,`; the objectives of a layer are
//!   separated by `+`, each with `*` and its weight when the weight is not 1, and a layer with a
//!   tolerance other than 0 ends with `~` and the tolerance: `crowding+overlaps*2~0.5`. A layer is
//!   a sum, so the order of its objectives means nothing: the text writes them sorted by name,
//!   and `overlaps*2+crowding` reads as the same layer. `none` is no objective at all.
//! - `grid` is a number, or `none` to leave free coordinates where the LP puts them.
//! - `budget` lists `name:count` pairs separated by `,`, now only `astar_expansions`.
//! - `time_limit` is a number of seconds, or `none` for no limit.

use rnl_runtime::geom::{fmt_num, TOL};

/// The time limit of the toolkit, in seconds: the standard does not fix one (the draft 0.3, 8.5).
pub const DEFAULT_TIME_LIMIT: f64 = 5.0;

/// The share of a level's limit kept for the finish of the drawing its search takes
/// (`SolverOptions::finish_reserve`).
pub const DEFAULT_FINISH_RESERVE: f64 = 0.05;

/// The largest share of a level's limit that may be kept for the finish: the search keeps half.
pub const MOST_FINISH_RESERVE: f64 = 0.5;

/// The objectives a solve may be given (`objectives`): those by which the lines layout ranks its
/// drawings, after its fixed ranks and before `lines_order` ([`crate::table::LINES_ORDER`]).
pub const OBJECTIVES: [&str; 4] = ["overlaps", "crowding", "misleading", "wire_over_symbol"];

/// The layers the group-tree layout that the lines layout starts from ranks its arrangements by,
/// before the objectives given ([`Objectives::in_force`]), one objective each with weight 1: the
/// prototype's order, which the user kept on 2026-10-16 (plan 5.4). No setting changes them.
pub(crate) const TREE_LAYERS: [&str; 9] = [
    "current_direction",
    "turns",
    "component_alignment",
    "distribution",
    "symmetry",
    "area",
    "crossings",
    "wire_length",
    "aspect",
];

/// The default layers: `crowding`, so that the texts a 0.4 level writes over symbols or other
/// texts decide between arrangements that the group-tree layers leave equal, and the lines layout
/// ranks its trees by them after the joins left (13.3).
pub const DEFAULT_LAYERS: [&str; 1] = ["crowding"];

/// The largest weight of an item of `lines_order`: a layer weighs a few items against each other,
/// and a drawing cut short still ranks after every whole one.
pub const MAX_LINES_WEIGHT: u32 = 1000;

/// The items by which the line layout ranks its drawings after the facts, the false joins, the
/// annotations and the rules (`lines_order`), as [`crate::table::LINES_ORDER`] names them.
pub const LINES_ITEMS: [&str; 8] = [
    "current",
    "crossings_and_bends",
    "mirror_pairs",
    "dots_near_pins",
    "length",
    "wire_lines",
    "symbol_lines",
    "area",
];

/// The default of `lines_order`, as the user set it on 2026-11-17 from the settings they solve with:
/// the pins against their CURRENT, then the crossings and bends, then alignment, one layer in which a
/// line of the wires counts two and a row or column of the symbols one, then the length and the area.
/// The hidden ports, the heights of the grounds and supplies, the mirror pairs off their axis and the
/// dots near pins do not rank.
pub const DEFAULT_LINES_ORDER: &str = "current,crossings_and_bends,symbol_lines+wire_lines*2,length,area";

/// The layers by which the line layout ranks its drawings after its rules (`lines_order`), the
/// most important first, as `objectives` writes layers: layers separated by commas, the items of a
/// layer joined by +, a weight as name*2. An item left out does not rank; `none` ranks by none.
/// A layer takes no tolerance: the line layout sorts its drawings by this order, which must be
/// one.
#[derive(Clone, Debug, PartialEq)]
pub struct LinesOrder {
    pub layers: Vec<Layer>,
}

impl Default for LinesOrder {
    fn default() -> Self {
        LinesOrder::parse(DEFAULT_LINES_ORDER).expect("the default lines_order reads")
    }
}

impl LinesOrder {
    /// As `lines_order` writes it, each layer's items by name, as `objectives` does.
    pub fn canonical(&self) -> String {
        if self.layers.is_empty() {
            return "none".to_string();
        }
        let layer = |l: &Layer| {
            let mut sorted: Vec<&(String, u32)> = l.items.iter().collect();
            sorted.sort();
            let items: Vec<String> = sorted
                .into_iter()
                .map(|(name, weight)| if *weight == 1 { name.clone() } else { format!("{name}*{weight}") })
                .collect();
            items.join("+")
        };
        self.layers.iter().map(layer).collect::<Vec<_>>().join(",")
    }

    /// From its text: every name known ([`LINES_ITEMS`]), none twice, every weight a count from 1
    /// to [`MAX_LINES_WEIGHT`], no layer empty, no tolerance.
    pub fn parse(text: &str) -> Result<LinesOrder, String> {
        if text.trim() == "none" {
            return Ok(LinesOrder { layers: Vec::new() });
        }
        let mut layers = Vec::new();
        let mut seen: Vec<String> = Vec::new();
        for layer in text.split(',') {
            if layer.contains('~') {
                return Err("lines_order takes no tolerance: the line layout sorts its drawings by it".into());
            }
            let mut parsed = Vec::new();
            for item in layer.split('+') {
                let (name, weight) = match item.split_once('*') {
                    Some((name, w)) => {
                        let w = w.trim();
                        let weight = w
                            .parse::<u32>()
                            .map_err(|_| format!("the weight of `{}` is not a count: `{w}`", name.trim()))?;
                        (name.trim(), weight)
                    }
                    None => (item.trim(), 1),
                };
                if name.is_empty() {
                    return Err("a layer of lines_order is empty".into());
                }
                if !LINES_ITEMS.contains(&name) {
                    return Err(format!("lines_order has no item `{name}`; its items are {}", LINES_ITEMS.join(", ")));
                }
                if seen.iter().any(|s| s == name) {
                    return Err(format!("the item `{name}` is given twice in lines_order"));
                }
                if weight == 0 {
                    return Err(format!("the weight of `{name}` is 0; leave the item out to turn it off"));
                }
                if weight > MAX_LINES_WEIGHT {
                    return Err(format!("the weight of `{name}` is above {MAX_LINES_WEIGHT}"));
                }
                seen.push(name.to_string());
                parsed.push((name.to_string(), weight));
            }
            parsed.sort();
            layers.push(Layer { items: parsed, tolerance: 0.0 });
        }
        Ok(LinesOrder { layers })
    }

    /// Whether an item ranks.
    pub fn takes(&self, name: &str) -> bool {
        self.layers.iter().any(|l| l.items.iter().any(|(n, _)| n == name))
    }
}

/// One layer of objectives: their weighted sum is one component of a candidate's score.
#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    /// The objectives, by name ([`OBJECTIVES`], or [`TREE_LAYERS`] inside the solver), with their
    /// weights. Their order means nothing:
    /// [`SolverOptions::parse`] gives them sorted by name, and the canonical text writes them so.
    pub items: Vec<(String, u32)>,
    /// Where candidates are ranked, a value of this layer no more than this above the least value
    /// of the layer counts as equal to it, and the next layer decides among those (plan 5.8); 0 by
    /// default. Each layer is held against its least value, never one candidate against another,
    /// so the ranking is well defined whatever the tolerances. The coordinate LP of a candidate
    /// has layers of its own, linear stand-ins (plan 5.6), and keeps each of their optima
    /// exactly: this tolerance does not reach it.
    pub tolerance: f64,
}

impl Layer {
    /// A layer of one objective with weight 1 and no tolerance.
    pub fn single(name: &str) -> Layer {
        Layer { items: vec![(name.to_string(), 1)], tolerance: 0.0 }
    }
}

/// The objectives, layer by layer, the most important first.
#[derive(Clone, Debug, PartialEq)]
pub struct Objectives {
    pub layers: Vec<Layer>,
}

impl Default for Objectives {
    fn default() -> Self {
        Objectives { layers: DEFAULT_LAYERS.iter().map(|name| Layer::single(name)).collect() }
    }
}

impl Objectives {
    /// No objective: the solver only satisfies the facts.
    pub fn none() -> Objectives {
        Objectives { layers: Vec::new() }
    }

    /// The layer of an objective, none when it is off.
    pub fn layer_of(&self, name: &str) -> Option<usize> {
        self.layers.iter().position(|layer| layer.items.iter().any(|(n, _)| n == name))
    }

    /// Whether an objective is on.
    pub fn is_on(&self, name: &str) -> bool {
        self.layer_of(name).is_some()
    }

    /// The layers a solve ranks by: those of the group-tree layout the lines layout starts from
    /// ([`TREE_LAYERS`]), then these.
    pub(crate) fn in_force(&self) -> Objectives {
        let mut layers: Vec<Layer> = TREE_LAYERS.iter().map(|name| Layer::single(name)).collect();
        layers.extend(self.layers.iter().cloned());
        Objectives { layers }
    }

    fn canonical(&self) -> String {
        if self.layers.is_empty() {
            return "none".to_string();
        }
        let layer = |l: &Layer| {
            // a layer is a sum: its objectives by name, so that equal layers are written alike
            let mut sorted: Vec<&(String, u32)> = l.items.iter().collect();
            sorted.sort();
            let items: Vec<String> = sorted
                .into_iter()
                .map(|(name, weight)| if *weight == 1 { name.clone() } else { format!("{name}*{weight}") })
                .collect();
            let mut text = items.join("+");
            if l.tolerance != 0.0 {
                text.push('~');
                text.push_str(&fmt_num(l.tolerance));
            }
            text
        };
        self.layers.iter().map(layer).collect::<Vec<_>>().join(",")
    }

    fn parse(text: &str) -> Result<Objectives, String> {
        if text.trim() == "none" {
            return Ok(Objectives::none());
        }
        let mut layers = Vec::new();
        for layer in text.split(',') {
            let (items, tolerance) = match layer.split_once('~') {
                Some((items, t)) => (items, number("the tolerance of a layer", t)?),
                None => (layer, 0.0),
            };
            let mut parsed = Vec::new();
            for item in items.split('+') {
                let (name, weight) = match item.split_once('*') {
                    Some((name, w)) => {
                        let w = w.trim();
                        (
                            name.trim(),
                            w.parse::<u32>()
                                .map_err(|_| format!("the weight of `{}` is not a count: `{w}`", name.trim()))?,
                        )
                    }
                    None => (item.trim(), 1),
                };
                parsed.push((name.to_string(), weight));
            }
            parsed.sort();
            layers.push(Layer { items: parsed, tolerance });
        }
        let objectives = Objectives { layers };
        objectives.validate()?;
        Ok(objectives)
    }

    /// Every name known, none twice, every weight at least 1, every tolerance finite and not
    /// negative, no layer empty.
    pub fn validate(&self) -> Result<(), String> {
        let mut seen: Vec<&str> = Vec::new();
        for layer in &self.layers {
            if layer.items.is_empty() {
                return Err("a layer of objectives is empty".to_string());
            }
            if !(layer.tolerance.is_finite() && layer.tolerance >= 0.0) {
                return Err(format!("the tolerance of a layer must be a number not below 0, not {}", layer.tolerance));
            }
            for (name, weight) in &layer.items {
                if !OBJECTIVES.contains(&name.as_str()) {
                    return Err(format!(
                        "no objective is called `{name}`; the objectives are {}",
                        OBJECTIVES.join(", ")
                    ));
                }
                if seen.contains(&name.as_str()) {
                    return Err(format!("the objective `{name}` is given twice"));
                }
                if *weight == 0 {
                    return Err(format!("the weight of `{name}` is 0; leave the objective out to turn it off"));
                }
                seen.push(name);
            }
        }
        Ok(())
    }
}

/// How much work the router may do, counted in steps rather than time so that its result does not
/// depend on the machine (plan 5.9). When the count runs out for a net, the net is left in parts.
///
/// The resolution of 8.5 has no budget of work: only the time limit bounds it
/// ([`SolverOptions::time_limit`], the draft 0.3, 8.5). The witness taken as written and the
/// solver's own uses of the resolution, for the relations of a candidate and the coordinate LP,
/// stay counted, by caps that the implementation fixes rather than options (`Caps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Budget {
    /// The cells the router expands for one net.
    pub astar_expansions: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Budget { astar_expansions: 200_000 }
    }
}

/// Where the lines layout's group-tree start stops refining its arrangement (`tree_work`): at a
/// work of the level, or not before its search ends or the budget runs out. A solve reports it
/// with its work, so that a run replays alike; left out, the solver takes the lesser of its
/// estimate of five seconds and three tenths of the level's limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeWork {
    /// When the level's work reaches this count.
    At(u64),
    /// Not before its search ends or the budget runs out (`tree_work=false`).
    Off,
}

impl TreeWork {
    /// As a setting: `tree_work=U` or `tree_work=false`.
    pub fn setting(self) -> String {
        match self {
            TreeWork::At(w) => format!("tree_work={w}"),
            TreeWork::Off => "tree_work=false".to_string(),
        }
    }
}

/// The work that the uses of the resolution other than the resolution of 8.5 itself may do: the
/// witness taken as written (`crate::resolve`), the relations of a candidate taken in after the
/// facts kept, the analysis of the rows, and the coordinate LP. They are not the checks of 8.5,
/// which only the time limit bounds ([`SolverOptions::time_limit`]); they are counted, so that
/// their result does not depend on the machine, by caps that the implementation fixes ([`CAPS`]),
/// backstops far above what a level of a few hundred objects needs. A search that reaches its cap
/// drops its relation without a conflict, a simplex that reaches its cap stops and the LP leaves
/// the candidate where its resolution put it, the witness is the resolution's, within the
/// tolerance, when it cannot be taken as written; the report says so in a note each time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Caps {
    /// The nodes of the search for the literals of one relation.
    pub nodes: u64,
    /// The pivots of each simplex. A pivot rewrites the rows it touches with exact rationals, so
    /// its cost grows with the size of the tableau and of its numbers: the count bounds the work,
    /// not the time. The pivots of a level are the sum over every simplex ([`crate::Work::pivots`]),
    /// which this does not bound.
    pub pivots: u64,
}

/// The caps of the solver's own uses of the resolution: those of the budget before the time
/// limit replaced it for the resolution of 8.5.
pub(crate) const CAPS: Caps = Caps { nodes: 10_000, pivots: 1_000_000 };

impl Budget {
    const NAMES: [&'static str; 1] = ["astar_expansions"];

    fn get(&mut self, name: &str) -> Option<&mut u64> {
        Some(match name {
            "astar_expansions" => &mut self.astar_expansions,
            _ => return None,
        })
    }

    fn canonical(&self) -> String {
        let Budget { astar_expansions } = self;
        format!("astar_expansions:{astar_expansions}")
    }

    /// Reads `name:count` pairs over this budget.
    fn read(&mut self, text: &str) -> Result<(), String> {
        let mut given: Vec<&str> = Vec::new();
        for pair in text.split(',') {
            let Some((name, count)) = pair.split_once(':') else {
                return Err(format!("a budget is `name:count`, not `{}`", pair.trim()));
            };
            let name = name.trim();
            let slot = self.get(name).ok_or_else(|| {
                let mut e = format!("the budget has no `{name}`; it has {}", Budget::NAMES.join(", "));
                if matches!(name, "resolve_nodes" | "pivots") {
                    e.push_str("; the resolution of 8.5 is bounded by `time_limit` instead");
                }
                e
            })?;
            *slot = count
                .trim()
                .parse::<u64>()
                .map_err(|_| format!("the budget `{name}` is not a count: `{}`", count.trim()))?;
            if given.contains(&name) {
                return Err(format!("the budget `{name}` is given twice"));
            }
            given.push(name);
        }
        Ok(())
    }
}

/// The options of the solver: every setting that changes its result.
#[derive(Clone, Debug, PartialEq)]
pub struct SolverOptions {
    pub settings: crate::Settings,
    /// Whole-solve limit for 0.4. None uses ten seconds, or no limit when `time_limit` is None.
    pub run_limit: Option<crate::RunLimit>,
    /// Emergency wall-clock ceiling for work replay; reaching it is reported as non-reproducible.
    pub safety_seconds: Option<f64>,
    /// Differences within it count as satisfied (11.7): the constant bounds of the facts are
    /// widened by it, never the equalities between variables (plan section 4).
    pub tolerance: f64,
    /// The grid free coordinates are rounded to when the facts allow it; none to leave them as
    /// the LP gives them. Rounding is the solver's own rule, ranked after all descriptions (11.7).
    pub grid: Option<f64>,
    /// The layered objectives.
    pub objectives: Objectives,
    pub budget: Budget,
    /// Where the lines layout's group-tree start stops refining ([`TreeWork`]); none to take it from
    /// the limit.
    pub tree_work: Option<TreeWork>,
    /// The share of the level's limit of work or time kept for the finish of the drawing its
    /// search takes: the search stops at the rest of the limit as at the limit, and the finish (the
    /// coordinates, the routing and the spacing of that drawing) goes on to the limit, its work
    /// counted with the search's (`crate::budget::Search`). From 0 to [`MOST_FINISH_RESERVE`];
    /// [`DEFAULT_FINISH_RESERVE`] by default. No share with a seed or no limit.
    pub finish_reserve: f64,
    /// The work at which the search of a solve replayed ended, which the work of the whole solve
    /// does not tell: given, the search stops there and not at its share of the limit. A solve
    /// reports it with its work (`SolveReport::replay_config`); none to take it from the limit.
    pub search_work: Option<u64>,
    /// How many seconds the resolution of a level may spend on checking, none for no limit (the
    /// draft 0.3, 8.5): the checks of the facts, each on its own first and then in order, and the
    /// search for all their minimal conflict groups, nothing else, on the clock the caller gives
    /// (`crate::solve_with_clock`). When the check of a fact does not finish within it, the fact
    /// is discarded undecided, with a warning (7.6), and so is every later fact that needs a
    /// check; a later fact that the placement reached by then already satisfies is kept. A fact
    /// whose check on its own does not finish is undecided too, not failed. The result may then
    /// differ from that of 8.5, and from one run to the next; without a limit, and whenever no
    /// check reaches it, it is that of 8.5. The placement is then taken from the facts kept with
    /// their constants as written all the same, which is not timed, so that a fact kept before the
    /// time ran out puts its objects where it says. When the groups are not all found within it,
    /// those found are given, each minimal, and the hint says that its list is not complete
    /// (`crate::Discarded::complete`). [`DEFAULT_TIME_LIMIT`] by default.
    pub time_limit: Option<f64>,
    /// Whether a fact of priority low that is discarded gets every minimal conflict group it has
    /// and its place in the hints by statement (the draft 0.3, 8.5). Discarding such a fact is
    /// expected, and its hints may be left out (8.5, 7.6); so, false by default, it gets only its
    /// first group, which the deletion filter makes of the explanation of its conflict, with
    /// `complete` false (`crate::Discarded::complete`), it is in no hint by statement, and a note
    /// says that the groups of such facts are listed only with `rnl solve --report`, which sets
    /// this. Enumerating every group of a low fact can cost far more than the rest of the
    /// resolution. It changes no fact kept and no placement, only the report, so it is not in the
    /// canonical text, and not in the hash (chapter 17), nor an option `--solver-options` reads.
    pub hints_for_low: bool,
}

impl Default for SolverOptions {
    fn default() -> Self {
        SolverOptions {
            settings: crate::Settings::default(),
            run_limit: None,
            safety_seconds: Some(30.0),
            tolerance: TOL,
            grid: Some(1.0),
            objectives: Objectives::default(),
            budget: Budget::default(),
            tree_work: None,
            finish_reserve: DEFAULT_FINISH_RESERVE,
            search_work: None,
            time_limit: Some(DEFAULT_TIME_LIMIT),
            hints_for_low: false,
        }
    }
}

const KEYS: [&str; 20] = [
    "tolerance",
    "grid",
    "objectives",
    "budget",
    "time_limit",
    "run",
    "spacing_x",
    "spacing_y",
    "join_trees",
    "reroute_nets",
    "nudge_wires",
    "search",
    "report_hints",
    "junction_utf8",
    "tree_work",
    "finish_reserve",
    "search_work",
    "lines_weights",
    "virtual_weight",
    "lines_order",
];

/// The value of a key of the `key=value;…` text that takes a string, `objectives`, `run`,
/// `search` or `lines_order`, without the double quotes the named syntax writes around a string:
/// `objectives="crowding"` is `objectives=crowding`. Another value is as it is.
pub(crate) fn string_value<'a>(key: &str, value: &'a str) -> &'a str {
    if !matches!(key, "objectives" | "run" | "search" | "lines_order") {
        return value;
    }
    match value.strip_prefix('"').and_then(|v| v.strip_suffix('"')) {
        Some(inner) if !inner.contains('"') => inner,
        _ => value,
    }
}

impl SolverOptions {
    /// The defaults without a time limit: the resolution is exactly that of 8.5, the same on every
    /// run and every machine, however long it takes. What the tests use; so that a slow machine
    /// does not change the result either, there is no safety limit of wall-clock time.
    pub fn without_time_limit() -> SolverOptions {
        SolverOptions { time_limit: None, safety_seconds: None, ..SolverOptions::default() }
    }

    /// The options as one string, every setting that changes the result, in a fixed order with
    /// numbers by `fmt_num`: what the options digest of the hash, `sig2`, hashes (chapter 17). The time limit
    /// is among them, as it may change which facts are kept (8.5); `hints_for_low`, which changes
    /// only the report, is not.
    pub fn canonical(&self) -> String {
        let none = |v: Option<f64>| v.map_or_else(|| "none".to_string(), fmt_num);
        let mut text = format!(
            "tolerance={};grid={};objectives={};budget={};time_limit={}",
            fmt_num(self.tolerance),
            none(self.grid),
            self.objectives.canonical(),
            self.budget.canonical(),
            none(self.time_limit)
        );
        if let Some(limit) = self.run_limit {
            text.push_str(&match limit {
                crate::RunLimit::Time(s) => format!(";run=time:{}", fmt_num(s)),
                crate::RunLimit::Work(w) => format!(";run=work:{w}"),
                crate::RunLimit::Unlimited => ";run=unlimited".into(),
                crate::RunLimit::Seed => ";run=seed".into(),
            });
            text.push_str(&format!(";report_hints={}", self.hints_for_low));
        }
        // named only when given, so that the text of the defaults is as it was
        if let Some(tree) = self.tree_work {
            text.push(';');
            text.push_str(&tree.setting());
        }
        if let Some(work) = self.search_work {
            text.push_str(&format!(";search_work={work}"));
        }
        // named only when not the default, so that the text of the defaults is as it was
        if self.finish_reserve != DEFAULT_FINISH_RESERVE {
            text.push_str(&format!(";finish_reserve={}", fmt_num(self.finish_reserve)));
        }
        if self.settings.spacing != [0, 0] {
            text.push_str(&format!(";spacing_x={};spacing_y={}", self.settings.spacing[0], self.settings.spacing[1]));
        }
        // named only when not the default, so that the text of the defaults is as it was
        if self.settings.lines_weights != crate::LinesWeights::default() {
            text.push_str(&format!(";lines_weights={}", self.settings.lines_weights.written()));
        }
        if self.settings.virtual_weight != crate::VirtualWeight::default() {
            text.push_str(&format!(";virtual_weight={}", rnl_runtime::geom::fmt_num(self.settings.virtual_weight.0)));
        }
        if self.settings.lines_order != LinesOrder::default() {
            text.push_str(&format!(";lines_order={}", self.settings.lines_order.canonical()));
        }
        // named only when on, so that the text of the defaults is as it was
        if self.settings.join_trees {
            text.push_str(";join_trees=true");
        }
        if self.settings.reroute_nets {
            text.push_str(";reroute_nets=true");
        }
        // on by default: named only when off, so that the text of the defaults is as it was
        if !self.settings.nudge_wires {
            text.push_str(";nudge_wires=false");
        }
        if let Some(junction) = &self.settings.junction {
            // UTF-8 hex keeps arbitrary quoted definition names independent of this format's
            // semicolon separator, while retaining exact option round trips.
            text.push_str(";junction_utf8=");
            for byte in junction.as_bytes() {
                text.push_str(&format!("{byte:02x}"));
            }
        }
        text
    }

    /// Options from their text: the defaults, with the settings the text gives.
    pub fn parse(text: &str) -> Result<SolverOptions, String> {
        SolverOptions::default().with_overrides(text)
    }

    /// These options with the settings of `text` over them: `key=value` pairs separated by `;`,
    /// as [`SolverOptions::canonical`] writes them. `objectives` replaces the whole list, `budget`
    /// only the counts it names; `grid` and `time_limit` take `none` as well as a number. An
    /// unknown key, a key given twice, or a value that does not read is an error.
    pub fn with_overrides(&self, text: &str) -> Result<SolverOptions, String> {
        let mut options = self.clone();
        let mut given: Vec<&str> = Vec::new();
        for setting in text.split(';') {
            if setting.trim().is_empty() {
                continue;
            }
            let Some((key, value)) = setting.split_once('=') else {
                return Err(format!("a setting is `key=value`, not `{}`", setting.trim()));
            };
            let key = key.trim();
            let value = string_value(key, value.trim());
            if !KEYS.contains(&key) {
                return Err(format!("the solver has no option `{key}`; it has {}", KEYS.join(", ")));
            }
            if given.contains(&key) {
                return Err(format!("the option `{key}` is given twice"));
            }
            given.push(key);
            match key {
                "tolerance" => options.tolerance = number("the tolerance", value)?,
                "grid" if value == "none" => options.grid = None,
                "grid" => options.grid = Some(number("the grid", value)?),
                "objectives" => options.objectives = Objectives::parse(value)?,
                "time_limit" if value == "none" => options.time_limit = None,
                "time_limit" => options.time_limit = Some(number("the time limit", value)?),
                "run" | "search" => {
                    options.run_limit = Some(match value.split_once(':') {
                        Some(("time", s)) => crate::RunLimit::Time(number("seconds", s)?),
                        Some(("work", n)) => crate::RunLimit::Work(n.parse().map_err(|_| "work must be an integer")?),
                        None if value == "unlimited" => crate::RunLimit::Unlimited,
                        None if value == "seed" => crate::RunLimit::Seed,
                        _ => return Err("run must be time:SECONDS, work:COUNT, seed or unlimited".into()),
                    });
                }
                "spacing_x" | "spacing_y" => {
                    options.settings.spacing[usize::from(key == "spacing_y")] =
                        value.parse().map_err(|_| "spacing must be an integer")?
                }
                "report_hints" => {
                    options.hints_for_low = value.parse().map_err(|_| "report_hints must be true or false")?
                }
                "lines_weights" => options.settings.lines_weights = crate::LinesWeights::parse(value)?,
                "virtual_weight" => {
                    options.settings.virtual_weight =
                        crate::VirtualWeight(value.parse().map_err(|_| "virtual_weight must be a number from 0 to 1")?)
                }
                "lines_order" => options.settings.lines_order = LinesOrder::parse(value)?,
                "tree_work" if value == "false" => options.tree_work = Some(TreeWork::Off),
                "tree_work" => {
                    options.tree_work =
                        Some(TreeWork::At(value.parse().map_err(|_| "tree_work must be a count of work or false")?))
                }
                "finish_reserve" => options.finish_reserve = number("the finish reserve", value)?,
                "search_work" => {
                    options.search_work = Some(value.parse().map_err(|_| "search_work must be a count of work")?)
                }
                "join_trees" => {
                    options.settings.join_trees = value.parse().map_err(|_| "join_trees must be true or false")?
                }
                "reroute_nets" => {
                    options.settings.reroute_nets = value.parse().map_err(|_| "reroute_nets must be true or false")?
                }
                "nudge_wires" => {
                    options.settings.nudge_wires = value.parse().map_err(|_| "nudge_wires must be true or false")?
                }
                "junction_utf8" => {
                    if !value.len().is_multiple_of(2) || !value.is_ascii() {
                        return Err("junction_utf8 must be UTF-8 bytes in hex".into());
                    }
                    let bytes = (0..value.len())
                        .step_by(2)
                        .map(|i| {
                            u8::from_str_radix(&value[i..i + 2], 16).map_err(|_| "junction_utf8 must be hexadecimal")
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    options.settings.junction =
                        Some(String::from_utf8(bytes).map_err(|_| "junction_utf8 must encode valid UTF-8")?);
                }
                _ => options.budget.read(value)?,
            }
        }
        options.validate()?;
        Ok(options)
    }

    /// Whether the options make sense: a tolerance not below 0, a grid above 0, objectives that
    /// [`Objectives::validate`] accepts, a time limit not below 0. The first
    /// of [`SolverOptions::problems`].
    pub fn validate(&self) -> Result<(), String> {
        match self.problems().into_iter().next() {
            Some((_, message)) => Err(message),
            None => Ok(()),
        }
    }

    /// Every way the options do not make sense, each with the setting it is about, in the order
    /// [`SolverOptions::validate`] checks them.
    pub fn problems(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (key, n) in ["spacing_x", "spacing_y"].into_iter().zip(self.settings.spacing) {
            if !(-1..=20).contains(&n) {
                out.push((key, "spacing must be between -1 and 20".into()));
            }
        }
        if let Some(problem) = self.settings.lines_weights.problem() {
            out.push(("lines_weights", problem));
        }
        if let Some(problem) = self.settings.virtual_weight.problem() {
            out.push(("virtual_weight", problem));
        }
        let run_seconds = match self.run_limit {
            Some(crate::RunLimit::Time(s)) => Some(s),
            _ => None,
        };
        for (key, seconds) in [("safety_seconds", self.safety_seconds), ("seconds", run_seconds)] {
            if seconds.is_some_and(|s| !s.is_finite() || s < 0.0) {
                out.push((key, "seconds must be finite and nonnegative".into()));
            }
        }
        if !(self.finish_reserve.is_finite() && (0.0..=MOST_FINISH_RESERVE).contains(&self.finish_reserve)) {
            out.push((
                "finish_reserve",
                format!(
                    "the finish reserve must be a share of the limit from 0 to {}, not {}",
                    fmt_num(MOST_FINISH_RESERVE),
                    self.finish_reserve
                ),
            ));
        }
        if !(self.tolerance.is_finite() && self.tolerance >= 0.0) {
            out.push(("tolerance", format!("the tolerance must be a number not below 0, not {}", self.tolerance)));
        }
        if let Some(grid) = self.grid {
            if !(grid.is_finite() && grid > 0.0) {
                out.push(("grid", format!("the grid must be a number above 0, not {grid}")));
            }
        }
        if let Some(limit) = self.time_limit {
            if !(limit.is_finite() && limit >= 0.0) {
                out.push((
                    "time_limit",
                    format!("the time limit must be a number of seconds not below 0, or none, not {limit}"),
                ));
            }
        }
        if let Err(message) = self.objectives.validate() {
            out.push(("objectives", message));
        }
        out
    }
}

/// A finite number.
fn number(what: &str, text: &str) -> Result<f64, String> {
    let text = text.trim();
    match text.parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v),
        _ => Err(format!("{what} is not a number: `{text}`")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEFAULT: &str = "tolerance=0.000001;grid=1;objectives=crowding;budget=astar_expansions:200000;time_limit=5";

    #[test]
    fn the_defaults_in_their_canonical_text() {
        let options = SolverOptions::default();
        assert_eq!(options.canonical(), DEFAULT);
        assert_eq!(options.tolerance, TOL);
        // the toolkit's time limit of the resolution: 5 seconds (the draft 0.3, 8.5)
        assert_eq!(options.time_limit, Some(5.0));
        let unlimited = SolverOptions::without_time_limit();
        assert_eq!(unlimited, SolverOptions { time_limit: None, safety_seconds: None, ..SolverOptions::default() });
        assert_eq!(unlimited.canonical(), DEFAULT.replace(";time_limit=5", ";time_limit=none"));
        // the safety limit of wall-clock time is not among the settings the hash covers
        assert_eq!(SolverOptions { safety_seconds: None, ..SolverOptions::default() }.canonical(), DEFAULT);
        assert_eq!(options.objectives.layers.len(), 1);
        assert!(options
            .objectives
            .layers
            .iter()
            .all(|l| l.items.len() == 1 && l.items[0].1 == 1 && l.tolerance == 0.0));
        assert_eq!(options.objectives.layer_of("crowding"), Some(0));
        // the group tree's layers come first in force, and are no setting
        assert!(!options.objectives.is_on("turns"));
        assert_eq!(options.objectives.in_force().layer_of("turns"), Some(1));
        assert_eq!(options.objectives.in_force().layer_of("crowding"), Some(TREE_LAYERS.len()));
        assert!(SolverOptions::parse("objectives=turns").unwrap_err().contains("no objective is called `turns`"));
        assert_eq!(options.validate(), Ok(()));
        // the groups of the facts of priority low are not all sought by default; asking for them
        // changes only the report, so not the canonical text, and no setting reads it (8.5, 7.6)
        assert!(!options.hints_for_low);
        let low = SolverOptions { hints_for_low: true, ..SolverOptions::default() };
        assert_eq!(low.canonical(), DEFAULT);
        assert!(SolverOptions::parse("hints_for_low=true").unwrap_err().contains("no option `hints_for_low`"));
    }

    #[test]
    fn the_canonical_text_reads_back_as_the_same_options() {
        let mut options = SolverOptions {
            tolerance: 0.001,
            grid: None,
            objectives: Objectives {
                layers: vec![
                    Layer::single("wire_over_symbol"),
                    Layer { items: vec![("crowding".to_string(), 1), ("overlaps".to_string(), 2)], tolerance: 0.5 },
                    Layer { items: vec![("misleading".to_string(), 3)], tolerance: 0.0 },
                ],
            },
            budget: Budget { astar_expansions: 8 },
            time_limit: None,
            hints_for_low: false,
            ..SolverOptions::default()
        };
        let text = options.canonical();
        assert_eq!(
            text,
            "tolerance=0.001;grid=none;objectives=wire_over_symbol,crowding+overlaps*2~0.5,misleading*3;\
             budget=astar_expansions:8;time_limit=none"
        );
        assert_eq!(SolverOptions::parse(&text), Ok(options.clone()));
        // the trees of a net as one: named only when on
        let mut joined = options.clone();
        joined.settings.join_trees = true;
        let text = joined.canonical();
        assert!(text.ends_with(";join_trees=true"), "{text}");
        assert_eq!(SolverOptions::parse(&text), Ok(joined));
        assert!(SolverOptions::parse("join_trees=yes").unwrap_err().contains("true or false"));
        // each net routed again: named only when on
        let mut again = options.clone();
        again.settings.reroute_nets = true;
        let text = again.canonical();
        assert!(text.ends_with(";reroute_nets=true"), "{text}");
        assert_eq!(SolverOptions::parse(&text), Ok(again));
        assert!(!options.canonical().contains("reroute_nets"));
        assert!(SolverOptions::parse("reroute_nets=yes").unwrap_err().contains("true or false"));
        // the ends of bent wires moved: on by default, named only when off
        let mut still = options.clone();
        still.settings.nudge_wires = false;
        let text = still.canonical();
        assert!(text.ends_with(";nudge_wires=false"), "{text}");
        assert_eq!(SolverOptions::parse(&text), Ok(still));
        assert!(!options.canonical().contains("nudge_wires"));
        assert!(SolverOptions::parse("nudge_wires=no").unwrap_err().contains("true or false"));
        // where the group-tree start stopped: named only when given, a work or false
        for (tree, written) in [(TreeWork::At(123), ";tree_work=123"), (TreeWork::Off, ";tree_work=false")] {
            let given =
                SolverOptions { run_limit: Some(crate::RunLimit::Work(9)), tree_work: Some(tree), ..options.clone() };
            let text = given.canonical();
            assert!(text.ends_with(written), "{text}");
            assert_eq!(SolverOptions::parse(&text), Ok(given));
        }
        assert!(SolverOptions::parse("tree_work=none").unwrap_err().contains("tree_work"));
        options.objectives = Objectives::none();
        options.grid = Some(0.5);
        options.time_limit = Some(0.25);
        assert!(options.canonical().contains(";grid=0.5;objectives=none;"));
        assert!(options.canonical().ends_with(";time_limit=0.25"));
        assert_eq!(SolverOptions::parse(&options.canonical()), Ok(options));
        assert_eq!(SolverOptions::parse(DEFAULT), Ok(SolverOptions::default()));
    }

    /// The weights are named in the canonical text only when not the default, without spaces, and
    /// read back; weights out of their bounds are an error.
    #[test]
    fn virtual_weight_is_named_only_when_not_the_default() {
        let d = SolverOptions::default();
        assert!(!d.canonical().contains("virtual_weight"));
        let o = d.with_overrides("virtual_weight=0.25").unwrap();
        assert!(o.canonical().ends_with(";virtual_weight=0.25"), "{}", o.canonical());
        assert_eq!(SolverOptions::parse(&o.canonical()).unwrap(), o);
        assert_eq!(d.with_overrides("virtual_weight=0.5").unwrap().canonical(), d.canonical());
        for bad in ["-1", "1.01", "a", "NaN"] {
            assert!(d.with_overrides(&format!("virtual_weight={bad}")).is_err(), "{bad}");
        }
    }

    /// `lines_order` is named only when not the default, its layers as the canonical text writes
    /// them, and reads back as it was; refused texts are errors.
    #[test]
    fn lines_order_is_named_only_when_not_the_default() {
        let d = SolverOptions::default();
        assert!(!d.canonical().contains("lines_order"));
        let default = format!("lines_order={DEFAULT_LINES_ORDER}");
        assert_eq!(d.with_overrides(&default).unwrap().canonical(), d.canonical());
        let o = d.with_overrides("lines_order=\"area , wire_lines*2+ length\"").unwrap();
        assert!(o.canonical().ends_with(";lines_order=area,length+wire_lines*2"), "{}", o.canonical());
        assert_eq!(SolverOptions::parse(&o.canonical()).unwrap(), o);
        let none = d.with_overrides("lines_order=none").unwrap();
        assert!(none.canonical().ends_with(";lines_order=none"), "{}", none.canonical());
        assert_eq!(SolverOptions::parse(&none.canonical()).unwrap(), none);
        for bad in ["area,area", "areas", "area~1", "area*0", "area*1001", "area*x", "area,", ""] {
            assert!(d.with_overrides(&format!("lines_order={bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn lines_weights_are_named_only_when_not_the_default() {
        let d = SolverOptions::default();
        assert!(!d.canonical().contains("lines_weights"));
        let o = d.with_overrides("lines_weights=[ 2 , 3 ]").unwrap();
        assert!(o.canonical().ends_with(";lines_weights=[2,3]"), "{}", o.canonical());
        assert_eq!(SolverOptions::parse(&o.canonical()).unwrap(), o);
        assert_eq!(d.with_overrides("lines_weights=[1,4]").unwrap().canonical(), d.canonical());
        for bad in ["[0,0]", "[1,1001]", "[1]", "1,4", "[a,4]"] {
            assert!(d.with_overrides(&format!("lines_weights={bad}")).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_time_limit_reads_back_as_a_number_or_none() {
        for (text, limit) in [("time_limit=5", Some(5.0)), ("time_limit=none", None), ("time_limit=0", Some(0.0))] {
            let options = SolverOptions::parse(text).unwrap();
            assert_eq!(options.time_limit, limit, "{text}");
            assert!(options.canonical().ends_with(&format!(";{text}")), "{}", options.canonical());
            assert_eq!(SolverOptions::parse(&options.canonical()), Ok(options));
        }
        // over options without a limit, a number sets one again
        let five = SolverOptions::without_time_limit().with_overrides("time_limit=5").unwrap();
        assert_eq!(five, SolverOptions { safety_seconds: None, ..SolverOptions::default() });
        // the limit is part of the options the hash covers
        assert_ne!(SolverOptions::default().canonical(), SolverOptions::without_time_limit().canonical());
        // the counts of work that the resolution had before are gone, and the error says why
        for gone in ["budget=resolve_nodes:10", "budget=pivots:10"] {
            let e = SolverOptions::parse(gone).unwrap_err();
            assert!(e.contains("it has astar_expansions") && e.contains("`time_limit`"), "{e}");
        }
    }

    #[test]
    fn the_order_within_a_layer_means_nothing() {
        let a = SolverOptions::parse("objectives=crowding+overlaps*2~0.5,misleading").unwrap();
        let b = SolverOptions::parse("objectives=overlaps*2+crowding~0.5,misleading").unwrap();
        assert_eq!(a, b);
        assert_eq!(a.canonical(), b.canonical());
        assert!(a.canonical().contains(";objectives=crowding+overlaps*2~0.5,misleading;"));
        // options made in code with the items in another order are written alike too
        let mut c = a.clone();
        c.objectives.layers[0].items.reverse();
        assert_eq!(c.canonical(), a.canonical());
        // the order of the layers does mean something
        let d = SolverOptions::parse("objectives=misleading,crowding+overlaps*2~0.5").unwrap();
        assert_ne!(d.canonical(), a.canonical());
    }

    #[test]
    fn overrides_change_only_what_they_give() {
        let options = SolverOptions::parse(" tolerance = 0.5 ; budget=astar_expansions:500 ;grid=none;").unwrap();
        assert_eq!(options.tolerance, 0.5);
        assert_eq!(options.grid, None);
        assert_eq!(options.budget, Budget { astar_expansions: 500 });
        assert_eq!(options.objectives, Objectives::default());
        assert_eq!(options.time_limit, Some(DEFAULT_TIME_LIMIT));
        let options =
            options.with_overrides("objectives=overlaps + misleading*3, crowding ~ 1e-3; tolerance=1e-4").unwrap();
        assert_eq!(options.tolerance, 0.0001);
        assert_eq!(
            options.objectives.layers[0].items,
            vec![("misleading".to_string(), 3), ("overlaps".to_string(), 1)]
        );
        assert_eq!(options.objectives.layers[1].tolerance, 0.001);
        assert_eq!(options.budget, Budget { astar_expansions: 500 });
        assert_eq!(SolverOptions::parse(""), Ok(SolverOptions::default()));
    }

    #[test]
    fn what_does_not_read_is_an_error() {
        let bad = [
            "grid",
            "speed=3",
            "grid=2;grid=3",
            "beam=4",
            "layout=rows",
            "tolerance=-1",
            "tolerance=NaN",
            "tolerance=inf",
            "grid=0",
            "grid=x",
            "objectives=",
            "objectives=beauty",
            "objectives=crowding,crowding",
            "objectives=crowding*0",
            "objectives=crowding*x",
            "objectives=crowding~-1",
            "objectives=crowding+",
            "budget=astar_expansions",
            "budget=speed:3",
            "budget=candidates:256",
            "budget=astar_expansions:-3",
            "budget=astar_expansions:1,astar_expansions:2",
            "budget=pivots:1000000",
            "budget=resolve_nodes:10000",
            "time_limit=",
            "time_limit=-1",
            "time_limit=inf",
            "time_limit=NaN",
            "time_limit=5s",
            "time_limit=5;time_limit=none",
        ];
        for text in bad {
            let result = SolverOptions::parse(text);
            assert!(result.is_err(), "{text}: {result:?}");
        }
        let mut options = SolverOptions::default();
        options.objectives.layers.push(Layer { items: Vec::new(), tolerance: 0.0 });
        assert!(options.validate().is_err());
    }

    #[test]
    fn every_objective_has_a_name_and_the_defaults_are_among_them() {
        assert!(DEFAULT_LAYERS.iter().all(|name| OBJECTIVES.contains(name)));
        let mut sorted = OBJECTIVES.to_vec();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), OBJECTIVES.len());
        // the names need no quoting in the canonical text
        assert!(OBJECTIVES.iter().all(|n| n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_')));
    }
}
