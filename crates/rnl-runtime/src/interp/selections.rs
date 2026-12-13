//! Circuit and drawing selections (10.1).

use std::collections::{BTreeMap, HashMap, HashSet};

use crate::host::glob;

use super::ctx::Ctx;
use super::obj::*;
use super::scene::name_match;
use super::Interp;

impl Interp<'_> {
    pub(super) fn writes_selection(&self, member: &crate::syntax::Member, ctx: &Ctx) -> bool {
        member.segments.iter().any(|segment| {
            if let Some(call) = &segment.call {
                let keyword = self.kw(&call.kw, ctx.text);
                if keyword.starts_with("SELECT-") {
                    return true;
                }
                if matches!(keyword.as_str(), "DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE" | "USE-PACKAGE") {
                    return false;
                }
            }
            segment.args.iter().any(|arg| match &arg.obj {
                crate::syntax::ObjExpr::Set(set) => set.members.iter().any(|member| self.writes_selection(member, ctx)),
                _ => false,
            })
        })
    }

    /// A recursive selection written anywhere in a pipe reaches the lower levels for the
    /// whole statement; a later SELECT-PIN must not narrow that reach to its own level (10.1).
    pub(super) fn writes_recursive_selection(&self, member: &crate::syntax::Member, ctx: &Ctx) -> bool {
        use crate::syntax::{ObjExpr, Value};
        member.segments.iter().any(|segment| {
            if let Some(call) = &segment.call {
                let keyword = self.kw(&call.kw, ctx.text);
                if keyword.starts_with("SELECT-")
                    && call.params.as_ref().is_some_and(|params| {
                        params.named.iter().any(|param| {
                            let name = if param.quoted { param.name.clone() } else { self.word(&param.name, ctx.text) };
                            name == "recursive"
                                && match &param.value {
                                    Value::Bool(value) => *value,
                                    Value::Word(word) => self.word(word, ctx.text) == "true",
                                    Value::Hole(name) => ctx.frame.as_ref().is_some_and(|frame| {
                                        frame
                                            .borrow()
                                            .param(name)
                                            .and_then(|value| value.as_ref())
                                            .and_then(Lit::boolean)
                                            == Some(true)
                                    }),
                                    _ => false,
                                }
                        })
                    })
                {
                    return true;
                }
                // An encapsulated body is another statement scope (5.4, 9.4).
                if matches!(keyword.as_str(), "DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE" | "USE-PACKAGE") {
                    return false;
                }
            }
            segment.args.iter().any(|arg| match &arg.obj {
                ObjExpr::Set(set) => set.members.iter().any(|member| self.writes_recursive_selection(member, ctx)),
                _ => false,
            })
        })
    }

    /// A symbol queue cannot read the result of assigning symbols, even through named sets.
    pub(super) fn symbol_selection_dependency(&mut self, object: ObjId) -> bool {
        #[derive(Clone, PartialEq, Eq, Hash)]
        struct Scope {
            keyword: String,
            role: Option<String>,
            unit: UnitId,
        }
        fn visit(
            it: &mut Interp<'_>,
            object: ObjId,
            scope: Option<Scope>,
            seen: &mut HashSet<(ObjId, Option<Scope>)>,
        ) -> bool {
            #[cfg(test)]
            tests::SYMBOL_DEPENDENCY_STEPS.with(|count| count.set(count.get() + 1));
            if !seen.insert((object, scope.clone())) {
                return false;
            }
            if let Some(input) = it.role_inputs.get(&object).cloned() {
                if scope.is_some()
                    && matches!(it.o(input.source), ObjData::Term { .. })
                    && !input.kinds.iter().any(|kind| kind == it.kind_of(input.source))
                    && input.kinds.iter().any(|kind| matches!(kind.as_str(), "pin" | "point"))
                {
                    return true;
                }
                return visit(it, input.source, scope, seen);
            }
            if let ObjData::Set(set) = it.o(object) {
                // Borrowed, not cloned: a set edited in every scene holds an edit per scene. Its
                // edits are walked by source, each once: a source walked again in this walk is
                // in `seen` and gives false, so the answer is the same.
                debug_assert_eq!(set.mod_sources, {
                    let mut once = Vec::new();
                    for m in &set.mods {
                        if !once.contains(&m.source) {
                            once.push(m.source);
                        }
                    }
                    once
                });
                let select = match &set.kind {
                    SetKind::Select { keyword, scope: selected_scope, params, writer, .. } => Some((
                        keyword.clone(),
                        *selected_scope,
                        params.get("role").and_then(Lit::str).map(String::from),
                        match params.get("role") {
                            Some(Lit::Str(s)) => s.unit.unwrap_or(*writer),
                            _ => *writer,
                        },
                        keyword == "SELECT-PIN" || params.contains_key("symbol") || params.contains_key("drawn"),
                    )),
                    _ => None,
                };
                let union = match &set.kind {
                    SetKind::Union { source } => Some(*source),
                    _ => None,
                };
                let blocked = match (select, union) {
                    (Some((keyword, selected_scope, role, unit, pins)), _) => {
                        pins || visit(it, selected_scope, Some(Scope { keyword, role, unit }), seen)
                    }
                    (None, Some(source)) => visit(it, source, scope.clone(), seen),
                    _ => false,
                };
                if blocked {
                    return true;
                }
                // the members, then the sources of the edits, read one at a time: nothing here
                // edits a set
                let member = |it: &Interp<'_>, i: usize| match it.o(object) {
                    ObjData::Set(set) => set.items.get(i).map(|(item, _)| *item),
                    _ => None,
                };
                let mut i = 0;
                while let Some(item) = member(it, i) {
                    if visit(it, item, scope.clone(), seen) {
                        return true;
                    }
                    i += 1;
                }
                let source = |it: &Interp<'_>, i: usize| match it.o(object) {
                    ObjData::Set(set) => set.mod_sources.get(i).copied(),
                    _ => None,
                };
                let mut i = 0;
                while let Some(source) = source(it, i) {
                    if visit(it, source, scope.clone(), seen) {
                        return true;
                    }
                    i += 1;
                }
                return false;
            }
            match it.o(object).clone() {
                ObjData::NamedSubobject { .. } | ObjData::ScenePin { .. } if scope.is_some() => true,
                ObjData::Pos { parent } if scope.is_some() => {
                    matches!(it.o(parent), ObjData::Term { .. } | ObjData::ScenePin { .. })
                        || (matches!(it.o(parent), ObjData::NamedSubobject { .. } | ObjData::Pos { .. })
                            || it.role_inputs.contains_key(&parent))
                            && visit(it, parent, scope, seen)
                }
                ObjData::Usage(usage) => {
                    let Some(mut scope) = scope else { return false };
                    if matches!(scope.keyword.as_str(), "SELECT-USAGE" | "SELECT-ANCESTOR-USAGE") {
                        return false;
                    }
                    let want = scope.role.take().map(|role| {
                        if usage.role(&role).is_some() {
                            role
                        } else {
                            it.scoped_for(scope.unit, usage.definition)
                                .iter()
                                .find(|(alias, _)| alias == &role)
                                .map(|(_, name)| name.clone())
                                .unwrap_or(role)
                        }
                    });
                    usage
                        .roles
                        .iter()
                        .filter(|(name, _)| want.as_ref().is_none_or(|want| want == name))
                        .any(|(_, filler)| visit(it, *filler, Some(scope.clone()), seen))
                }
                _ => false,
            }
        }
        visit(self, object, None, &mut HashSet::new())
    }

    pub(super) fn check_symbol_selection(
        &mut self,
        scene: SceneId,
        object: ObjId,
        ctx: &Ctx,
        off: usize,
    ) -> super::eval::R<()> {
        if !self.symbol_selection_dependency(object) {
            return Ok(());
        }
        let first = self.scenes[scene].bad_symbol_selections.insert((ctx.rec, off));
        if first {
            self.fail(ctx, crate::diag::codes::SELECT_SYMBOL_DEPENDENCY,
                "a selection of SET-SYMBOL depends on symbols; SELECT-PIN, symbol=, drawn= and scopes through pins cannot be used in the symbol queue (8.2, 10.1)", off)
        } else {
            Err(super::eval::Stop::Fail(None))
        }
    }

    pub(crate) fn object_drawn(&self, scene: SceneId, object: ObjId) -> bool {
        !self.is_failed(object) && self.scenes[scene].symbol.contains_key(&object)
    }

    pub(crate) fn symbol_matches(&self, scene: SceneId, object: ObjId, pattern: &str) -> bool {
        self.object_drawn(scene, object)
            && self.scenes[scene].symbol_names.get(&object).is_some_and(|name| glob(pattern, name, true))
    }

    pub(super) fn selection_symbol_matches(
        &self,
        scene: SceneId,
        object: ObjId,
        params: &BTreeMap<String, Lit>,
    ) -> bool {
        params.get("drawn").and_then(Lit::boolean).is_none_or(|want| self.object_drawn(scene, object) == want)
            && params.get("symbol").and_then(Lit::str).is_none_or(|pattern| self.symbol_matches(scene, object, pattern))
    }

    fn owner_pins(&mut self, scene: SceneId, owner: ObjId) -> Vec<ObjId> {
        if !self.object_drawn(scene, owner) {
            return Vec::new();
        }
        let symbol = self.scenes[scene].symbol[&owner];
        (0..self.symbol(symbol).pins.len()).map(|index| self.scene_pin_object(scene, owner, index)).collect()
    }

    pub(super) fn selection_value(&mut self, object: ObjId, phase: usize) -> ObjId {
        if phase >= 5 && self.role_inputs.get(&object).is_some_and(|input| !input.collection) {
            self.resolve_role_input(object);
        }
        self.scene_value(object)
    }

    /// Ancestors compare the same post-symbol role values as their selection scope (10.1).
    /// This consumer walk never rewrites the handles used by earlier creation or set edits.
    pub(super) fn selected_usage_members(
        &mut self,
        scene: SceneId,
        usage: ObjId,
        phase: usize,
        ctx: Option<&Ctx>,
    ) -> Vec<ObjId> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack = vec![usage];
        while let Some(object) = stack.pop() {
            let object = if phase >= 5 { self.selection_value(object, phase) } else { self.written_input(object) };
            if self.is_failed(object) || !seen.insert(object) {
                continue;
            }
            if self.is_set(object) {
                for input in self.scene_input_members_at(scene, object, phase, ctx) {
                    if !input.dependencies.iter().any(|dependency| self.is_failed(*dependency)) {
                        stack.push(input.object);
                    }
                }
            } else {
                if object != usage {
                    out.push(object);
                }
                if let ObjData::Usage(member) = self.o(object).clone() {
                    for (_, filler) in member.roles {
                        for input in self.scene_input_members_at(scene, filler, phase, ctx) {
                            if !input.dependencies.iter().any(|dependency| self.is_failed(*dependency)) {
                                stack.push(input.object);
                            }
                        }
                    }
                }
            }
        }
        out
    }

    /// Scope usages contribute role members of the requested kind, never another scope step.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    pub(super) fn walk_selection_usages(
        &mut self,
        scene: SceneId,
        pool: &[ObjId],
        role: Option<&Lit>,
        writer: UnitId,
        phase: usize,
        ctx: Option<&Ctx>,
        keyword: &str,
    ) -> Vec<ObjId> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut stack: Vec<_> = pool.iter().rev().map(|object| (*object, true)).collect();
        let unit = match role {
            Some(Lit::Str(value)) => value.unit.unwrap_or(writer),
            _ => writer,
        };
        while let Some((object, top)) = stack.pop() {
            let object = self.selection_value(object, phase);
            if self.is_set(object) {
                let members = self.scene_input_members_at(scene, object, phase, ctx);
                stack.extend(members.into_iter().rev().map(|member| (member.object, top)));
                continue;
            }
            if self.is_failed(object) {
                continue;
            }
            if let ObjData::Usage(usage) = self.o(object).clone() {
                if top && keyword == "SELECT-PIN" && role.is_none() && self.object_drawn(scene, object) {
                    for pin in self.owner_pins(scene, object) {
                        out.push(pin);
                    }
                    continue;
                }
                if !seen.insert((object, top)) {
                    continue;
                }
                // a usage in the scope is an object too: SELECT-LABEL takes the labels attached to it,
                // those its symbol draws, as well as what its roles give (10.1, 13.3)
                if top && keyword == "SELECT-LABEL" && role.is_none() {
                    out.push(object);
                }
                let want = if top {
                    role.and_then(Lit::str).map(|name| {
                        if usage.role(name).is_some() {
                            name.to_string()
                        } else {
                            self.scoped_for(unit, usage.definition)
                                .iter()
                                .find(|(alias, _)| alias == name)
                                .map(|(_, original)| original.clone())
                                .unwrap_or_else(|| name.to_string())
                        }
                    })
                } else {
                    None
                };
                let mut children = Vec::new();
                for (name, filler) in usage.roles {
                    if want.as_ref().is_some_and(|want| want != &name) {
                        continue;
                    }
                    for input in self.scene_input_members_at(scene, filler, phase, ctx) {
                        if !input.dependencies.iter().any(|dependency| self.is_failed(*dependency)) {
                            children.push((input.object, false));
                        }
                    }
                }
                stack.extend(children.into_iter().rev());
            } else if top
                || match keyword {
                    "SELECT-INSTANCE" => self.obj_kind(object) == Some("instance"),
                    "SELECT-TERMINAL" => matches!(self.o(object), ObjData::Term { .. }),
                    "SELECT-NET" => matches!(self.o(object), ObjData::Net { .. }),
                    "SELECT-PIN" => self.obj_kind(object) == Some("pin"),
                    "SELECT-WIRE" => self.obj_kind(object) == Some("wire"),
                    "SELECT-LABEL" => self.obj_kind(object) == Some("label"),
                    "SELECT-ANNOTATION" => self.obj_kind(object) == Some("annotation"),
                    _ => false,
                }
            {
                // Decide for this occurrence: the same object can occur later as a direct
                // scope, without making this role member take an extra step (10.1, 10.3).
                out.push(object);
            }
        }
        out
    }

    pub(super) fn selected_pin_terminals(&mut self, scene: SceneId, owner: ObjId, index: usize) -> Vec<ObjId> {
        if !matches!(self.o(owner), ObjData::Inst { .. } | ObjData::Bundle { .. }) {
            return Vec::new();
        }
        self.terminal_pins(scene, owner)
            .into_iter()
            .filter(|(_, pins)| pins.contains(&index))
            .map(|(terminal, _)| terminal)
            .collect()
    }

    /// Each net with the pins of `pins` on it, in their order; a pin on two nets is under both.
    fn pins_by_net(&mut self, scene: SceneId, pins: &[ObjId]) -> HashMap<ObjId, Vec<ObjId>> {
        let mut by_net: HashMap<ObjId, Vec<ObjId>> = HashMap::new();
        for &pin in pins {
            let ObjData::ScenePin { owner, index } = *self.o(pin) else { continue };
            let mut nets = self.scene_pin_nets(scene, owner, index);
            nets.sort_unstable();
            nets.dedup();
            for net in nets {
                by_net.entry(net).or_default().push(pin);
            }
        }
        by_net
    }

    #[inline(never)]
    pub(super) fn select_pins(
        &mut self,
        scene: SceneId,
        pool: Option<Vec<ObjId>>,
        params: &BTreeMap<String, Lit>,
        snapshot: bool,
    ) -> Vec<ObjId> {
        // The pins of every drawable object of the level, in the order of selection: taken only
        // when they are needed, for no pool or a net in it. Sorting the drawables is the larger
        // part of a selection, and a pool of usages or instances, as each stub's selection of its
        // pin has, needs none of it.
        let needs_all =
            pool.as_ref().is_none_or(|pool| pool.iter().any(|object| matches!(self.o(*object), ObjData::Net { .. })));
        let mut all = Vec::new();
        if needs_all {
            for owner in self.selection_drawables(scene, snapshot) {
                all.extend(self.owner_pins(scene, owner));
            }
        }
        #[cfg(test)]
        tests::LEVEL_PINS_TAKEN.with(|count| count.set(count.get() + all.len()));
        let mut candidates = Vec::new();
        if let Some(pool) = pool {
            // The pins of each net, in the order of `all`, found once for the whole pool: a pool
            // of every net would otherwise ask every pin for its nets once per net.
            let mut net_pins: Option<HashMap<ObjId, Vec<ObjId>>> = None;
            for object in pool {
                match self.o(object).clone() {
                    ObjData::ScenePin { .. } => candidates.push(object),
                    ObjData::Inst { .. } | ObjData::Bundle { .. } => {
                        let owner = self.bundle_of(object);
                        candidates.extend(self.owner_pins(scene, owner));
                    }
                    ObjData::Term { owner, .. } if self.object_drawn(scene, owner) => {
                        for index in self.pins_for(scene, owner, object) {
                            candidates.push(self.scene_pin_object(scene, owner, index));
                        }
                    }
                    ObjData::Net { .. } => {
                        let net_pins = match net_pins {
                            Some(ref net_pins) => net_pins,
                            None => net_pins.insert(self.pins_by_net(scene, &all)),
                        };
                        candidates.extend(net_pins.get(&object).into_iter().flatten().copied());
                    }
                    _ => {}
                }
            }
        } else {
            candidates = all;
        }
        let ends = if params.contains_key("wired") { self.wire_ends(scene) } else { Default::default() };
        let mut seen = HashSet::new();
        candidates
            .into_iter()
            .filter(|pin| {
                if !seen.insert(*pin) {
                    return false;
                }
                let ObjData::ScenePin { owner, index } = *self.o(*pin) else { return false };
                if !self.object_drawn(scene, owner) || !self.inst_match(owner, params, true) {
                    return false;
                }
                if let Some(want) = params.get("terminal") {
                    // a string of digits is the terminal number (6.4)
                    let want = &super::terminal_maps::terminal_value(want);
                    let matched = if let ObjData::Usage(_) = self.o(owner) {
                        let symbol = self.scenes[scene].symbol[&owner];
                        self.symbol(symbol).pins[index].terms.iter().any(|term| match (term, want) {
                            (TermKey::Name(name), Lit::Str(want)) => name == want.as_str(),
                            _ => false,
                        })
                    } else {
                        self.selected_pin_terminals(scene, owner, index).iter().any(|terminal| {
                            let ObjData::Term { index, name, .. } = self.o(*terminal) else { return false };
                            match want {
                                Lit::Num(want) => *index as f64 == *want,
                                Lit::Str(want) => name.as_ref().is_some_and(|name| {
                                    if self.host_case(owner) {
                                        name == want.as_str()
                                    } else {
                                        name.eq_ignore_ascii_case(want.as_str())
                                    }
                                }),
                                _ => false,
                            }
                        })
                    };
                    if !matched {
                        return false;
                    }
                }
                if let Some(pattern) = params.get("net").and_then(Lit::str) {
                    let matched = self.scene_pin_nets(scene, owner, index).iter().any(|net| match self.o(*net) {
                        ObjData::Net { key, .. } => name_match(self, self.scenes[scene].level, pattern, key),
                        _ => false,
                    });
                    if !matched {
                        return false;
                    }
                }
                params
                    .get("wired")
                    .and_then(Lit::boolean)
                    .is_none_or(|want| (self.wired(scene, *pin, &ends) || self.routing_pin_wired(scene, *pin)) == want)
            })
            .collect()
    }
}

