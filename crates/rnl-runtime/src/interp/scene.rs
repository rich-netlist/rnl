//! One drawing level: its objects and facts, sets and selections (standard 5.2, 8.2, 10).
//!
//! Phase 3 happens while statements are evaluated; the later phases are in `phases.rs`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;

use crate::diag::{codes, DiagId};
use crate::geom::Orient;
use crate::host::{glob, LevelId};

use super::ctx::Ctx;
use super::eval::{Stop, R};
use super::obj::*;
use super::unit::{DeviceDecl, Place, UnitKind};
use super::Interp;

/// A statement whose input is a selection, run at its phase (8.2, 10.4).
pub type Task = Rc<dyn Fn(&mut Interp, SceneId, usize)>;

/// A block symbol assignment, including the name tested by symbol= (9.2.6, 10.1).
#[derive(Clone, Debug)]
pub(crate) struct BlockSymbol {
    pub pos: Pos,
    pub symbol: ObjId,
    pub name: Option<String>,
}

/// What a statement adds to each object of its single-object position. The `spread` of PRIORITY
/// holds the sets among several objects written for the slot, which are spread into their members
/// like any other set (5.2.1), a set with GROUP too.
#[derive(Clone, Debug)]
pub enum TargetOp {
    Place {
        x: Option<f64>,
        y: Option<f64>,
        priority: Option<Priority>,
        off: usize,
    },
    /// `codes`, two or more, when a list of them is written, of which `code` is the first (11.2).
    Orient {
        code: Orient,
        codes: Vec<Orient>,
        priority: Option<Priority>,
        off: usize,
    },
    Layer {
        layer: String,
        off: usize,
    },
    Symbol {
        symbol: ObjId,
        name: Option<String>,
        map: Option<Rc<super::terminal_maps::TerminalMap>>,
        off: usize,
    },
    Style {
        style: ObjId,
        off: usize,
    },
    Current {
        direction: String,
        off: usize,
    },
    Priority {
        priority: Priority,
        off: usize,
        spread: Vec<ObjId>,
    },
    Route {
        mode: String,
        style: StyleMap,
        off: usize,
    },
}

#[derive(Clone, Debug)]
pub enum FactData {
    Coord(char, f64),
    /// A coordinate in a general definition body, relative to its usage (9.4).
    RelativeCoord(char, f64, ObjId),
    Orient(Orient),
    Layer(String),
    Symbol(ObjId, Option<String>),
    Style(ObjId),
    /// Style parameters written on the object itself (8.3).
    OwnStyle(StyleMap),
    Priority(Priority),
}

#[derive(Clone, Debug)]
pub struct Fact {
    pub pos: Pos,
    pub target: ObjId,
    pub data: FactData,
    pub priority: Option<Priority>,
    pub ctx: Option<Rc<Ctx>>,
    pub off: usize,
    /// Directly names the object, as opposed to reaching it through a selection (8.3).
    pub direct: bool,
    /// The usages whose expansion made it, outermost first (14.8).
    pub chain: Vec<ObjId>,
    pub segments: Segments,
}

impl Fact {
    /// Its position in the order of resolution (8.5).
    pub fn order(&self) -> Pos {
        order_pos(&self.pos, &self.segments)
    }
}

/// A WIRE given a wire in a statement, which rewrites the wire (13.1): the
/// list of points and the mode that replace the wire's, read as a new WIRE's are, with where the
/// statement is written. It has a key, the wire: of several, the one written last by position
/// takes effect, and among those at one position (the segments of a pipe) the one read last
/// (5.8, 8.4). One that fails once the symbols are known, such as one that lists a terminal
/// without a pin, has no effect, its style parameters included: the wire keeps the list and the
/// mode of the latest rewrite that holds, or those it was made with.
#[derive(Clone, Debug)]
pub struct Rewrite {
    /// Its place in the order of writing: its position, with the segment of each pipe it is
    /// written in (5.5).
    pub pos: Pos,
    /// The order in which the rewrites of the scene were read.
    pub seq: usize,
    pub points: Vec<ObjId>,
    pub mode: String,
    /// Written in the body of a usage that a rule made (10.5).
    pub generated: bool,
    pub site: Rc<Ctx>,
    pub off: usize,
    /// Why it fails, found in the geometry phase (9.2.4, 11.8, 12.1): the error it gives.
    pub fault: Option<(crate::diag::Code, String)>,
    /// Its style parameters, as the fact in `Scene::styles` that makes them direct style of the
    /// wire (8.3), which a rewrite that fails takes back before the style queue (8.2).
    pub style: Option<usize>,
}

/// What a wire is drawn by (13.1): its points and its mode, with the statement that gives them,
/// the WIRE that made the wire or the rewrite that takes effect.
#[derive(Clone, Debug)]
pub struct WireShape {
    pub points: Vec<ObjId>,
    pub mode: String,
    pub generated: bool,
    pub site: Option<Rc<Ctx>>,
    pub off: usize,
}

pub struct Scene {
    pub level: LevelId,
    pub levelobj: ObjId,
    pub phase: usize,
    pub insts: Vec<ObjId>,
    pub inst_keys: HashMap<String, ObjId>,
    pub nets: Vec<ObjId>,
    pub net_keys: HashMap<String, ObjId>,
    pub terms: HashMap<(ObjId, u32), ObjId>,
    pub points: Vec<ObjId>,
    pub usages: Vec<ObjId>,
    pub prims: Vec<ObjId>,
    pub texts: Vec<ObjId>,
    /// The texts of each object they are attached to, in the order of `texts`, of the first
    /// `texts_by_attach_len` of them. `texts` only grows, and a text stays attached to its object.
    pub(super) texts_by_attach: HashMap<ObjId, Vec<ObjId>>,
    pub(super) texts_by_attach_len: usize,
    /// The key texts already in `texts`.
    pub listed_keytexts: HashSet<ObjId>,
    pub wires: Vec<ObjId>,
    /// The wires on each net, in the order of `wires`; `scene_add_wire` keeps it.
    pub wires_by_net: HashMap<ObjId, Vec<ObjId>>,
    /// The rewrites of each wire, in the order they were read (13.1).
    pub rewrites: HashMap<ObjId, Vec<Rewrite>>,
    pub rewrite_count: usize,
    pub bundles: Vec<ObjId>,
    pub constraints: Vec<ObjId>,
    pub routes: Vec<ObjId>,
    pub(super) routing_requests: Vec<super::routes::RoutingRequest>,
    pub(super) condition_trees: Vec<super::routes::RouteTree>,
    pub(super) routing_failed: HashSet<usize>,
    pub(super) resolved_trees: Vec<super::routes::RouteTree>,
    pub keytexts: HashMap<(ObjId, String), ObjId>,
    pub named_subobjects: HashMap<(ObjId, String), ObjId>,
    /// The named sub-objects `::net`, in the order they were made.
    pub(super) net_subobjects: Vec<ObjId>,
    /// `Interp::subobject_inputs` when every named sub-object was last resolved: while it is the
    /// same, resolving them all again gives each the value it has, but those of `::net`.
    pub(super) subobjects_resolved_at: Option<u64>,
    /// The nets of each pin of an instance or of the level's ports, as `scene_pin_nets` found
    /// them. They follow from the owner's symbol, its device and its terminals' nodes alone (9.2.4,
    /// 6.4), so three writers forget them all: `device_info.insert` (a device matched, in
    /// devices.rs), `set_symbol` (a symbol set) and `resolve_bundles` (the bundles of the level).
    /// The pins of usages, whose nets follow their roles, are not kept. Debug builds check every
    /// kept value against the nets found again.
    pub pin_nets: HashMap<(ObjId, usize), Vec<ObjId>>,
    /// The wires drawn through each point, as indexes into `wires` in their order, for the nets
    /// the output gives a usage attached to points. Made when the output first asks: by then every
    /// phase of the level has run, and making the output adds no wire and fails none.
    pub wires_through: Option<HashMap<ObjId, Vec<usize>>>,
    pub pins: HashMap<(ObjId, usize), ObjId>,
    pub at: Vec<Fact>,
    /// The indexes in `at` of each object's facts, in order; `add_at` keeps it.
    pub at_by_target: HashMap<ObjId, Vec<usize>>,
    pub orient: Vec<Fact>,
    /// The ORIENT facts written with a list of codes (11.2), by their index in
    /// `orient`: every code, two or more, of which one is to hold; the fact's own is the first.
    pub orient_codes: HashMap<usize, Vec<Orient>>,
    pub appear: Vec<Fact>,
    pub styles: Vec<Fact>,
    pub layers: Vec<Fact>,
    pub prioritys: Vec<Fact>,
    /// CURRENT on host terminals, each with its place in the order of writing (5.5, 15.2) and where
    /// it is written.
    pub currents: Vec<super::currents::CurrentFact>,
    /// The sets given GROUP (11.5), in the order of writing.
    pub groups: Vec<GroupFact>,
    pub solver_config: Vec<super::solver_config::ConfigFact>,
    pub tasks: Vec<Vec<(Pos, Task)>>,
    pub created: HashMap<ObjId, Pos>,
    /// Contexts that created objects, for failures learned after symbol assignment.
    pub creation_sites: HashMap<ObjId, Rc<Ctx>>,
    /// Where each object is made, in the order of writing: `created` with the segment of each
    /// pipe (5.5), for the drawing order (11.6), bundles (11.8) and the style of a text (8.3).
    pub created_order: HashMap<ObjId, Pos>,
    /// Creation step, independent of the order in which forward references were evaluated (10.3).
    pub created_phase: HashMap<ObjId, usize>,
    /// Symbol texts follow their owners, then the statements of the symbol (10.3).
    pub symbol_text_order: HashMap<ObjId, (ObjId, usize)>,
    pub symbol_label_owners: HashSet<ObjId>,
    pub items_cache: HashMap<(ObjId, usize), Vec<InputMember>>,
    pub pos_cache: HashMap<ObjId, ObjId>,
    /// The nets of the members at each terminal of a bundle, by bundle and terminal number, in the
    /// order of the members ([`Interp::bundle_member_nets`]): a bundle's members, their terminals
    /// and the nets their nodes name do not change once the scene's devices are prepared (11.8).
    pub bundle_nets: HashMap<(ObjId, u32), Rc<[ObjId]>>,
    /// The scene's instances, each bundle once in place of its members ([`Interp::inst_like`]):
    /// they change only when the bundles are resolved.
    pub inst_like: Option<Rc<[ObjId]>>,
    pub symbol: HashMap<ObjId, ObjId>,
    /// The dollar name written in the winning assignment, after aliases (10.1).
    pub symbol_names: HashMap<ObjId, String>,
    pub bad_symbol_selections: HashSet<(Option<RecId>, usize)>,
    pub(crate) pin_text_sources: Vec<super::pin_names::PinTextSource>,
    pub pos: HashMap<ObjId, [Option<f64>; 2]>,
    pub ori: HashMap<ObjId, Orient>,
    pub style: HashMap<ObjId, BTreeMap<String, (Lit, Pos)>>,
    pub layer: HashMap<ObjId, (String, Pos)>,
    pub unplaced: Vec<String>,
    pub failed_facts: HashSet<(u8, usize)>,
    /// The symbol facts weighed for some object, and those that won (8.3), by index in `appear`.
    pub symbol_weighed: HashSet<usize>,
    pub symbol_won: HashSet<usize>,
    /// The fact kept per (object, axis) and per object's orientation: (priority, position, index).
    pub at_best: HashMap<(ObjId, char), (Priority, Pos, usize)>,
    /// Coordinate proofs when relative body coordinates connect several objects.
    pub coordinate_proofs: HashMap<(ObjId, char), Vec<usize>>,
    pub relative_kept: HashSet<usize>,
    pub ori_best: HashMap<ObjId, (Priority, Pos, usize)>,
    /// The indexes in `at` and `orient` of the facts whose objects PLACE and ORIENT take, as the
    /// geometry phase finds them (7.1, 12.1, 11.8).
    pub at_live: Vec<usize>,
    pub orient_live: Vec<usize>,
    pub devices: Option<Vec<DeviceDecl>>,
    pub(crate) device_info: HashMap<ObjId, super::devices::DeviceInfo>,
    pub busy: HashSet<(ObjId, usize)>,
    pub hinted: HashSet<ObjId>,
    pub dropped: usize,
    /// The applications of definitions in the level's records that failed, in the order found.
    pub failed_usages: Vec<FailedApplication>,
}

/// A GROUP (11.5): the set, where it is written and the usages whose expansion wrote it, outermost
/// first (14.8), with the context of its statement and where GROUP is in it.
#[derive(Clone, Debug)]
pub struct GroupFact {
    /// Optional whole grid-unit additions to the solver's default spacing (11.5).
    pub spacing_x: Option<f64>,
    pub spacing_y: Option<f64>,
    /// A TABLE contributes one group, governed by its constraint handle.
    pub table: Option<ObjId>,
    pub pos: Pos,
    pub set: ObjId,
    pub chain: Vec<ObjId>,
    pub site: Rc<Ctx>,
    pub off: usize,
    /// Whether it has more members than the limits of the implementation allow (1.6): it fails.
    pub too_many: bool,
}

/// An application of a definition that failed and made no usage ([`crate::model::FailedUsage`]).
#[derive(Clone, Debug)]
pub struct FailedApplication {
    pub name: Option<String>,
    pub definition: Option<ObjId>,
    pub roles: Vec<(Option<String>, ObjId)>,
    /// The record and the statement's first and last offset in it.
    pub stmt: (Option<RecId>, usize, usize),
    pub diag: Option<DiagId>,
}

impl Scene {
    /// Add a coordinate fact (PLACE, or the coordinates of a point).
    /// Note where an object is made, by the context of its statement.
    pub(crate) fn note_created(&mut self, o: ObjId, at: Pos, ctx: &Ctx) {
        self.note_created_at(o, at, Rc::new(ctx.clone()));
    }

