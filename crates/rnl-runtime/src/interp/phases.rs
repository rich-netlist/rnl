//! The phases after creation (standard 8.2–8.5): symbol queue (4, 6), generation (5), geometry
//! (7), style queue (8). There is no solver here: positions come from PLACE and the coordinates of
//! points; constraints are checked against them, and the ones that lose in the order of 8.5 are
//! reported.

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::diag::{codes, Code, Loc, Severity};
use crate::geom::{fmt_num, route, Orient, Pt};

use super::obj::*;
use super::scene::{Fact, FactData, WireShape};
use super::Interp;

fn level(p: Priority) -> u8 {
    p as u8
}

/// Why a wire cannot reach a terminal of its list (9.2.4, 11.8, 12.1), by the label of the usage,
/// the terminal or the instance at fault.
enum Fault {
    NoSymbol(String),
    NoPin(String),
    InBundle(String),
}

impl Fault {
    /// The error of a wire whose list fails so: the wire fails.
    fn for_wire(&self) -> (Code, String) {
        match self {
            Fault::NoSymbol(l) => {
                (codes::WIRE_NO_SYMBOL, format!("{l} has no symbol: a wire to its terminal fails (12.1)"))
            }
            Fault::NoPin(l) => (codes::WIRE_NO_PIN, format!("{l} has no pin in its symbol: the wire fails (9.2.4)")),
            Fault::InBundle(l) => {
                (codes::WIRE_IN_BUNDLE, format!("{l} is in a bundle; wires go to the terminals of the bundle (11.8)"))
            }
        }
    }

    /// The error of a rewrite of `wire` whose list fails so (13.1): it has no
    /// effect, its style parameters included, and the wire does not fail.
    fn for_rewrite(&self, wire: &str) -> (Code, String) {
        let (code, cause, section) = match self {
            Fault::NoSymbol(l) => (codes::WIRE_REWRITE_NO_SYMBOL, format!("{l} has no symbol"), "12.1"),
            Fault::NoPin(l) => (codes::WIRE_REWRITE_NO_PIN, format!("{l} has no pin in its symbol"), "9.2.4"),
            Fault::InBundle(l) => (
                codes::WIRE_REWRITE_IN_BUNDLE,
                format!("{l} is in a bundle, and wires go to the terminals of the bundle"),
                "11.8",
            ),
        };
        (code, format!("{cause}: this rewrite of {wire} fails and has no effect, its style parameters included; the wire keeps the list and mode of the latest rewrite that holds, or those it was made with ({section}, 5.8, 13.1)"))
    }
}

/// A priority said of a fact by a PRIORITY statement or a usage's own priority (14.8).
struct Said {
    /// What ranks it: the depth of its target, from outside, a statement rather than a
    /// parameter, and its place in the order of writing (5.5).
    rank: (usize, bool, bool, Option<Pos>),
    /// The depth it is written at.
    at: usize,
    value: Priority,
}

/// The style facts of a scene by target, each list in the order of the facts (8.3).
#[derive(Default)]
struct StyleIndex {
    /// Style parameters written on the object itself, with where they were written.
    own: HashMap<ObjId, Vec<(Pos, StyleMap)>>,
    /// The indexes of the SET-STYLE facts whose style is a style object.
    styles: HashMap<ObjId, Vec<usize>>,
}

