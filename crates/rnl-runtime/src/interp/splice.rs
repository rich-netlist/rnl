//! Included files spliced into the level that includes them (6.1, 2.2, 6.6).
//!
//! The records of an included file's file level, other than its header records, are records of the
//! level that includes it: the nearest level above it with a circuit, the main file's level or a
//! subcircuit, through the files that include it in turn. They come at the place of the include
//! line in the text of that level, in the order of their file (2.2). They are read in the version
//! and with the aliases of their own file (16.1, 16.5): each keeps the unit of its file as the unit
//! its text is read with ([`Interp::text_unit`]), while its statements, names and packages are
//! those of the level that includes it.

use std::collections::{HashMap, HashSet};

use crate::host::{LevelId, LevelKind};
use crate::syntax::Value;

use super::obj::{RecId, UnitId};
use super::Interp;

/// What the reading splices: for each level that included files splice into, its records and theirs
/// in the order of its text, and for each of those records its place in that order.
#[derive(Default)]
pub(crate) struct Splice {
    /// The file levels whose records are spliced, each with the level they are spliced into.
    pub target: HashMap<LevelId, LevelId>,
    /// The records spliced into another level.
    pub spliced: HashSet<RecId>,
    /// For a level records are spliced into, all its records but its header records' others, in the
    /// order of its text (2.2): its own and those spliced into it.
    pub order: HashMap<UnitId, Vec<RecId>>,
    /// The place of each record of `order` in it.
    pub rank: HashMap<RecId, i64>,
    /// For a level that files are included into, those file levels, in the order of reading (2.2):
    /// by their include lines, a file before the files it includes. Their header records'
    /// packages fill in for the level (16.3).
    pub included: HashMap<LevelId, Vec<LevelId>>,
}

/// Whether a record's head declares `type="header"`, without reading it.
fn is_header_record(ast: &crate::syntax::RecordAst) -> bool {
    ast.header.as_ref().and_then(|h| h.get("type")) == Some(&Value::Str("header".into()))
}