    /// The same, sharing a context already kept, such as an expanded constraint's own.
    pub(crate) fn note_created_at(&mut self, o: ObjId, at: Pos, site: Rc<Ctx>) {
        self.created_order.insert(o, order_pos(&at, &site.segments));
        self.creation_sites.insert(o, site);
        self.created_phase.insert(o, self.phase.max(3));
        self.created.insert(o, at);
    }

    pub(crate) fn add_at(&mut self, f: Fact) {
        self.at_by_target.entry(f.target).or_default().push(self.at.len());
        self.at.push(f);
    }

    /// Whether GROUP marks the set in this level (11.5); complete once generation is done (10.5).
    pub(crate) fn grouped(&self, set: ObjId) -> bool {
        self.groups.iter().any(|g| g.set == set)
    }

    fn new(level: LevelId, levelobj: ObjId) -> Scene {
        Scene {
            level,
            levelobj,
            phase: 3,
            insts: Vec::new(),
            inst_keys: HashMap::new(),
            nets: Vec::new(),
            net_keys: HashMap::new(),
            terms: HashMap::new(),
            points: Vec::new(),
            usages: Vec::new(),
            prims: Vec::new(),
            texts: Vec::new(),
            texts_by_attach: HashMap::new(),
            texts_by_attach_len: 0,
            listed_keytexts: HashSet::new(),
            wires: Vec::new(),
            wires_by_net: HashMap::new(),
            rewrites: HashMap::new(),
            rewrite_count: 0,
            bundles: Vec::new(),
            constraints: Vec::new(),
            routes: Vec::new(),
            routing_requests: Vec::new(),
            condition_trees: Vec::new(),
            routing_failed: HashSet::new(),
            resolved_trees: Vec::new(),
            keytexts: HashMap::new(),
            named_subobjects: HashMap::new(),
            net_subobjects: Vec::new(),
            subobjects_resolved_at: None,
            pin_nets: HashMap::new(),
            wires_through: None,
            pins: HashMap::new(),
            at: Vec::new(),
            at_by_target: HashMap::new(),
            orient: Vec::new(),
            orient_codes: HashMap::new(),
            appear: Vec::new(),
            styles: Vec::new(),
            layers: Vec::new(),
            prioritys: Vec::new(),
            currents: Vec::new(),
            groups: Vec::new(),
            solver_config: Vec::new(),
            tasks: (0..10).map(|_| Vec::new()).collect(),
            created: HashMap::new(),
            creation_sites: HashMap::new(),
            created_order: HashMap::new(),
            created_phase: HashMap::new(),
            symbol_text_order: HashMap::new(),
            symbol_label_owners: HashSet::new(),
            items_cache: HashMap::new(),
            pos_cache: HashMap::new(),
            bundle_nets: HashMap::new(),
            inst_like: None,
            symbol: HashMap::new(),
            symbol_names: HashMap::new(),
            bad_symbol_selections: HashSet::new(),
            pin_text_sources: Vec::new(),
            pos: HashMap::new(),
            ori: HashMap::new(),
            style: HashMap::new(),
            layer: HashMap::new(),
            unplaced: Vec::new(),
            failed_facts: HashSet::new(),
            symbol_weighed: HashSet::new(),
            symbol_won: HashSet::new(),
            at_best: HashMap::new(),
            coordinate_proofs: HashMap::new(),
            relative_kept: HashSet::new(),
            ori_best: HashMap::new(),
            at_live: Vec::new(),
            orient_live: Vec::new(),
            devices: None,
            device_info: HashMap::new(),
            busy: HashSet::new(),
            hinted: HashSet::new(),
            dropped: 0,
            failed_usages: Vec::new(),
        }
    }
}

/// A net name condition on a net of the level `level`: `*` patterns against the net, otherwise the
/// same node (6.3, 10.1), by the rules of the level's file.
pub(crate) fn name_match(it: &Interp, level: LevelId, pattern: &str, key: &str) -> bool {
    if pattern.contains('*') {
        glob(pattern, key, it.doc.level_rules(level).case_sensitive)
    } else {
        key == it.doc.net_key_in(level, pattern, &it.doc.levels[level].file)
    }
}

pub(crate) fn dedup(objs: Vec<ObjId>) -> Vec<ObjId> {
    let mut seen = HashSet::new();
    objs.into_iter().filter(|o| seen.insert(*o)).collect()
}

/// The terminal names that the language adds to the adapter's defaults of the SPICE family, by
/// element letter (6.12): `p1 n1 p2 n2` for T and O, `a b ref` for U, `d g s` for Z.
pub(crate) fn added_terminals(letter: char) -> Option<&'static [&'static str]> {
    Some(match letter {
        'T' | 'O' => &["p1", "n1", "p2", "n2"],
        'U' => &["a", "b", "ref"],
        'Z' => &["d", "g", "s"],
        _ => return None,
    })
}

/// Borrowed or shared context carried across an iterative set/selection evaluation stack.
#[derive(Clone)]
enum InputCtx<'a> {
    None,
    Borrowed(&'a Ctx),
    Owned(Rc<Ctx>),
}

impl<'a> InputCtx<'a> {
    fn from_opt(ctx: Option<&'a Ctx>) -> Self {
        match ctx {
            Some(c) => InputCtx::Borrowed(c),
            None => InputCtx::None,
        }
    }

    fn as_deref(&self) -> Option<&Ctx> {
        match self {
            InputCtx::None => None,
            InputCtx::Borrowed(c) => Some(c),
            InputCtx::Owned(c) => Some(c),
        }
    }
}