impl Interp<'_> {
    pub(crate) fn run_scene(&mut self, s: SceneId) {
        // the bundles of step 3 are known when the symbol queue evaluates the selections of its
        // rules, so that they select a bundle rather than its members (8.2, 10.1)
        for ph in [3usize, 4] {
            self.scenes[s].phase = ph;
            self.run_tasks(s, ph);
            if ph == 3 {
                self.resolve_bundles(s);
            }
        }
        self.scenes[s].phase = 4;
        self.resolve_symbols(s, false);
        self.resolve_scene_subobjects(s);
        if self.check_scene_pin_bindings(s) {
            self.resolve_scene_subobjects(s);
        }
        self.symbol_labels(s);
        self.resolve_currents(s, false);
        if !self.scenes[s].routing_requests.is_empty() || !self.scenes[s].tasks[9].is_empty() {
            // Routing rules read one common snapshot of ordinary statements. Their
            // results become the snapshot used by generation and later conditions.
            self.scenes[s].condition_trees = self.resolve_routing_trees(s, true, false);
            self.run_tasks_in_phase(s, 9, 4);
            self.scenes[s].condition_trees = self.resolve_routing_trees(s, true, false);
            self.note_routes_without_a_tree(s);
        }
        self.scenes[s].phase = 5;
        self.run_tasks(s, 5);
        self.resolve_currents(s, false);
        self.scenes[s].phase = 6;
        self.run_tasks(s, 6);
        self.resolve_symbols(s, true);
        self.resolve_scene_subobjects(s);
        self.check_scene_pin_bindings(s);
        self.resolve_currents(s, false);
        self.note_overridden_symbols(s);
        self.symbol_labels(s);
        self.check_scene_pin_text_names(s);
        self.finish_scene_subobjects(s);
        if self.check_scene_pin_bindings(s) {
            self.finish_scene_subobjects(s);
        }
        self.scenes[s].phase = 7;
        self.resolve_role_inputs(s);
        self.finish_scene_subobjects(s);
        if self.check_scene_pin_bindings(s) {
            self.finish_scene_subobjects(s);
        }
        self.check_scene_pin_roles(s);
        self.materialize_constraints(s);
        self.run_tasks(s, 7);
        self.materialize_annotations(s);
        self.check_scene_pin_roles(s);
        self.split_usage_constraints(s);
        self.resolve_currents(s, true);
        self.resolve_geometry(s);
        self.scenes[s].phase = 8;
        self.run_tasks(s, 8);
        // the members of the groups are known: they count toward the limits (1.6)
        self.count_group_members(s);
        // a reading that counts the objects of the authored records stops here: what follows
        // only reads the scene, once no constraint of it waits to be made (5.9, `NumberRun::cut`)
        if self.cuts() && !self.constraint_pending_in(s) {
            return;
        }
        self.resolve_styles(s);
        self.resolve_layers(s);
        if !self.scenes[s].routing_requests.is_empty() {
            self.scenes[s].resolved_trees = self.resolve_routing_trees(s, false, true);
        }
    }

    fn run_tasks(&mut self, s: SceneId, ph: usize) {
        self.run_tasks_in_phase(s, ph, ph);
    }

    fn run_tasks_in_phase(&mut self, s: SceneId, queue: usize, ph: usize) {
        let mut tasks = std::mem::take(&mut self.scenes[s].tasks[queue]);
        tasks.sort_by(|a, b| a.0.cmp(&b.0));
        for (_, t) in tasks {
            t(self, s, ph);
        }
    }

    pub(super) fn site_loc(
        &self,
        site: &Option<std::rc::Rc<super::ctx::Ctx>>,
        off: usize,
    ) -> (Option<Loc>, String, String) {
        match site {
            Some(c) => (self.rec_loc(c.rec, off), c.origin.to_string(), self.ctx_pkg(c)),
            None => (None, String::new(), String::new()),
        }
    }

    /// A diagnostic of the later phases. It concerns what the statement does in this document, even
    /// when the statement is written in a package, so it is shown like the document's own (7.6).
    pub(super) fn diag_site(
        &mut self,
        sev: Severity,
        code: Code,
        site: &Option<std::rc::Rc<super::ctx::Ctx>>,
        off: usize,
        msg: String,
    ) {
        if sev == Severity::Error {
            if let Some(c) = site {
                self.note_failed_at(c.rec, off, false);
            }
        }
        let (loc, origin, _pkg) = self.site_loc(site, off);
        self.sink.add(sev, code, msg, loc, crate::diag::Extra { cause: None, origin, in_package: String::new() });
    }

    // ---- bundles (11.8)

    #[inline(never)]
    fn resolve_bundles(&mut self, s: SceneId) {
        self.scenes[s].pin_nets.clear();
        // a bundle keeps only the members no later bundle takes: its nets are taken again
        self.scenes[s].bundle_nets.clear();
        // and its members are set to it: the instances of the scene are taken again
        self.scenes[s].inst_like = None;
        let mut bundles = self.scenes[s].bundles.clone();
        bundles.sort_by(|a, b| self.scenes[s].created_order[a].cmp(&self.scenes[s].created_order[b]));
        let mut owner: HashMap<ObjId, ObjId> = HashMap::new();
        for &b in &bundles {
            let ObjData::Bundle { members, site, .. } = self.o(b).clone() else { continue };
            for m in members {
                if let Some(prev) = owner.get(&m) {
                    if *prev != b {
                        let l = self.label(m);
                        self.diag_site(
                            Severity::Hint,
                            codes::BUNDLE_MEMBER_IN_SEVERAL_BUNDLES,
                            &site,
                            0,
                            format!("{l} is written into several bundles and goes to the later one (11.8)"),
                        );
                    }
                }
                owner.insert(m, b);
            }
        }
        for b in self.scenes[s].bundles.clone() {
            let ObjData::Bundle { members, site, .. } = self.o(b).clone() else { continue };
            let kept: Vec<ObjId> = members.into_iter().filter(|m| owner.get(m) == Some(&b)).collect();
            let empty = kept.is_empty();
            if empty {
                self.diag_site(
                    Severity::Warning,
                    codes::BUNDLE_EMPTY,
                    &site,
                    0,
                    "every member of the bundle was taken by later bundles; the empty bundle is not drawn (11.8)"
                        .into(),
                );
            }
            for &m in &kept {
                if let ObjData::Inst { bundle, .. } = self.om(m) {
                    *bundle = Some(b);
                }
            }
            if let Some(&first) = kept.first() {
                let f = self.inst_of(first).clone();
                let first_terms = self.owner_terms(s, first);
                for &m in &kept[1..] {
                    let i = self.inst_of(m).clone();
                    let names_equal = |a: &str, b: &str| {
                        if i.case_sensitive || f.case_sensitive {
                            a == b
                        } else {
                            a.eq_ignore_ascii_case(b)
                        }
                    };
                    let same_model = match (&i.model, &f.model) {
                        (Some(a), Some(b)) => names_equal(a, b),
                        (None, None) => true,
                        _ => false,
                    };
                    let terms = self.owner_terms(s, m);
                    let same = i.letter == f.letter
                        && same_model
                        && terms.len() == first_terms.len()
                        && terms.iter().zip(&first_terms).all(|((_, a), (_, b))| match (a, b) {
                            (Some(a), Some(b)) => names_equal(a, b),
                            (None, None) => true,
                            _ => false,
                        });
                    if !same {
                        self.diag_site(
                            Severity::Warning,
                            codes::BUNDLE_MEMBER_KIND_DIFFERS,
                            &site,
                            0,
                            format!("the bundle member {} is not the same kind as {} (11.8)", i.name, f.name),
                        );
                    }
                }
            }
            if let ObjData::Bundle { members: ms, empty: e, .. } = self.om(b) {
                *ms = kept;
                *e = empty;
            }
        }
    }

    pub(crate) fn bundle_empty(&self, b: ObjId) -> bool {
        matches!(self.o(b), ObjData::Bundle { empty: true, .. })
    }

    // ---- symbol queue (8.3)

    #[inline(never)]
    fn resolve_symbols(&mut self, s: SceneId, generated: bool) {
        let mut objs = Vec::new();
        if !generated {
            for o in self.inst_like(s) {
                if !self.bundle_empty(o) {
                    objs.push(o);
                }
            }
            for &a in &self.scenes[s].usages {
                let u = self.usage(a);
                if !u.generated && !u.in_symbol {
                    objs.push(a);
                }
            }
        } else {
            for &a in &self.scenes[s].usages {
                let u = self.usage(a);
                if u.generated && !u.in_symbol {
                    objs.push(a);
                }
            }
        }
        let appear = self.scenes[s].appear.clone();
        // the SET-SYMBOL facts by target, each list in the order of `appear`
        let mut by_target: HashMap<ObjId, Vec<usize>> = HashMap::new();
        for (k, f) in appear.iter().enumerate() {
            if let FactData::Symbol(..) = f.data {
                by_target.entry(f.target).or_default().push(k);
            }
        }
        for o in objs {
            // each candidate with the index of its fact in `appear`; a block symbol has none
            let mut direct: Vec<(Pos, ObjId, Option<usize>, Option<String>)> = Vec::new();
            let mut other: Vec<(Pos, ObjId, Option<usize>, Option<String>)> = Vec::new();
            let (base, members) = match self.o(o) {
                ObjData::Bundle { members, .. } => (members[0], members.clone()),
                _ => (o, Vec::new()),
            };
            if let ObjData::Inst { .. } = self.o(base) {
                let inst = self.inst_of(base).clone();
                if inst.is_subckt {
                    if let Some(k) = self.doc.bound_of(&inst) {
                        if let Some(block) = self.bound_block_symbols.get(&k) {
                            let mut pp = vec![PosElem::Int(1)];
                            pp.extend(block.pos.iter().cloned());
                            other.push((pp, block.symbol, None, block.name.clone()));
                        }
                    } else if let Some(m) = &inst.model {
                        // the subcircuit it names, by the rules of its file; its blocks by its name
                        let key = match self.doc.subckt_of(&inst) {
                            Some(sub) => self.doc.level_key(sub),
                            None => self.doc.key(m),
                        };
                        if let Some(blocks) = self.block_symbols.get(&key) {
                            for block in blocks.values() {
                                let mut pp = vec![PosElem::Int(1)];
                                pp.extend(block.pos.iter().cloned());
                                other.push((pp, block.symbol, None, block.name.clone()));
                            }
                        }
                    }
                }
            }
            for &k in by_target.get(&o).into_iter().flatten() {
                let f = &appear[k];
                let FactData::Symbol(sym, ref name) = f.data else { continue };
                self.scenes[s].symbol_weighed.insert(k);
                if f.direct {
                    direct.push((f.order(), sym, Some(k), name.clone()));
                } else {
                    other.push((f.order(), sym, Some(k), name.clone()));
                }
            }
            // a symbol given to a member of a bundle fails, in the order of the facts (11.8)
            let mut ks: Vec<usize> = members.iter().filter_map(|m| by_target.get(m)).flatten().copied().collect();
            ks.sort_unstable();
            ks.dedup();
            for k in ks {
                self.member_draw_error(s, 'a', k, &appear[k], appear[k].target);
            }
            let pick = if !direct.is_empty() {
                direct.into_iter().max_by(|a, b| a.0.cmp(&b.0))
            } else {
                other.into_iter().max_by(|a, b| a.0.cmp(&b.0))
            };
            if let Some((_, sym, fact, name)) = pick {
                if let Some(k) = fact {
                    self.scenes[s].symbol_won.insert(k);
                }
                self.set_symbol(s, o, sym);
                if let Some(name) = name {
                    self.scenes[s].symbol_names.insert(o, name);
                }
                self.warn_pin_bindings(s, o, fact.map(|k| &appear[k]));
            } else if matches!(self.o(o), ObjData::Inst { .. } | ObjData::Bundle { .. }) {
                // no instance is left without a symbol: it has the default block symbol, after
                // the whole queue, and is drawn like any other (9.2.6, 9.2.8)
                let d = self.default_block_symbol(s, base);
                self.set_symbol(s, o, d);
            }
        }
        self.hint_undefined(s);
        self.tell_bound(s);
        self.warn_port_counts(s);
    }

    /// One warning for each definition and node count of the level whose instances have not as
    /// many nodes as the definition has ports: they are paired in order (6.4), so the last ports
    /// have no node, or the last nodes have no port name. A bound name is told of by its binding
    /// ([`Self::tell_bound`]), and a name that no file read defines by [`Self::hint_undefined`].
    fn warn_port_counts(&mut self, s: SceneId) {
        let mut groups: Vec<(crate::host::LevelId, usize, Vec<ObjId>)> = Vec::new();
        let mut index: HashMap<(crate::host::LevelId, usize), usize> = HashMap::new();
        for o in self.scenes[s].insts.clone() {
            let inst = self.inst_of(o);
            if !inst.is_subckt || self.doc.bound_of(inst).is_some() {
                continue;
            }
            let Some(lv) = self.doc.subckt_of(inst) else { continue };
            let nodes = inst.nodes.len();
            if nodes == self.doc.levels[lv].ports.len() {
                continue;
            }
            match index.get(&(lv, nodes)) {
                Some(&at) => groups[at].2.push(o),
                None => {
                    index.insert((lv, nodes), groups.len());
                    groups.push((lv, nodes, vec![o]));
                }
            }
        }
        for (lv, nodes, insts) in groups {
            let level = &self.doc.levels[lv];
            let (what, name, ports) =
                (if level.circuit { "subcircuit" } else { "module" }, level.name.clone(), level.ports.clone());
            let names: Vec<String> = insts.iter().map(|o| self.inst_of(*o).name.clone()).collect();
            let first = self.inst_of(insts[0]).clone();
            let shown = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
            let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
            let verb = if names.len() == 1 { "has" } else { "have" };
            let rest = if nodes < ports.len() {
                let missing = &ports[nodes..];
                match missing {
                    [one] => format!("the port {one} has no node"),
                    _ => {
                        let shown = missing.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
                        let more =
                            if missing.len() > 8 { format!(" and {} more", missing.len() - 8) } else { String::new() };
                        format!("the ports {shown}{more} have no node")
                    }
                }
            } else {
                format!("the nodes from {} on have no port name", ports.len() + 1)
            };
            self.sink.warning(
                codes::SUBCKT_INSTANCE_PORTS,
                format!(
                    "{shown}{more} {verb} {nodes} {} and the {what} {name} has {} {}: they are paired in order; {rest}",
                    if nodes == 1 { "node" } else { "nodes" },
                    ports.len(),
                    if ports.len() == 1 { "port" } else { "ports" }
                ),
                Some(Loc::line(first.file.clone(), first.line.max(1))),
            );
        }
    }

    /// Whether an instance names a subcircuit meant to stay outside a library read in place
    /// ([`super::Options::leaves`]), compared as its file compares names.
    pub(crate) fn is_leaf(&self, inst: &crate::host::Instance) -> bool {
        let Some(name) = inst.model.as_deref() else { return false };
        let case = self.doc.rules(&inst.file).case_sensitive && inst.case_sensitive;
        self.leaves.iter().any(|leaf| if case { leaf == name } else { leaf.eq_ignore_ascii_case(name) })
    }

    /// The diagnostics of the instances of the level whose names are bound to the interfaces of
    /// other files ([`crate::host::Binding`]): one for each binding that gives them nothing, its
    /// entry not read or not defining it, and one for each instance whose nodes are not as many as
    /// the ports it is bound to; and a hint for a binding that takes the place of a subcircuit the
    /// document defines.
    fn tell_bound(&mut self, s: SceneId) {
        // the instances of each binding, the bindings in the order of their first instance
        let mut by_binding: Vec<(usize, Vec<ObjId>)> = Vec::new();
        let mut index: HashMap<usize, usize> = HashMap::new();
        for o in self.scenes[s].insts.clone() {
            let inst = self.inst_of(o);
            let Some(k) = self.doc.bound_of(inst) else { continue };
            match index.get(&k) {
                Some(&at) => by_binding[at].1.push(o),
                None => {
                    index.insert(k, by_binding.len());
                    by_binding.push((k, vec![o]));
                }
            }
        }
        for (k, insts) in by_binding {
            let interface = self.doc.interfaces[k].clone();
            let binding = &interface.binding;
            let first = self.inst_of(insts[0]).clone();
            let at = Some(Loc::line(first.file.clone(), first.line.max(1)));
            if let Some(why) = &interface.error {
                let names: Vec<String> = insts.iter().map(|o| self.inst_of(*o).name.clone()).collect();
                let shown = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
                let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
                let verb = if names.len() == 1 { "is" } else { "are" };
                self.sink.error(
                    codes::VIEW_BINDING_UNDEFINED,
                    format!(
                        "{} is bound to {} of {}, which gives no ports: {why}; so {shown}{more} {verb} drawn as a box of its nodes",
                        binding.name, binding.definition, binding.entry
                    ),
                    at.clone(),
                );
                continue;
            }
            for o in &insts {
                let inst = self.inst_of(*o).clone();
                if inst.nodes.len() != interface.ports.len() {
                    self.sink.warning(
                        codes::VIEW_BINDING_PORTS,
                        format!(
                            "{} has {} nodes and {} of {}, which {} is bound to, has {} ports: they are paired in order",
                            inst.name,
                            inst.nodes.len(),
                            binding.definition,
                            binding.entry,
                            binding.name,
                            interface.ports.len()
                        ),
                        Some(Loc::line(inst.file.clone(), inst.line.max(1))),
                    );
                }
            }
            let name = binding.name.clone();
            let case = self.doc.rules(&first.file).case_sensitive && first.case_sensitive;
            if let Some(local) = self.doc.subckt_for(&name, case) {
                let local = &self.doc.levels[local];
                self.sink.hint(
                    codes::VIEW_BINDING_SHADOWS,
                    format!(
                        "{name} is bound to {} of {}, which takes the place of the subcircuit {} that {} defines",
                        binding.definition, binding.entry, local.name, local.file
                    ),
                    at,
                );
            }
        }
    }

    /// One hint for each subcircuit that instances of the level name, that no file read defines,
    /// and that they are drawn with the renderer's stand-in box for, as no rule or package gives
    /// them a symbol (6.4, 9.2.6): a missing include is told, a PDK device with a symbol is not.
    fn hint_undefined(&mut self, s: SceneId) {
        let mut by_master: Vec<(String, Vec<ObjId>)> = Vec::new();
        for o in self.scenes[s].insts.clone() {
            let default = self.scenes[s].symbol.get(&o).is_some_and(|sym| self.symbol(*sym).default);
            if !default {
                continue;
            }
            let inst = self.inst_of(o);
            let Some(master) = inst.model.clone().filter(|_| inst.is_subckt) else { continue };
            // a bound name is told of by its binding; a leaf is meant to stay outside a library
            if self.doc.subckt_of(inst).is_some() || self.doc.bound_of(inst).is_some() || self.is_leaf(inst) {
                continue;
            }
            match by_master.iter_mut().find(|(m, _)| *m == master) {
                Some((_, v)) => v.push(o),
                None => by_master.push((master, vec![o])),
            }
        }
        for (master, insts) in by_master {
            let names: Vec<String> = insts.iter().map(|o| self.inst_of(*o).name.clone()).collect();
            let first = self.inst_of(insts[0]).clone();
            let shown = names.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
            let more = if names.len() > 8 { format!(" and {} more", names.len() - 8) } else { String::new() };
            let verb = if names.len() == 1 { "is" } else { "are" };
            self.sink.hint(codes::SYMBOL_SUBCKT_UNDEFINED,
                format!(
                    "no file read defines the subcircuit {master}, so {shown}{more} {verb} drawn as a box of its terminals; an include may be missing (6.4, 9.2.6)"
                ),
                Some(Loc::line(first.file.clone(), first.line.max(1))),
            );
        }
    }

    /// A statement whose symbols lose in the queue of every object it gives one to takes no
    /// effect: it is overridden (7.5, 8.3).
    fn note_overridden_symbols(&mut self, s: SceneId) {
        // by record and place, so that the statements are noted in the same order every time
        let mut won: BTreeMap<(Option<RecId>, usize), bool> = BTreeMap::new();
        for (k, f) in self.scenes[s].appear.iter().enumerate() {
            if !matches!(f.data, FactData::Symbol(..)) || !self.scenes[s].symbol_weighed.contains(&k) {
                continue;
            }
            let Some(c) = &f.ctx else { continue };
            *won.entry((c.rec, f.off)).or_insert(false) |= self.scenes[s].symbol_won.contains(&k);
        }
        for ((rec, off), w) in won {
            if !w {
                self.note_failed_at(rec, off, true);
            }
        }
    }

    fn set_symbol(&mut self, s: SceneId, o: ObjId, sym: ObjId) {
        let sym = if self.host_case(o) { sym } else { self.fold_symbol_pins(sym) };
        if !self.scenes[s].symbol.contains_key(&o) {
            self.symbol_order.entry(s).or_default().push(o);
        }
        self.scenes[s].symbol.insert(o, sym);
        self.scenes[s].pin_nets.clear();
        self.subobject_inputs += 1;
    }

    /// Matching uses the owner's electrical terminal names, or a usage's role names (11.3).
    /// An unmatched binding leaves the pin drawn, with no connection for that binding.
    fn warn_pin_bindings(&mut self, s: SceneId, owner: ObjId, fact: Option<&Fact>) {
        let sym = self.scenes[s].symbol[&owner];
        if !self.symbol(sym).independent_pins {
            return;
        }
        let usage = matches!(self.o(owner), ObjData::Usage(_));
        let terms = self.owner_terms(s, owner);
        let cs = self.host_case(owner);
        for (i, pin) in self.symbol(sym).pins.clone().iter().enumerate() {
            for key in &pin.terms {
                let bound = terms.iter().any(|(index, name)| match key {
                    TermKey::Num(n) => !usage && n == index,
                    TermKey::Name(n) => {
                        name.as_ref().is_some_and(|name| if cs { name == n } else { name.eq_ignore_ascii_case(n) })
                    }
                });
                if bound {
                    continue;
                }
                let (code, target, binding) = match key {
                    TermKey::Num(n) if usage => (codes::PIN_NUMBER_BINDS_NO_ROLE, "role", n.to_string()),
                    TermKey::Name(n) if usage => (codes::PIN_TERMINAL_NAMES_NO_ROLE, "role", n.clone()),
                    TermKey::Num(n) => (codes::PIN_TERMINAL_NOT_IN_OWNER, "terminal", n.to_string()),
                    TermKey::Name(n) => (codes::PIN_TERMINAL_NOT_IN_OWNER, "terminal", n.clone()),
                };
                let message = format!(
                    "pin {} of {}: terminal={binding} binds no {target} of {}; this binding is unconnected (11.3)",
                    i + 1,
                    self.label(sym),
                    self.label(owner)
                );
                if let Some(f) = fact {
                    self.diag_fact(Severity::Warning, code, f, message);
                } else {
                    let loc = self.symbol(sym).source.as_ref().map(|(start, _)| start.clone());
                    self.sink.warning(code, message, loc);
                }
            }
        }
        if matches!(self.o(owner), ObjData::Inst { .. })
            && !self.symbol(sym).default
            && self.instance_type(owner).is_none()
        {
            let inst = self.inst_of(owner).clone();
            if inst.is_subckt && self.doc.ports_of(&inst).is_some() {
                let pin_keys: Vec<TermKey> =
                    self.symbol(sym).pins.iter().flat_map(|pin| pin.terms.iter().cloned()).collect();
                let mut missing = Vec::new();
                for (index, name) in &terms {
                    let net = inst.nodes.get(*index as usize - 1).map(String::as_str);
                    let is_ground = net.is_some_and(|n| {
                        n == "0"
                            || self.doc.dialect.ground_aliases.iter().any(|g| {
                                if cs {
                                    n == g
                                } else {
                                    n.eq_ignore_ascii_case(g)
                                }
                            })
                    });
                    if is_ground {
                        continue;
                    }
                    let drawn = pin_keys.iter().any(|key| match key {
                        TermKey::Num(n) => n == index,
                        TermKey::Name(n) => {
                            name.as_ref().is_some_and(|name| if cs { name == n } else { name.eq_ignore_ascii_case(n) })
                        }
                    });
                    if !drawn {
                        missing.push(name.clone().unwrap_or_else(|| index.to_string()));
                    }
                }
                if !missing.is_empty() {
                    let noun = if missing.len() == 1 { "terminal is" } else { "terminals are" };
                    let shown = missing.iter().take(8).cloned().collect::<Vec<_>>().join(", ");
                    let more =
                        if missing.len() > 8 { format!(" and {} more", missing.len() - 8) } else { String::new() };
                    let message = format!(
                        "{}: {} subcircuit {noun} not bound to any pin of {}: {shown}{more} (9.2.4, 11.3)",
                        self.label(owner),
                        missing.len(),
                        self.label(sym)
                    );
                    if let Some(f) = fact {
                        self.diag_fact(Severity::Hint, codes::SUBCKT_TERMINAL_UNDRAWN, f, message);
                    } else {
                        let loc = Some(Loc::line(inst.file, inst.line.max(1)));
                        self.sink.hint(codes::SUBCKT_TERMINAL_UNDRAWN, message, loc);
                    }
                }
            }
        }
    }

    /// The defining file does not decide how terminal names match. Retain both `P` and `p`
    /// in a reusable definition; SPICE owners fold them only when taking their symbol.
    pub(crate) fn fold_symbol_pins(&mut self, sym: ObjId) -> ObjId {
        if let Some(&folded) = self.folded_symbols.get(&sym) {
            return folded;
        }
        let mut view = self.symbol(sym).clone();
        let pins = std::mem::take(&mut view.pins);
        for pin in &pins {
            super::kw::add_pin_with_case(&mut view, pin.clone(), false);
        }
        let folded = if view.pins == pins {
            sym
        } else {
            view.original = Some(sym);
            let folded = self.new_obj(ObjData::Symbol(Box::new(view)));
            self.objs[folded.0 as usize].name = self.objs[sym.0 as usize].name.clone();
            folded
        };
        self.folded_symbols.insert(sym, folded);
        folded
    }

    pub(crate) fn member_draw_error(&mut self, s: SceneId, list: char, k: usize, f: &Fact, member: ObjId) {
        if f.ctx.is_none() || !self.scenes[s].failed_facts.insert((list as u8, k)) {
            return;
        }
        let l = self.label(member);
        self.diag_fact(
            Severity::Error,
            codes::BUNDLE_MEMBER_DRAWN_ALONE,
            f,
            format!("{l} is in a bundle and is not drawn on its own: this description fails (11.8)"),
        );
    }

    /// The default block symbol of an instance that no rule, statement or block symbol gives a
    /// symbol (9.2.6): a square box centred on the origin, with a pin for each port of the
    /// subcircuit or module the file reads, by its name, or else for each node, by its number. Of
    /// n pins, the first ceil(n/2) are on the left, from 1 below the top corner down, the others
    /// on the right, centred; 2 apart, at the edge and facing out. The box's half side is the
    /// number on the left, at least 1. Each pin shows its port, terminal (6.12) or number; the
    /// name of the instance is above the box and its model below.
    fn default_block_symbol(&mut self, s: SceneId, inst: ObjId) -> ObjId {
        let i = self.inst_of(inst).clone();
        let by_port = i.is_subckt && self.doc.ports_of(&i).is_some();
        let terms = self.owner_terms(s, inst);
        let n = terms.len();
        let (left, right) = (n.div_ceil(2), n - n.div_ceil(2));
        let k = left.max(1) as f64;
        let mut sym = SymbolDef { default: true, ..SymbolDef::default() };
        sym.push_prim(SymPrim {
            shape: Shape::Rectangle,
            points: vec![(-k, -k), (k, k)],
            params: PrimParams::default(),
            style: StyleMap::new(),
            text: None,
        });
        for (at, (number, name)) in terms.into_iter().enumerate() {
            let (pos, dir) = if at < left {
                ((-k, k - 1.0 - 2.0 * at as f64), 180u16)
            } else {
                ((k, right as f64 - 1.0 - 2.0 * (at - left) as f64), 0u16)
            };
            let terms = match (&name, by_port) {
                (Some(port), true) => vec![TermKey::Name(port.clone())],
                _ => vec![TermKey::Num(number)],
            };
            sym.pins.push(Pin {
                names: Vec::new(),
                terms,
                bus: false,
                pos,
                label: Some(name.unwrap_or_else(|| number.to_string())),
                label_name_formats: false,
                dir: Some(dir),
            });
        }
        for (key, text, y, valign) in [("name", "${name}", k + 0.3, "bottom"), ("model", "${model}", -k - 0.3, "top")] {
            sym.push_label(SymLabel {
                key: Some(key.into()),
                items: TextItems {
                    text: Some(WStr::new(text, None)),
                    halign: Some("middle".into()),
                    valign: Some(valign.into()),
                    ..TextItems::default()
                },
                position: Some((0.0, y)),
                style: StyleMap::new(),
                unit: 0,
                site: None,
                off: 0,
            });
        }
        let id = self.new_obj(ObjData::Symbol(Box::new(sym)));
        self.objs[id.0 as usize].name = "(default block symbol)".into();
        id
    }

    /// Texts written in a symbol under a key are sub-objects of what the symbol draws (13.3).
    fn symbol_labels(&mut self, s: SceneId) {
        let order = self.symbol_order.get(&s).cloned().unwrap_or_default();
        for owner in order {
            if !self.scenes[s].symbol_label_owners.insert(owner) {
                continue;
            }
            let sym = self.scenes[s].symbol[&owner];
            let labels = self.symbol(sym).labels.clone();
            for (label_index, lab) in labels.into_iter().enumerate() {
                if let Some(key) = &lab.key {
                    if lab.site.is_some() && self.symbol_has_pin_name(sym, key) {
                        let label = self.label(owner);
                        self.diag_site(Severity::Error, codes::PIN_NAME_IS_TEXT_KEY_SYMBOL, &lab.site, lab.off,
                            format!("the text key {key} of the symbol drawn on {label} is a pin name: `::` finds the pin first; this TEXT fails (6.5, 13.3)"));
                        continue;
                    }
                    if matches!(self.o(owner), ObjData::Usage(_)) && lab.site.is_some() {
                        // a key written in the symbol may not be spelled like a role or local name of the usage
                        // it is drawn on, or an alias of one; the text is left out (6.5, 13.3)
                        // one kind of its own, whichever clash it is
                        if let Some((_, clash)) = self.key_clash(key, lab.unit, Some(owner)) {
                            let l = self.label(owner);
                            self.diag_site(
                                Severity::Error,
                                codes::TEXT_SYMBOL_KEY_CLASH,
                                &lab.site,
                                lab.off,
                                format!("{clash}; a text written in the symbol, drawn on {l}"),
                            );
                            continue;
                        }
                    }
                    let kt = self.scene_keytext(s, owner, key);
                    if let ObjData::KeyText { layers, sym_pos, from_symbol, .. } = self.om(kt) {
                        layers.insert(0, (pos(&[-1]), lab.items.clone(), lab.style.clone()));
                        *sym_pos = lab.position;
                        *from_symbol = true;
                    }
                    if self.scenes[s].listed_keytexts.insert(kt) {
                        self.scenes[s].texts.push(kt);
                        self.made_with(s, kt, owner, label_index);
                    }
                } else {
                    let t = self.new_obj(ObjData::Text {
                        attach: owner,
                        items: lab.items.clone(),
                        style: lab.style.clone(),
                        from_symbol: true,
                        sym_pos: lab.position,
                        generated: false,
                        failed: false,
                        site: None,
                        off: 0,
                    });
                    self.scenes[s].texts.push(t);
                    self.made_with(s, t, owner, label_index);
                }
            }
        }
    }

    /// A text that a symbol gives is made where its owner is.
    fn made_with(&mut self, s: SceneId, t: ObjId, owner: ObjId, label_index: usize) {
        let phase = if self.is_generated(owner) { 6 } else { 4 };
        let sc = &mut self.scenes[s];
        let c = sc.created.get(&owner).cloned().unwrap_or_else(|| pos(&[0]));
        let o = sc.created_order.get(&owner).cloned().unwrap_or_else(|| c.clone());
        sc.created.insert(t, c);
        sc.created_order.insert(t, o);
        sc.created_phase.insert(t, phase);
        sc.symbol_text_order.insert(t, (owner, label_index));
    }

    // ---- priorities (14.8)

    /// The effective priority of a fact (14.8). `priority` is the fact's own parameter or its record head's
    /// default, `chain` the usages whose expansion made it, outermost first, and `own` its own
    /// object, a constraint or a set with GROUP, when PRIORITY can name it.
    ///
    /// A PRIORITY statement on `own` or on a usage of the chain has two depths. Its target's is i
    /// for `chain[i]` and n, the length of the chain, for `own`. It is written at 0 outside every
    /// usage of the chain, and at j + 1 in the body of `chain[j]`, or of a usage in its expansion
    /// that is not in the chain, outside `chain[j + 1]`. Written at a depth lower than its
    /// target's, it comes from outside; otherwise it is the target's own. Only a statement that
    /// names its target, through `::`, comes from outside (14.8): one that a selection reaches
    /// (`Fact::direct` false) is an ordinary statement on its target, one of the target's own,
    /// wherever it is written. A usage's own statements, else its `priority=`, are its own
    /// priority, written at the usage's depth; the own statements on `own` are written at n,
    /// inside every usage.
    ///
    /// The priority of a usage goes down: from the outermost inward, a usage governs when its own
    /// priority, or a statement from outside on it, is written no deeper than a bound, which then
    /// comes down to the usage's depth; whatever is written deeper than the bound is blocked. So a
    /// statement in the body of an enclosing definition stays under the enclosing usage, and one
    /// from outside on a local usage makes it the outermost usage with a priority for its
    /// expansion. Of what is not blocked, the innermost target wins; on one target, a statement
    /// from outside beats the target's own, a statement beats a parameter, and the later beats the
    /// earlier. When nothing is left, the fact's own parameter decides, else it is "normal".
    pub(crate) fn eff_priority(
        &self,
        s: SceneId,
        priority: Option<Priority>,
        chain: &[ObjId],
        own: Option<ObjId>,
    ) -> Priority {
        let n = chain.len();
        let mut said: Vec<Said> = Vec::new();
        // a constraint split off another is what its statement wrote, as that one is (14.1)
        let own = own.map(|o| self.split_from.get(&o).copied().unwrap_or(o));
        for (t, target) in chain.iter().copied().chain(own).enumerate() {
            // the target's own statement written last
            let mut latest: Option<(Pos, Priority)> = None;
            for g in self.scenes[s].prioritys.iter().filter(|g| g.target == target) {
                let FactData::Priority(value) = g.data else { continue };
                let at = if g.direct { self.written_depth(g, chain) } else { t };
                let order = g.order();
                if at < t {
                    said.push(Said { rank: (t, true, true, Some(order)), at, value });
                } else if latest.as_ref().is_none_or(|(q, _)| *q <= order) {
                    latest = Some((order, value));
                }
            }
            match latest {
                Some((q, value)) => said.push(Said { rank: (t, false, true, Some(q)), at: t, value }),
                None if t < n => {
                    if let Some(value) = self.usage(target).priority {
                        said.push(Said { rank: (t, false, false, None), at: t, value });
                    }
                }
                None => {}
            }
        }
        let mut bound = n;
        for j in 0..n {
            if said.iter().any(|x| x.rank.0 == j && x.at <= bound) {
                bound = bound.min(j);
            }
        }
        said.iter()
            .filter(|x| x.at <= bound)
            .max_by(|a, b| a.rank.cmp(&b.rank))
            .map(|x| x.value)
            .or(priority)
            .unwrap_or(Priority::Normal)
    }

    /// The depth a PRIORITY statement is written at, for a fact made through `chain` (14.8): 0
    /// outside every usage of the chain, j + 1 in the body of `chain[j]`, or of a usage in its
    /// expansion that is not in the chain, outside `chain[j + 1]`.
    fn written_depth(&self, g: &Fact, chain: &[ObjId]) -> usize {
        let mut at = g.ctx.as_ref().and_then(|c| c.frame_usage());
        while let Some(u) = at {
            if let Some(j) = chain.iter().position(|c| *c == u) {
                return j + 1;
            }
            at = self.usage(u).parent;
        }
        0
    }

    pub(crate) fn fact_priority(&self, s: SceneId, f: &Fact) -> Priority {
        self.eff_priority(s, f.priority, &f.chain, None)
    }

    // ---- geometry (8.5, 11.x, 12.1, 14.x)

    #[inline(never)]
    fn resolve_geometry(&mut self, s: SceneId) {
        // 1. check what PLACE, ORIENT and constraints reach (7.1, 12.1, 11.8)
        let at = self.scenes[s].at.clone();
        let mut live_at = Vec::new();
        for (k, f) in at.iter().enumerate() {
            if self.geom_target_ok(s, 'p', k, f, "PLACE") {
                live_at.push(k);
            }
        }
        let orient = self.scenes[s].orient.clone();
        let mut live_or = Vec::new();
        for (k, f) in orient.iter().enumerate() {
            if self.geom_target_ok(s, 'o', k, f, "ORIENT") {
                live_or.push(k);
            }
        }
        self.scenes[s].at_live = live_at.clone();
        self.scenes[s].orient_live = live_or.clone();
        // 2. coordinates: per object and axis the fact with the highest priority (8.5)
        let tol = self.tol;
        let coordinate_graph = at.iter().any(|f| matches!(f.data, FactData::RelativeCoord(..)))
            || self.scenes[s].usages.iter().any(|&u| self.usage_own_point(u));
        let mut best: HashMap<(ObjId, char), (Priority, Pos, usize)> = HashMap::new();
        let mut best_order: Vec<(ObjId, char)> = Vec::new();
        for k in live_at.into_iter().filter(|_| !coordinate_graph) {
            let f = &at[k];
            let p = self.fact_priority(s, f);
            if p == Priority::Disabled {
                continue;
            }
            let FactData::Coord(axis, v) = f.data else { continue };
            let key = (f.target, axis);
            // in the order of resolution, of the segments of one pipe the later comes first (8.5)
            let order = f.order();
            match best.get(&key).cloned() {
                None => {
                    best.insert(key, (p, order, k));
                    best_order.push(key);
                }
                Some(cur) => {
                    let FactData::Coord(_, cv) = at[cur.2].data else { continue };
                    if (level(p), &order, k) > (level(cur.0), &cur.1, cur.2) {
                        if (cv - v).abs() > tol {
                            self.note_conflict(s, &at[cur.2]);
                        }
                        best.insert(key, (p, order, k));
                    } else if (cv - v).abs() > tol {
                        self.note_conflict(s, f);
                    }
                }
            }
        }
        let mut targets: Vec<(ObjId, [Option<f64>; 2])> = Vec::new();
        let mut target_at: HashMap<ObjId, usize> = HashMap::new();
        for key in &best_order {
            let (_, _, k) = best[key];
            let FactData::Coord(axis, v) = at[k].data else { continue };
            let i = if axis == 'x' { 0 } else { 1 };
            match target_at.get(&key.0) {
                Some(&t) => targets[t].1[i] = Some(v),
                None => {
                    let mut xy = [None, None];
                    xy[i] = Some(v);
                    target_at.insert(key.0, targets.len());
                    targets.push((key.0, xy));
                }
            }
        }
        for (o, xy) in &targets {
            if matches!(self.o(*o), ObjData::Pos { .. }) {
                continue;
            }
            self.scenes[s].pos.insert(*o, *xy);
        }
        self.scenes[s].at_best = best.clone();
        // orientation
        let mut ob: HashMap<ObjId, (Priority, Pos, usize)> = HashMap::new();
        if self.scenes[s].orient_codes.is_empty() {
            for k in live_or {
                let f = &orient[k];
                // A pin direction is a solver fact, not the owner's unsolved preview orientation.
                if self.is_pin_direction_input(f.target) {
                    continue;
                }
                let p = self.fact_priority(s, f);
                if p == Priority::Disabled {
                    continue;
                }
                let FactData::Orient(code) = f.data else { continue };
                let order = f.order();
                match ob.get(&f.target).cloned() {
                    None => {
                        ob.insert(f.target, (p, order, k));
                    }
                    Some(cur) => {
                        let FactData::Orient(cc) = orient[cur.2].data else { continue };
                        if (level(p), &order, k) > (level(cur.0), &cur.1, cur.2) {
                            if cc != code {
                                self.note_conflict(s, &orient[cur.2]);
                            }
                            ob.insert(f.target, (p, order, k));
                        } else if cc != code {
                            self.note_conflict(s, f);
                        }
                    }
                }
            }
            for (o, (_, _, k)) in &ob {
                if let FactData::Orient(c) = orient[*k].data {
                    self.scenes[s].ori.insert(*o, c);
                }
            }
        } else {
            // A list is one hard fact: intersect the alternatives in 8.5 order.
            // The unsolved preview keeps the first alternative of the highest-ranked fact.
            let mut ordered = live_or.clone();
            ordered.sort_by(|&a, &b| {
                let x = &orient[a];
                let y = &orient[b];
                (level(self.fact_priority(s, y)), y.order(), b).cmp(&(level(self.fact_priority(s, x)), x.order(), a))
            });
            let mut choices: HashMap<ObjId, Vec<Orient>> = HashMap::new();
            for k in ordered {
                let f = &orient[k];
                if self.is_pin_direction_input(f.target) {
                    continue;
                }
                let priority = self.fact_priority(s, f);
                if priority == Priority::Disabled {
                    continue;
                }
                let FactData::Orient(code) = f.data else { continue };
                let values = self.scenes[s].orient_codes.get(&k).cloned().unwrap_or_else(|| vec![code]);
                if let Some(current) = choices.get_mut(&f.target) {
                    let intersection: Vec<_> = current.iter().copied().filter(|c| values.contains(c)).collect();
                    if intersection.is_empty() {
                        if ob.contains_key(&f.target) {
                            self.note_conflict(s, f);
                        }
                    } else {
                        *current = intersection;
                    }
                } else {
                    choices.insert(f.target, values);
                    ob.insert(f.target, (priority, f.order(), k));
                }
            }
            for (object, (_, _, k)) in &ob {
                if let FactData::Orient(code) = orient[*k].data {
                    self.scenes[s].ori.insert(*object, code);
                }
            }
        }
        self.scenes[s].ori_best = ob;
        // `X::position` of an object is the object itself (6.5)
        for key in &best_order {
            let (_, _, k) = best[key];
            let obj = at[k].target;
            if let ObjData::Pos { parent } = self.o(obj).clone() {
                if !self.is_set(parent) {
                    let FactData::Coord(axis, v) = at[k].data else { continue };
                    let e = self.scenes[s].pos.entry(parent).or_insert([None, None]);
                    e[if axis == 'x' { 0 } else { 1 }] = Some(v);
                }
            }
        }
        if coordinate_graph {
            self.resolve_body_coordinates(s);
        }
        // 3. check constraints against the positions (no solver)
        self.check_constraints(s);
        self.report_discards(s);
        // 4. failures that need symbols: wires to pinless terminals, labels on symbol-less usages.
        // A rewrite that fails so is an error and has no effect, its style
        // parameters included: the wire keeps the list and mode of the latest rewrite that holds,
        // or those it was made with, and is warned about and checked by them, there (5.8, 13.1)
        self.check_rewrites(s);
        self.check_currents(s);
        for w in self.scenes[s].wires.clone() {
            let ObjData::Wire { nets, .. } = self.o(w).clone() else { continue };
            let Some(WireShape { points, generated, site, off, .. }) = self.wire_shape(s, w) else { continue };
            if site.is_none() || generated {
                continue;
            }
            for q in &points {
                let (tn, kind) = match self.o(self.scene_value(*q)).clone() {
                    ObjData::Term { .. } => (self.term_nets(s, *q), "terminal"),
                    ObjData::ScenePin { owner, index } => (self.scene_pin_nets(s, owner, index), "pin"),
                    _ => continue,
                };
                let empty_pin = matches!(self.o(self.scene_value(*q)), ObjData::ScenePin { owner, index }
                    if self.scene_pin_has_empty_node(s, *owner, *index));
                if (!tn.is_empty() && !tn.iter().any(|n| nets.contains(n)))
                    || (tn.is_empty() && empty_pin && !nets.is_empty())
                {
                    let mut wn: Vec<String> = nets.iter().map(|n| self.net_display(*n)).collect();
                    let mut names: Vec<String> = tn.iter().map(|n| self.net_display(*n)).collect();
                    if wn.is_empty() {
                        wn.push("no net".into());
                    }
                    if names.is_empty() {
                        names.push("no net".into());
                    }
                    let ql = self.label(*q);
                    self.diag_site(
                        Severity::Warning,
                        codes::WIRE_NET_MISMATCH,
                        &site,
                        off,
                        format!(
                            "the wire is marked on net {}, but the {kind} {ql} it reaches is on {} (13.1)",
                            wn.join(","),
                            names.join(",")
                        ),
                    );
                }
            }
        }
        for w in self.scenes[s].wires.clone() {
            let mut rewrites = self.scenes[s].rewrites.get(&w).cloned().unwrap_or_default();
            rewrites.sort_by(|a, b| (&a.pos, a.seq).cmp(&(&b.pos, b.seq)));
            for r in &rewrites {
                if let Some((code, msg)) = &r.fault {
                    self.diag_site(Severity::Error, *code, &Some(r.site.clone()), r.off, msg.clone());
                }
            }
            if rewrites.iter().any(|r| r.fault.is_none()) {
                continue; // drawn by a rewrite that holds
            }
            let Some(WireShape { points, site, off, .. }) = self.wire_shape(s, w) else { continue };
            for q in &points {
                if let Some(fault) = self.term_fault(s, *q) {
                    let (code, msg) = fault.for_wire();
                    self.diag_site(Severity::Error, code, &site, off, msg);
                    self.set_failed(w);
                    break;
                }
            }
        }
        for t in self.scenes[s].texts.clone() {
            if self.is_obj_failed(t) {
                continue;
            }
            // `by_rule`: only rules gave the text, a TEXT for what a selection reached (10.4); one
            // that lands on a usage without a symbol or a terminal without a pin does nothing then,
            // and says nothing, as SET-STYLE does on a semantic usage (8.3), such as the rules of
            // rnl-std-no-labels on the usages of structures; written for the object, it fails
            let (att, from_symbol, site, off, by_rule) = match self.o(t) {
                ObjData::Text { attach, from_symbol, site, off, generated, .. } => {
                    (*attach, *from_symbol, site.clone(), *off, *generated)
                }
                ObjData::KeyText { attach, from_symbol, site, off, generated, direct, .. } => match direct {
                    Some((c, o)) => (*attach, *from_symbol, Some(c.clone()), *o, false),
                    None => (*attach, *from_symbol, site.clone(), *off, *generated),
                },
                _ => continue,
            };
            let mut failed = false;
            match self.o(att).clone() {
                ObjData::Usage(_) if !self.scenes[s].symbol.contains_key(&att) && !from_symbol => {
                    if site.is_some() && !by_rule {
                        let l = self.label(att);
                        self.diag_site(
                            Severity::Error,
                            codes::TEXT_USAGE_NO_SYMBOL,
                            &site,
                            off,
                            format!("{l} has no symbol and no drawing meaning: this TEXT fails (12.1, 13.3)"),
                        );
                    }
                    failed = true;
                }
                ObjData::Term { .. } if !self.has_pin(s, att) => {
                    if site.is_some() && !by_rule {
                        let l = self.label(att);
                        self.diag_site(
                            Severity::Error,
                            codes::TEXT_TERMINAL_NO_PIN,
                            &site,
                            off,
                            format!("{l} has no pin in its symbol: this TEXT fails (9.2.4, 13.3)"),
                        );
                    }
                    failed = true;
                }
                ObjData::Inst { bundle: Some(_), .. } if site.is_some() => {
                    let l = self.label(att);
                    self.diag_site(
                        Severity::Error,
                        codes::TEXT_ON_BUNDLE_MEMBER,
                        &site,
                        off,
                        format!("{l} is in a bundle and is not drawn on its own: this TEXT fails (11.8)"),
                    );
                    failed = true;
                }
                _ => {}
            }
            if let ObjData::KeyText { layers, .. } = self.o(t) {
                if layers.is_empty() {
                    failed = true;
                }
            }
            if failed {
                self.set_failed(t);
            } else {
                self.check_attrs(s, t, &site, off);
            }
            if let ObjData::KeyText { layers, .. } = self.o(t).clone() {
                if !layers.is_empty() && !layers.iter().any(|(_, it, _)| it.text.is_some()) {
                    if site.is_some() {
                        let l = self.label(t);
                        self.diag_site(
                            Severity::Error,
                            codes::TEXT_KEYTEXT_NO_CONTENT,
                            &site,
                            off,
                            format!(
                                "{l} has no content: the symbol has no such key and the scene wrote no text= (13.3)"
                            ),
                        );
                    }
                    self.set_failed(t);
                }
            }
        }
        // 5. unplaced drawn objects
        self.hint_idle_usage_points(s);
        let mut un = Vec::new();
        for o in self.inst_like(s) {
            if self.bundle_empty(o) {
                continue;
            }
            if self.xy(s, o).is_none() {
                un.push(self.label(o));
            }
        }
        for a in self.scenes[s].usages.clone() {
            if self.usage(a).in_symbol || !self.scenes[s].symbol.contains_key(&a) {
                continue;
            }
            if self.xy(s, a).is_none() {
                un.push(self.label(a));
            }
        }
        if !un.is_empty() {
            let lv = &self.doc.levels[self.scenes[s].level];
            let title = lv.title();
            let loc = Loc::line(lv.file.clone(), lv.line.max(1));
            let shown: Vec<&String> = un.iter().take(12).collect();
            let more = if un.len() > 12 { ", …" } else { "" };
            let description = if un.len() == 1 {
                "1 object has no position and is left to a solver; it is not drawn".to_owned()
            } else {
                format!("{} objects have no position and are left to a solver; they are not drawn", un.len())
            };
            self.sink.hint(
                codes::UNPLACED_OBJECTS,
                format!(
                    "{title}: {description}: {}{more}",
                    shown.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
                ),
                Some(loc),
            );
            self.scenes[s].unplaced = un;
        }
    }

    pub(crate) fn set_failed(&mut self, o: ObjId) {
        match self.om(o) {
            ObjData::Wire { failed, .. } | ObjData::Text { failed, .. } | ObjData::KeyText { failed, .. } => {
                *failed = true
            }
            ObjData::Constraint(c) => c.failed = true,
            ObjData::Annotation(a) => a.failed = true,
            _ => {}
        }
    }

    pub(crate) fn is_obj_failed(&self, o: ObjId) -> bool {
        if self.is_failed(o) {
            return true;
        }
        match self.o(o) {
            ObjData::Wire { failed, .. } | ObjData::Text { failed, .. } | ObjData::KeyText { failed, .. } => *failed,
            ObjData::Constraint(c) => c.failed,
            ObjData::Annotation(a) => a.failed,
            _ => false,
        }
    }

    pub(crate) fn net_display(&self, n: ObjId) -> String {
        match self.o(self.scene_value(n)) {
            ObjData::Net { display, .. } => display.clone(),
            _ => self.label(n),
        }
    }

    /// 13.6: a `${…}` path that reaches nothing, or ends on something that cannot be shown, fails the text.
    fn check_attrs(&mut self, s: SceneId, t: ObjId, site: &Option<std::rc::Rc<super::ctx::Ctx>>, off: usize) {
        let items = self.text_items(t);
        let Some(text) = items.text else { return };
        let unit = text.unit;
        let att = self.text_attach(t);
        let mut bad = Vec::new();
        for path in crate::markup::attr_refs(text.as_str()) {
            if let Err(e) = self.eval_path(s, att, &path, unit) {
                bad.push(format!("`${{{path}}}`: {e}"));
            }
        }
        if bad.is_empty() {
            return;
        }
        self.set_failed(t);
        let msg = format!("{}: this text fails (13.6)", bad.join("; "));
        if site.is_some() {
            self.diag_site(Severity::Error, codes::TEXT_ATTR_PATH_FAILS, site, off, msg);
        } else {
            let sym = self.scenes[s].symbol.get(&att).map(|x| self.label(*x)).unwrap_or_else(|| "?".into());
            let lv = &self.doc.levels[self.scenes[s].level];
            let loc = Loc::line(lv.file.clone(), lv.line.max(1));
            self.sink.error(
                codes::TEXT_ATTR_PATH_FAILS_IN_SYMBOL,
                format!("{msg}, the text is written in the symbol {sym}"),
                Some(loc),
            );
        }
    }

    pub(super) fn fact_text(&self, f: &Fact) -> String {
        match &f.data {
            FactData::Coord(axis, v) => format!("the {axis} of {} = {}", self.label(f.target), fmt_num(*v)),
            FactData::RelativeCoord(axis, v, base) => format!(
                "the {axis} of {} = the {axis} of {} + {}",
                self.label(f.target),
                self.label(*base),
                fmt_num(*v)
            ),
            FactData::Orient(c) => format!("the orientation {} of {}", c.as_str(), self.label(f.target)),
            _ => self.label(f.target),
        }
    }

    fn geom_target_ok(&mut self, s: SceneId, list: char, k: usize, f: &Fact, what: &str) -> bool {
        if self.is_obj_failed(f.target) || f.ctx.as_ref().is_some_and(|ctx| self.failed_body(ctx)) {
            return false;
        }
        if f.ctx.is_none() {
            return true;
        }
        let obj = f.target;
        if what == "ORIENT" && self.is_pin_direction_input(obj) {
            return match self.direction_pin(s, obj) {
                Some((_, _, Some(_))) => true,
                Some((_, _, None)) => {
                    self.diag_fact(
                        Severity::Error,
                        codes::PIN_DIRECTION_MISSING,
                        f,
                        format!(
                            "{} has no written pin direction: this {what} fails (9.2.4, 11.2, 14.9)",
                            self.label(obj)
                        ),
                    );
                    false
                }
                None => {
                    self.diag_fact(
                        Severity::Error,
                        codes::PLACE_ORIENT_NOT_TAKEN,
                        f,
                        format!("{} has no usable pin in its symbol: ORIENT fails (5.2.4, 11.2)", self.label(obj)),
                    );
                    false
                }
            };
        }
        match self.o(obj).clone() {
            ObjData::Inst { bundle: Some(_), .. } => {
                self.member_draw_error(s, list, k, f, obj);
                return false;
            }
            ObjData::Usage(_)
                if !self.scenes[s].symbol.contains_key(&obj) && (what != "PLACE" || !self.usage_own_point(obj)) =>
            {
                let l = self.label(obj);
                self.diag_fact(
                    Severity::Error,
                    codes::PLACE_USAGE_NO_SYMBOL,
                    f,
                    format!("{l} has no symbol and no drawing meaning: {what} fails (12.1)"),
                );
                return false;
            }
            _ => {}
        }
        let place_ok = matches!(
            self.o(obj),
            ObjData::Inst { .. }
                | ObjData::Usage(_)
                | ObjData::Bundle { .. }
                | ObjData::Point { .. }
                | ObjData::Text { .. }
                | ObjData::KeyText { .. }
                | ObjData::Pos { .. }
        );
        if what == "PLACE" && !place_ok {
            let l = self.label(obj);
            self.diag_fact(Severity::Error, codes::PLACE_NOT_TAKEN, f, format!("PLACE does not take {l} (11.1)"));
            return false;
        }
        if what == "ORIENT" && !matches!(self.o(obj), ObjData::Inst { .. } | ObjData::Usage(_) | ObjData::Bundle { .. })
        {
            let l = self.label(obj);
            self.diag_fact(
                Severity::Error,
                codes::PLACE_ORIENT_NOT_TAKEN,
                f,
                format!("ORIENT does not take {l} (11.2)"),
            );
            return false;
        }
        true
    }

    /// Why a wire cannot reach a point of its list, once the symbols are known: a terminal of a
    /// usage without a symbol (12.1), a terminal without a pin (9.2.4), or a terminal of an
    /// instance in a bundle (11.8). None for a terminal it reaches, and for a point.
    fn term_fault(&mut self, s: SceneId, t: ObjId) -> Option<Fault> {
        let ObjData::Term { owner, .. } = self.o(t).clone() else { return None };
        if matches!(self.o(owner), ObjData::Usage(_)) && !self.scenes[s].symbol.contains_key(&owner) {
            return Some(Fault::NoSymbol(self.label(owner)));
        }
        if !self.has_pin(s, t) {
            return Some(Fault::NoPin(self.label(t)));
        }
        if self.bundle_field(owner).is_some() {
            return Some(Fault::InBundle(self.label(owner)));
        }
        None
    }

    /// The CURRENT statements of a net together are an assertion (15.2): when every
    /// terminal on the net, the ports of this level included, has a CURRENT of "in" or "out", and all
    /// of them move current the same way with respect to the net, the current has nowhere to go. That
    /// is a violation (7.6), which names the net and its terminals, at the latest of those CURRENTs;
    /// nothing fails, and the CURRENTs stay in effect. A device terminal with "in" takes current out of
    /// the net, a port of this level with "in" brings current into it. A global net (6.3), such as
    /// `0`, is not checked: it is the same node in every level, so the current may leave through the
    /// terminals of other levels.
    fn check_currents(&mut self, s: SceneId) {
        if self.scenes[s].currents.is_empty() {
            return;
        }
        let levelobj = self.scenes[s].levelobj;
        let mut owners = self.scenes[s].insts.clone();
        owners.push(levelobj);
        // each net with its terminals, in the order of the netlist
        let mut nets: Vec<(ObjId, Vec<ObjId>)> = Vec::new();
        for owner in owners {
            for t in self.terms_of(s, owner) {
                let [net] = self.tnets(s, t)[..] else { continue };
                match nets.iter_mut().find(|(n, _)| *n == net) {
                    Some((_, terms)) => terms.push(t),
                    None => nets.push((net, vec![t])),
                }
            }
        }
        let lv = self.scenes[s].level;
        for (net, terms) in nets {
            if matches!(self.o(net), ObjData::Net { key, .. } if self.doc.is_global(lv, key)) {
                continue;
            }
            // 1 for a terminal that brings current into the net, -1 for one that takes it out
            let ways: Vec<i8> = terms
                .iter()
                .map(|&t| {
                    let way = match self.current_of(s, t).as_str() {
                        "in" => -1,
                        "out" => 1,
                        _ => 0,
                    };
                    let port = matches!(self.o(t), ObjData::Term { owner, .. } if *owner == levelobj);
                    if port {
                        -way
                    } else {
                        way
                    }
                })
                .collect();
            if !(ways.iter().all(|w| *w > 0) || ways.iter().all(|w| *w < 0)) {
                continue;
            }
            let loc = self.scenes[s]
                .currents
                .iter()
                .filter(|fact| {
                    fact.terminal.is_some_and(|terminal| terms.contains(&terminal))
                        && self.current_fact_active(s, fact, usize::MAX)
                })
                .max_by(|a, b| a.pos.cmp(&b.pos))
                .and_then(|fact| fact.loc.clone());
            let names = terms.iter().map(|t| self.label(*t)).collect::<Vec<_>>().join(", ");
            let into = if ways[0] > 0 { "into" } else { "out of" };
            let net = self.label(net);
            let msg = format!("the current of {net} goes one way: every terminal on it, {names}, has a CURRENT that moves current {into} the net, which gives it nowhere to go (15.2)");
            self.sink.add(
                Severity::Violation,
                codes::VIOLATION_CURRENT_ONE_WAY,
                msg,
                loc,
                crate::diag::Extra::default(),
            );
        }
    }

    /// Find which rewrites of the wires of scene `s` fail (13.1): those whose list
    /// has a point that a wire cannot reach. Such a rewrite has no effect: its list and its mode
    /// do not replace the wire's (`wire_shape`), and its style parameters are taken back here, in
    /// step 7, before the style queue of step 8 reads them (8.2). Its error is given with the other
    /// failures of the wire.
    fn check_rewrites(&mut self, s: SceneId) {
        let mut wires: Vec<ObjId> = self.scenes[s].rewrites.keys().copied().collect();
        wires.sort();
        for w in wires {
            let wire = self.label(w);
            for k in 0..self.scenes[s].rewrites[&w].len() {
                let points = self.scenes[s].rewrites[&w][k].points.clone();
                let site = self.scenes[s].rewrites[&w][k].site.clone();
                let fault = self
                    .wire_rewrite_error(&site, &points)
                    .or_else(|| points.iter().find_map(|q| self.term_fault(s, *q)).map(|f| f.for_rewrite(&wire)));
                let Some(r) = self.scenes[s].rewrites.get_mut(&w).map(|r| &mut r[k]) else { continue };
                let style = r.style.filter(|_| fault.is_some());
                r.fault = fault;
                if let Some(f) = style.and_then(|j| self.scenes[s].styles.get_mut(j)) {
                    f.data = FactData::OwnStyle(StyleMap::new());
                }
            }
        }
    }

    // positions of things

    pub(crate) fn orientation(&self, s: SceneId, o: ObjId) -> Orient {
        self.scenes[s].ori.get(&o).copied().unwrap_or_default()
    }

    pub(crate) fn xy(&self, s: SceneId, o: ObjId) -> Option<Pt> {
        match self.scenes[s].pos.get(&o) {
            Some([Some(x), Some(y)]) => Some((*x, *y)),
            _ => None,
        }
    }

    /// The coordinate point of a locatable object (14.1), or None when it is free.
    pub(crate) fn point_of(&mut self, s: SceneId, o: ObjId) -> Option<Pt> {
        if self.is_failed(o) {
            return None;
        }
        match self.o(o).clone() {
            ObjData::NamedSubobject { resolved, .. } => self.point_of(s, resolved?),
            ObjData::ScenePin { owner, index } => {
                let symbol = *self.scenes[s].symbol.get(&owner)?;
                let local = self.symbol(symbol).pins.get(index)?.pos;
                let base = self.xy(s, owner)?;
                let delta = self.orientation(s, owner).apply(local);
                Some((base.0 + delta.0, base.1 + delta.1))
            }
            ObjData::Point { .. } => self.xy(s, o),
            ObjData::Annotation(data) => match data.anchor {
                AnnotationAnchor::Independent(point) => self.point_of(s, point),
                AnnotationAnchor::Follow(object) => self.point_of(s, object),
            },
            ObjData::Pos { parent } => {
                if self.is_set(parent) {
                    self.set_center(s, parent)
                } else {
                    self.point_of(s, parent)
                }
            }
            ObjData::Inst { bundle: Some(b), .. } => self.point_of(s, b),
            ObjData::Inst { .. } | ObjData::Bundle { .. } | ObjData::Usage(_) => self.xy(s, o),
            ObjData::Term { owner, index, name } => {
                let mut owner = owner;
                let mut t = o;
                if let Some(b) = self.bundle_field(owner) {
                    owner = b;
                    t = self.term_obj(s, owner, index, name);
                }
                let pin = self.pin_for(s, owner, t)?;
                let base = self.xy(s, owner)?;
                let sym = self.scenes[s].symbol[&owner];
                let pp = self.symbol(sym).pins[pin].pos;
                let d = self.orientation(s, owner).apply(pp);
                Some((base.0 + d.0, base.1 + d.1))
            }
            ObjData::Text { .. } | ObjData::KeyText { .. } => self.text_anchor(s, o),
            _ => None,
        }
    }

    pub(crate) fn set_center(&mut self, s: SceneId, set: ObjId) -> Option<Pt> {
        let members = self.flatten(s, set, 7, None);
        if members.is_empty() {
            return None;
        }
        let mut pts = Vec::new();
        for m in members {
            pts.push(self.point_of(s, m)?);
        }
        let (mut x0, mut x1, mut y0, mut y1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for (x, y) in pts {
            x0 = x0.min(x);
            x1 = x1.max(x);
            y0 = y0.min(y);
            y1 = y1.max(y);
        }
        Some(((x0 + x1) / 2.0, (y0 + y1) / 2.0))
    }

    /// Where the text's `dx` or `dy` was last written (13.3), as a place in the order of writing, where
    /// a later segment of a pipe is later (5.5).
    pub(crate) fn offset_pos(&self, s: SceneId, t: ObjId, dx: bool) -> Pos {
        let mut p = self.scenes[s].created_order.get(&t).cloned().unwrap_or_else(|| pos(&[0]));
        if let ObjData::KeyText { layers, .. } = self.o(t) {
            let mut ls: Vec<&(Pos, TextItems, StyleMap)> = layers.iter().collect();
            ls.sort_by(|a, b| a.0.cmp(&b.0));
            for (lp, it, _) in ls {
                if (dx && it.dx.is_some()) || (!dx && it.dy.is_some()) {
                    p = lp.clone();
                }
            }
        }
        p
    }

    pub(crate) fn text_sym_pos(&self, t: ObjId) -> Option<(f64, f64)> {
        match self.o(t) {
            ObjData::Text { sym_pos, .. } | ObjData::KeyText { sym_pos, .. } => *sym_pos,
            _ => None,
        }
    }

    /// A label eligible for a symbol column, after scene edits and text expansion (9.2.5).
    fn column_label(&mut self, s: SceneId, t: ObjId) -> Option<(Pt, TextItems)> {
        let at = self.text_sym_pos(t)?;
        if self.style_of(s, t).get("textvisible").and_then(|v| v.boolean()) == Some(false) {
            return None;
        }
        let items = self.text_items(t);
        let text = items.text.as_ref()?;
        if !(items.modern_text || text.unit.is_some()) || items.dx.is_some() || items.dy.is_some() {
            return None;
        }
        let sc = &self.scenes[s];
        if sc.at_by_target.get(&t).into_iter().flatten().any(|&j| {
            let f = &sc.at[j];
            matches!(f.data, FactData::Coord(..) | FactData::RelativeCoord(..))
                && self.fact_priority(s, f) != Priority::Disabled
        }) {
            return None;
        }
        let owner = self.text_attach(t);
        if self.text_lines(s, text, owner).iter().all(|line| crate::markup::plain(line).is_empty()) {
            return None;
        }
        Some((at, items))
    }

    /// Alternate local position when the owning object's orientation reverses a column.
    pub(crate) fn text_column_position(&mut self, s: SceneId, t: ObjId) -> Option<Pt> {
        let (at, items) = self.column_label(s, t)?;
        let owner = self.text_attach(t);
        let mut column = Vec::new();
        for other in self.texts_attached_to(s, owner) {
            let Some((pos, it)) = self.column_label(s, other) else { continue };
            if pos.0 == at.0
                && it.halign.as_deref().unwrap_or("start") == items.halign.as_deref().unwrap_or("start")
                && it.valign.as_deref().unwrap_or("baseline") == items.valign.as_deref().unwrap_or("baseline")
                && it.rotate.unwrap_or(0.0) == items.rotate.unwrap_or(0.0)
                && it.fix_rotate.unwrap_or(false) == items.fix_rotate.unwrap_or(false)
                && it.upright.unwrap_or(true) == items.upright.unwrap_or(true)
            {
                column.push((other, pos));
            }
        }
        column.sort_by(|a, b| b.1 .1.total_cmp(&a.1 .1));
        let index = column.iter().position(|(id, _)| *id == t)?;
        let other = column[column.len() - 1 - index].1;
        (other != at).then_some(other)
    }

    /// The texts of the scene attached to `owner`, in the order of the scene's texts.
    fn texts_attached_to(&mut self, s: SceneId, owner: ObjId) -> Vec<ObjId> {
        let from = self.scenes[s].texts_by_attach_len;
        for k in from..self.scenes[s].texts.len() {
            let text = self.scenes[s].texts[k];
            let attach = self.text_attach(text);
            self.scenes[s].texts_by_attach.entry(attach).or_default().push(text);
        }
        self.scenes[s].texts_by_attach_len = self.scenes[s].texts.len();
        self.scenes[s].texts_by_attach.get(&owner).cloned().unwrap_or_default()
    }

    pub(crate) fn text_anchor(&mut self, s: SceneId, t: ObjId) -> Option<Pt> {
        self.text_anchor_source(s, t).map(|(at, _)| at)
    }

    /// The anchor and whether at least one axis comes from the symbol's local position.
    fn text_anchor_source(&mut self, s: SceneId, t: ObjId) -> Option<(Pt, bool)> {
        let (xy, from_symbol) = self.text_axes(s, t);
        if let [Some(x), Some(y)] = xy {
            return Some(((x, y), from_symbol));
        }
        // a free axis: where this implementation puts the text, on the axes the scene leaves free
        let att = self.text_attach(t);
        let base = self.text_base(s, att);
        let free = self.text_default_place(s, att, base)?;
        Some(((xy[0].unwrap_or(free.0), xy[1].unwrap_or(free.1)), from_symbol))
    }

    /// The coordinate point of what a text is attached to, when it has one.
    fn text_base(&mut self, s: SceneId, att: ObjId) -> Option<Pt> {
        match self.o(att) {
            ObjData::Point { .. }
            | ObjData::Pos { .. }
            | ObjData::Term { .. }
            | ObjData::ScenePin { .. }
            | ObjData::NamedSubobject { .. }
            | ObjData::Inst { .. }
            | ObjData::Usage(_)
            | ObjData::Bundle { .. } => self.point_of(s, att),
            _ => None,
        }
    }

    /// The axes of a text that the scene or the symbol give, None on those left free, and whether at
    /// least one comes from the symbol's local position.
    pub(crate) fn text_axes(&mut self, s: SceneId, t: ObjId) -> ([Option<f64>; 2], bool) {
        let att = self.text_attach(t);
        let items = self.text_items(t);
        let base = self.text_base(s, att);
        // Each axis on its own (13.3): an absolute position (PLACE) or an offset (dx, dy), whichever was
        // written later, whatever the priority; failing both, the position the symbol gives a label it
        // defines, turned with the owner; failing that, the axis is free.
        let mut xy = self.scenes[s].pos.get(&t).copied().unwrap_or([None, None]);
        let mut from_symbol = false;
        if let Some(b) = base {
            for (k, axis, item) in [(0usize, 'x', items.dx), (1, 'y', items.dy)] {
                let Some(d) = item else { continue };
                let sc = &self.scenes[s];
                let ats: Vec<Pos> = sc
                    .at_by_target
                    .get(&t)
                    .into_iter()
                    .flatten()
                    .map(|&j| &sc.at[j])
                    .filter(|f| {
                        matches!(f.data, FactData::Coord(a, _) | FactData::RelativeCoord(a, _, _) if a == axis)
                            && self.fact_priority(s, f) != Priority::Disabled
                    })
                    .map(|f| f.order())
                    .collect();
                let off = self.offset_pos(s, t, k == 0);
                if ats.is_empty() || off > *ats.iter().max().unwrap() {
                    xy[k] = Some(if k == 0 { b.0 } else { b.1 } + d);
                }
            }
            if let Some(sp) = self.text_sym_pos(t) {
                if matches!(self.o(att), ObjData::Inst { .. } | ObjData::Usage(_) | ObjData::Bundle { .. }) {
                    from_symbol = xy.iter().any(Option::is_none);
                    let orient = self.orientation(s, att);
                    let sp =
                        if orient.reverses_text_column() { self.text_column_position(s, t).unwrap_or(sp) } else { sp };
                    let d = orient.apply(sp);
                    xy = [xy[0].or(Some(b.0 + d.0)), xy[1].or(Some(b.1 + d.1))];
                }
            }
        }
        (xy, from_symbol)
    }

    /// Where this implementation puts a text whose position the scene and the symbol leave free:
    /// on the point it is attached to, beside the object, on the first wire of the net, or above the
    /// middle of the wire (13.3).
    fn text_default_place(&mut self, s: SceneId, att: ObjId, base: Option<Pt>) -> Option<Pt> {
        let att = self.scene_value(att);
        if matches!(self.o(att), ObjData::Point { .. } | ObjData::Pos { .. }) {
            return base;
        }
        if let Some(b) = base {
            return Some((b.0 + 1.2, b.1 + 1.2)); // this implementation's own default place
        }
        match self.o(att).clone() {
            ObjData::Net { .. } => {
                // the first wire on the net that has its points
                let ws = self.scenes[s].wires_by_net.get(&att).cloned().unwrap_or_default();
                for w in ws {
                    if !matches!(self.o(w), ObjData::Wire { failed: false, .. }) {
                        continue;
                    }
                    if let Some(pts) = self.wire_points(s, w) {
                        return pts.first().copied();
                    }
                }
                None
            }
            ObjData::Wire { .. } => {
                let pts = self.wire_points(s, att)?;
                let k = pts.len() / 2;
                let (a, b) = (if k > 0 { pts[k - 1] } else { pts[0] }, pts[k]);
                Some(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0 + 0.6))
            }
            _ => None,
        }
    }

    /// Where a viewer that does not solve draws a text (13.3): at its
    /// anchor, or, when the anchor leaves it without a position while what it is attached to is
    /// drawn, beside that by this implementation's default rule. That is a wire drawn only in part
    /// or as a flyline, a net none of whose wires has all its points placed, and a graphic. The axes
    /// that a PLACE fixes keep their values. This place is the viewer's only: constraints and the
    /// solver's view still see such a text without a position.
    pub(crate) fn text_drawn_at(&mut self, s: SceneId, t: ObjId) -> Option<(Pt, bool)> {
        if let Some(at) = self.text_anchor_source(s, t) {
            return Some(at);
        }
        let att = self.text_attach(t);
        let xy = self.scenes[s].pos.get(&t).copied().unwrap_or([None, None]);
        let free = self.drawn_default_place(s, att)?;
        Some(((xy[0].unwrap_or(free.0), xy[1].unwrap_or(free.1)), false))
    }

    /// The default place of a text whose attached object is drawn although `text_default_place`
    /// finds no place for it: above the middle of what is drawn of a wire, flylines included; at
    /// the start of the first wire of a net that is drawn at all, else at the first pin on the net
    /// that is drawn (13.3: next to one of its wires or terminals); beside the first point of a
    /// graphic, as beside the origin of an object. None when nothing of it is drawn.
    fn drawn_default_place(&mut self, s: SceneId, att: ObjId) -> Option<Pt> {
        let att = self.scene_value(att);
        match self.o(att).clone() {
            ObjData::Wire { .. } => {
                let pts = self.wire_path(s, att);
                if pts.len() < 2 {
                    return None;
                }
                let k = pts.len() / 2;
                let (a, b) = (pts[k - 1], pts[k]);
                Some(((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0 + 0.6))
            }
            ObjData::Net { .. } => {
                for w in self.scenes[s].wires_by_net.get(&att).cloned().unwrap_or_default() {
                    if !matches!(self.o(w), ObjData::Wire { failed: false, .. }) {
                        continue;
                    }
                    let pts = self.wire_path(s, w);
                    if pts.len() >= 2 {
                        return pts.first().copied();
                    }
                }
                let terms = self.route_terms(s);
                for &(_, t, _) in terms.get(&att).into_iter().flatten() {
                    if self.has_pin(s, t) {
                        if let Some(p) = self.point_of(s, t) {
                            return Some(p);
                        }
                    }
                }
                None
            }
            ObjData::Prim { points, .. } => {
                // a graphic is drawn when all its points have a position (13.4)
                let mut first = None;
                for q in points {
                    let p = self.point_of(s, q)?;
                    first.get_or_insert(p);
                }
                first.map(|p| (p.0 + 1.2, p.1 + 1.2))
            }
            _ => None,
        }
    }

    /// What is drawn of a wire, as one line: its runs of points that have a position after its
    /// mode, joined by its flylines ([`Interp::wire_runs`]); the vertices of the wire when all its
    /// points have a position.
    fn wire_path(&mut self, s: SceneId, w: ObjId) -> Vec<Pt> {
        let Some(runs) = self.wire_runs(s, w) else {
            return Vec::new();
        };
        runs.into_iter().flatten().collect()
    }

    pub(crate) fn text_items(&self, t: ObjId) -> TextItems {
        match self.o(t) {
            ObjData::KeyText { layers, .. } => {
                let mut ls: Vec<&(Pos, TextItems, StyleMap)> = layers.iter().collect();
                ls.sort_by(|a, b| a.0.cmp(&b.0));
                let mut items = TextItems::default();
                for (_, it, _) in ls {
                    items.update(it);
                }
                items
            }
            ObjData::Text { items, .. } => items.clone(),
            _ => TextItems::default(),
        }
    }

    /// The terminals a ROUTE looks among, by net, gathered once per scene: those of the instances
    /// and bundles on the net, then those of drawn usages whose role is the net, each as (owner,
    /// terminal, index) in the order of the scene (13.7).
    pub(crate) fn route_terms(&mut self, s: SceneId) -> HashMap<ObjId, Vec<(ObjId, ObjId, u32)>> {
        let mut out: HashMap<ObjId, Vec<(ObjId, ObjId, u32)>> = HashMap::new();
        for ow in self.inst_like(s) {
            if self.add_independent_route_pins(s, ow, &mut out) {
                continue;
            }
            for t in self.terms_of(s, ow) {
                let ObjData::Term { index: i, .. } = *self.o(t) else { continue };
                let nets = self.tnets(s, t);
                for (k, n) in nets.iter().enumerate() {
                    if !nets[..k].contains(n) {
                        out.entry(*n).or_default().push((ow, t, i));
                    }
                }
            }
        }
        for a in self.scenes[s].usages.clone() {
            if self.usage(a).in_symbol || !self.scenes[s].symbol.contains_key(&a) {
                continue;
            }
            if self.add_independent_route_pins(s, a, &mut out) {
                continue;
            }
            for t in self.terms_of(s, a) {
                let ObjData::Term { index: i, name, .. } = self.o(t).clone() else { continue };
                if let Some(role) = name.as_ref().and_then(|n| self.usage(a).role(n)) {
                    out.entry(role).or_default().push((a, t, i));
                }
            }
        }
        out
    }

    fn add_independent_route_pins(
        &mut self,
        scene: SceneId,
        owner: ObjId,
        out: &mut HashMap<ObjId, Vec<(ObjId, ObjId, u32)>>,
    ) -> bool {
        let Some(&symbol) = self.scenes[scene].symbol.get(&owner) else { return false };
        if !self.symbol(symbol).independent_pins {
            return false;
        }
        if self.is_failed(owner) {
            return true;
        }
        for index in 0..self.symbol(symbol).pins.len() {
            let object = self.scene_pin_object(scene, owner, index);
            let mut seen = HashSet::new();
            for net in self.scene_pin_nets(scene, owner, index) {
                if seen.insert(net) {
                    out.entry(net).or_default().push((owner, object, index as u32));
                }
            }
        }
        true
    }

    /// The direction of an actual endpoint pin in scene coordinates. Explicit position
    /// subobjects remain points; equal coordinates never convert them to physical pins.
    fn auto_wire_direction(&mut self, scene: SceneId, object: ObjId) -> Option<crate::geom::auto::Direction> {
        let value = self.scene_value(object);
        let (owner, index) = match self.o(value).clone() {
            ObjData::ScenePin { owner, index } => (owner, index),
            ObjData::Term { mut owner, index, name } => {
                let mut terminal = value;
                if let Some(bundle) = self.bundle_field(owner) {
                    owner = bundle;
                    terminal = self.term_obj(scene, owner, index, name);
                }
                (owner, self.pin_for(scene, owner, terminal)?)
            }
            _ => return None,
        };
        let symbol = *self.scenes[scene].symbol.get(&owner)?;
        let local = self.symbol(symbol).pins.get(index)?.dir?;
        let degrees = self.orientation(scene, owner).direction(local)?;
        crate::geom::auto::Direction::from_degrees(degrees)
    }

    /// Route one complete run. `ends` identifies whether the run retains each endpoint of the
    /// original WIRE; an internal gap is not an endpoint pin, even if its coordinate coincides.
    /// An `"auto"` run leaves and enters its pins along their directions (13.1).
    pub(crate) fn routed_wire_run(
        &mut self,
        scene: SceneId,
        points: &[ObjId],
        mode: &str,
        ends: (bool, bool),
    ) -> Option<Vec<Pt>> {
        let coords: Vec<Pt> = points.iter().map(|&p| self.point_of(scene, p)).collect::<Option<_>>()?;
        if mode != "auto" || coords.len() < 2 {
            return Some(route(&coords, mode));
        }
        let first = if ends.0 { points.first().and_then(|&p| self.auto_wire_direction(scene, p)) } else { None };
        let last = if ends.1 { points.last().and_then(|&p| self.auto_wire_direction(scene, p)) } else { None };
        let segments = crate::geom::auto::auto_wire(&coords, first, last)?;
        let mut out = Vec::new();
        for segment in segments {
            if out.is_empty() {
                out.push(segment[0]);
            }
            if segment.len() == 1 {
                out.push(segment[0]);
            } else {
                out.extend(segment.into_iter().skip(1));
            }
        }
        Some(out)
    }

    pub(crate) fn wire_points(&mut self, scene: SceneId, wire: ObjId) -> Option<Vec<Pt>> {
        let shape = self.wire_shape(scene, wire)?;
        self.routed_wire_run(scene, &shape.points, &shape.mode, (true, true))
    }

    /// Consecutive positioned runs after routing. The corresponding source indices distinguish
    /// real wire endpoints from the free ends of an intermediate partially positioned run.
    pub(crate) fn wire_runs(&mut self, scene: SceneId, wire: ObjId) -> Option<Vec<Vec<Pt>>> {
        let shape = self.wire_shape(scene, wire)?;
        let mut ranges: Vec<Vec<ObjId>> = Vec::new();
        let mut starts = Vec::new();
        let mut ends = Vec::new();
        let mut gap = true;
        for (i, &point) in shape.points.iter().enumerate() {
            if self.point_of(scene, point).is_some() {
                if gap {
                    ranges.push(Vec::new());
                    starts.push(i == 0);
                    ends.push(false);
                    gap = false;
                }
                ranges.last_mut().unwrap().push(point);
                *ends.last_mut().unwrap() = i + 1 == shape.points.len();
            } else {
                gap = true;
            }
        }
        let mut runs = Vec::new();
        for ((points, first), last) in ranges.into_iter().zip(starts).zip(ends) {
            runs.push(self.routed_wire_run(scene, &points, &shape.mode, (first, last))?);
        }
        Some(runs)
    }

    pub(crate) fn wire_drawing(&mut self, scene: SceneId, wire: ObjId) -> (Vec<Vec<Pt>>, Vec<(Pt, Pt)>) {
        let Some(runs) = self.wire_runs(scene, wire) else {
            return (Vec::new(), Vec::new());
        };
        let flylines = runs.windows(2).map(|pair| (*pair[0].last().unwrap(), pair[1][0])).collect();
        let drawn = runs.into_iter().filter(|run| run.len() >= 2).collect();
        (drawn, flylines)
    }

    // ---- constraints (14)

    fn check_constraints(&mut self, s: SceneId) {
        // the kept coordinate facts of each object on each axis, for the constraints that are
        // violated: a constraint is weighed against the coordinates of the axis it reads only
        let mut kept: HashMap<(ObjId, char), Vec<usize>> = HashMap::new();
        for (&(o, axis), &(_, _, k)) in &self.scenes[s].at_best {
            kept.entry((o, axis)).or_default().push(k);
        }
        for (&(o, axis), proof) in &self.scenes[s].coordinate_proofs {
            kept.entry((o, axis)).or_default().extend(proof);
        }
        for c in self.scenes[s].constraints.clone() {
            if self.is_failed(c) {
                self.constraint_mut(c).status = Some("failed");
                continue;
            }
            let ObjData::Constraint(mut cd) = self.o(c).clone() else { continue };
            let site = cd.site.clone();
            let p = self.eff_priority(s, cd.priority_param, &cd.chain, Some(c));
            self.constraint_mut(c).eff = Some(p);
            if p == Priority::Disabled {
                self.constraint_mut(c).status = Some("disabled");
                continue;
            }
            if cd.kind == ConstraintKind::Table {
                if !self.prepare_table(s, c, &cd) {
                    continue;
                }
                cd = match self.o(c) {
                    ObjData::Constraint(data) => data.clone(),
                    _ => unreachable!(),
                };
            }
            let relation = cd.kind == ConstraintKind::OrientRelation;
            let ctx = site.as_deref();
            let members: Vec<ObjId> = if let Some(rows) = &cd.table {
                rows.points().into_iter().copied().collect()
            } else if cd.kind == ConstraintKind::Distance || relation {
                let mut out = Vec::new();
                for a in &cd.args {
                    if self.is_set(*a) {
                        out.extend(self.flatten(s, *a, 7, ctx));
                    } else {
                        out.push(*a);
                    }
                }
                out
            } else if self.is_set(cd.args[0]) {
                let mut out = Vec::new();
                for m in self.items_of(s, cd.args[0], 7, ctx) {
                    // a set without members is no member (14.1)
                    if !(self.is_set(m) && self.flatten(s, m, 7, ctx).is_empty()) {
                        out.push(m);
                    }
                }
                out
            } else {
                vec![cd.args[0]]
            };
            let leaves = self.leaves(s, &members);
            if relation && site.is_some() {
                let pin_count = leaves.iter().filter(|m| self.is_pin_direction_input(**m)).count();
                if pin_count > 0 && pin_count < leaves.len() {
                    self.diag_site(
                        Severity::Error,
                        codes::CONSTRAINT_ORIENT_RELATION_MIXED_KINDS,
                        &site,
                        cd.off,
                        "ORIENT-RELATION relates two pins or two oriented objects, not a pin to an object (14.9)"
                            .into(),
                    );
                    self.constraint_mut(c).failed = true;
                    continue;
                }
                let mut no_direction = false;
                for &member in &leaves {
                    if matches!(self.direction_pin(s, member), Some((_, _, None))) {
                        self.diag_site(
                            Severity::Error,
                            codes::PIN_DIRECTION_MISSING,
                            &site,
                            cd.off,
                            format!(
                                "{} has no written pin direction: this ORIENT-RELATION fails (9.2.4, 11.2, 14.9)",
                                self.label(member)
                            ),
                        );
                        no_direction = true;
                    }
                }
                if no_direction {
                    self.constraint_mut(c).failed = true;
                    continue;
                }
            }
            let mut bad = None;
            for &m in &leaves {
                let why = if relation {
                    if site.is_some() && self.direction_pin(s, m).is_some_and(|(_, _, dir)| dir.is_some()) {
                        None
                    } else {
                        self.orientable(s, m)
                    }
                } else if site.is_some()
                    && matches!(
                        self.o(m),
                        ObjData::Prim { .. }
                            | ObjData::Definition(_)
                            | ObjData::Symbol(_)
                            | ObjData::Style(_)
                            | ObjData::LevelObj { .. }
                            | ObjData::Marker
                    )
                {
                    Some(format!("{} cannot be located", self.label(m)))
                } else {
                    self.locatable(s, m)
                };
                if why.is_some() {
                    bad = why;
                    break;
                }
            }
            if let Some(why) = bad {
                let l = self.label(c);
                let section = if relation && site.is_some() { "14.9" } else { "14.1" };
                self.diag_site(
                    Severity::Error,
                    codes::CONSTRAINT_MEMBER_NOT_LOCATABLE,
                    &site,
                    cd.off,
                    format!("a member of {l}: {why}; this constraint fails ({section})"),
                );
                self.constraint_mut(c).failed = true;
                continue;
            }
            // ORIENT-RELATION relates one object to one object: a set of more than
            // one member in both slots is an error (5.2.1, 14.9)
            if relation && site.is_some() {
                let mut sides = Vec::new();
                for a in &cd.args[..2] {
                    sides.push(if self.is_set(*a) { self.flatten(s, *a, 7, ctx) } else { vec![*a] });
                }
                if sides.iter().all(|side| side.len() > 1) {
                    let l = self.label(c);
                    let shown: Vec<String> = sides
                        .iter()
                        .map(|side| {
                            format!("{{{}}}", side.iter().map(|m| self.label(*m)).collect::<Vec<_>>().join(" "))
                        })
                        .collect();
                    self.diag_site(
                        Severity::Error,
                        codes::CONSTRAINT_ORIENT_RELATION_SETS_BOTH_SIDES,
                        &site,
                        cd.off,
                        format!("{l} relates one object to one object, and both its slots have more than one member, {} and {}: pairing them in order and relating every pair would both make sense; this constraint fails (5.2.1, 14.9)", shown[0], shown[1]),
                    );
                    self.constraint_mut(c).failed = true;
                    continue;
                }
            }
            // checked on its own first: one without a solution of its own fails and takes no part
            // in the resolution, nor in what a solver is given (8.5)
            if let Some(no) = self.self_contradiction(s, &cd, &members) {
                let l = self.label(c);
                self.diag_site(
                    Severity::Error,
                    codes::CONSTRAINT_SELF_CONTRADICTION,
                    &site,
                    cd.off,
                    format!("{l} has no solution on its own: {}; this constraint fails (8.5, {})", no.why, no.section),
                );
                self.constraint_mut(c).failed = true;
                continue;
            }
            let ok = self.satisfied(s, c, &members);
            match ok {
                None => {
                    self.constraint_mut(c).status = Some("unsolved");
                    continue;
                }
                Some(true) => {
                    self.constraint_mut(c).status = Some("ok");
                    continue;
                }
                Some(false) => {}
            }
            // violated: compare its priority with the coordinates it involves (8.5)
            let created = &self.scenes[s].created[&c];
            let at = match &site {
                Some(sc) => order_pos(created, &sc.segments),
                None => created.clone(),
            };
            let pr = (level(p), at);
            // the axes whose coordinates decide it, as `satisfied` reads them: a TABLE both, any
            // other constraint its axis
            let axes: &[char] = if cd.table.is_some() {
                &['x', 'y']
            } else if cd.params.axis == Some('y') {
                &['y']
            } else {
                &['x']
            };
            let mut involved: Vec<Fact> = Vec::new();
            for m in &leaves {
                if relation {
                    if let Some((_, _, k)) = self.scenes[s].ori_best.get(m) {
                        involved.push(self.scenes[s].orient[*k].clone());
                    }
                } else {
                    let target = match self.o(*m) {
                        ObjData::Term { owner, .. } => *owner,
                        _ if !self.scenes[s].coordinate_proofs.is_empty() => self.coordinate_object(*m),
                        _ => *m,
                    };
                    let mut ks: Vec<usize> =
                        axes.iter().filter_map(|axis| kept.get(&(target, *axis))).flatten().copied().collect();
                    ks.sort();
                    ks.dedup();
                    for k in ks {
                        involved.push(self.scenes[s].at[k].clone());
                    }
                }
            }
            let what = if relation { "orientations" } else { "coordinates" };
            let weaker = involved.iter().any(|f| (level(self.fact_priority(s, f)), f.order()) < pr);
            let l = self.label(c);
            if !involved.is_empty() && !weaker {
                self.constraint_mut(c).status = Some("dropped");
                if p != Priority::Low {
                    if let Some(sc) = &site {
                        self.note_failed_at(sc.rec, cd.off, true);
                    }
                    // its hint, with the other discards, once the geometry is resolved
                    self.note_discarded(s, c, &cd, &members, &involved);
                }
            } else {
                self.constraint_mut(c).status = Some("needs-solver");
                self.diag_site(
                    Severity::Hint,
                    codes::CONSTRAINT_NEEDS_SOLVER, &site,
                    cd.off,
                    format!("{l} comes before some of the {what} it involves in the order of 8.5, so they should change; without a solver the written {what} are drawn"),
                );
            }
        }
    }

    pub(crate) fn constraint_mut(&mut self, c: ObjId) -> &mut ConstraintData {
        match self.om(c) {
            ObjData::Constraint(cd) => cd,
            _ => panic!("not a constraint"),
        }
    }

    pub(crate) fn leaves(&mut self, s: SceneId, members: &[ObjId]) -> Vec<ObjId> {
        let mut out = Vec::new();
        for &m in members {
            if self.is_set(m) {
                let f = self.flatten(s, m, 7, None);
                out.extend(self.leaves(s, &f));
            } else {
                out.push(m);
            }
        }
        out
    }

    pub(super) fn locatable(&mut self, s: SceneId, m: ObjId) -> Option<String> {
        let l = self.label(m);
        match self.o(m).clone() {
            ObjData::Usage(_) => {
                if !self.scenes[s].symbol.contains_key(&m) && !self.usage_own_point(m) {
                    return Some(format!("{l} has no symbol"));
                }
                None
            }
            ObjData::Wire { .. } | ObjData::Net { .. } | ObjData::Constraint(_) => {
                Some(format!("{l} cannot be located"))
            }
            ObjData::Term { .. } if !self.has_pin(s, m) => Some(format!("{l} has no pin in its symbol")),
            ObjData::Inst { bundle: Some(_), .. } => Some(format!("{l} is in a bundle")),
            _ => None,
        }
    }

    /// ORIENT-RELATION takes what ORIENT takes (11.2, 14.9).
    fn orientable(&self, s: SceneId, m: ObjId) -> Option<String> {
        let l = self.label(m);
        match self.o(m) {
            ObjData::Inst { bundle, .. } => bundle.map(|_| format!("{l} is in a bundle")),
            ObjData::Bundle { .. } => None,
            ObjData::Usage(_) => {
                if self.scenes[s].symbol.contains_key(&m) {
                    None
                } else {
                    Some(format!("{l} has no symbol"))
                }
            }
            _ => Some(format!("{l} has no orientation")),
        }
    }

    fn coord_of(&mut self, s: SceneId, m: ObjId, axis: char) -> Option<f64> {
        let p = if self.is_set(m) { self.set_center(s, m) } else { self.point_of(s, m) }?;
        Some(if axis == 'x' { p.0 } else { p.1 })
    }

    /// The range of the members along an axis: None when unknown, Some(None) when empty.
    fn range(&mut self, s: SceneId, a: ObjId, axis: char) -> Option<Option<(f64, f64)>> {
        let leaves = if self.is_set(a) { self.flatten(s, a, 7, None) } else { vec![a] };
        if leaves.is_empty() {
            return Some(None);
        }
        let mut lo = f64::MAX;
        let mut hi = f64::MIN;
        for m in leaves {
            let p = self.point_of(s, m)?;
            let v = if axis == 'x' { p.0 } else { p.1 };
            lo = lo.min(v);
            hi = hi.max(v);
        }
        Some(Some((lo, hi)))
    }

    fn satisfied(&mut self, s: SceneId, c: ObjId, members: &[ObjId]) -> Option<bool> {
        let ObjData::Constraint(cd) = self.o(c).clone() else { return Some(true) };
        let tol = self.tol;
        if let Some(rows) = &cd.table {
            let mut unknown = false;
            for (axis, from, to) in rows.orders(crate::problem::Axis::of(cd.params.axis.unwrap_or('y'))) {
                let axis = if axis == crate::problem::Axis::X { 'x' } else { 'y' };
                let (Some(from), Some(to)) = (self.coord_of(s, *from, axis), self.coord_of(s, *to, axis)) else {
                    unknown = true;
                    continue;
                };
                let gap = if axis == 'x' { to - from } else { from - to };
                if gap < 1.0 - tol {
                    return Some(false);
                }
            }
            return if unknown { None } else { Some(true) };
        }
        if cd.kind == ConstraintKind::OrientRelation {
            if cd.site.is_some() && cd.args.len() == 2 && self.is_pin_direction_input(cd.args[0]) {
                let (a, _, ad) = self.direction_pin(s, cd.args[0])?;
                let (b, _, bd) = self.direction_pin(s, cd.args[1])?;
                let from = self.scenes[s].ori.get(&a)?.direction(ad?)?;
                let to = self.scenes[s].ori.get(&b)?.direction(bd?)?;
                return Some(cd.params.relations().iter().any(|rel| rel.direction(from) == Some(to)));
            }
            // each side shares one orientation; `to` is `from` turned by the relation in the drawing's frame (14.9)
            let mut sides = Vec::new();
            for a in &cd.args {
                sides.push(if self.is_set(*a) { self.flatten(s, *a, 7, None) } else { vec![*a] });
            }
            if sides.iter().any(|x| x.is_empty()) {
                return Some(true);
            }
            let mut fixed = Vec::new();
            for side in &sides {
                let codes: HashSet<Orient> = side.iter().filter_map(|m| self.scenes[s].ori.get(m).copied()).collect();
                if codes.len() > 1 {
                    return Some(false);
                }
                fixed.push(codes.into_iter().next());
            }
            // of a list of relations, one is to hold (14.9)
            let relations = cd.params.relations();
            if let (Some(a), Some(b)) = (fixed[0], fixed[1]) {
                if !relations.is_empty() && !relations.iter().any(|rel| b == a.then(*rel)) {
                    return Some(false);
                }
            }
            if sides.iter().flatten().any(|m| !self.scenes[s].ori.contains_key(m)) {
                return None;
            }
            return Some(true);
        }
        let axis = cd.params.axis.unwrap_or('x');
        if cd.kind == ConstraintKind::Distance {
            let ra = self.range(s, cd.args[0], axis)?;
            let rb = self.range(s, cd.args[1], axis)?;
            let (Some(ra), Some(rb)) = (ra, rb) else { return Some(true) };
            let d = match cd.params.sense {
                Some("increasing") => rb.0 - ra.1,
                Some("decreasing") => ra.0 - rb.1,
                _ => (rb.0 - ra.1).max(ra.0 - rb.1),
            };
            let lo_ok = cd.params.min.is_none_or(|lo| d >= lo - tol);
            let hi_ok = cd.params.max.is_none_or(|hi| d <= hi + tol);
            return Some(lo_ok && hi_ok);
        }
        let mut vals = Vec::new();
        for &m in members {
            vals.push(self.coord_of(s, m, axis)?);
        }
        match cd.kind {
            ConstraintKind::Align => Some(vals.len() < 2 || vals.iter().all(|v| (v - vals[0]).abs() <= tol)),
            ConstraintKind::Order => {
                if vals.len() < 2 {
                    return Some(true);
                }
                let inc = vals.windows(2).all(|w| w[1] - w[0] >= 1.0 - tol);
                let dec = vals.windows(2).all(|w| w[0] - w[1] >= 1.0 - tol);
                Some(match cd.params.sense {
                    Some("increasing") => inc,
                    Some("decreasing") => dec,
                    _ => inc || dec,
                })
            }
            ConstraintKind::Distribute => {
                // with a sense, the members follow one another in it as
                // for ORDER (14.4)
                let ordered = match cd.params.sense {
                    Some("increasing") => vals.windows(2).all(|w| w[1] - w[0] >= 1.0 - tol),
                    Some("decreasing") => vals.windows(2).all(|w| w[0] - w[1] >= 1.0 - tol),
                    _ => true,
                };
                if vals.len() < 3 {
                    return Some(ordered);
                }
                let d0 = vals[1] - vals[0];
                Some(ordered && vals.windows(2).all(|w| ((w[1] - w[0]) - d0).abs() <= tol))
            }
            _ => Some(true),
        }
    }

    // ---- style queue (8.3, 9.3, 11.3)

    #[inline(never)]
    fn resolve_styles(&mut self, s: SceneId) {
        // neither the facts nor the objects change in this pass, so the index and the entries kept
        // in `done` stay valid until its end
        let mut idx = StyleIndex::default();
        for (k, f) in self.scenes[s].styles.iter().enumerate() {
            if self.is_obj_failed(f.target) || f.ctx.as_ref().is_some_and(|ctx| self.failed_body(ctx)) {
                continue;
            }
            match &f.data {
                FactData::OwnStyle(m) => idx.own.entry(f.target).or_default().push((f.order(), m.clone())),
                FactData::Style(sty) if matches!(self.o(*sty), ObjData::Style(_)) => {
                    idx.styles.entry(f.target).or_default().push(k)
                }
                _ => {}
            }
        }
        let mut objs = self.drawables(s, false);
        let mut listed: HashSet<ObjId> = objs.iter().copied().collect();
        for &t in &self.scenes[s].texts {
            if matches!(self.o(t), ObjData::KeyText { .. }) && listed.insert(t) {
                objs.push(t);
            }
        }
        let mut done = HashMap::new();
        for o in objs {
            let e = self.style_entries(s, o, &idx, &mut done).clone();
            self.scenes[s].style.insert(o, e);
        }
    }

    /// The style entries of an object, computed once per object and kept in `done`.
    fn style_entries<'a>(
        &mut self,
        s: SceneId,
        o: ObjId,
        idx: &StyleIndex,
        done: &'a mut HashMap<ObjId, BTreeMap<String, (Lit, Pos)>>,
    ) -> &'a BTreeMap<String, (Lit, Pos)> {
        let o = self.scene_value(o);
        if done.contains_key(&o) {
            return &done[&o];
        }
        let mut direct: BTreeMap<String, (Lit, Pos)> = BTreeMap::new();
        let mut other: BTreeMap<String, (Lit, Pos)> = BTreeMap::new();
        fn put(d: &mut BTreeMap<String, (Lit, Pos)>, props: &StyleMap, p: &Pos) {
            for (k, v) in props {
                let replace = match d.get(k) {
                    None => true,
                    Some(cur) => *p >= cur.1,
                };
                if replace {
                    d.insert(k.clone(), (v.clone(), p.clone()));
                }
            }
        }
        if let Some(v) = idx.own.get(&o) {
            for (p, props) in v {
                put(&mut direct, props, p);
            }
        }
        match self.o(o).clone() {
            ObjData::KeyText { layers, .. } => {
                for (p, _, st) in &layers {
                    put(&mut direct, st, p);
                }
            }
            ObjData::Text { style, .. } if !style.is_empty() => {
                let p = self.scenes[s].created_order.get(&o).cloned().unwrap_or_else(|| pos(&[0]));
                put(&mut direct, &style, &p);
            }
            _ => {}
        }
        for &k in idx.styles.get(&o).into_iter().flatten() {
            let f = &self.scenes[s].styles[k];
            let FactData::Style(sty) = f.data else { continue };
            let ObjData::Style(props) = self.o(sty) else { continue };
            if f.direct {
                put(&mut direct, props, &f.order());
            } else {
                put(&mut other, props, &f.order());
            }
        }
        // a style given to a member of a bundle fails, in the order of the facts (11.8)
        if let ObjData::Bundle { members, .. } = self.o(o) {
            let mut ks: Vec<usize> = members.iter().filter_map(|m| idx.styles.get(m)).flatten().copied().collect();
            ks.sort_unstable();
            ks.dedup();
            for k in ks {
                let f = self.scenes[s].styles[k].clone();
                self.member_draw_error(s, 's', k, &f, f.target);
            }
        }
        // passed down: labels take the style of the object they are attached to (8.3)
        let src = match self.o(o) {
            ObjData::Text { attach, .. } | ObjData::KeyText { attach, .. } => {
                if matches!(
                    self.o(self.scene_value(*attach)),
                    ObjData::Inst { .. }
                        | ObjData::Usage(_)
                        | ObjData::Bundle { .. }
                        | ObjData::Wire { .. }
                        | ObjData::Prim { .. }
                        | ObjData::ScenePin { .. }
                ) {
                    Some(*attach)
                } else {
                    None
                }
            }
            ObjData::ScenePin { owner, .. } => Some(*owner),
            _ => None,
        };
        if let Some(src) = src {
            for (k, v) in self.style_entries(s, src, idx, done) {
                let replace = match other.get(k) {
                    None => true,
                    Some(cur) => v.1 >= cur.1,
                };
                if replace {
                    other.insert(k.clone(), v.clone());
                }
            }
        }
        let mut out = other;
        for (k, v) in direct {
            out.insert(k, v);
        }
        done.entry(o).or_insert(out)
    }

    #[inline(never)]
    fn resolve_layers(&mut self, s: SceneId) {
        let layers = self.scenes[s].layers.clone();
        for (k, f) in layers.iter().enumerate() {
            if self.is_obj_failed(f.target) || f.ctx.as_ref().is_some_and(|ctx| self.failed_body(ctx)) {
                continue;
            }
            let o = f.target;
            if f.ctx.is_some()
                && !matches!(
                    self.o(o),
                    ObjData::Inst { .. }
                        | ObjData::Usage(_)
                        | ObjData::Bundle { .. }
                        | ObjData::Wire { .. }
                        | ObjData::Prim { .. }
                        | ObjData::Annotation(_)
                        | ObjData::Text { .. }
                        | ObjData::KeyText { .. }
                        | ObjData::SymLabel { .. }
                )
            {
                let label = self.label(o);
                self.diag_fact(
                    Severity::Error,
                    codes::LAYER_NOT_TAKEN,
                    f,
                    format!("LAYER does not take {label} (11.6)"),
                );
                continue;
            }
            match self.o(o) {
                ObjData::Point { .. } | ObjData::Net { .. } | ObjData::Constraint(_) => {
                    let l = self.label(o);
                    self.diag_fact(
                        Severity::Error,
                        codes::LAYER_NOT_TAKEN,
                        f,
                        format!("LAYER does not take {l} (11.6)"),
                    );
                    continue;
                }
                ObjData::Inst { bundle: Some(_), .. } => {
                    self.member_draw_error(s, 'l', k, f, o);
                    continue;
                }
                _ => {}
            }
            let FactData::Layer(name) = &f.data else { continue };
            // of the segments of one pipe, the later is written later (5.5)
            let order = f.order();
            let replace = match self.scenes[s].layer.get(&o) {
                None => true,
                Some(cur) => order >= cur.1,
            };
            if replace {
                self.scenes[s].layer.insert(o, (name.clone(), order));
            }
        }
    }
}