impl Interp<'_> {
    /// Plan the splices of the document (6.1): every included file level with a record other than
    /// its header records, read in a version this reading reads, splices those records into the
    /// level that includes it. A file of Verilog-A holds only header records outside its modules
    /// (2.9), and is not spliced. Every included file level, of Verilog-A too, is noted with that
    /// level, for its header records' packages to fill in there (16.3).
    pub(crate) fn plan_splices(&mut self) {
        let mut by_target: HashMap<LevelId, Vec<LevelId>> = HashMap::new();
        for lv in 1..self.doc.levels.len() {
            let level = &self.doc.levels[lv];
            if level.kind != LevelKind::File || level.parent.is_none() || !self.file_ok(lv) {
                continue;
            }
            let Some(target) = self.splice_target(lv) else { continue };
            self.splice.included.entry(target).or_default().push(lv);
            if self.doc.is_veriloga(&self.doc.levels[lv].file) {
                continue;
            }
            let u = self.level_unit[lv];
            let mut records = Vec::new();
            for rec in self.unit_recs[u].clone() {
                let ast = self.parse(rec);
                if !is_header_record(&ast) {
                    records.push(rec);
                }
            }
            if records.is_empty() {
                continue;
            }
            self.splice.spliced.extend(records);
            self.splice.target.insert(lv, target);
            by_target.entry(target).or_default().push(lv);
        }
        for (target, files) in by_target {
            let tu = self.level_unit[target];
            let mut keyed: Vec<(Vec<(u32, u32)>, RecId)> = Vec::new();
            for &rec in &self.unit_recs[tu] {
                let at = self.recs[rec].loc(0);
                keyed.push((vec![(at.line, at.col)], rec));
            }
            for f in files {
                let path = self.include_path(f, target);
                let fu = self.level_unit[f];
                for &rec in &self.unit_recs[fu] {
                    if !self.splice.spliced.contains(&rec) {
                        continue;
                    }
                    let at = self.recs[rec].loc(0);
                    let mut key = path.clone();
                    key.push((at.line, at.col));
                    keyed.push((key, rec));
                }
            }
            keyed.sort();
            let order: Vec<RecId> = keyed.into_iter().map(|(_, rec)| rec).collect();
            for (k, &rec) in order.iter().enumerate() {
                self.splice.rank.insert(rec, k as i64);
            }
            self.splice.order.insert(tu, order);
        }
        let mut included = std::mem::take(&mut self.splice.included);
        for (&target, files) in included.iter_mut() {
            files.sort_by_cached_key(|&f| self.include_path(f, target));
        }
        self.splice.included = included;
    }

    /// The file levels included into the level `lv`, in the order of reading (2.2): those whose
    /// header records' packages fill in for it (16.3).
    pub(crate) fn included_into(&self, lv: LevelId) -> &[LevelId] {
        self.splice.included.get(&lv).map_or(&[], Vec::as_slice)
    }

    /// The level that the records of the included file level `lv` are spliced into: the nearest
    /// level above it with a circuit (6.1).
    fn splice_target(&self, lv: LevelId) -> Option<LevelId> {
        let mut at = self.doc.levels[lv].parent?;
        loop {
            let level = &self.doc.levels[at];
            if level.circuit {
                return Some(at);
            }
            at = level.parent?;
        }
    }

    /// Where the included file level `lv` sits in the text of `target`: the place of each include
    /// line from `target` down to it, outermost first. An include without a line, as the tool's
    /// automatic includes are, sits after the text of the level that includes it.
    fn include_path(&self, lv: LevelId, target: LevelId) -> Vec<(u32, u32)> {
        let mut path = Vec::new();
        let mut at = lv;
        while at != target {
            let level = &self.doc.levels[at];
            path.push(level.include_site.as_ref().map_or((u32::MAX, u32::MAX), |l| (l.line, l.col)));
            match level.parent {
                Some(p) => at = p,
                None => break,
            }
        }
        path.reverse();
        path
    }

    /// The records of the unit `u` in the order of its text, with those spliced into it (2.2).
    pub(crate) fn unit_order(&self, u: UnitId) -> Vec<RecId> {
        match self.splice.order.get(&u) {
            Some(order) => order.clone(),
            None => self.unit_recs[u].clone(),
        }
    }

    /// Whether the record `rec` is spliced into another level, which reads it (6.1).
    pub(crate) fn spliced_away(&self, rec: RecId) -> bool {
        self.splice.spliced.contains(&rec)
    }

    /// The unit whose file's aliases and directory the text of a statement of the unit `u`, in the
    /// record `rec`, is read with (16.5, 16.2): that of the file it is written in, which is not the
    /// unit's own for a record spliced into it (6.1).
    pub(crate) fn text_unit(&self, u: UnitId, rec: Option<RecId>) -> UnitId {
        match rec {
            Some(r) if self.splice.spliced.contains(&r) => self.rec_unit[r],
            _ => u,
        }
    }

    /// The place of a record among the records of its level, spliced ones included: None for a
    /// level nothing is spliced into, whose records are in the order of their numbers.
    pub(crate) fn splice_rank(&self, rec: RecId) -> Option<i64> {
        self.splice.rank.get(&rec).copied()
    }

    /// Whether a binding in the record `rec` of the unit `u` binds again, as a later file, a name
    /// that `existing` binds in it (6.6): both are records of a level that files are spliced into,
    /// in two files, and the file of `existing` does not include the other one. A file binds a
    /// name once, and an included file does not bind again what the file that includes it bound.
    /// Gives the file of `existing` and the place of its binding, as a hint names them.
    pub(crate) fn rebinds_by_file(
        &self,
        u: UnitId,
        existing: &super::unit::Binding,
        rec: Option<RecId>,
    ) -> Option<(String, String)> {
        let order = self.splice.order.get(&u)?;
        let (Some(first), Some(later)) = (existing.rec, rec) else { return None };
        if !order.contains(&first) || !order.contains(&later) {
            return None;
        }
        let (a, b) = (self.file_level_of(u, first), self.file_level_of(u, later));
        if a == b || self.includes(a, b) {
            return None;
        }
        let at = self.recs[first].loc(existing.off);
        Some((self.doc.levels[a].name.clone(), format!("{}:{}", crate::host::file_name(&at.file), at.line)))
    }

    /// The name of the file a binding in the record `rec` of the unit `u` is written in.
    pub(crate) fn binding_file(&self, u: UnitId, rec: Option<RecId>) -> String {
        match rec {
            Some(r) => self.doc.levels[self.file_level_of(u, r)].name.clone(),
            None => String::new(),
        }
    }

    /// The file level whose text the record `rec`, read in the unit `u`, is in.
    pub(crate) fn file_level_of(&self, u: UnitId, rec: RecId) -> LevelId {
        let text = self.text_unit(u, Some(rec));
        self.file_unit(text).and_then(|f| self.units[f].level).unwrap_or(0)
    }

    /// Whether the file level `a` includes the file level `b`, directly or through others.
    fn includes(&self, a: LevelId, b: LevelId) -> bool {
        let mut at = self.doc.levels[b].parent;
        while let Some(p) = at {
            if p == a {
                return true;
            }
            at = self.doc.levels[p].parent;
        }
        false
    }

    /// The binding of a name of the unit `owner` that is in effect at the member `k` of the record
    /// `rec` (6.6): of the bindings that later files make anew, the last one at or before it, the
    /// first for a place before them all; for a place not in the unit's text, `binding` as it is,
    /// the last.
    pub(crate) fn binding_in_effect(
        &self,
        binding: super::unit::Binding,
        rec: Option<RecId>,
        k: usize,
    ) -> super::unit::Binding {
        let key = (binding.prefix, binding.name.clone());
        let Some(heads) = self.units[binding.owner].epochs.get(&key) else { return binding };
        let Some(at) = rec.and_then(|r| self.splice_rank_in(binding.owner, r)).map(|rank| (rank, k)) else {
            return binding;
        };
        let place = |b: &super::unit::Binding| self.binding_place(b);
        heads.iter().rev().find(|head| place(head) <= at).unwrap_or(&heads[0]).clone()
    }

    /// Where a binding of a unit that files are spliced into is written: the place of its record
    /// among the unit's, and its member; after all for one not in its text.
    fn binding_place(&self, b: &super::unit::Binding) -> (i64, usize) {
        b.rec.and_then(|r| self.splice_rank_in(b.owner, r)).map_or((i64::MAX, usize::MAX), |rank| (rank, b.index))
    }

    /// The place of the record `rec` among the records of the unit `u`, when it is one of them and
    /// files are spliced into it.
    pub(crate) fn splice_rank_in(&self, u: UnitId, rec: RecId) -> Option<i64> {
        let order = self.splice.order.get(&u)?;
        order.contains(&rec).then(|| self.splice.rank[&rec])
    }

    /// The bindings of a name of the unit `owner` that compete with `binding` (6.6): those of the
    /// same file in its epoch, from the binding that opens the epoch to the next one.
    pub(crate) fn epoch_of<'a>(
        &self,
        binding: &super::unit::Binding,
        all: &'a [super::unit::Binding],
    ) -> Option<(usize, Vec<&'a super::unit::Binding>)> {
        let key = (binding.prefix, binding.name.clone());
        let heads = self.units[binding.owner].epochs.get(&key)?;
        let place = |b: &super::unit::Binding| self.binding_place(b);
        let me = place(binding);
        let index = heads.iter().rposition(|h| place(h) <= me).unwrap_or(0);
        let (from, to) = (place(&heads[index]), heads.get(index + 1).map_or((i64::MAX, usize::MAX), place));
        Some((index, all.iter().filter(|b| (from..to).contains(&place(b))).collect()))
    }

    /// The records of the solver of the unit `u`, the level `lv`, that a file above theirs in the
    /// include chain overrides (17): of the records of the solver that take effect in the level,
    /// whose `circuit` matches or who have none, only those of the topmost file of a chain take
    /// effect. Each record left out comes with that file. Files side by side, neither including
    /// the other, keep theirs.
    pub(crate) fn generated_of_lower_files(&mut self, u: UnitId, lv: LevelId) -> HashMap<RecId, LevelId> {
        let mut out = HashMap::new();
        if !self.read_generated || !self.splice.order.contains_key(&u) {
            return out;
        }
        let mut taking: Vec<(RecId, LevelId)> = Vec::new();
        for rec in self.unit_order(u) {
            let ast = self.parse(rec);
            if ast.error.is_some() || !super::unit::is_generated_record(&ast) {
                continue;
            }
            let head = ast.header.as_ref();
            if head.is_some_and(|h| h.get("scope").is_some()) {
                continue;
            }
            let written = head.and_then(|h| h.get("circuit")).and_then(|v| match v {
                Value::Str(s) if crate::circuit::is_check(s) => Some(s.clone()),
                _ => None,
            });
            if let Some(written) = written.filter(|_| !self.ignore_circuit) {
                let doc = &self.doc;
                let now = self.circuit_checks.entry(lv).or_insert_with(|| crate::circuit::check(doc, lv));
                if !written.eq_ignore_ascii_case(now) {
                    continue;
                }
            }
            taking.push((rec, self.file_level_of(u, rec)));
        }
        let files: Vec<LevelId> = taking.iter().map(|&(_, f)| f).collect();
        for &(rec, f) in &taking {
            // the topmost file above it with records of its own: one no other such file includes
            let above = files.iter().copied().filter(|&g| g != f && self.includes(g, f));
            if let Some(top) = above.clone().find(|&g| !files.iter().any(|&h| h != g && self.includes(h, g))) {
                out.insert(rec, top);
            }
        }
        out
    }

    /// The levels spliced into `target`, which are read before it.
    pub(crate) fn spliced_into(&self, target: LevelId) -> Vec<LevelId> {
        let mut out: Vec<LevelId> = self.splice.target.iter().filter(|(_, t)| **t == target).map(|(f, _)| *f).collect();
        out.sort_unstable();
        out
    }
}