#[cfg(test)]
pub(super) mod tests {
    use std::cell::Cell;

    use crate::diag::{Severity, Sink};
    use crate::host::{Dialect, HostDocument, Instance, Level, LevelKind};
    use crate::records::{package_lines, scan_run};
    use crate::source::MemoryProvider;
    use crate::{interpret, Options};

    thread_local! {
        /// How many pins SELECT-PIN took from every drawable object of the level, on this thread.
        pub(in crate::interp) static LEVEL_PINS_TAKEN: Cell<usize> = const { Cell::new(0) };
        /// How many objects the check of a selection of SET-SYMBOL went to, on this thread.
        pub(in crate::interp) static SYMBOL_DEPENDENCY_STEPS: Cell<usize> = const { Cell::new(0) };
    }

    /// The pins of the whole level that SELECT-PIN takes while a level of `n` instances of five
    /// terminals is read with `rule`, which attaches a definition to the pins it selects.
    fn level_pins_taken(n: usize, selection: &str) -> usize {
        let mut sink = Sink::new();
        let mut main = Level::new(LevelKind::File, "row.sp", "row.sp", "row.sp");
        main.circuit = true;
        for k in 0..n {
            main.instances.push(Instance {
                name: format!("X{}", k + 1),
                letter: Some('X'),
                nodes: vec![format!("n{k}"), format!("n{}", k + 1), format!("n{}", k + 2), "vdd".into(), "vss".into()],
                file: "row.sp".into(),
                line: k as u32 + 1,
                order: k,
                default_terminals: Some(["a", "b", "y", "vdd", "vss"].map(String::from).to_vec()),
                ..Instance::default()
            });
        }
        let records = format!(
            "@RNL(type=\"header\") {{ @VERSION(\"0.4\")}}\n@RNL {{\n  $TP = @DEFINE(roles=[[\"t\", [\"net\", \"terminal\"]]]) {{}};\n  %pins = {selection};\n  $TP @ATTACH %pins\n}}"
        );
        main.records = scan_run(&package_lines(&records), "row.sp", &mut sink);
        let dialect = Dialect { name: "spice".into(), case_sensitive: false, ground_aliases: vec![] };
        LEVEL_PINS_TAKEN.with(|count| count.set(0));
        let read = interpret(
            HostDocument::new(main, dialect),
            &MemoryProvider::new(),
            &Options { std: false, ..Options::default() },
            sink,
        );
        let errors: Vec<_> = read.sink.all().iter().filter(|d| d.severity == Severity::Error).collect();
        assert!(errors.is_empty(), "{errors:?}");
        LEVEL_PINS_TAKEN.with(Cell::get)
    }