enum InputGoal<'a> {
    Items(ObjId, InputCtx<'a>),
    Flatten(ObjId, InputCtx<'a>, bool),
    Select(ObjId, InputCtx<'a>),
}

type SelectCacheEntry = ((ObjId, usize), Vec<(bool, ObjId, Rc<Ctx>)>);

enum InputFrame<'a> {
    RoleView {
        obj: ObjId,
        view: Box<super::conversions::RoleInput>,
    },
    Plain {
        key: (ObjId, usize),
        ctx: InputCtx<'a>,
        mods: Vec<(bool, ObjId, Rc<Ctx>)>,
        items: Vec<(ObjId, bool)>,
        item_deps: Vec<Vec<ObjId>>,
        idx: usize,
        cur_deps: Vec<ObjId>,
        out: Vec<InputMember>,
    },
    UnionSource {
        key: (ObjId, usize),
        ctx: InputCtx<'a>,
        mods: Vec<(bool, ObjId, Rc<Ctx>)>,
    },
    UnionExpand {
        key: (ObjId, usize),
        ctx: InputCtx<'a>,
        mods: Vec<(bool, ObjId, Rc<Ctx>)>,
        members: Vec<InputMember>,
        cur_deps: Vec<ObjId>,
        seen: HashSet<ObjId>,
        out: Vec<InputMember>,
    },
    SelectPool {
        obj: ObjId,
        cache_entry: Option<SelectCacheEntry>,
        ctx: InputCtx<'a>,
        filter_failed: bool,
    },
    Mods {
        key: (ObjId, usize),
        ctx: InputCtx<'a>,
        mods: Vec<(bool, ObjId, Rc<Ctx>)>,
        idx: usize,
        base: Vec<InputMember>,
    },
    Flatten {
        ctx: InputCtx<'a>,
        expand_scene_value: bool,
        initialized: bool,
        pending: Vec<InputMember>,
        cur_deps: Vec<ObjId>,
        out: Vec<InputMember>,
    },
}

impl Interp<'_> {
    // ------------------------------------------------------------------ the scene of a level

    pub(crate) fn create_scene(&mut self, level: LevelId) -> SceneId {
        let s = self.scenes.len();
        let levelobj = self.new_obj(ObjData::LevelObj { scene: s });
        self.scenes.push(Scene::new(level, levelobj));
        self.level_scene[level] = Some(s);
        let n = self.doc.levels[level].instances.len();
        for idx in 0..n {
            let o = self.new_obj(ObjData::Inst { scene: s, idx, bundle: None });
            let key = self.doc.key_in(level, &self.doc.levels[level].instances[idx].name);
            self.scenes[s].insts.push(o);
            self.scenes[s].inst_keys.insert(key, o);
        }
        self.prepare_devices(s);
        let ports = self.doc.levels[level].ports.clone();
        for p in ports {
            self.net_obj(s, &p);
        }
        for idx in 0..n {
            let inst = &self.doc.levels[level].instances[idx];
            let (nodes, file) = (inst.nodes.clone(), inst.file.clone());
            for nd in nodes {
                self.net_obj_in(s, &nd, &file);
            }
        }
        s
    }

    /// The net `name` of the scene `s`, written in the scene's own file, as its ports and its
    /// records are.
    pub(crate) fn net_obj(&mut self, s: SceneId, name: &str) -> ObjId {
        let file = self.doc.levels[self.scenes[s].level].file.clone();
        self.net_obj_in(s, name, &file)
    }

    /// The node `node` of a host instance of the scene `s`: the net it is on.
    fn inst_net(&mut self, s: SceneId, inst: ObjId, node: &str) -> ObjId {
        let file = self.inst_of(inst).file.clone();
        self.net_obj_in(s, node, &file)
    }

    /// The net `name` of the scene `s`, as the file `written` writes it: its key is by the rules of
    /// the scene's file, its ground by those of `written` ([`HostDocument::net_key_in`]).
    ///
    /// [`HostDocument::net_key_in`]: crate::host::HostDocument::net_key_in
    pub(crate) fn net_obj_in(&mut self, s: SceneId, name: &str, written: &str) -> ObjId {
        let key = self.doc.net_key_in(self.scenes[s].level, name, written);
        if let Some(&o) = self.scenes[s].net_keys.get(&key) {
            return o;
        }
        let display = if key == "0" { "0".to_string() } else { name.to_string() };
        let o = self.new_obj(ObjData::Net { scene: s, key: key.clone(), display });
        self.scenes[s].nets.push(o);
        self.scenes[s].net_keys.insert(key, o);
        o
    }

    pub(crate) fn scene_inst(&self, s: SceneId, name: &str) -> Option<ObjId> {
        self.scenes[s].inst_keys.get(&self.doc.key_in(self.scenes[s].level, name)).copied()
    }

    pub(crate) fn scene_net(&self, s: SceneId, name: &str) -> Option<ObjId> {
        let level = self.scenes[s].level;
        self.scenes[s].net_keys.get(&self.doc.net_key_in(level, name, &self.doc.levels[level].file)).copied()
    }

    pub(crate) fn inst_of(&self, id: ObjId) -> &crate::host::Instance {
        match self.o(id) {
            ObjData::Inst { scene, idx, .. } => &self.doc.levels[self.scenes[*scene].level].instances[*idx],
            _ => panic!("not an instance"),
        }
    }

    pub(crate) fn bundle_field(&self, id: ObjId) -> Option<ObjId> {
        match self.o(id) {
            ObjData::Inst { bundle, .. } => *bundle,
            _ => None,
        }
    }

    /// Terminal names of a host instance: subcircuit ports or DEVICE (6.4, 6.12).
    pub(crate) fn term_names(&mut self, s: SceneId, inst: ObjId) -> Vec<String> {
        if let Some(info) = self.scenes[s].device_info.get(&inst) {
            return info.terminals.clone();
        }
        let i = self.inst_of(inst).clone();
        if i.is_subckt {
            // a subcircuit's ports, or those of the interface its name is bound to
            if let Some(ports) = self.doc.ports_of(&i) {
                return ports.to_vec();
            }
        }
        self.device_pins(s, &i).unwrap_or_default()
    }

    fn device_pins(&mut self, s: SceneId, inst: &crate::host::Instance) -> Option<Vec<String>> {
        if self.scenes[s].devices.is_none() {
            let lv = self.scenes[s].level;
            let d = self.devices_for(lv);
            self.scenes[s].devices = Some(d);
        }
        let cs = inst.case_sensitive;
        let mut found = None;
        for d in self.scenes[s].devices.as_ref().unwrap() {
            let model_ok = match &d.model {
                None => true,
                Some(m) => inst.model.as_ref().is_some_and(|im| glob(m, im, cs)),
            };
            if let Some(terminals) = &d.terminals {
                if glob(&d.name, &inst.name, cs) && model_ok {
                    found = Some(
                        terminals
                            .iter()
                            .map(|t| match t {
                                Lit::Str(s) => s.as_str().to_string(),
                                Lit::Num(n) => crate::geom::fmt_num(*n),
                                other => other.show(),
                            })
                            .collect(),
                    );
                }
            }
        }
        found.or_else(|| self.default_terminals(inst))
    }

    /// The default terminal names of an instance, the defaults of the adapter (6.12): the
    /// adapter's table, and else the names the language adds for the SPICE family
    /// ([`added_terminals`]). The adapter does not know these, so the runtime gives them by the
    /// element letter.
    pub(super) fn default_terminals(&self, inst: &crate::host::Instance) -> Option<Vec<String>> {
        if inst.default_terminals.is_some() {
            return inst.default_terminals.clone();
        }
        let names = added_terminals(inst.letter?)?;
        Some(names.iter().map(|n| n.to_string()).collect())
    }

    /// The terminals of an owner: (index from 1, name).
    pub(crate) fn owner_terms(&mut self, s: SceneId, owner: ObjId) -> Vec<(u32, Option<String>)> {
        #[cfg(test)]
        super::scene_pins::tests::OWNER_TERMS_TAKEN.with(|count| count.set(count.get() + 1));
        match self.o(owner).clone() {
            ObjData::Inst { .. } => {
                let n = self.inst_of(owner).nodes.len();
                let names = self.term_names(s, owner);
                (0..n).map(|k| (k as u32 + 1, names.get(k).cloned())).collect()
            }
            ObjData::Bundle { members, .. } => match members.first() {
                Some(m) => self.owner_terms(s, *m),
                None => Vec::new(),
            },
            ObjData::LevelObj { .. } => {
                let lv = self.scenes[s].level;
                self.doc.levels[lv].ports.iter().enumerate().map(|(k, p)| (k as u32 + 1, Some(p.clone()))).collect()
            }
            ObjData::Usage(u) => {
                let d = self.def(u.definition);
                d.roles
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| !r.is_set)
                    .map(|(k, r)| (k as u32 + 1, Some(r.name.clone())))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    pub(crate) fn host_case(&self, owner: ObjId) -> bool {
        match self.o(owner) {
            ObjData::Usage(_) => true,
            ObjData::Inst { .. } => self.inst_of(owner).case_sensitive,
            ObjData::Bundle { members, .. } => members.first().is_some_and(|m| self.host_case(*m)),
            ObjData::LevelObj { scene } => self.doc.levels[self.scenes[*scene].level].case_sensitive,
            _ => self.doc.dialect.case_sensitive,
        }
    }

    pub(crate) fn scene_term(
        &mut self,
        s: SceneId,
        owner: ObjId,
        name: Option<&str>,
        number: Option<u32>,
    ) -> Option<ObjId> {
        let cs = self.host_case(owner);
        for (idx, tname) in self.owner_terms(s, owner) {
            let by_num = number.is_some_and(|n| n == idx);
            let by_name = match (&tname, name) {
                (Some(t), Some(n)) => {
                    if cs {
                        t == n
                    } else {
                        t.eq_ignore_ascii_case(n)
                    }
                }
                _ => false,
            };
            if by_num || by_name {
                return Some(self.term_obj(s, owner, idx, tname));
            }
        }
        None
    }

    pub(crate) fn term_obj(&mut self, s: SceneId, owner: ObjId, idx: u32, name: Option<String>) -> ObjId {
        if let Some(&t) = self.scenes[s].terms.get(&(owner, idx)) {
            return t;
        }
        let t = self.new_obj(ObjData::Term { owner, index: idx, name });
        self.scenes[s].terms.insert((owner, idx), t);
        t
    }

    pub(crate) fn terms_of(&mut self, s: SceneId, owner: ObjId) -> Vec<ObjId> {
        self.owner_terms(s, owner).into_iter().map(|(idx, n)| self.term_obj(s, owner, idx, n)).collect()
    }

    pub(crate) fn term_net(&mut self, s: SceneId, t: ObjId, ctx: &Ctx, off: usize) -> R<ObjId> {
        let ObjData::Term { owner, index, name } = self.o(t).clone() else { unreachable!() };
        match self.o(owner).clone() {
            ObjData::Inst { .. } => {
                let node = self.inst_of(owner).nodes[index as usize - 1].clone();
                return Ok(self.inst_net(s, owner, &node));
            }
            ObjData::LevelObj { .. } => {
                let lv = self.scenes[s].level;
                let p = self.doc.levels[lv].ports[index as usize - 1].clone();
                return Ok(self.net_obj(s, &p));
            }
            ObjData::Bundle { .. } => {
                let nets = self.bundle_member_nets(s, owner, index);
                let Some(&first) = nets.first() else {
                    let l = self.label(t);
                    return self.fail(ctx, codes::NET_TERMINAL_ON_NO_NET, format!("{l} is on no net (6.5)"), off);
                };
                if nets.iter().all(|n| *n == first) {
                    return Ok(first);
                }
                return Ok(self.new_obj(ObjData::Set(Box::new(SetData::plain(
                    nets.iter().map(|&n| (n, true)).collect(),
                    false,
                )))));
            }
            ObjData::Usage(u) => {
                if let Some(mem) = name.as_ref().and_then(|n| u.role(n)) {
                    match self.o(mem) {
                        ObjData::Net { .. } => return Ok(mem),
                        ObjData::Term { .. } => return self.term_net(s, mem, ctx, off),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
        let l = self.label(t);
        self.fail(ctx, codes::NET_TERMINAL_ON_NO_NET, format!("{l} is on no net (6.5)"), off)
    }

    /// The nets a terminal is on (several for a bundle's terminal).
    pub(crate) fn tnets(&mut self, s: SceneId, t: ObjId) -> Vec<ObjId> {
        let ObjData::Term { owner, index, .. } = self.o(t).clone() else { return Vec::new() };
        match self.o(owner).clone() {
            ObjData::Bundle { site, .. } => {
                let mut nets = self.bundle_member_nets(s, owner, index).to_vec();
                if site.is_some() && nets.first().is_some_and(|first| nets.iter().all(|net| net == first)) {
                    nets.truncate(1);
                }
                nets
            }
            ObjData::Inst { .. } => {
                let node = self.inst_of(owner).nodes[index as usize - 1].clone();
                vec![self.inst_net(s, owner, &node)]
            }
            ObjData::LevelObj { .. } => {
                let lv = self.scenes[s].level;
                let p = self.doc.levels[lv].ports[index as usize - 1].clone();
                vec![self.net_obj(s, &p)]
            }
            _ => Vec::new(),
        }
    }

    /// The nets of the members of `bundle` at its terminal numbered `index`, in the order of the
    /// members; a shorter member, which has no such terminal, gives none (11.8). Taken once per
    /// scene ([`Scene::bundle_nets`]): a debug build reads the scene as a release build does, so
    /// it does not take them again to check them, which would change the interpreter's state.
    pub(crate) fn bundle_member_nets(&mut self, s: SceneId, bundle: ObjId, index: u32) -> Rc<[ObjId]> {
        if let Some(nets) = self.scenes[s].bundle_nets.get(&(bundle, index)).cloned() {
            return nets;
        }
        let nets: Rc<[ObjId]> = self.bundle_member_nets_now(s, bundle, index).into();
        self.scenes[s].bundle_nets.insert((bundle, index), nets.clone());
        nets
    }

    fn bundle_member_nets_now(&mut self, s: SceneId, bundle: ObjId, index: u32) -> Vec<ObjId> {
        let mut nets = Vec::new();
        for (member, member_index) in self.bundle_member_terminals(s, bundle, index) {
            // A heterogeneous bundle is still valid (11.8). A shorter member has no corresponding
            // terminal, so it contributes no net to this bundle pin.
            if let Some(node) = self.inst_of(member).nodes.get(member_index as usize - 1).cloned() {
                nets.push(self.inst_net(s, member, &node));
            }
        }
        nets
    }

    /// A bundle terminal denotes the same name in each member (11.8).
    /// A terminal with no name still has its electrical number (6.4).
    fn bundle_member_terminals(&mut self, scene: SceneId, bundle: ObjId, index: u32) -> Vec<(ObjId, u32)> {
        let ObjData::Bundle { members, site, .. } = self.o(bundle).clone() else { return Vec::new() };
        let name = site
            .is_some()
            .then(|| {
                self.owner_terms(scene, bundle)
                    .into_iter()
                    .find(|(number, _)| *number == index)
                    .and_then(|(_, name)| name)
            })
            .flatten();
        members
            .into_iter()
            .filter_map(|member| {
                let Some(name) = &name else { return Some((member, index)) };
                let case_sensitive = self.inst_of(member).case_sensitive;
                self.owner_terms(scene, member).into_iter().find_map(|(number, candidate)| {
                    candidate
                        .filter(
                            |candidate| {
                                if case_sensitive {
                                    candidate == name
                                } else {
                                    candidate.eq_ignore_ascii_case(name)
                                }
                            },
                        )
                        .map(|_| (member, number))
                })
            })
            .collect()
    }

    pub(crate) fn scene_pos_of(&mut self, s: SceneId, obj: ObjId) -> ObjId {
        if let Some(&p) = self.scenes[s].pos_cache.get(&obj) {
            return p;
        }
        let p = self.new_obj(ObjData::Pos { parent: obj });
        self.scenes[s].pos_cache.insert(obj, p);
        p
    }

    pub(crate) fn scene_keytext(&mut self, s: SceneId, obj: ObjId, key: &str) -> ObjId {
        if let Some(&k) = self.scenes[s].keytexts.get(&(obj, key.to_string())) {
            return k;
        }
        let k = self.new_obj(ObjData::KeyText {
            attach: obj,
            key: key.to_string(),
            layers: Vec::new(),
            from_symbol: false,
            sym_pos: None,
            generated: false,
            failed: false,
            site: None,
            off: 0,
            direct: None,
        });
        self.scenes[s].keytexts.insert((obj, key.to_string()), k);
        self.subobject_inputs += 1;
        k
    }

    /// The ordering position of a member of a unit in this scene (8.3, 8.5).
    pub(crate) fn position_of(&mut self, s: SceneId, u: UnitId, rec: Option<RecId>, k: Option<usize>) -> Pos {
        let lv = self.scenes[s].level;
        // the records of a level that files are spliced into are in the order of its text (2.2)
        let place = rec.map(|r| self.splice_rank(r).unwrap_or(r as i64));
        let tail = [place.unwrap_or(0), k.map(|k| k as i64).unwrap_or(0)];
        if self.units[u].kind == UnitKind::Level {
            let ul = self.units[u].level;
            // a record written above with scope= comes after the level's own text (2.6), in the
            // level and, for its rules, in the levels below it
            let scope = rec.and_then(|r| self.units[u].scope_places.get(&r).copied());
            if ul == Some(lv) {
                if let Some(place) = scope {
                    return pos(&[4, place, tail[0], tail[1]]);
                }
                return pos(&[3, 0, tail[0], tail[1]]);
            }
            let anc = self.doc.ancestors(lv);
            if let Some(i) = anc.iter().position(|a| Some(*a) == ul) {
                let depth = (anc.len() - i) as i64;
                if let Some(place) = scope {
                    let mut p = pos(&[2, depth]);
                    p.push(PosElem::Tag("scope"));
                    p.extend(pos(&[place, tail[0], tail[1]]));
                    return p;
                }
                return pos(&[2, depth, tail[0], tail[1]]);
            }
            return pos(&[9, 0, tail[0], tail[1]]);
        }
        // a package's content at the place of the USE-PACKAGE that brings it in, in the order of
        // what that brings in (16.2)
        let eff = self.effective_packages(lv);
        match eff.entry(u).map(|e| (e.place, e.decl.as_ref().map(|d| d.rec))) {
            Some((Place::Root(k0, j), _)) => pos(&[0, k0 as i64, j as i64, tail[0], tail[1]]),
            Some((Place::Level(at, upos, j), Some(rec))) => {
                let au = self.level_unit[at];
                let mut base = self.position_of(s, au, rec, Some(upos.1));
                base.push(PosElem::Tag("pkg"));
                base.push(PosElem::Int(j as i64));
                base.push(PosElem::Int(tail[0]));
                base.push(PosElem::Int(tail[1]));
                base
            }
            _ => pos(&[9, 1, tail[0], tail[1]]),
        }
    }

    // ------------------------------------------------------------------ creation (phase 3)

    pub(crate) fn scene_add_point(&mut self, s: SceneId, p: ObjId, at: Pos, ctx: &Ctx) {
        let (x, y) = match self.o(p) {
            ObjData::Point { x, y, .. } => (*x, *y),
            _ => return,
        };
        self.made.facts += usize::from(x.is_some()) + usize::from(y.is_some());
        let base = self.coordinate_base(ctx);
        let chain = if base.is_some() { self.apply_chain(ctx) } else { Vec::new() };
        let sc = &mut self.scenes[s];
        sc.points.push(p);
        sc.note_created(p, at.clone(), ctx);
        let mut fp = at;
        fp.push(PosElem::Tag("p"));
        for (axis, v) in [('x', x), ('y', y)] {
            if let Some(v) = v {
                sc.add_at(Fact {
                    pos: fp.clone(),
                    target: p,
                    data: base.map_or(FactData::Coord(axis, v), |b| FactData::RelativeCoord(axis, v, b)),
                    priority: None,
                    ctx: base.map(|_| Rc::new(ctx.clone())),
                    off: base.and(ctx.stmt).map_or(0, |st| st.start),
                    direct: true,
                    chain: chain.clone(),
                    segments: ctx.segments.clone(),
                });
            }
        }
    }

    pub(crate) fn scene_add_usage(&mut self, s: SceneId, a: ObjId, at: Pos, ctx: &Ctx) {
        self.scenes[s].usages.push(a);
        self.scenes[s].note_created(a, at, ctx);
    }

    pub(crate) fn scene_add_prim(&mut self, s: SceneId, prim: ObjId, at: Pos, ctx: &Ctx) {
        let style = match self.o(prim) {
            ObjData::Prim { style, .. } => style.clone(),
            ObjData::Annotation(data) => data.style.clone(),
            _ => StyleMap::new(),
        };
        let sc = &mut self.scenes[s];
        sc.prims.push(prim);
        sc.note_created(prim, at.clone(), ctx);
        if !style.is_empty() {
            sc.styles.push(Fact {
                pos: at,
                target: prim,
                data: FactData::OwnStyle(style),
                priority: None,
                ctx: Some(Rc::new(ctx.clone())),
                off: 0,
                direct: true,
                chain: Vec::new(),
                segments: ctx.segments.clone(),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scene_add_text(
        &mut self,
        s: SceneId,
        att: ObjId,
        key: Option<String>,
        items: TextItems,
        style: StyleMap,
        at: Pos,
        ctx: &Ctx,
        generated: bool,
        key_unit: UnitId,
        off: usize,
    ) -> R<ObjId> {
        if let ObjData::Failed(d) = self.o(att) {
            let d = *d;
            let id = self.err_cause(
                ctx,
                codes::TEXT_ATTACHED_OBJECT_FAILED,
                "the object the TEXT is attached to failed",
                off,
                d,
            );
            return Err(Stop::Fail(Some(id)));
        }
        let site = Some(Rc::new(ctx.clone()));
        let kind = self.o(att).clone();
        let t = match kind {
            ObjData::Point { .. } | ObjData::Pos { .. } => {
                if key.is_some() {
                    return self.fail(
                        ctx,
                        codes::TEXT_POINT_TAKES_NO_KEY,
                        "a text attached to a point takes no key= (13.3)",
                        off,
                    );
                }
                if items.text.is_none() {
                    return self.fail(ctx, codes::TEXT_MISSING_TEXT, "the text= of TEXT must be written (13.3)", off);
                }
                self.new_obj(ObjData::Text {
                    attach: att,
                    items,
                    style,
                    from_symbol: false,
                    sym_pos: None,
                    generated,
                    failed: false,
                    site,
                    off: 0,
                })
            }
            ObjData::Inst { .. }
            | ObjData::Usage(_)
            | ObjData::Bundle { .. }
            | ObjData::Term { .. }
            | ObjData::ScenePin { .. }
            | ObjData::NamedSubobject { .. }
            | ObjData::Wire { .. }
            | ObjData::Prim { .. }
            | ObjData::Net { .. } => {
                if let (Some(k), ObjData::Usage(_)) = (&key, &kind) {
                    // not spelled like a role or local name of the usage, or an alias of one (6.5, 13.3)
                    if let Some((code, clash)) = self.key_clash(k, key_unit, Some(att)) {
                        return self.fail(ctx, code, clash, off);
                    }
                }
                if let Some(k) = &key {
                    let kt = self.scene_keytext(s, att, k);
                    self.scenes[s].pin_text_sources.push(super::pin_names::PinTextSource {
                        text: kt,
                        order: order_pos(&at, &ctx.segments),
                        ctx: Rc::new(ctx.clone()),
                        off,
                        generated,
                    });
                    let keeps_creation = self.scenes[s].created.contains_key(&kt);
                    if let ObjData::KeyText { layers, site: ks, generated: g, direct, .. } = self.om(kt) {
                        // its place in the order of writing, where a later segment is later (5.5)
                        layers.push((order_pos(&at, &ctx.segments), items, style));
                        if !generated {
                            *direct = site.clone().map(|c| (c, 0));
                        }
                        *ks = site;
                        if !keeps_creation {
                            *g = generated;
                        }
                    }
                    let sc = &mut self.scenes[s];
                    if !sc.created.contains_key(&kt) {
                        sc.note_created(kt, at, ctx);
                    }
                    if sc.listed_keytexts.insert(kt) {
                        sc.texts.push(kt);
                    }
                    return Ok(kt);
                }
                if items.text.is_none() {
                    return self.fail(ctx, codes::TEXT_MISSING_TEXT, "the text= of TEXT must be written (13.3)", off);
                }
                let has_offset = items.dx.is_some() || items.dy.is_some();
                if has_offset && matches!(kind, ObjData::Wire { .. } | ObjData::Net { .. }) {
                    return self.fail(
                        ctx,
                        codes::TEXT_WIRE_NET_NO_OFFSET,
                        "a text attached to a wire or a net takes no dx, dy (13.3)",
                        off,
                    );
                }
                self.new_obj(ObjData::Text {
                    attach: att,
                    items,
                    style,
                    from_symbol: false,
                    sym_pos: None,
                    generated,
                    failed: false,
                    site,
                    off: 0,
                })
            }
            _ => {
                let l = self.label(att);
                return self.fail(
                    ctx,
                    codes::TEXT_ATTACH_NOT_ALLOWED,
                    format!("TEXT cannot be attached to {l} (13.3)"),
                    off,
                );
            }
        };
        self.scenes[s].texts.push(t);
        self.scenes[s].note_created(t, at, ctx);
        Ok(t)
    }

    pub(crate) fn scene_add_wire(&mut self, s: SceneId, w: ObjId, at: Pos, ctx: &Ctx) {
        let (style, nets) = match self.o(w) {
            ObjData::Wire { style, nets, .. } => (style.clone(), nets.clone()),
            _ => (StyleMap::new(), Vec::new()),
        };
        let sc = &mut self.scenes[s];
        sc.wires.push(w);
        // a wire's nets do not change after it is made
        for (k, n) in nets.iter().enumerate() {
            if !nets[..k].contains(n) {
                sc.wires_by_net.entry(*n).or_default().push(w);
            }
        }
        sc.note_created(w, at.clone(), ctx);
        if !style.is_empty() {
            sc.styles.push(Fact {
                pos: at,
                target: w,
                data: FactData::OwnStyle(style),
                priority: None,
                ctx: Some(Rc::new(ctx.clone())),
                off: 0,
                direct: true,
                chain: Vec::new(),
                segments: ctx.segments.clone(),
            });
        }
    }

    /// A WIRE given the wire `w` in a statement (13.1): its list of points and
    /// its mode are kept, to replace the wire's when this is the rewrite that takes effect; its
    /// style parameters are direct style of the wire, as if a SET-STYLE were written for the wire
    /// at the statement (8.3), unless the rewrite fails (`check_rewrites`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn scene_rewrite_wire(
        &mut self,
        s: SceneId,
        w: ObjId,
        points: Vec<ObjId>,
        mode: String,
        style: StyleMap,
        ctx: &Ctx,
        off: usize,
    ) {
        let site = Rc::new(ctx.clone());
        let sc = &mut self.scenes[s];
        let seq = sc.rewrite_count;
        sc.rewrite_count += 1;
        let generated = ctx.frame_generated();
        let style = (!style.is_empty()).then(|| {
            sc.styles.push(Fact {
                pos: ctx.pos.clone(),
                target: w,
                data: FactData::OwnStyle(style),
                priority: None,
                ctx: Some(Rc::new(ctx.clone())),
                off: 0,
                direct: true,
                chain: Vec::new(),
                segments: ctx.segments.clone(),
            });
            sc.styles.len() - 1
        });
        let pos = order_pos(&ctx.pos, &ctx.segments);
        let r = Rewrite { pos, seq, points, mode, generated, site, off, fault: None, style };
        sc.rewrites.entry(w).or_default().push(r);
    }

    /// What a wire of scene `s` is drawn by (13.1): its points and its mode as the rewrite that
    /// takes effect gives them, otherwise as the WIRE that made it. That is the
    /// latest rewrite by key that holds: one found to fail in the geometry phase takes no effect,
    /// and the wire keeps its earlier list and mode (5.8).
    pub(crate) fn wire_shape(&self, s: SceneId, w: ObjId) -> Option<WireShape> {
        self.wire_shape_of(s, w, true)
    }

    /// The same, with the rewrites that fail in the geometry phase or without them. The explicit
    /// wires are fixed in step 3 (8.2), before any rewrite is found to fail: what selections read
    /// of them, such as `wired=`, is the latest rewrite whether it holds or not.
    pub(crate) fn wire_shape_of(&self, s: SceneId, w: ObjId, holding: bool) -> Option<WireShape> {
        let ObjData::Wire { points, mode, generated, site, off, .. } = self.o(w) else { return None };
        let last = self.scenes[s].rewrites.get(&w).and_then(|rs| {
            rs.iter().filter(|r| !holding || r.fault.is_none()).max_by(|a, b| (&a.pos, a.seq).cmp(&(&b.pos, b.seq)))
        });
        Some(match last {
            Some(r) => WireShape {
                points: r.points.clone(),
                mode: r.mode.clone(),
                generated: r.generated,
                site: Some(r.site.clone()),
                off: r.off,
            },
            None => WireShape {
                points: points.clone(),
                mode: mode.clone(),
                generated: *generated,
                site: site.clone(),
                off: *off,
            },
        })
    }

    pub(crate) fn scene_add_bundle(&mut self, s: SceneId, b: ObjId, at: Pos, ctx: &Ctx) {
        self.scenes[s].bundles.push(b);
        self.scenes[s].note_created(b, at, ctx);
    }

    /// Add a constraint made at `at`, noted by its own context when it has one, else by `ctx`.
    pub(crate) fn scene_add_constraint(&mut self, s: SceneId, c: ObjId, at: Pos, site: Option<Rc<Ctx>>, ctx: &Ctx) {
        self.made.facts += 1;
        self.scenes[s].constraints.push(c);
        let site = site.unwrap_or_else(|| Rc::new(ctx.clone()));
        self.scenes[s].note_created_at(c, at, site);
    }

    /// Apply a single-object statement to one object.
    pub(crate) fn apply_op(
        &mut self,
        s: SceneId,
        op: &TargetOp,
        obj: ObjId,
        at: Pos,
        direct: bool,
        ctx: &Ctx,
    ) -> R<()> {
        let chain = self.apply_chain(ctx);
        let site = Some(Rc::new(ctx.clone()));
        let obj = if self.scenes[s].phase >= 7 { self.scene_value(obj) } else { obj };
        match op {
            TargetOp::Place { x, y, priority, off } => {
                // An ANNOTATION is locatable but PLACE takes its position subobject, not
                // the annotation itself (13.5). Check before coordinate normalization so
                // a following annotation cannot accidentally move its owner.
                if matches!(self.o(obj), ObjData::Annotation(_)) {
                    return self.fail(
                        ctx,
                        codes::PLACE_NOT_TAKEN,
                        format!("PLACE does not take {}; use its ::position (11.1, 13.5)", self.label(obj)),
                        *off,
                    );
                }
                let obj = self.coordinate_object(obj);
                let base = self.coordinate_base(ctx);
                if base.is_some_and(|b| self.coordinate_object(obj) == b) {
                    return self.fail(
                        ctx,
                        codes::PLACE_SELF_RELATIVE_04,
                        "PLACE on the usage's own point in its body would be relative to itself and fails (9.4, 11.1)",
                        *off,
                    );
                }
                let n = usize::from(x.is_some()) + usize::from(y.is_some());
                if self.facts_over(n) {
                    return Err(Stop::Fail(Some(self.facts_error(ctx, *off, n))));
                }
                self.made.facts += n;
                let mut px = at.clone();
                px.push(PosElem::Int(0));
                let mut py = at;
                py.push(PosElem::Int(1));
                if let Some(x) = x {
                    self.scenes[s].add_at(Fact {
                        pos: px,
                        target: obj,
                        data: base.map_or(FactData::Coord('x', *x), |b| FactData::RelativeCoord('x', *x, b)),
                        priority: *priority,
                        ctx: site.clone(),
                        off: *off,
                        direct,
                        chain: chain.clone(),
                        segments: ctx.segments.clone(),
                    });
                }
                if let Some(y) = y {
                    self.scenes[s].add_at(Fact {
                        pos: py,
                        target: obj,
                        data: base.map_or(FactData::Coord('y', *y), |b| FactData::RelativeCoord('y', *y, b)),
                        priority: *priority,
                        ctx: site,
                        off: *off,
                        direct,
                        chain,
                        segments: ctx.segments.clone(),
                    });
                }
            }
            TargetOp::Orient { code, codes, priority, off } => {
                if self.facts_over(1) {
                    return Err(Stop::Fail(Some(self.facts_error(ctx, *off, 1))));
                }
                self.made.facts += 1;
                if codes.len() > 1 {
                    let k = self.scenes[s].orient.len();
                    self.scenes[s].orient_codes.insert(k, codes.clone());
                }
                self.scenes[s].orient.push(Fact {
                    pos: at,
                    target: obj,
                    data: FactData::Orient(*code),
                    priority: *priority,
                    ctx: site,
                    off: *off,
                    direct,
                    chain,
                    segments: ctx.segments.clone(),
                });
            }
            TargetOp::Layer { layer, off } => {
                self.scenes[s].layers.push(Fact {
                    pos: at,
                    target: obj,
                    data: FactData::Layer(layer.clone()),
                    priority: None,
                    ctx: site,
                    off: *off,
                    direct,
                    chain: Vec::new(),
                    segments: ctx.segments.clone(),
                });
            }
            TargetOp::Symbol { symbol, name, map, off } => {
                self.check_symbol_pin_names(*symbol, Some(obj), ctx, *off)?;
                let symbol = if let Some(map) = map {
                    let target = self.map_target(s, obj);
                    self.mapped_symbol(*symbol, map, &target, ctx, *off)?
                } else {
                    *symbol
                };
                self.scenes[s].appear.push(Fact {
                    pos: at,
                    target: obj,
                    data: FactData::Symbol(symbol, name.clone()),
                    priority: None,
                    ctx: site,
                    off: *off,
                    direct,
                    chain: Vec::new(),
                    segments: ctx.segments.clone(),
                });
            }
            TargetOp::Style { style, off } => {
                self.scenes[s].styles.push(Fact {
                    pos: at,
                    target: obj,
                    data: FactData::Style(*style),
                    priority: None,
                    ctx: site,
                    off: *off,
                    direct,
                    chain: Vec::new(),
                    segments: ctx.segments.clone(),
                });
            }
            TargetOp::Current { direction, off } => {
                self.record_current(s, obj, direction, *off, at, ctx)?;
            }
            TargetOp::Priority { priority, off, spread } => {
                if !matches!(self.o(obj), ObjData::Constraint(_) | ObjData::Usage(_) | ObjData::Set(_)) {
                    let l = self.label(obj);
                    // a group among several objects is spread too: it is taken as the group only
                    // when it is written alone
                    let hint = if spread.iter().any(|g| self.scenes[s].grouped(*g)) {
                        "; several objects are spread into their members, so write one PRIORITY for each group (5.2.1)"
                    } else {
                        ""
                    };
                    return self.fail(
                        ctx,
                        codes::PRIORITY_TARGET_NOT_ALLOWED,
                        format!("PRIORITY takes constraints, usages and grouped sets only, not {l} (14.8){hint}"),
                        *off,
                    );
                }
                self.scenes[s].prioritys.push(Fact {
                    pos: at,
                    target: obj,
                    data: FactData::Priority(*priority),
                    priority: None,
                    ctx: site,
                    off: *off,
                    direct,
                    chain: Vec::new(),
                    segments: ctx.segments.clone(),
                });
            }
            TargetOp::Route { mode, style, off } => {
                if !matches!(self.o(obj), ObjData::Net { .. }) {
                    let l = self.label(obj);
                    return self.fail(
                        ctx,
                        codes::ROUTE_TARGET_NOT_NET,
                        format!("ROUTE takes nets, not {l} (13.7)"),
                        *off,
                    );
                }
                let r = self.new_obj(ObjData::Route {
                    net: obj,
                    mode: mode.clone(),
                    style: style.clone(),
                    site: Some(Rc::new(ctx.clone())),
                });
                self.scenes[s].routes.push(r);
                self.scenes[s].note_created(r, at, ctx);
                self.made_routes.push(r);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------------ sets (5.2, 10.3)

    /// Leaf members, sets inside sets spread all the way (done one by one, 5.2.1).
    pub(crate) fn flatten(&mut self, s: SceneId, obj: ObjId, phase: usize, ctx: Option<&Ctx>) -> Vec<ObjId> {
        self.flatten_inputs(s, obj, phase, ctx).into_iter().map(|member| member.object).collect()
    }

    pub(crate) fn flatten_inputs(
        &mut self,
        s: SceneId,
        obj: ObjId,
        phase: usize,
        ctx: Option<&Ctx>,
    ) -> Vec<InputMember> {
        self.eval_input_stack(s, phase, InputGoal::Flatten(obj, InputCtx::from_opt(ctx), false))
    }

    pub(crate) fn scene_input_members_iter(
        &mut self,
        s: SceneId,
        obj: ObjId,
        phase: usize,
        ctx: Option<&Ctx>,
    ) -> Vec<InputMember> {
        self.eval_input_stack(s, phase, InputGoal::Flatten(obj, InputCtx::from_opt(ctx), true))
    }

    /// Members of a set one level deep: references to sets are spread, written `{…}` stay.
    pub(crate) fn items_of(&mut self, s: SceneId, obj: ObjId, phase: usize, ctx: Option<&Ctx>) -> Vec<ObjId> {
        self.input_items(s, obj, phase, ctx).into_iter().map(|member| member.object).collect()
    }

    pub(super) fn input_items(&mut self, s: SceneId, obj: ObjId, phase: usize, ctx: Option<&Ctx>) -> Vec<InputMember> {
        self.eval_input_stack(s, phase, InputGoal::Items(obj, InputCtx::from_opt(ctx)))
    }

    fn eval_input_stack(&mut self, s: SceneId, phase: usize, initial: InputGoal<'_>) -> Vec<InputMember> {
        let mut frames: Vec<InputFrame<'_>> = Vec::new();
        let mut next: Option<InputGoal<'_>> = Some(initial);
        let mut result: Option<Vec<InputMember>> = None;

        'outer: loop {
            if let Some(goal) = next.take() {
                match goal {
                    InputGoal::Flatten(obj, ctx, expand_scene_value) => {
                        if expand_scene_value {
                            if self.is_empty_node(obj) {
                                result = Some(Vec::new());
                                continue;
                            }
                            if !self.is_set(obj) && !self.is_set(self.scene_value(obj)) {
                                result = Some(vec![InputMember::plain(obj)]);
                                continue;
                            }
                        }
                        frames.push(InputFrame::Flatten {
                            ctx: ctx.clone(),
                            expand_scene_value,
                            initialized: false,
                            pending: Vec::new(),
                            cur_deps: Vec::new(),
                            out: Vec::new(),
                        });
                        next = Some(InputGoal::Items(obj, ctx));
                        continue;
                    }
                    InputGoal::Select(sel, ctx) => {
                        if !self.selection_reaches(s, sel) {
                            result = Some(Vec::new());
                            continue;
                        }
                        let SetKind::Select { scope, .. } = self.set(sel).kind else { unreachable!() };
                        if scope == LEVEL || matches!(self.o(scope), ObjData::LevelObj { .. }) {
                            result = Some(self.finish_select(s, sel, None, phase, ctx.as_deref()));
                        } else if phase >= 5 {
                            frames.push(InputFrame::SelectPool {
                                obj: sel,
                                cache_entry: None,
                                ctx: ctx.clone(),
                                filter_failed: true,
                            });
                            next = Some(InputGoal::Flatten(scope, ctx, true));
                        } else if self.is_set(scope) {
                            frames.push(InputFrame::SelectPool {
                                obj: sel,
                                cache_entry: None,
                                ctx: ctx.clone(),
                                filter_failed: false,
                            });
                            next = Some(InputGoal::Flatten(scope, ctx, false));
                        } else {
                            result = Some(self.finish_select(s, sel, Some(vec![scope]), phase, ctx.as_deref()));
                        }
                        continue;
                    }
                    InputGoal::Items(obj, ctx) => {
                        if self.is_empty_node(obj) {
                            result = Some(Vec::new());
                            continue;
                        }
                        if let Some(view) = self
                            .role_inputs
                            .get(&obj)
                            .filter(|view| view.collection && view.resolved.is_none())
                            .cloned()
                        {
                            if let Some(cached) = self.scenes[s].items_cache.get(&(obj, phase)) {
                                result = Some(cached.clone());
                                continue;
                            }
                            let source = view.source;
                            frames.push(InputFrame::RoleView { obj, view: Box::new(view) });
                            next = Some(InputGoal::Items(source, ctx));
                            continue;
                        }
                        self.materialize_constraint(obj);
                        if obj == LEVEL {
                            result = Some(vec![InputMember::plain(self.scenes[s].levelobj)]);
                            continue;
                        }
                        if !self.is_set(obj) {
                            result = Some(if ctx.as_deref().is_some_and(|c| self.foreign_body_object(obj, c)) {
                                Vec::new()
                            } else {
                                vec![InputMember::plain(obj)]
                            });
                            continue;
                        }
                        if self.set(obj).reach_site.is_some() {
                            let reach = self.set_reach(s, obj, &mut HashSet::new());
                            if reach.selected && !reach.reaches {
                                result = Some(Vec::new());
                                continue;
                            }
                        }
                        let key = (obj, phase);
                        if let Some(v) = self.scenes[s].items_cache.get(&key) {
                            result = Some(
                                v.iter()
                                    .filter(|member| {
                                        !ctx.as_deref().is_some_and(|c| self.foreign_body_object(member.object, c))
                                    })
                                    .cloned()
                                    .collect(),
                            );
                            continue;
                        }
                        if self.scenes[s].busy.contains(&key) {
                            // the statement that would close a cycle of sets in a level fails (5.2.2), so a set
                            // never comes back to itself; this only guards against it
                            result = Some(Vec::new());
                            continue;
                        }
                        self.scenes[s].busy.insert(key);
                        // this scene's edits as they are now, in the order of writing, where of the segments of
                        // one pipe the later is later (5.5); the edits of the other scenes are not looked at
                        let mods = self.scene_set_mods(s, obj);
                        let immediate_base: Option<Vec<InputMember>> = match &self.set(obj).kind {
                            SetKind::Constraints { members, .. } => {
                                Some(members.iter().copied().map(InputMember::plain).collect())
                            }
                            SetKind::Gen { by_scene } => Some(if phase >= 5 {
                                by_scene.get(&s).into_iter().flatten().copied().map(InputMember::plain).collect()
                            } else {
                                Vec::new()
                            }),
                            &SetKind::Union { source } => {
                                frames.push(InputFrame::UnionSource { key, ctx: ctx.clone(), mods });
                                next = Some(InputGoal::Items(source, ctx));
                                continue;
                            }
                            SetKind::Plain => {
                                let (items, item_deps) = {
                                    let sd = self.set(obj);
                                    (sd.items.clone(), sd.item_dependencies.clone())
                                };
                                frames.push(InputFrame::Plain {
                                    key,
                                    ctx,
                                    mods,
                                    items,
                                    item_deps,
                                    idx: 0,
                                    cur_deps: Vec::new(),
                                    out: Vec::new(),
                                });
                                continue;
                            }
                            &SetKind::Select { scope, .. } => {
                                if !self.selection_reaches(s, obj) {
                                    Some(Vec::new())
                                } else if scope == LEVEL || matches!(self.o(scope), ObjData::LevelObj { .. }) {
                                    Some(self.finish_select(s, obj, None, phase, ctx.as_deref()))
                                } else if phase >= 5 {
                                    frames.push(InputFrame::SelectPool {
                                        obj,
                                        cache_entry: Some((key, mods)),
                                        ctx: ctx.clone(),
                                        filter_failed: true,
                                    });
                                    next = Some(InputGoal::Flatten(scope, ctx, true));
                                    continue;
                                } else if self.is_set(scope) {
                                    frames.push(InputFrame::SelectPool {
                                        obj,
                                        cache_entry: Some((key, mods)),
                                        ctx: ctx.clone(),
                                        filter_failed: false,
                                    });
                                    next = Some(InputGoal::Flatten(scope, ctx, false));
                                    continue;
                                } else {
                                    Some(self.finish_select(s, obj, Some(vec![scope]), phase, ctx.as_deref()))
                                }
                            }
                        };
                        if let Some(base) = immediate_base {
                            if mods.is_empty() {
                                result = Some(self.finish_input_set(s, key, base, ctx.as_deref()));
                            } else {
                                let source = mods[0].1;
                                let mctx = mods[0].2.clone();
                                frames.push(InputFrame::Mods { key, ctx, mods, idx: 0, base });
                                next = Some(InputGoal::Items(source, InputCtx::Owned(mctx)));
                            }
                        }
                        continue;
                    }
                }
            }

            let Some(frame) = frames.pop() else {
                return result.unwrap_or_default();
            };
            match frame {
                InputFrame::RoleView { obj, view } => {
                    let members = result.take().unwrap_or_default();
                    result = Some(self.finish_role_view(s, obj, phase, &view, members));
                }
                InputFrame::Plain { key, ctx, mods, items, item_deps, mut idx, mut cur_deps, mut out } => {
                    if let Some(children) = result.take() {
                        for mut child in children {
                            child.depend_on(&cur_deps);
                            out.push(child);
                        }
                        cur_deps.clear();
                    }
                    while idx < items.len() {
                        let (o, spread) = items[idx];
                        let index = idx;
                        idx += 1;
                        if self.is_empty_node(o) || (self.is_failed(o) && !self.late_input(o)) {
                            continue;
                        }
                        let dependencies = item_deps.get(index).cloned().unwrap_or_default();
                        if self.is_set(o) && (spread || !self.set(o).explicit) {
                            let child_ctx = ctx.clone();
                            frames.push(InputFrame::Plain {
                                key,
                                ctx,
                                mods,
                                items,
                                item_deps,
                                idx,
                                cur_deps: dependencies,
                                out,
                            });
                            next = Some(InputGoal::Items(o, child_ctx));
                            continue 'outer;
                        }
                        out.push(InputMember {
                            object: if o == LEVEL { self.scenes[s].levelobj } else { o },
                            dependencies,
                        });
                    }
                    if mods.is_empty() {
                        result = Some(self.finish_input_set(s, key, out, ctx.as_deref()));
                    } else {
                        let source = mods[0].1;
                        let mctx = mods[0].2.clone();
                        frames.push(InputFrame::Mods { key, ctx, mods, idx: 0, base: out });
                        next = Some(InputGoal::Items(source, InputCtx::Owned(mctx)));
                    }
                }
                InputFrame::UnionSource { key, ctx, mods } => {
                    let mut members = result.take().unwrap_or_default();
                    members.reverse();
                    frames.push(InputFrame::UnionExpand {
                        key,
                        ctx,
                        mods,
                        members,
                        cur_deps: Vec::new(),
                        seen: HashSet::new(),
                        out: Vec::new(),
                    });
                }
                InputFrame::UnionExpand { key, ctx, mods, mut members, mut cur_deps, mut seen, mut out } => {
                    if let Some(children) = result.take() {
                        for mut child in children {
                            child.depend_on(&cur_deps);
                            if seen.insert(self.written_input(child.object)) {
                                out.push(child);
                            }
                        }
                        cur_deps.clear();
                    }
                    while let Some(m) = members.pop() {
                        if self.is_set(m.object) && !self.set(m.object).explicit {
                            let child_ctx = ctx.clone();
                            frames.push(InputFrame::UnionExpand {
                                key,
                                ctx,
                                mods,
                                members,
                                cur_deps: m.dependencies,
                                seen,
                                out,
                            });
                            next = Some(InputGoal::Items(m.object, child_ctx));
                            continue 'outer;
                        }
                        if seen.insert(self.written_input(m.object)) {
                            out.push(m);
                        }
                    }
                    if mods.is_empty() {
                        result = Some(self.finish_input_set(s, key, out, ctx.as_deref()));
                    } else {
                        let source = mods[0].1;
                        let mctx = mods[0].2.clone();
                        frames.push(InputFrame::Mods { key, ctx, mods, idx: 0, base: out });
                        next = Some(InputGoal::Items(source, InputCtx::Owned(mctx)));
                    }
                }
                InputFrame::SelectPool { obj, cache_entry, ctx, filter_failed } => {
                    let pool_members = result.take().unwrap_or_default();
                    let pool: Vec<ObjId> = if filter_failed {
                        pool_members
                            .into_iter()
                            .filter(|member| {
                                !self.is_failed(member.object)
                                    && !member.dependencies.iter().any(|dependency| self.is_failed(*dependency))
                            })
                            .map(|member| member.object)
                            .collect()
                    } else {
                        pool_members.into_iter().map(|member| member.object).collect()
                    };
                    let base = self.finish_select(s, obj, Some(pool), phase, ctx.as_deref());
                    match cache_entry {
                        None => result = Some(base),
                        Some((key, mods)) => {
                            if mods.is_empty() {
                                result = Some(self.finish_input_set(s, key, base, ctx.as_deref()));
                            } else {
                                let source = mods[0].1;
                                let mctx = mods[0].2.clone();
                                frames.push(InputFrame::Mods { key, ctx, mods, idx: 0, base });
                                next = Some(InputGoal::Items(source, InputCtx::Owned(mctx)));
                            }
                        }
                    }
                }
                InputFrame::Mods { key, ctx, mods, idx, mut base } => {
                    let srcm = result.take().unwrap_or_default();
                    let (add, _, ref mctx) = mods[idx];
                    self.apply_one_scene_mod(add, mctx, srcm, &mut base);
                    let next_idx = idx + 1;
                    if next_idx < mods.len() {
                        let source = mods[next_idx].1;
                        let mctx = mods[next_idx].2.clone();
                        frames.push(InputFrame::Mods { key, ctx, mods, idx: next_idx, base });
                        next = Some(InputGoal::Items(source, InputCtx::Owned(mctx)));
                    } else {
                        result = Some(self.finish_input_set(s, key, base, ctx.as_deref()));
                    }
                }
                InputFrame::Flatten {
                    ctx,
                    expand_scene_value,
                    mut initialized,
                    mut pending,
                    mut cur_deps,
                    mut out,
                } => {
                    if let Some(children) = result.take() {
                        if !initialized {
                            initialized = true;
                            pending = children;
                            pending.reverse();
                        } else {
                            for mut child in children.into_iter().rev() {
                                child.depend_on(&cur_deps);
                                pending.push(child);
                            }
                            cur_deps.clear();
                        }
                    }
                    while let Some(member) = pending.pop() {
                        if self.is_empty_node(member.object) {
                            continue;
                        }
                        if self.is_set(member.object) {
                            let child_ctx = ctx.clone();
                            frames.push(InputFrame::Flatten {
                                ctx,
                                expand_scene_value,
                                initialized,
                                pending,
                                cur_deps: member.dependencies,
                                out,
                            });
                            next = Some(InputGoal::Items(member.object, child_ctx));
                            continue 'outer;
                        }
                        if expand_scene_value {
                            let value = self.scene_value(member.object);
                            if value != member.object && self.is_set(value) {
                                if !self.is_empty_node(value) {
                                    let mut deps = member.dependencies;
                                    deps.push(member.object);
                                    let child_ctx = ctx.clone();
                                    frames.push(InputFrame::Flatten {
                                        ctx,
                                        expand_scene_value,
                                        initialized,
                                        pending,
                                        cur_deps: deps,
                                        out,
                                    });
                                    next = Some(InputGoal::Items(value, child_ctx));
                                    continue 'outer;
                                }
                                continue;
                            }
                        }
                        out.push(member);
                    }
                    result = Some(out);
                }
            }
        }
    }

    #[inline(never)]
    fn finish_role_view(
        &mut self,
        s: SceneId,
        obj: ObjId,
        phase: usize,
        view: &super::conversions::RoleInput,
        mut members: Vec<InputMember>,
    ) -> Vec<InputMember> {
        for member in &mut members {
            let collection = self.is_set(member.object);
            member.object = self
                .role_input(member.object, &Some(view.kinds.clone()), &view.role, collection, &view.site, view.off)
                .expect("pre-symbol input view");
            if let Some(child) = self.role_inputs.get_mut(&member.object) {
                child.allow_set = true;
            }
        }
        self.scenes[s].items_cache.insert((obj, phase), members.clone());
        members
    }

    #[inline(never)]
    fn finish_input_set(
        &mut self,
        s: SceneId,
        key: (ObjId, usize),
        base: Vec<InputMember>,
        ctx: Option<&Ctx>,
    ) -> Vec<InputMember> {
        let base: Vec<InputMember> = base
            .into_iter()
            .filter(|x| self.belongs(s, x.object) && !ctx.is_some_and(|ctx| self.foreign_body_object(x.object, ctx)))
            .collect();
        self.scenes[s].busy.remove(&key);
        self.scenes[s].items_cache.insert(key, base.clone());
        base
    }

    #[inline(never)]
    fn apply_one_scene_mod(&self, add: bool, mctx: &Ctx, mut srcm: Vec<InputMember>, base: &mut Vec<InputMember>) {
        let deps = mctx.reference_dependencies.borrow();
        for member in &mut srcm {
            member.depend_on(&deps);
        }
        if add {
            base.extend(srcm);
        } else {
            let ids: HashSet<ObjId> = srcm.into_iter().map(|member| self.written_input(member.object)).collect();
            base.retain(|x| !ids.contains(&self.written_input(x.object)));
        }
    }

    #[inline(never)]
    fn finish_select(
        &mut self,
        s: SceneId,
        sel: ObjId,
        pool: Option<Vec<ObjId>>,
        phase: usize,
        ctx: Option<&Ctx>,
    ) -> Vec<InputMember> {
        let mut selected = self.select_from_pool(s, sel, pool, phase, ctx);
        if matches!(&self.set(sel).kind, SetKind::Select { site: Some(_), .. }) {
            self.filter_selection_language(s, sel, &mut selected);
        }
        selected.into_iter().map(InputMember::plain).collect()
    }

    #[inline(never)]
    fn scene_set_mods(&self, s: SceneId, obj: ObjId) -> Vec<(bool, ObjId, Rc<Ctx>)> {
        let sd = self.set(obj);
        let Some(ks) = sd.mods_by_scene.get(&Some(s)).filter(|ks| !ks.is_empty()) else {
            return Vec::new();
        };
        let mut ks = ks.clone();
        ks.sort_by_cached_key(|&k| order_pos(&sd.mods[k].pos, &sd.mods[k].ctx.segments));
        ks.into_iter().map(|k| (sd.mods[k].add, sd.mods[k].source, sd.mods[k].ctx.clone())).collect()
    }

    pub(super) fn belongs(&self, s: SceneId, x: ObjId) -> bool {
        match self.o(x) {
            ObjData::Inst { scene, .. } | ObjData::Net { scene, .. } => *scene == s,
            ObjData::Term { owner, .. } => match self.o(*owner) {
                ObjData::LevelObj { .. } => *owner == self.scenes[s].levelobj,
                _ => self.belongs(s, *owner),
            },
            ObjData::LevelObj { .. } => x == self.scenes[s].levelobj,
            ObjData::Usage(_)
            | ObjData::Wire { .. }
            | ObjData::Prim { .. }
            | ObjData::Text { .. }
            | ObjData::Bundle { .. }
            | ObjData::Constraint(_)
            | ObjData::Point { .. } => self.scenes[s].created.contains_key(&x) || self.scenes[s].points.contains(&x),
            _ => true,
        }
    }

    // ------------------------------------------------------------------ selections (10.1)

    pub(super) fn select(&mut self, s: SceneId, sel: ObjId, phase: usize, ctx: Option<&Ctx>) -> Vec<ObjId> {
        self.eval_input_stack(s, phase, InputGoal::Select(sel, InputCtx::from_opt(ctx)))
            .into_iter()
            .map(|member| member.object)
            .collect()
    }

    #[inline(never)]
    fn filter_selection_language(&mut self, s: SceneId, sel: ObjId, selected: &mut Vec<ObjId>) {
        if let SetKind::Select { site: Some(site), .. } = &self.set(sel).kind {
            let mut site = Box::new((**site).clone());
            site.scene = Some(s);
            selected.retain(|object| self.language_reaches_object(*object, &site));
        }
    }

    #[inline(never)]
    fn select_from_pool(
        &mut self,
        s: SceneId,
        sel: ObjId,
        pool: Option<Vec<ObjId>>,
        phase: usize,
        ctx: Option<&Ctx>,
    ) -> Vec<ObjId> {
        let SetKind::Select { keyword, params, writer, definition, site, off, .. } = self.set(sel).kind.clone() else {
            unreachable!()
        };
        let snapshot = phase <= 5; // generated objects are not seen before step 6 (10.5)
        if keyword == "SELECT-USAGE" || keyword == "SELECT-ANCESTOR-USAGE" {
            let pool =
                pool.map(|members| members.into_iter().map(|member| self.selection_value(member, phase)).collect());
            let usages = self.select_usages(s, sel, &keyword, pool, definition, phase, ctx, snapshot, site, off);
            return usages.into_iter().filter(|usage| self.selection_symbol_matches(s, *usage, &params)).collect();
        }
        let role = params.get("role").cloned();
        let pool = pool.map(|p| self.walk_selection_usages(s, &p, role.as_ref(), writer, phase, ctx, &keyword));
        let mut selected = match keyword.as_str() {
            "SELECT-PIN" => self.select_pins(s, pool, &params, snapshot),
            "SELECT-INSTANCE" => self.select_instances(s, pool, &params),
            "SELECT-TERMINAL" => self.select_terminals(s, pool, &params, phase),
            "SELECT-NET" => self.select_nets(s, pool, &params),
            "SELECT-WIRE" => self.select_wires(s, pool, &params, snapshot),
            "SELECT-LABEL" => self.select_labels(s, pool, &params, snapshot),
            "SELECT-ANNOTATION" => self.select_annotations(s, pool, snapshot),
            _ => Vec::new(),
        };
        if snapshot {
            // The snapshot excludes everything a generation creates, including graphics
            // inside its usages, which have no separate `generated` flag (10.5).
            selected.retain(|object| self.in_generation_snapshot(s, *object));
        }
        selected
    }

    #[inline(never)]
    fn select_instances(&mut self, s: SceneId, pool: Option<Vec<ObjId>>, params: &BTreeMap<String, Lit>) -> Vec<ObjId> {
        let cands = match &pool {
            None => self.inst_like(s),
            Some(pool) => {
                // A terminal gives its device, a net the devices with a terminal on it,
                // drawn or not (10.1).
                let mut cands = Vec::new();
                // the terminals on each net, found once for a pool of several nets
                let several = pool.iter().filter(|&&o| matches!(self.o(o), ObjData::Net { .. })).count() > 1;
                let mut on_nets = None;
                for &o in pool {
                    match self.o(o).clone() {
                        ObjData::Inst { .. } | ObjData::Bundle { .. } => cands.push(self.bundle_of(o)),
                        ObjData::Term { owner, .. }
                            if matches!(self.o(owner), ObjData::Inst { .. } | ObjData::Bundle { .. }) =>
                        {
                            cands.push(self.bundle_of(owner));
                        }
                        ObjData::Net { .. } if several => {
                            let on_nets = on_nets.get_or_insert_with(|| self.terminals_by_net(s));
                            let mut last = None;
                            for &(ow, _) in on_nets.get(&o).into_iter().flatten() {
                                if last != Some(ow) {
                                    cands.push(ow);
                                    last = Some(ow);
                                }
                            }
                        }
                        ObjData::Net { .. } => {
                            for ow in self.inst_like(s) {
                                let mut hit = false;
                                for t in self.terms_of(s, ow) {
                                    if self.tnets(s, t).contains(&o) {
                                        hit = true;
                                        break;
                                    }
                                }
                                if hit {
                                    cands.push(ow);
                                }
                            }
                        }
                        _ => {}
                    }
                }
                cands
            }
        };
        let out: Vec<ObjId> = cands
            .into_iter()
            .filter(|o| self.inst_match(*o, params, false) && self.selection_symbol_matches(s, *o, params))
            .collect();
        // the instances of the scene are each there once already
        if pool.is_none() {
            out
        } else {
            dedup(out)
        }
    }

    #[inline(never)]
    fn select_terminals(
        &mut self,
        s: SceneId,
        pool: Option<Vec<ObjId>>,
        params: &BTreeMap<String, Lit>,
        phase: usize,
    ) -> Vec<ObjId> {
        let terms: Vec<ObjId> = match &pool {
            None => {
                let mut out = Vec::new();
                for o in self.inst_like(s) {
                    out.extend(self.terms_of(s, o));
                }
                out
            }
            Some(pool) => {
                let mut out = Vec::new();
                // the terminals on each net, found once for a pool of several nets
                let several = pool.iter().filter(|&&o| matches!(self.o(o), ObjData::Net { .. })).count() > 1;
                let mut on_nets = None;
                for &o in pool {
                    match self.o(o).clone() {
                        ObjData::Net { .. } if several => {
                            let on_nets = on_nets.get_or_insert_with(|| self.terminals_by_net(s));
                            out.extend(on_nets.get(&o).into_iter().flatten().map(|&(_, t)| t));
                        }
                        ObjData::Net { .. } => {
                            for ow in self.inst_like(s) {
                                for t in self.terms_of(s, ow) {
                                    if self.tnets(s, t).contains(&o) {
                                        out.push(t);
                                    }
                                }
                            }
                        }
                        ObjData::Inst { .. } | ObjData::Bundle { .. } => {
                            let b = self.bundle_of(o);
                            out.extend(self.terms_of(s, b));
                        }
                        ObjData::Term { .. } => out.push(o),
                        ObjData::ScenePin { owner, index } => {
                            out.extend(self.selected_pin_terminals(s, owner, index));
                        }
                        _ => {}
                    }
                }
                out
            }
        };
        let ends = if params.contains_key("wired") { self.wire_ends(s) } else { HashMap::new() };
        let mut out = Vec::new();
        for t in terms {
            let ObjData::Term { owner, index, name } = self.o(t).clone() else { continue };
            if !self.inst_match(owner, params, true) {
                continue;
            }
            if let Some(pv) = params.get("terminal") {
                // a string of digits is the terminal number (6.4)
                let pv = &super::terminal_maps::terminal_value(pv);
                let ok = match pv {
                    Lit::Num(n) => index == *n as u32,
                    Lit::Str(w) => name.as_ref().is_some_and(|n| {
                        if self.host_case(owner) {
                            n == w.as_str()
                        } else {
                            n.eq_ignore_ascii_case(w.as_str())
                        }
                    }),
                    _ => false,
                };
                if !ok {
                    continue;
                }
            }
            if let Some(net) = params.get("net").and_then(Lit::str) {
                let net = net.to_string();
                let nets = self.tnets(s, t);
                let ok = nets.iter().any(|n| match self.o(*n) {
                    ObjData::Net { key, .. } => name_match(self, self.scenes[s].level, &net, key),
                    _ => false,
                });
                if !ok {
                    continue;
                }
            }
            if let Some(w) = params.get("wired").and_then(Lit::boolean) {
                if self.wired(s, t, &ends) != w {
                    continue;
                }
            }
            if let Some(c) = params.get("current").and_then(Lit::str) {
                if self.current_of_at(s, t, phase) != c {
                    continue;
                }
            }
            out.push(t);
        }
        dedup(out)
    }

    #[inline(never)]
    fn select_nets(&mut self, s: SceneId, pool: Option<Vec<ObjId>>, params: &BTreeMap<String, Lit>) -> Vec<ObjId> {
        let cands = match &pool {
            None => self.scenes[s].nets.clone(),
            Some(pool) => {
                // a device, terminal or wire in the scope gives the nets it is on (TR11)
                let mut cands = Vec::new();
                for &o in pool {
                    match self.o(o).clone() {
                        ObjData::Net { .. } => cands.push(o),
                        ObjData::Inst { .. } | ObjData::Bundle { .. } => {
                            let b = self.bundle_of(o);
                            for t in self.terms_of(s, b) {
                                cands.extend(self.tnets(s, t));
                            }
                        }
                        ObjData::Term { .. } => cands.extend(self.tnets(s, o)),
                        ObjData::Wire { nets, .. } => cands.extend(nets),
                        ObjData::ScenePin { owner, index } => cands.extend(self.scene_pin_nets(s, owner, index)),
                        _ => {}
                    }
                }
                dedup(cands)
            }
        };
        let lv = self.scenes[s].level;
        let file = &self.doc.levels[lv].file;
        let ports: Vec<String> = self.doc.levels[lv].ports.iter().map(|p| self.doc.net_key_in(lv, p, file)).collect();
        let ends = if params.contains_key("wired") { self.wire_ends(s) } else { HashMap::new() };
        let mut terminals = super::routes::NetTerminals::default();
        let mut out = Vec::new();
        for n in cands {
            let key = match self.o(n) {
                ObjData::Net { key, .. } => key.clone(),
                _ => continue,
            };
            if let Some(name) = params.get("name").and_then(Lit::str) {
                if !name_match(self, lv, name, &key) {
                    continue;
                }
            }
            if let Some(port) = params.get("port").and_then(Lit::boolean) {
                if ports.contains(&key) != port {
                    continue;
                }
            }
            if let Some(g) = params.get("global").and_then(Lit::boolean) {
                if self.doc.is_global(lv, &key) != g {
                    continue;
                }
            }
            if let Some(w) = params.get("wired").and_then(Lit::boolean) {
                if self.routing_net_wired(s, n, &ends, &mut terminals) != w {
                    continue;
                }
            }
            out.push(n);
        }
        out
    }

    #[inline(never)]
    fn select_wires(
        &mut self,
        s: SceneId,
        pool: Option<Vec<ObjId>>,
        params: &BTreeMap<String, Lit>,
        snapshot: bool,
    ) -> Vec<ObjId> {
        let wires: Vec<ObjId> = self
            .selection_drawables(s, snapshot)
            .into_iter()
            .filter(|o| matches!(self.o(*o), ObjData::Wire { .. }))
            .collect();
        let cands: Vec<ObjId> = match &pool {
            None => wires,
            Some(pool) => {
                let ids: HashSet<_> = wires.iter().copied().collect();
                let mut by_net: HashMap<ObjId, Vec<ObjId>> = HashMap::new();
                for wire in wires {
                    if let ObjData::Wire { nets, .. } = self.o(wire) {
                        for net in nets {
                            by_net.entry(*net).or_default().push(wire);
                        }
                    }
                }
                let mut out = Vec::new();
                for object in pool {
                    if ids.contains(object) {
                        out.push(*object);
                    } else if let Some(wires) = by_net.get(object) {
                        out.extend(wires);
                    }
                }
                dedup(out)
            }
        };
        let mut out = Vec::new();
        for w in cands {
            let ObjData::Wire { nets, bus, .. } = self.o(w).clone() else { continue };
            if let Some(net) = params.get("net").and_then(Lit::str) {
                let ok = nets
                    .iter()
                    .any(|n| matches!(self.o(*n), ObjData::Net { key, .. } if name_match(self, self.scenes[s].level, net, key)));
                if !ok {
                    continue;
                }
            }
            if let Some(b) = params.get("bus").and_then(Lit::boolean) {
                if bus != b {
                    continue;
                }
            }
            out.push(w);
        }
        out
    }

    #[inline(never)]
    fn select_labels(
        &mut self,
        s: SceneId,
        pool: Option<Vec<ObjId>>,
        params: &BTreeMap<String, Lit>,
        snapshot: bool,
    ) -> Vec<ObjId> {
        let labels: Vec<ObjId> =
            self.selection_drawables(s, snapshot).into_iter().filter(|o| self.obj_kind(*o) == Some("label")).collect();
        let cands: Vec<ObjId> = match &pool {
            None => labels,
            Some(pool) => {
                let ids: HashSet<_> = labels.iter().copied().collect();
                let mut by_owner: HashMap<ObjId, Vec<ObjId>> = HashMap::new();
                for label in labels {
                    by_owner.entry(self.text_attach(label)).or_default().push(label);
                }
                let mut out = Vec::new();
                for object in pool {
                    if ids.contains(object) {
                        out.push(*object);
                    } else if let Some(labels) = by_owner.get(object) {
                        out.extend(labels);
                    }
                }
                dedup(out)
            }
        };
        let mut out = Vec::new();
        for x in cands {
            if let Some(k) = params.get("key").and_then(Lit::str) {
                let ok = match self.o(x) {
                    ObjData::KeyText { key, .. } => glob(k, key, true),
                    _ => false,
                };
                if !ok {
                    continue;
                }
            }
            out.push(x);
        }
        out
    }

    #[inline(never)]
    fn select_annotations(&mut self, s: SceneId, pool: Option<Vec<ObjId>>, snapshot: bool) -> Vec<ObjId> {
        // the graphics written in the scene, and texts attached to points (13.4, TR3)
        let objs = match pool {
            None => self.selection_drawables(s, snapshot),
            Some(p) => p,
        };
        dedup(objs.into_iter().filter(|o| self.obj_kind(*o) == Some("annotation")).collect())
    }

    pub(crate) fn text_attach(&self, t: ObjId) -> ObjId {
        match self.o(t) {
            ObjData::Text { attach, .. } | ObjData::KeyText { attach, .. } => *attach,
            _ => NOTHING,
        }
    }

    /// SELECT-USAGE looks inward, SELECT-ANCESTOR-USAGE outward (10.1).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn select_usages(
        &mut self,
        s: SceneId,
        sel: ObjId,
        kw: &str,
        pool: Option<Vec<ObjId>>,
        dfn: Option<ObjId>,
        phase: usize,
        ctx: Option<&Ctx>,
        snapshot: bool,
        site: Option<Rc<Ctx>>,
        off: usize,
    ) -> Vec<ObjId> {
        let mut usages: Vec<ObjId> = self.scenes[s]
            .usages
            .clone()
            .into_iter()
            .filter(|a| {
                let u = self.usage(*a);
                !u.in_symbol && !(snapshot && u.generated)
            })
            .collect();
        usages.sort_by_cached_key(|object| self.selection_order_key(s, *object));
        if kw == "SELECT-USAGE" {
            let Some(pool) = pool else {
                return usages.into_iter().filter(|a| dfn.is_none_or(|d| self.usage(*a).definition == d)).collect();
            };
            let mut found = Vec::new();
            let mut seen = HashSet::new();
            let others: Vec<ObjId> =
                pool.iter().filter(|o| !matches!(self.o(**o), ObjData::Usage(_))).copied().collect();
            let mut stack: Vec<ObjId> =
                pool.iter().filter(|o| matches!(self.o(**o), ObjData::Usage(_))).copied().rev().collect();
            // depth-first, in order
            while let Some(u) = stack.pop() {
                if !seen.insert(u) {
                    continue;
                }
                found.push(u);
                for m in self.usage_members(s, u, phase, ctx).into_iter().rev() {
                    if matches!(self.o(m), ObjData::Usage(_)) {
                        stack.push(m);
                    }
                }
            }
            if let (Some(first), Some(site)) = (others.first(), site) {
                if self.scenes[s].hinted.insert(sel) {
                    let l = self.label(*first);
                    self.hint_at(&site, codes::SELECT_USAGE_NOT_USAGE, format!("SELECT-USAGE looks inward and {l} is not a usage, so nothing is selected; to find the usages it is in, use SELECT-ANCESTOR-USAGE (10.1)"), off);
                }
            }
            let ids: HashSet<ObjId> = usages.into_iter().collect();
            return found
                .into_iter()
                .filter(|a| dfn.is_none_or(|d| self.usage(*a).definition == d) && ids.contains(a))
                .collect();
        }
        let pool = pool.unwrap_or_default();
        let ids: HashSet<ObjId> = pool.iter().copied().collect();
        let mut ancestors: HashMap<ObjId, Vec<ObjId>> = HashMap::new();
        for usage in usages {
            if Some(self.usage(usage).definition) != dfn || ids.contains(&usage) {
                continue;
            }
            let members = self.selected_usage_members(s, usage, phase, ctx);
            for member in members.into_iter().collect::<HashSet<_>>() {
                ancestors.entry(member).or_default().push(usage);
            }
        }
        let mut out = Vec::new();
        for member in pool {
            if let Some(usages) = ancestors.get(&member) {
                out.extend(usages);
            }
        }
        dedup(out)
    }

    pub(crate) fn usage_members(&mut self, s: SceneId, u: ObjId, phase: usize, ctx: Option<&Ctx>) -> Vec<ObjId> {
        let roles = self.usage(u).roles.clone();
        let mut out = Vec::new();
        for (_, v) in roles {
            if self.is_set(v) {
                out.extend(self.flatten(s, v, phase, ctx));
            } else {
                out.push(v);
            }
        }
        out
    }

    /// The scene's instances, a bundle once in place of its members, in the order of the first of
    /// them. Taken once per scene ([`Scene::inst_like`]); in debug builds, taken again on each later
    /// call and checked.
    pub(crate) fn inst_like(&mut self, s: SceneId) -> Vec<ObjId> {
        if let Some(objects) = &self.scenes[s].inst_like {
            debug_assert_eq!(**objects, *self.inst_like_now(s), "the instances of the scene changed");
            return objects.to_vec();
        }
        let objects = self.inst_like_now(s);
        self.scenes[s].inst_like = Some(objects.as_slice().into());
        objects
    }

    fn inst_like_now(&self, s: SceneId) -> Vec<ObjId> {
        dedup(self.scenes[s].insts.iter().map(|&i| self.bundle_of(i)).collect())
    }

    pub(crate) fn bundle_of(&self, o: ObjId) -> ObjId {
        self.bundle_field(o).unwrap_or(o)
    }

    pub(super) fn inst_match(&self, o: ObjId, p: &BTreeMap<String, Lit>, owner_only: bool) -> bool {
        let o = match self.o(o) {
            ObjData::Bundle { members, .. } => members[0],
            _ => o,
        };
        if !matches!(self.o(o), ObjData::Inst { .. }) {
            return if owner_only { !["name", "model", "type"].iter().any(|k| p.contains_key(*k)) } else { false };
        }
        let inst = self.inst_of(o);
        if !owner_only && p.get("terminals").and_then(Lit::num).is_some_and(|n| inst.nodes.len() as f64 != n) {
            return false;
        }
        let cs = inst.case_sensitive;
        // name conditions take `*` and compare by the host's case rule (10.1)
        if let Some(n) = p.get("name").and_then(Lit::str) {
            if !glob(n, &inst.name, cs) {
                return false;
            }
        }
        // model: the name in the model position, a `.model` name or a subcircuit name (TR1)
        if let Some(m) = p.get("model").and_then(Lit::str) {
            match &inst.model {
                Some(im) if glob(m, im, cs) => {}
                _ => return false,
            }
        }
        if let Some(t) = p.get("type").and_then(Lit::str) {
            if !self.instance_type_matches(o, t) {
                return false;
            }
        }
        true
    }

    /// The terminals on each net of the scene's instances and bundles, with their owners, in the
    /// order of the owners and of their terminals. Every net of the scene exists before any
    /// selection, so this makes no net; it makes the terminals of every owner, in the order a
    /// selection that goes through the terminals of a net makes them.
    fn terminals_by_net(&mut self, s: SceneId) -> HashMap<ObjId, Vec<(ObjId, ObjId)>> {
        let mut by_net: HashMap<ObjId, Vec<(ObjId, ObjId)>> = HashMap::new();
        for owner in self.inst_like(s) {
            for t in self.terms_of(s, owner) {
                for net in self.tnets_once(s, t) {
                    by_net.entry(net).or_default().push((owner, t));
                }
            }
        }
        by_net
    }

    /// The nets of a terminal, each once, in order.
    pub(super) fn tnets_once(&mut self, s: SceneId, t: ObjId) -> Vec<ObjId> {
        let mut nets = self.tnets(s, t);
        let mut seen = HashSet::new();
        nets.retain(|net| seen.insert(*net));
        nets
    }

    /// The terminals that explicit wires touch, by owner: what `wired` looks among (10.2). A
    /// rewritten wire touches the points of its latest rewrite (13.1), as fixed in
    /// step 3, before the geometry phase finds whether it holds (8.2).
    pub(crate) fn wire_ends(&self, s: SceneId) -> HashMap<ObjId, Vec<ObjId>> {
        let mut ends: HashMap<ObjId, Vec<ObjId>> = HashMap::new();
        for &w in &self.scenes[s].wires {
            if !matches!(self.o(w), ObjData::Wire { generated: false, .. }) {
                continue;
            }
            let Some(shape) = self.wire_shape_of(s, w, false) else { continue };
            for q in shape.points {
                if let ObjData::Term { owner, .. } | ObjData::ScenePin { owner, .. } = self.o(self.scene_value(q)) {
                    ends.entry(*owner).or_default().push(q);
                }
            }
        }
        ends
    }

    /// 10.2: a terminal is wired when an explicit wire touches it (or its bus pin). `ends` is what
    /// `wire_ends` gives while the wires stay as they are.
    pub(crate) fn wired(&mut self, s: SceneId, t: ObjId, ends: &HashMap<ObjId, Vec<ObjId>>) -> bool {
        let (ObjData::Term { owner, .. } | ObjData::ScenePin { owner, .. }) = *self.o(self.scene_value(t)) else {
            return false;
        };
        for &q in ends.get(&owner).into_iter().flatten() {
            if self.same_pin(s, q, t) {
                return true;
            }
        }
        false
    }

    fn same_pin(&mut self, s: SceneId, a: ObjId, b: ObjId) -> bool {
        if a == b {
            return true;
        }
        let key = |this: &mut Self, object| {
            let object = this.scene_value(object);
            match this.o(object).clone() {
                ObjData::ScenePin { owner, index } => Some((owner, index)),
                ObjData::Term { owner, .. } => this.pin_for(s, owner, object).map(|index| (owner, index)),
                _ => None,
            }
        };
        match (key(self, a), key(self, b)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    pub(crate) fn has_pin(&mut self, s: SceneId, t: ObjId) -> bool {
        let t = self.scene_value(t);
        if let ObjData::ScenePin { owner, index } = *self.o(t) {
            return !self.is_failed(owner)
                && self.scenes[s]
                    .symbol
                    .get(&owner)
                    .is_some_and(|symbol| self.symbol(*symbol).pins.get(index).is_some());
        }
        let ObjData::Term { owner, .. } = self.o(t).clone() else { return false };
        self.pin_for(s, owner, t).is_some()
    }

    /// The index of the pin of `owner`'s symbol that draws terminal `t`.
    pub(crate) fn pin_for(&mut self, s: SceneId, owner: ObjId, t: ObjId) -> Option<usize> {
        let pins = self.pins_for(s, owner, t);
        self.drawing_pin(s, owner, &pins)
    }

    /// [`Self::pin_for`] of a terminal of `owner` whose [`Self::pins_for`] are `pins`.
    pub(crate) fn drawing_pin(&self, s: SceneId, owner: ObjId, pins: &[usize]) -> Option<usize> {
        let sym = *self.scenes[s].symbol.get(&owner)?;
        if self.symbol(sym).independent_pins {
            pins.last().copied()
        } else {
            pins.first().copied()
        }
    }

    /// Each terminal of `owner` ([`Self::terms_of`]) with its [`Self::pins_for`], the terminals
    /// taken once for them all.
    pub(crate) fn terminal_pins(&mut self, s: SceneId, owner: ObjId) -> Vec<(ObjId, Vec<usize>)> {
        let terms = self.owner_terms(s, owner);
        let objects: Vec<_> = terms.iter().map(|(idx, name)| self.term_obj(s, owner, *idx, name.clone())).collect();
        let sym = self.scenes[s].symbol.get(&owner).copied();
        let pins = sym.map_or_else(|| vec![Vec::new(); terms.len()], |sym| self.pins_by_terminal(sym, owner, &terms));
        objects.into_iter().zip(pins).collect()
    }

    /// All pins bound to a terminal, in declaration order (9.2.4); of a symbol whose pins are not
    /// independent, only the first.
    pub(crate) fn pins_for(&mut self, s: SceneId, owner: ObjId, t: ObjId) -> Vec<usize> {
        let Some(&sym) = self.scenes[s].symbol.get(&owner) else { return Vec::new() };
        let ObjData::Term { index, .. } = *self.o(t) else { return Vec::new() };
        let terms = self.owner_terms(s, owner);
        self.pins_bound(sym, owner, &terms, index)
    }

    /// [`Self::pins_for`] of the terminal numbered `index` of `owner`, whose terminals are `terms`
    /// and whose symbol is `sym`: taken once, they serve each terminal of the owner.
    pub(crate) fn pins_bound(
        &self,
        sym: ObjId,
        owner: ObjId,
        terms: &[(u32, Option<String>)],
        index: u32,
    ) -> Vec<usize> {
        let cs = self.host_case(owner);
        let independent = self.symbol(sym).independent_pins;
        let by_number = !independent || !matches!(self.o(owner), ObjData::Usage(_));
        // the names of the terminal, taken once rather than for each key of each pin
        let names: Vec<&str> =
            terms.iter().filter(|(idx, _)| *idx == index).filter_map(|(_, tn)| tn.as_deref()).collect();
        let mut bound = Vec::new();
        for (k, pin) in self.symbol(sym).pins.iter().enumerate() {
            let matches = pin.terms.iter().any(|key| match key {
                TermKey::Num(n) => by_number && *n == index,
                TermKey::Name(name) => names.iter().any(|tn| {
                    #[cfg(test)]
                    super::scene_pins::tests::TERMINAL_NAMES_COMPARED.with(|count| count.set(count.get() + 1));
                    if cs {
                        *tn == name.as_str()
                    } else {
                        tn.eq_ignore_ascii_case(name)
                    }
                }),
            });
            if matches {
                bound.push(k);
                if !independent {
                    break;
                }
            }
        }
        #[cfg(debug_assertions)]
        debug_assert_eq!(bound, self.pins_bound_scan(sym, owner, terms, index));
        bound
    }

    /// [`Self::pins_bound`] as it scanned every terminal for each key of each pin: what the
    /// faster ways of binding are checked against in debug builds.
    #[cfg(debug_assertions)]
    fn pins_bound_scan(&self, sym: ObjId, owner: ObjId, terms: &[(u32, Option<String>)], index: u32) -> Vec<usize> {
        let cs = self.host_case(owner);
        let independent = self.symbol(sym).independent_pins;
        let by_number = !independent || !matches!(self.o(owner), ObjData::Usage(_));
        let mut bound = Vec::new();
        for (k, pin) in self.symbol(sym).pins.iter().enumerate() {
            let matches = pin.terms.iter().any(|key| match key {
                TermKey::Num(n) => by_number && *n == index,
                TermKey::Name(name) => terms.iter().any(|(idx, tn)| {
                    *idx == index
                        && tn.as_ref().is_some_and(|tn| if cs { tn == name } else { tn.eq_ignore_ascii_case(name) })
                }),
            });
            if matches {
                bound.push(k);
                if !independent {
                    break;
                }
            }
        }
        bound
    }

    /// [`Self::pins_bound`] of each of `terms`, in their order, taken in one pass over the symbol's
    /// pins: the terminals are found by number and by name through an index, so that an owner with
    /// many terminals does not scan them all for each pin (9.2.4).
    pub(crate) fn pins_by_terminal(
        &self,
        sym: ObjId,
        owner: ObjId,
        terms: &[(u32, Option<String>)],
    ) -> Vec<Vec<usize>> {
        let cs = self.host_case(owner);
        let symbol = self.symbol(sym);
        let independent = symbol.independent_pins;
        let by_number = !independent || !matches!(self.o(owner), ObjData::Usage(_));
        let fold = |name: &str| if cs { name.to_string() } else { name.to_ascii_lowercase() };
        // the terminals of each number, and the numbers of each name
        let mut at_number: HashMap<u32, Vec<usize>> = HashMap::new();
        let mut numbers: HashMap<String, Vec<u32>> = HashMap::new();
        for (at, (number, name)) in terms.iter().enumerate() {
            at_number.entry(*number).or_default().push(at);
            if let Some(name) = name {
                numbers.entry(fold(name)).or_default().push(*number);
            }
        }
        let mut bound = vec![Vec::new(); terms.len()];
        let mut hit: Vec<usize> = Vec::new();
        for (k, pin) in symbol.pins.iter().enumerate() {
            hit.clear();
            for key in &pin.terms {
                match key {
                    TermKey::Num(n) if by_number => hit.extend(at_number.get(n).into_iter().flatten()),
                    TermKey::Num(_) => {}
                    TermKey::Name(name) => {
                        #[cfg(test)]
                        super::scene_pins::tests::TERMINAL_NAMES_COMPARED.with(|count| count.set(count.get() + 1));
                        for number in numbers.get(&fold(name)).into_iter().flatten() {
                            hit.extend(at_number.get(number).into_iter().flatten());
                        }
                    }
                }
            }
            hit.sort_unstable();
            hit.dedup();
            for &at in &hit {
                // of a symbol whose pins are not independent, a terminal takes its first pin only
                if independent || bound[at].is_empty() {
                    bound[at].push(k);
                }
            }
        }
        #[cfg(debug_assertions)]
        for (at, (number, _)) in terms.iter().enumerate() {
            debug_assert_eq!(bound[at], self.pins_bound_scan(sym, owner, terms, *number));
        }
        bound
    }

    pub(crate) fn obj_kind(&self, o: ObjId) -> Option<&'static str> {
        match self.o(o) {
            ObjData::NamedSubobject { resolved: Some(value), .. } => self.obj_kind(*value),
            ObjData::ScenePin { .. } => Some("pin"),
            ObjData::Inst { .. } | ObjData::Bundle { .. } => Some("instance"),
            ObjData::Usage(_) => Some("usage"),
            ObjData::Wire { .. } => Some("wire"),
            ObjData::Prim { .. } | ObjData::Annotation(_) => Some("annotation"),
            ObjData::Text { attach, .. } | ObjData::KeyText { attach, .. } => {
                if matches!(self.o(*attach), ObjData::Point { .. } | ObjData::Pos { .. }) {
                    Some("annotation")
                } else {
                    Some("label")
                }
            }
            _ => None,
        }
    }

    /// What a selection may take in scene `s`, in the order of selection; with `snapshot`, only
    /// what is there before generation (10.5).
    pub(super) fn selection_drawables(&mut self, s: SceneId, snapshot: bool) -> Vec<ObjId> {
        let mut objects = self.drawables(s, false);
        if snapshot {
            objects.retain(|object| self.in_generation_snapshot(s, *object));
        }
        objects.sort_by_cached_key(|object| self.selection_order_key(s, *object));
        objects
    }

    pub(super) fn in_generation_snapshot(&self, s: SceneId, object: ObjId) -> bool {
        if let Some(phase) = self.scenes[s].created_phase.get(&object) {
            return *phase < 5;
        }
        match self.o(object) {
            ObjData::Term { owner, .. } | ObjData::ScenePin { owner, .. } => self.in_generation_snapshot(s, *owner),
            ObjData::Pos { parent } | ObjData::NamedSubobject { parent, .. } => self.in_generation_snapshot(s, *parent),
            _ => !self.made_by_rule(s, object),
        }
    }

    fn selection_order_key(&self, s: SceneId, object: ObjId) -> (usize, Pos) {
        let scene = &self.scenes[s];
        if let Some((owner, index)) = scene.symbol_text_order.get(&object) {
            let (_, mut key) = self.selection_order_key(s, *owner);
            key.push(PosElem::Int(*index as i64));
            return (scene.created_phase[&object], key);
        }
        match self.o(object) {
            ObjData::Inst { .. } => (0, pos(&[0, self.inst_of(object).order as i64])),
            ObjData::Bundle { members, .. } => (0, pos(&[0, self.inst_of(members[0]).order as i64])),
            _ => {
                let mut key = pos(&[1]);
                key.extend(scene.created_order.get(&object).into_iter().flatten().cloned());
                (scene.created_phase.get(&object).copied().unwrap_or(3), key)
            }
        }
    }

    pub(crate) fn drawables(&mut self, s: SceneId, snapshot: bool) -> Vec<ObjId> {
        let mut out = self.inst_like(s);
        let sc = &self.scenes[s];
        for &a in &sc.usages {
            let u = self.usage(a);
            if !u.in_symbol && !(snapshot && u.generated) {
                out.push(a);
            }
        }
        out.extend(sc.wires.iter().copied());
        out.extend(sc.prims.iter().copied());
        for &t in &sc.texts {
            if !(snapshot && self.is_generated(t)) {
                out.push(t);
            }
        }
        out.retain(|object| !self.is_failed(*object));
        out
    }

    pub(crate) fn diag_fact(
        &mut self,
        sev: crate::diag::Severity,
        code: crate::diag::Code,
        f: &Fact,
        msg: String,
    ) -> Option<DiagId> {
        let c = f.ctx.clone()?;
        if sev == crate::diag::Severity::Error {
            self.note_failed_at(c.rec, f.off, false);
        }
        let loc = self.rec_loc(c.rec, f.off);
        // shown like the document's own, as the later phases' diagnostics are (7.6)
        Some(self.sink.add(
            sev,
            code,
            msg,
            loc,
            crate::diag::Extra { cause: None, origin: c.origin.to_string(), in_package: String::new() },
        ))
    }
}