    fn resistor(name: &str, a: &str, b: &str, order: usize) -> Instance {
        Instance {
            name: name.into(),
            letter: Some('R'),
            nodes: vec![a.into(), b.into()],
            value: Some("1k".into()),
            file: "cells.sp".into(),
            line: 1,
            order,
            default_terminals: Some(vec!["p".into(), "n".into()]),
            ..Instance::default()
        }
    }

    /// The steps of the checks of the selections of SET-SYMBOL while a main file with `n`
    /// subcircuits of two resistors is read, whose rules, as the standard package's do, edit the
    /// selection that SET-SYMBOL takes in every level: the selection then holds an edit of each
    /// level read so far.
    fn symbol_dependency_steps(n: usize) -> usize {
        let mut sink = Sink::new();
        let mut main = Level::new(LevelKind::File, "cells.sp", "cells.sp", "cells.sp");
        main.circuit = true;
        main.instances.push(resistor("R1", "n1", "n2", 0));
        for k in 0..n {
            main.instances.push(Instance {
                name: format!("X{k}"),
                letter: Some('X'),
                nodes: vec![format!("a{k}"), format!("b{k}")],
                model: Some(format!("cell{k}")),
                file: "cells.sp".into(),
                line: 2,
                order: k + 1,
                is_subckt: true,
                ..Instance::default()
            });
        }
        let records = r#"@RNL(type="header") { @VERSION("0.4")}
@RNL {
  $BAR = @DEFINE-SYMBOL { (0, 2) @PIN(terminal="p", direction="up"); (0, -2) @PIN(terminal="n", direction="down"); @LINE {(0, 2) (0, -2)} };
  %rs = # @SELECT-INSTANCE(name="R*", recursive=true);
  # @SELECT-INSTANCE(name="R2", recursive=true) => @REMOVE-FROM %rs;
  %rs @SET-SYMBOL $BAR
}"#;
        main.records = scan_run(&package_lines(records), "cells.sp", &mut sink);
        let dialect = Dialect { name: "spice".into(), case_sensitive: false, ground_aliases: vec![] };
        let mut doc = HostDocument::new(main, dialect);
        for k in 0..n {
            let name = format!("cell{k}");
            let mut level = Level::new(LevelKind::Subckt, &name, "cells.sp", "cells.sp");
            level.circuit = true;
            level.ports = vec!["a".into(), "b".into()];
            level.instances.push(resistor("R1", "a", "m", 0));
            level.instances.push(resistor("R2", "m", "b", 1));
            let id = doc.add_level(level, Some(0));
            doc.subckts.insert(doc.key(&name), id);
        }
        SYMBOL_DEPENDENCY_STEPS.with(|count| count.set(0));
        let read = interpret(doc, &MemoryProvider::new(), &Options { std: false, ..Options::default() }, sink);
        let errors: Vec<_> = read.sink.all().iter().filter(|d| d.severity == Severity::Error).collect();
        assert!(errors.is_empty(), "{errors:?}");
        SYMBOL_DEPENDENCY_STEPS.with(Cell::get)
    }

    #[test]
    fn the_check_of_a_symbol_selection_edited_in_every_level_grows_with_the_levels_not_their_square() {
        let (small, large) = (symbol_dependency_steps(20), symbol_dependency_steps(40));
        assert!(small > 0, "SET-SYMBOL checks the selection it takes");
        // Twice the levels: the checks of each level's own reading double; going through the edit
        // of every level read so far, as before, they would grow four times.
        assert!(large <= small * 5 / 2, "{small} steps for 20 levels, {large} for 40");
    }

    #[test]
    fn selecting_pins_of_instances_does_not_take_the_pins_of_the_whole_level() {
        // A pool of instances gives their own pins: the level's other pins are not needed.
        assert_eq!(level_pins_taken(40, "# @SELECT-INSTANCE => @SELECT-PIN(terminal=\"a\")"), 0);
        // A pool of nets takes the pins of the level, to keep their order.
        assert!(level_pins_taken(40, "# @SELECT-NET(name=\"vdd\") => @SELECT-PIN") >= 40 * 5);
    }
}
