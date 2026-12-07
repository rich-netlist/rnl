//! Isolated interpretation of candidate generated records. This module never calls a solver.
use crate::junction_completion::{self, Axis, Point, Suggestion};
use crate::junction_completion_problem::{
    added_fact_indices, rebased_reference, suggestions, validate_interpreted_trial, MovedTail, TrialValidation,
};
use rnl_runtime::{
    problem::{LevelProblem, PointRef, Position, Reference, Slot},
    solution::{Solution, Written},
    source::{Layered, MemoryProvider, Provider},
    Interpretation, Options,
};
use rnl_view::DocumentReading;
use std::cell::RefCell;
use std::collections::BTreeMap;

pub struct Context<'a> {
    pub entry: &'a str,
    pub dialect: Option<&'a str>,
    pub formats: &'a BTreeMap<String, String>,
    pub files: &'a dyn Provider,
    pub runtime: &'a Options,
    pub original: &'a Interpretation,
    pub problem: &'a LevelProblem,
    pub original_text: &'a str,
    pub host_path: &'a str,
    pub kept: &'a [usize],
    pub solution: &'a Solution,
    /// Must satisfy both normal interpretation and the effective solver tolerance.
    pub tolerance: f64,
    pub on_interpret: Option<&'a dyn Fn()>,
}

/// The finisher of the records of the level of `ctx`, for the trials of its dots one after another.
fn finisher<'a>(ctx: &Context<'a>) -> Finisher<'a> {
    Finisher {
        records: rnl_view::RecordFinisher::new(&ctx.original.doc, ctx.files, ctx.formats, ctx.runtime, ctx.problem),
        counted: RefCell::new(None),
    }
}

/// The finisher of the records of a level, finishing each on the document as written
/// ([`rnl_view::RecordFinisher::finish_written`]), with the last objects of the authored records
/// it counted: the text of the level's file they were counted on, the lines of the level's record
/// of the solver in it, and the count.
struct Finisher<'a> {
    records: rnl_view::RecordFinisher<'a>,
    counted: RefCell<Option<Counted>>,
}

/// A count of the objects of the authored records: the text of the level's file it was made on,
/// the lines of the level's record of the solver in it, and the count.
type Counted = (String, (u32, u32), rnl_runtime::AuthoredCounts);

/// Whether `a` and `b`, two texts of the level's file, have the same lines but those from `lines.0`
/// to `lines.1` (from 1), where `a` has the level's record of the solver, and as many of them; and
/// `record`, what `b` has there, is a record of the solver over as many lines. Then the files read
/// with them make host documents that differ in the text of that record alone, each in the same
/// lines, and a reading without the records of the solver counts the same objects of the authored
/// records in both (5.9): it does not read that record.
fn same_but_the_record(a: &str, b: &str, lines: (u32, u32), record: &str) -> bool {
    let (first, last) = (lines.0 as usize, lines.1 as usize);
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split('\n').collect(), b.split('\n').collect());
    first >= 1
        && first <= last
        && last <= a.len()
        && a.len() == b.len()
        && record.split('\n').count() == last - first + 1
        && rnl_runtime::solution::is_solver_record(record)
        && a[..first - 1] == b[..first - 1]
        && a[last..] == b[last..]
}

/// The document read with `record`, the record as it is read: finished with the check of its
/// numbers, as a record written is; and the text of the level's file it read.
///
/// A record that uses a number is finished on the document with it written, without its
/// `numbering`; the reading with it written with `numbering` takes the objects of the authored
/// records that the finish counted. A record finished after another takes those the finish of the
/// other counted when the texts with them written differ in the record alone
/// ([`same_but_the_record`]). Otherwise the reading counts them.
fn read_with_text(
    ctx: &Context<'_>,
    finisher: &Finisher<'_>,
    record: &str,
) -> Result<(DocumentReading, String, String), String> {
    // Numeric references are inactive until their record has a valid check. Prepare each
    // complete candidate, including its appended PLACE statements, in the same package
    // environment as the normal reading. Keep the caller's raw record and byte spans intact.
    let written = |record: &str| {
        rnl_runtime::writeback::replace_generated_with_header(
            &ctx.original.doc,
            ctx.problem.level,
            ctx.original_text,
            record,
            &ctx.problem.version,
        )
    };
    // the objects of the authored records of the reading that the problem was read from, which a
    // reading of the document with the record written takes when they were counted of what it
    // would count of (`rnl_runtime::interpret_taking`)
    let mut counts = ctx.original.authored_counts();
    let finished_written = rnl_runtime::solution::record_uses_numbers(record);
    let numbered = if finished_written {
        let text = written(record);
        let mut overlay = MemoryProvider::new();
        overlay.insert(ctx.host_path, &text);
        let layered = Layered { layers: vec![&overlay, ctx.files] };
        if let Some((before, lines, counted)) = &*finisher.counted.borrow() {
            if same_but_the_record(before, &text, *lines, record) {
                counts = counted.clone();
            }
        }
        let (numbered, lines) =
            finisher.records.finish_written(ctx.entry, ctx.dialect, &layered, record, &mut counts)?;
        let kept = lines.map(|lines| (text, lines, counts.clone()));
        *finisher.counted.borrow_mut() = kept;
        numbered
    } else {
        // as the finish gives a record that uses no number, without reading it again
        record.to_string()
    };
    if let Some(observe) = ctx.on_interpret {
        observe();
    }
    let text = written(&numbered);
    // the reading takes the count of the finish when the record it wrote is all that differs
    let taken = finisher
        .counted
        .borrow()
        .as_ref()
        .filter(|(before, lines, _)| finished_written && same_but_the_record(before, &text, *lines, &numbered))
        .map(|(_, _, counted)| counted.clone());
    let mut counts = taken.unwrap_or_else(|| ctx.original.authored_counts());
    let mut overlay = MemoryProvider::new();
    overlay.insert(ctx.host_path, &text);
    let layered = Layered { layers: vec![&overlay, ctx.files] };
    let opts = Options { generated: true, problems: true, ..ctx.runtime.clone() };
    let reading = rnl_view::read_noting_taking(ctx.entry, ctx.dialect, ctx.formats, &layered, &opts, &mut counts)?;
    let read = &reading.interpretation;
    let file = &read.doc.levels.get(ctx.problem.level).ok_or("trial level missing")?.file;
    let numbering =
        read.numbering.iter().find(|level| level.level == ctx.problem.level).ok_or("trial numbering unavailable")?;
    if !numbering.records.iter().any(|record| record.file == *file)
        || numbering.records.iter().any(|record| record.file == *file && !record.holds())
    {
        return Err("trial generated record has missing or stale numbering".into());
    }
    Ok((reading, numbered, text))
}

/// With `Options::check_whole`, the document with `text` as the level's file read
/// whole, when the readings of the check are of the level's file alone, or of the level alone; in a
/// debug build too for a reading of the level alone (`Options::only_level`); none otherwise.
fn whole_as_well(ctx: &Context<'_>, text: &str) -> Option<std::rc::Rc<Interpretation>> {
    let alone = ctx.runtime.only_level.is_some();
    if !(ctx.runtime.check_whole || (cfg!(debug_assertions) && alone)) || (ctx.runtime.only_file.is_none() && !alone) {
        return None;
    }
    let mut overlay = MemoryProvider::new();
    overlay.insert(ctx.host_path, text);
    let layered = Layered { layers: vec![&overlay, ctx.files] };
    let opts = Options { generated: true, problems: true, only_file: None, only_level: None, ..ctx.runtime.clone() };
    let mut counts = ctx.original.authored_counts();
    let read = rnl_view::read_noting_taking(ctx.entry, ctx.dialect, ctx.formats, &layered, &opts, &mut counts);
    Some(read.expect("the whole document read as well").interpretation)
}

/// Canonicalize identities in the identity fields of the comparison copies. An arbitrary
/// string (including a label that looks exactly like an id) keeps its original spelling.
#[derive(Default)]
struct RunningIds {
    objects: BTreeMap<String, usize>,
    symbols: BTreeMap<u32, u32>,
}

impl RunningIds {
    fn object(&mut self, id: &mut String) {
        let Some(n) = id.strip_prefix('@') else { return };
        if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) {
            let next = self.objects.len();
            let canonical = self.objects.entry(id.clone()).or_insert(next);
            *id = format!("@{canonical}");
        }
    }

    fn optional(&mut self, id: &mut Option<String>) {
        if let Some(id) = id {
            self.object(id);
        }
    }

    fn symbol(&mut self, s: &mut rnl_runtime::model::SymbolView) {
        let next = self.symbols.len() as u32;
        s.id = *self.symbols.entry(s.id).or_insert(next);
    }

    fn attachment(&mut self, a: &mut rnl_runtime::model::Attach) {
        use rnl_runtime::model::Attach;
        match a {
            Attach::Object(id) => self.object(id),
            Attach::Set(members) => members.iter_mut().for_each(|m| self.attachment(m)),
            Attach::At(_) => {}
        }
    }

    fn annotation(&mut self, a: &mut rnl_runtime::model::AnnotationView) {
        self.object(&mut a.object_id);
        self.optional(&mut a.anchor_object);
    }

    fn level(&mut self, v: &mut rnl_runtime::model::LevelView) {
        use rnl_runtime::model::Vertex;
        for s in v.symbols.iter_mut().chain(&mut v.unplaced_symbols) {
            self.symbol(s);
        }
        if let Some(b) = &mut v.block_symbol {
            self.symbol(&mut b.view);
            for s in &mut b.symbols {
                self.symbol(s);
            }
        }
        for item in v.items.iter_mut().chain(&mut v.unplaced_items) {
            self.object(&mut item.id);
            self.object(&mut item.object_id);
        }
        for w in &mut v.wires {
            self.object(&mut w.id);
            self.object(&mut w.object_id);
            for vertex in &mut w.via {
                match vertex {
                    Vertex::Terminal(id)
                    | Vertex::Point(id)
                    | Vertex::Usage { usage: id, .. }
                    | Vertex::Pin { owner: id, .. } => self.object(id),
                    Vertex::At(_) => {}
                }
            }
        }
        for a in &mut v.annotations {
            self.annotation(a);
        }
        for s in &mut v.shapes {
            self.object(&mut s.object_id);
        }
        for t in &mut v.texts {
            self.object(&mut t.id);
            self.object(&mut t.object_id);
            self.optional(&mut t.attach);
        }
        for p in &mut v.points {
            self.object(&mut p.id);
        }
        for o in &mut v.objects {
            self.object(&mut o.id);
            self.optional(&mut o.parent);
            self.optional(&mut o.pin_of);
            for (_, a) in &mut o.attach {
                self.attachment(a);
            }
            for pin in &mut o.pins {
                if let Some(identity) = &mut pin.identity {
                    self.object(&mut identity.id);
                }
            }
        }
        for u in &mut v.failed_usages {
            self.optional(&mut u.id);
            for (_, a) in &mut u.roles {
                self.attachment(a);
            }
        }
        for g in &mut v.groups {
            self.object(&mut g.id);
            self.optional(&mut g.parent);
            for a in &mut g.members {
                self.attachment(a);
            }
        }
    }
}

/// Compare each file's diagnostics with their original text. The crowded-group hint
/// names objects from the drawing, so render that hint also with the drawing's normalized IDs.
fn comparison_diagnostics(read: &Interpretation, file: &str) -> Vec<String> {
    use rnl_runtime::{diag::codes::CROWDED_NODE, group_nodes};

    let diagnostics: Vec<_> =
        read.diagnostics().into_iter().filter(|d| d.loc.as_ref().is_some_and(|l| l.file == file)).collect();
    let mut crowded: BTreeMap<_, BTreeMap<_, _>> = BTreeMap::new();
    if diagnostics.iter().any(|d| d.code == CROWDED_NODE) {
        for view in &read.model.levels {
            let nodes = group_nodes::crowded(view);
            if !nodes.iter().any(|(group, _)| group.is_some()) {
                continue;
            }
            let mut normalized = view.clone();
            RunningIds::default().level(&mut normalized);
            for (group, count) in nodes.into_iter().filter(|(group, _)| group.is_some()) {
                let loc = group_nodes::crowded_location(view, group, &read.doc, &read.sources);
                if loc.file != file {
                    continue;
                }
                let message = group_nodes::crowded_message(view, group, count);
                let canonical = group_nodes::crowded_message(&normalized, group, count);
                if canonical != message {
                    crowded.entry(loc).or_default().insert(message, canonical);
                }
            }
        }
    }
    let mut compared: Vec<_> = diagnostics
        .into_iter()
        .map(|d| {
            let mut message = &d.message;
            if d.code == CROWDED_NODE {
                message = d
                    .loc
                    .as_ref()
                    .and_then(|loc| crowded.get(loc))
                    .and_then(|hints| hints.get(message))
                    .unwrap_or(message);
            }
            format!("{:?} {} {} {:?}", d.severity, d.code, message, d.loc)
        })
        .collect();
    compared.sort();
    compared
}

/// With `Options::check_whole`, that the level's part of `per_file`, a reading of the level's file
/// alone, is that of `whole`, the whole document read with the same text: its problem, view,
/// numbering, the ids and places of the objects of the problem, the statements failed and the
/// diagnostics in the level's file, the running ids renumbered by first appearance. A reading of
/// the level alone (`Options::only_level`) builds none of the other levels of the file, so the
/// statements failed and the diagnostics in the file are only among the whole document's.
fn same_level_part(ctx: &Context<'_>, per_file: &Interpretation, whole: &Interpretation) {
    let level = ctx.problem.level;
    let file = &ctx.original.doc.levels[level].file;
    let part = |i: &Interpretation| {
        let diagnostics = comparison_diagnostics(i, file);
        let mut ids = RunningIds::default();
        let mut problem = i.problems.iter().find(|p| p.level == level).cloned();
        if let Some(p) = &mut problem {
            for id in p.ids.objects.iter_mut().chain(&mut p.ids.usages) {
                ids.object(id);
            }
            for a in &mut p.annotations {
                ids.annotation(&mut a.view);
            }
        }
        let mut view = i.model.levels.iter().find(|l| l.level == level).cloned();
        if let Some(v) = &mut view {
            ids.level(v);
        }
        let mut document = rnl_runtime::previous::document_ids(ctx.problem, i);
        for id in document.objects.iter_mut().chain(&mut document.usages) {
            ids.optional(id);
        }
        let failed: Vec<String> = i.failed.iter().filter(|x| x.start.file == *file).map(|x| format!("{x:?}")).collect();
        let level = format!(
            "{problem:?}\n{view:?}\n{:?}\n{document:?}\n{:?}",
            i.numbering.iter().find(|n| n.level == level),
            rnl_runtime::previous::drawn(ctx.problem, i),
        );
        (level, failed, diagnostics)
    };
    let (alone, whole) = (part(per_file), part(whole));
    if ctx.runtime.only_level.is_some() {
        assert!(alone.0 == whole.0, "the level read alone is not as the whole document has it");
        let among = |a: &[String], b: &[String]| a.iter().all(|x| b.contains(x));
        assert!(among(&alone.1, &whole.1), "the level read alone fails a statement the whole document does not");
        assert!(among(&alone.2, &whole.2), "the level read alone reports what the whole document does not");
    } else {
        assert!(alone == whole, "the level read of its file alone is not as the whole document has it");
    }
}

/// Why a record does not read back when objects of the level are lost in it: an object the solve
/// placed is not made when the document is read with its record. Nothing the dots do can mend it.
pub const LOST: &str = "not made when the result is read again: a rule selects by what the solve writes back";

/// The objects of `p`, the problem the solve read, that `read`, the document read with the record
/// written, does not make: those a written name or a rule refers to, none of which a record of the
/// solver takes away. A rule that selects by what the record writes, such as the pins a stub of
/// the fill was to go on before it is written, makes them no more. An object with a name is lost
/// when nothing in `read` is known to be it ([`rnl_runtime::previous::document_ids`]) and the level
/// of `read` has no object of its id; the usages a rule made and the record does not write, when
/// the rule makes fewer of them in `read`. Named in [`LOST`], at most three, a usage by its rule's
/// place.
fn lost(p: &LevelProblem, read: &Interpretation, auxiliary: &[bool]) -> Option<String> {
    use std::collections::{BTreeMap, HashSet};
    // the place of the rule that made a usage, from its id "@file:line:column", with "#n" after it
    // when the rule made more than one
    let site = |id: &str| id.split('#').next().unwrap_or(id).trim_start_matches('@').to_string();
    let ids = rnl_runtime::previous::document_ids(p, read);
    let again = read.problems.iter().find(|q| q.level == p.level)?;
    let objects: HashSet<&String> = again.ids.objects.iter().collect();
    let mut gone = Vec::new();
    // by the place of its rule: the usages not written, the label of one and its definition
    let mut unwritten: BTreeMap<String, (usize, &str, &str)> = BTreeMap::new();
    // the point of a usage that only helps the solve is not written, and is not lost when the
    // document read with the record no longer makes it
    for (((o, known), id), auxiliary) in p.objects.iter().zip(&ids.objects).zip(&p.ids.objects).zip(auxiliary) {
        if known.is_some() || *auxiliary {
            continue;
        }
        match &o.reference {
            Reference::Name(name) if !objects.contains(id) => gone.push(name.clone()),
            Reference::Generated { usage, path } if path.is_empty() => {
                let (Some(id), Some(entry)) = (p.ids.usages.get(*usage), p.usages.get(*usage)) else { continue };
                let entry = unwritten.entry(site(id)).or_insert((0, &o.label, &entry.definition));
                entry.0 += 1;
            }
            _ => {}
        }
    }
    for (at, (count, label, definition)) in unwritten {
        let made = again.ids.usages.iter().filter(|id| site(id) == at).count();
        match count.saturating_sub(made) {
            0 => {}
            1 => gone.push(format!("{label} from the rule at {at}")),
            n => gone.push(format!("{n} usages of {definition} from the rule at {at}")),
        }
    }
    let (first, rest) = gone.split_first()?;
    let mut said = first.clone();
    for name in rest.iter().take(2) {
        said.push_str("; ");
        said.push_str(name);
    }
    if rest.len() > 2 {
        said.push_str(&format!("; and {} more", rest.len() - 2));
    }
    let verb = if gone.len() == 1 { "is" } else { "are" };
    Some(format!("{said} {verb} {LOST}"))
}

/// Whether the document read with the record as it is written makes the objects the solve read:
/// [`LOST`] when it does not. A level with dots to place has this checked with the dots
/// ([`complete_what_can_be_by`]); one without has only this, since what the record writes, such as a
/// wire, may change what a rule selects when the document is read again.
pub fn reads_back(ctx: &Context<'_>, written: &Written) -> Result<ReadBack, String> {
    let finisher = finisher(ctx);
    let (reading, finished, text) = read_with_text(ctx, &finisher, &written.record)?;
    if let Some(whole) = whole_as_well(ctx, &text) {
        same_level_part(ctx, &reading.interpretation, &whole);
    }
    let auxiliary = crate::junction_completion_problem::auxiliary(ctx.problem);
    match lost(ctx.problem, &reading.interpretation, &auxiliary.points) {
        Some(why) => Err(why),
        None => Ok(ReadBack { reading, finished, text }),
    }
}

/// What [`reads_back`] read: the document with the record, read with its records and its
/// problems, with the files it missed; the record finished with the check of its numbers, as it is
/// written; and the text of the level's file with it.
pub struct ReadBack {
    pub reading: DocumentReading,
    pub finished: String,
    pub text: String,
}

fn line_mapping(
    ctx: &Context<'_>,
    new_read: &Interpretation,
    record: &str,
) -> Result<(Vec<Option<u32>>, Vec<MovedTail>), String> {
    let old_level = ctx.original.doc.levels.get(ctx.problem.level).ok_or("old level missing")?;
    let new_level = new_read.doc.levels.get(ctx.problem.level).ok_or("new level missing")?;
    let generated_ranges = |level: &rnl_runtime::host::Level| -> Vec<(u32, u32)> {
        level
            .records
            .iter()
            .filter(|r| r.file == old_level.file && rnl_runtime::writeback::record_type(r) == "generated")
            .map(|r| r.lines)
            .collect()
    };
    // the header records of the reading of the level's file that the writer writes into, its file
    // level: a file read whole and through a library section has one reading of each (2.8)
    let headers = |doc: &rnl_runtime::host::HostDocument| -> Vec<rnl_runtime::host::Record> {
        let file_level = doc.file_level(ctx.problem.level);
        (0..doc.levels.len())
            .filter(|&lv| doc.file_level(lv) == file_level)
            .flat_map(|lv| &doc.levels[lv].records)
            .filter(|r| r.file == old_level.file && rnl_runtime::writeback::record_type(r) == "header")
            .cloned()
            .collect()
    };
    let old_headers = headers(&ctx.original.doc);
    let new_headers = headers(&new_read.doc);
    let mut old_ranges = generated_ranges(old_level);
    let mut new_ranges = generated_ranges(new_level);
    if !old_headers.iter().map(|r| &r.text).eq(new_headers.iter().map(|r| &r.text)) {
        // A changed header may alter columns on a shared physical line. Do not guess
        // positions of an adjacent record; unchanged headers retain ordinary line mapping.
        let shared = |doc: &rnl_runtime::host::HostDocument, headers: &[rnl_runtime::host::Record]| {
            doc.levels.iter().flat_map(|level| &level.records).any(|r| {
                r.file == old_level.file
                    && rnl_runtime::writeback::record_type(r) != "header"
                    && headers.iter().any(|h| r.lines.0 <= h.lines.1 && h.lines.0 <= r.lines.1)
            })
        };
        if shared(&ctx.original.doc, &old_headers) || shared(&new_read.doc, &new_headers) {
            return Err("changed header shares a physical line with another record".into());
        }
        old_ranges.extend(old_headers.iter().map(|r| r.lines));
        new_ranges.extend(new_headers.iter().map(|r| r.lines));
    }
    let new_text = rnl_runtime::writeback::replace_generated_with_header(
        &ctx.original.doc,
        ctx.problem.level,
        ctx.original_text,
        record,
        &ctx.problem.version,
    );
    // A file that had no header and whose first line is a statement, such as an included file
    // that begins with its `.subckt`, gets its new header on line 2, after a line of its comment
    // marker alone that the writer puts in front: line 1 of a file carries no RNL (2.2). That line
    // is new, as the header is.
    let first = |text: &str| text.lines().next().map(|l| l.trim().to_string());
    let new_first = first(&new_text);
    if old_headers.is_empty()
        && new_headers.iter().any(|h| h.lines.0 == 2)
        && new_first.as_deref().is_some_and(|l| l == "*" || l == "//")
        && first(ctx.original_text) != new_first
    {
        new_ranges.push((1, 1));
    }
    let kept = |line: u32, ranges: &[(u32, u32)]| !ranges.iter().any(|&(start, end)| start <= line && line <= end);
    let old: Vec<_> = ctx.original_text.lines().enumerate().filter(|(i, _)| kept(*i as u32 + 1, &old_ranges)).collect();
    let new: Vec<_> = new_text.lines().enumerate().filter(|(i, _)| kept(*i as u32 + 1, &new_ranges)).collect();
    // What follows an old generated record on its last line stays where the record was, on a line
    // of its own, behind an empty record when it is formal tokens (2.4): such a line is new, and
    // what is on it is the old text, moved. Each old record has at most one such line, between the
    // kept lines around it; several records may each have theirs.
    let old_lines: Vec<&str> = ctx.original_text.lines().collect();
    let tail_of = |index: usize, line: &str, end: u32| -> Option<MovedTail> {
        let body = line.trim_start().trim_start_matches(['*', '/']).trim_start();
        let rest = body.strip_prefix("@RNL").map(str::trim_start).and_then(|r| r.strip_prefix("{}"));
        let tail = rest.unwrap_or(body).trim();
        if tail.is_empty() {
            return None;
        }
        let start = line.len() - line.trim_start().len() + line.trim_start().find(tail)?;
        let old_line = old_lines.get(end as usize - 1)?.trim_end();
        let from = old_line.strip_suffix(tail)?;
        Some(MovedTail {
            from: (end, from.chars().count() as u32 + 1),
            to: (index as u32 + 1, line[..start].chars().count() as u32 + 1),
        })
    };
    let mut moved = Vec::new();
    let mut used = vec![false; old_ranges.len()];
    let mut map = vec![None; old_lines.len() + 1];
    let (mut i, mut j) = (0, 0);
    while j < new.len() {
        let (new_index, new_line) = new[j];
        // the old records a moved tail may come from lie between the kept old lines i - 1 and i
        let after = if i == 0 { 0 } else { old[i - 1].0 as u32 + 1 };
        let before = old.get(i).map_or(u32::MAX, |&(k, _)| k as u32 + 1);
        let tail = old_ranges
            .iter()
            .enumerate()
            .filter(|&(r, &(_, end))| !used[r] && after < end && end < before)
            .find_map(|(r, &(_, end))| tail_of(new_index, new_line, end).map(|t| (r, t)));
        let same = old.get(i).is_some_and(|&(_, line)| line == new_line);
        // a line that reads as both is the moved tail when the next line is the kept old one
        let take_tail = tail.is_some() && (!same || new.get(j + 1).map(|n| n.1) == old.get(i).map(|o| o.1));
        if let (true, Some((r, t))) = (take_tail, tail) {
            used[r] = true;
            moved.push(t);
            j += 1;
            continue;
        }
        if i == old.len() {
            return Err("cannot map lines outside generated record edits".into());
        }
        if !same {
            return Err("non-generated line moved or changed during writeback".into());
        }
        map[old[i].0 + 1] = Some(new_index as u32 + 1);
        i += 1;
        j += 1;
    }
    if i != old.len() {
        return Err("cannot map lines outside generated record edits".into());
    }
    Ok((map, moved))
}

fn named_point(problem: &LevelProblem, name: &str) -> Option<Point> {
    let mut matching = problem.objects.iter().filter(|o| o.reference == Reference::Name(name.to_owned()));
    let o = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    let Position::Own { x: Slot::Fixed { value: x, .. }, y: Slot::Fixed { value: y, .. } } = &o.position else {
        return None;
    };
    Some(Point { x: *x, y: *y })
}

fn fixed_point(read: &Interpretation, p: &LevelProblem, point: &PointRef) -> Option<Point> {
    fixed_point_inner(read, p, point, 0)
}
fn fixed_point_inner(read: &Interpretation, p: &LevelProblem, point: &PointRef, depth: usize) -> Option<Point> {
    if depth > p.objects.len() {
        return None;
    }
    let level = read.model.levels.iter().find(|v| v.level == p.level)?;
    match point {
        PointRef::Origin(index) => {
            let object = p.objects.get(*index)?;
            if let Position::At(point) = &object.position {
                if point == &PointRef::Origin(*index) {
                    return None;
                }
                return fixed_point_inner(read, p, point, depth + 1);
            }
            if let Reference::Name(name) = &object.reference {
                if let Some(point) = named_point(p, name) {
                    return Some(point);
                }
            }
            let id = p.ids.objects.get(*index)?;
            let mut found = level.objects.iter().filter(|o| &o.id == id);
            let at = found.next()?.at?;
            if found.next().is_some() {
                return None;
            }
            Some(Point { x: at.0, y: at.1 })
        }
        PointRef::Pin { object, pin, .. }
        | PointRef::SymbolPin { object, pin, .. }
        | PointRef::PinPosition { object, pin, .. } => {
            let id = p.ids.objects.get(*object)?;
            let mut owner = level.objects.iter().filter(|o| &o.id == id);
            let owner = owner.next()?;
            let mut found = owner.pins.iter().filter(|q| q.identity.as_ref().is_some_and(|id| id.index == *pin));
            let at = found.next()?.at?;
            if found.next().is_some() {
                return None;
            }
            Some(Point { x: at.0, y: at.1 })
        }
        PointRef::Centre(points) => {
            let coords: Vec<_> =
                points.iter().map(|q| fixed_point_inner(read, p, q, depth + 1)).collect::<Option<_>>()?;
            let first = coords.first()?;
            let (mut xmin, mut xmax, mut ymin, mut ymax) = (first.x, first.x, first.y, first.y);
            for q in coords {
                xmin = xmin.min(q.x);
                xmax = xmax.max(q.x);
                ymin = ymin.min(q.y);
                ymax = ymax.max(q.y);
            }
            Some(Point { x: (xmin + xmax) / 2., y: (ymin + ymax) / 2. })
        }
    }
}
fn original_point_in_trial(
    point: &PointRef,
    original: &LevelProblem,
    trial: &LevelProblem,
    ids: &[Option<String>],
) -> Option<PointRef> {
    let owner = |index: usize| -> Option<usize> {
        let old = original.objects.get(index)?;
        let id = ids.get(index)?.as_ref()?;
        let mut found = trial.ids.objects.iter().enumerate().filter(|(_, candidate)| *candidate == id);
        let (index, _) = found.next()?;
        if found.next().is_some() || trial.objects.get(index)?.kind != old.kind {
            return None;
        }
        Some(index)
    };
    let pin_owner = |object: usize, pin: usize| -> Option<usize> {
        let mapped = owner(object)?;
        let old_symbol = original.symbols.get(original.objects.get(object)?.symbol?)?;
        let new_symbol = trial.symbols.get(trial.objects.get(mapped)?.symbol?)?;
        if old_symbol.name != new_symbol.name || old_symbol.pins.get(pin)? != new_symbol.pins.get(pin)? {
            return None;
        }
        Some(mapped)
    };
    match point {
        PointRef::Origin(i) => Some(PointRef::Origin(owner(*i)?)),
        PointRef::Pin { object, pin, terminal } => {
            Some(PointRef::Pin { object: pin_owner(*object, *pin)?, pin: *pin, terminal: terminal.clone() })
        }
        PointRef::SymbolPin { object, pin, reference } => {
            let mapped = pin_owner(*object, *pin)?;
            Some(PointRef::SymbolPin {
                object: mapped,
                pin: *pin,
                reference: rebased_reference(
                    reference,
                    &original.objects[*object].reference,
                    &trial.objects[mapped].reference,
                )?,
            })
        }
        PointRef::PinPosition { object, pin, reference } => {
            let mapped = pin_owner(*object, *pin)?;
            Some(PointRef::PinPosition {
                object: mapped,
                pin: *pin,
                reference: rebased_reference(
                    reference,
                    &original.objects[*object].reference,
                    &trial.objects[mapped].reference,
                )?,
            })
        }
        PointRef::Centre(_) => None,
    }
}

/// Returns a replacement record only after normal interpretation and conservative validation.
/// Unmappable/ambiguous usages and non-positioned role targets fail closed.
pub struct Completion {
    pub record: String,
    /// `record` finished with the check of its numbers, as the trial read it and as it is written
    pub numbered: String,
    /// The document the trial that passed read, with `numbered`, its records and its problems, as
    /// [`ReadBack::reading`]; and the text of the level's file it read, as [`ReadBack::text`]
    pub reading: DocumentReading,
    pub text: String,
    pub trials: usize,
    pub elapsed: std::time::Duration,
}
pub fn complete_record(ctx: &Context<'_>, written: &Written) -> Result<Completion, String> {
    complete_within(ctx, written, None, true, &mut 0, None)
}

/// The work a trial of the dots is charged, per byte of the level's file that it reads back: a
/// trial reads the file with its record, checks it, and reads it again when the document has other
/// files, so its time grows with the file. A trial of a file of about 9,000 bytes takes about
/// 0.3 s, about 2·10^7 units of a level's work, of which 10 s are about 6.4·10^8.
pub const TRIAL_WORK_PER_BYTE: u64 = 2_200;

/// Why a dot is left out when the level's time ran out before it was tried, apart from a dot that
/// has no place: the time, not the dot.
pub const RAN_OUT: &str = "the time of the level ran out before the dot was tried";

/// Why a dot is left out when the work for the level's dots ran out before its places were all
/// tried ([`complete_what_can_be_by`]): the work, not the dot.
pub const WORK_RAN_OUT: &str = "the work for the level's dots ran out before its places were all tried";

/// The absolute end of a safety budget, on the clock that measured the solve.
pub struct Deadline<'a> {
    clock: &'a dyn rnl_solver::Clock,
    at: f64,
}

impl<'a> Deadline<'a> {
    /// The deadline at the absolute reading `at` of the clock that measured the solve.
    pub fn at(clock: &'a dyn rnl_solver::Clock, at: f64) -> Self {
        Self { clock, at }
    }

    fn passed(&self) -> bool {
        self.clock.elapsed() >= self.at
    }
}

/// [`complete_record`] with each candidate trial counted into `used` and charged to `meter`, the
/// first one too unless `first_free`, and none begun after `deadline`: it fails with [`RAN_OUT`]
/// when the deadline has passed, and with [`WORK_RAN_OUT`] when the meter refuses a trial.
fn complete_within(
    ctx: &Context<'_>,
    written: &Written,
    meter: Option<&rnl_solver::WorkMeter<'_>>,
    first_free: bool,
    used: &mut usize,
    deadline: Option<&Deadline>,
) -> Result<Completion, String> {
    let start = crate::solve::Stopwatch::start();
    let late = || deadline.is_some_and(Deadline::passed);
    if late() {
        return Err(RAN_OUT.into());
    }
    if !written.unsolved.is_empty() {
        return Err("first-pass decisions could not all be written".into());
    }
    let record = &written.record;
    let finisher = finisher(ctx);
    let (before, _, before_text) = read_with_text(ctx, &finisher, record)?;
    let before = before.interpretation;
    let whole_before = whole_as_well(ctx, &before_text);
    if let Some(whole) = &whole_before {
        same_level_part(ctx, &before, whole);
    }
    // what only helps the solve, once for every trial below
    let auxiliary = crate::junction_completion_problem::auxiliary(ctx.problem);
    if let Some(why) = lost(ctx.problem, &before, &auxiliary.points) {
        return Err(why);
    }
    let (line_map, moved) = line_mapping(ctx, &before, record)?;
    let problem = before.problems.iter().find(|p| p.level == ctx.problem.level).ok_or("trial problem missing")?;
    // The writer omits coordinates already supplied by following text or a symbol.
    // Compare their interpreted positions, using the same generated-reference mapping
    // as previous results, rather than requiring redundant fixed slots in the record.
    let drawn = rnl_runtime::previous::drawn(ctx.problem, &before);
    for placement in &ctx.solution.placements {
        // the record does not write the point of a usage that only helps the solve
        if auxiliary.points.get(placement.object).copied().unwrap_or(false) {
            continue;
        }
        let new = drawn.get(placement.object).ok_or("first-pass placement index invalid")?;
        for (axis, (wanted, actual)) in [placement.x, placement.y].into_iter().zip(new.at).enumerate() {
            if let Some(wanted) = wanted {
                if !actual.is_some_and(|actual| (actual - wanted).abs() <= ctx.tolerance) {
                    return Err(format!(
                        "first-pass placement did not survive interpretation: object {}, axis {axis}, expected {wanted}, drawn {actual:?}",
                        placement.object
                    ));
                }
            }
        }
        if let Some(orient) = placement.orient {
            if new.orient != Some(orient) {
                return Err("first-pass orientation did not survive interpretation".into());
            }
        }
    }

    let host = before.doc.levels.get(ctx.problem.level).ok_or("trial level missing")?;
    let generated: Vec<_> =
        host.records.iter().filter(|r| rnl_runtime::writeback::record_type(r) == "generated").collect();
    if generated.len() != 1 {
        return Err("generated record missing or ambiguous".into());
    }
    struct Plan {
        end: usize,
        usage_id: String,
        fixed: [Option<f64>; 2],
        candidates: Vec<Point>,
    }
    let mut plans = Vec::new();
    let original_ids = rnl_runtime::previous::document_ids(ctx.problem, &before);
    for junction in &written.junctions {
        let prefix = record.get(..junction.span.start).ok_or("invalid junction span")?;
        let line = generated[0].lines.0 + prefix.bytes().filter(|byte| *byte == b'\n').count() as u32;
        let file = &generated[0].file;
        let mut found = problem
            .usages
            .iter()
            .enumerate()
            .filter(|(_, u)| u.source.as_ref().is_some_and(|s| s.file == *file && s.line == line));
        let (usage, u) = found.next().ok_or("junction usage not interpreted")?;
        if found.next().is_some() {
            return Err("ambiguous junction source".into());
        }
        let own = u.object.ok_or("junction has no own point")?;
        let usage_id = problem.ids.objects.get(own).ok_or("junction object id missing")?.clone();
        let role = if let Some(original) = &junction.original {
            let mapped = original_point_in_trial(original, ctx.problem, problem, &original_ids.objects)
                .ok_or("original junction identity is ambiguous")?;
            fixed_point(&before, problem, &mapped).ok_or("original junction identity has no fixed location")?
        } else {
            named_point(problem, &junction.target).ok_or("branch point has no fixed location")?
        };
        let view =
            before.model.levels.iter().find(|level| level.level == ctx.problem.level).ok_or("trial level missing")?;
        let object = view.objects.iter().find(|object| object.id == usage_id).ok_or("junction view missing")?;
        let mut fixed = object.at.map(|(x, y)| [Some(x), Some(y)]).unwrap_or([None, None]);
        if let Position::Own { x, y } = &problem.objects[own].position {
            for (axis, slot) in [x, y].into_iter().enumerate() {
                if fixed[axis].is_none() {
                    if let Slot::Fixed { value, .. } = slot {
                        fixed[axis] = Some(*value);
                    }
                }
            }
        }
        let mut facts = suggestions(problem, usage, own, |q| fixed_point(&before, problem, q));
        if let Some(value) = fixed[0] {
            facts.insert(0, Suggestion { axis: Axis::X, value });
        }
        if let Some(value) = fixed[1] {
            facts.insert(0, Suggestion { axis: Axis::Y, value });
        }
        let mut candidates = Vec::new();
        let result = junction_completion::complete(role, &facts, 64, |p| {
            if fixed[0].is_none_or(|x| x == p.x) && fixed[1].is_none_or(|y| y == p.y) {
                candidates.push(p);
            }
            Err("collect".into())
        });
        if !matches!(result, Err(junction_completion::CompletionError::Unresolved(_))) || candidates.is_empty() {
            return Err("junction candidate limit or invalid coordinate".into());
        }
        plans.push(Plan { end: junction.span.end, usage_id, fixed, candidates });
    }
    let mut indexes = vec![0usize; plans.len()];
    let mut last_error = String::from("no candidates");
    // the trials read the level's file back, about as long each as the one read above
    let cost = (before_text.len() as u64).saturating_mul(TRIAL_WORK_PER_BYTE);
    for attempt in 0.. {
        if late() {
            return Err(RAN_OUT.into());
        }
        if !(first_free && attempt == 0) && meter.is_some_and(|meter| !meter.permit(cost)) {
            return Err(WORK_RAN_OUT.into());
        }
        *used += 1;
        let mut trial = record.clone();
        let targets: Vec<_> = plans.iter().zip(&indexes).map(|(p, &i)| (p.usage_id.clone(), p.candidates[i])).collect();
        for (plan, &index) in plans.iter().zip(&indexes).rev() {
            let q = plan.candidates[index];
            let place = match plan.fixed {
                [Some(_), Some(_)] => String::new(),
                [Some(_), None] => format!(" => @PLACE(y={})", q.y),
                [None, Some(_)] => format!(" => @PLACE(x={})", q.x),
                [None, None] => format!(" => @PLACE({}, {})", q.x, q.y),
            };
            trial.insert_str(plan.end, &place);
        }
        let (reading, numbered, text) = read_with_text(ctx, &finisher, &trial)?;
        let after = reading.interpretation.clone();
        let after_problem =
            after.problems.iter().find(|p| p.level == ctx.problem.level).ok_or("trial problem missing")?;
        let added = added_fact_indices(
            ctx.problem,
            after_problem,
            &ctx.original.doc.levels[ctx.problem.level].file,
            &line_map,
            &after,
            &auxiliary,
        )
        .map_err(str::to_owned)?;
        let valid = validate_interpreted_trial(TrialValidation {
            original: ctx.original,
            original_problem: ctx.problem,
            host_file: &ctx.original.doc.levels[ctx.problem.level].file,
            line_map: &line_map,
            moved: &moved,
            kept: ctx.kept,
            before: &before,
            after: &after,
            level: ctx.problem.level,
            targets: &targets,
            added_facts: &added,
            tolerance: ctx.tolerance,
            auxiliary: &auxiliary,
        });
        if let Some(whole_before) = &whole_before {
            let whole_after = whole_as_well(ctx, &text).expect("the whole document read as well");
            same_level_part(ctx, &after, &whole_after);
            let file = &ctx.original.doc.levels[ctx.problem.level].file;
            let whole_problem = whole_after.problems.iter().find(|p| p.level == ctx.problem.level);
            let whole_added = whole_problem
                .and_then(|wp| added_fact_indices(ctx.problem, wp, file, &line_map, &whole_after, &auxiliary).ok());
            let whole_valid = match whole_added {
                Some(added) => validate_interpreted_trial(TrialValidation {
                    original: ctx.original,
                    original_problem: ctx.problem,
                    host_file: file,
                    line_map: &line_map,
                    moved: &moved,
                    kept: ctx.kept,
                    before: whole_before,
                    after: &whole_after,
                    level: ctx.problem.level,
                    targets: &targets,
                    added_facts: &added,
                    tolerance: ctx.tolerance,
                    auxiliary: &auxiliary,
                }),
                None => Err("the facts added, read of the whole document".into()),
            };
            // the check of the level's file decides as the check of the whole document does
            assert_eq!(valid, whole_valid, "the trial's check of the level's file alone");
        }
        match valid {
            Ok(()) => {
                let trials = attempt + 1;
                let elapsed = start.elapsed();
                return Ok(Completion { record: trial, numbered, reading, text, trials, elapsed });
            }
            Err(e) => {
                last_error = e;
                if let Some(d) = after.diagnostics().iter().find(|d| {
                    matches!(d.severity, rnl_runtime::diag::Severity::Error | rnl_runtime::diag::Severity::Violation)
                }) {
                    last_error.push_str(&format!(": {}: {}", d.code, d.message));
                }
            }
        }
        let mut advanced = false;
        for i in (0..indexes.len()).rev() {
            indexes[i] += 1;
            if indexes[i] < plans[i].candidates.len() {
                advanced = true;
                break;
            }
            indexes[i] = 0;
        }
        if !advanced {
            break;
        }
    }
    Err(format!("junction placement unresolved after every candidate was tried: {last_error}"))
}

/// The record with the dots that can be placed: what [`Partial::record`] holds, and the dots left
/// out, by their index in [`Written::junctions`], with why.
pub struct Partial {
    pub record: String,
    /// `record` finished with the check of its numbers, as [`Completion::numbered`]
    pub numbered: String,
    /// The document read with `numbered` by the trial that passed, and the text of the level's
    /// file it read, as [`Completion::reading`] and [`Completion::text`]
    pub reading: DocumentReading,
    pub text: String,
    pub trials: usize,
    pub elapsed: std::time::Duration,
    pub dropped: Vec<(usize, String)>,
}

/// Places every dot when [`complete_record`] can; otherwise keeps, in order, each dot that can
/// be placed beside those kept before it, and leaves out the rest. A dot that no place keeps the
/// facts of the level for costs only itself: the rest of the record is written. The record without
/// any dot must pass the same checks, or nothing is written: what fails then is not the dots'.
pub fn complete_what_can_be(ctx: &Context<'_>, written: &Written) -> Result<Partial, String> {
    complete_what_can_be_by(ctx, written, None, None)
}

/// [`complete_what_can_be`] with no trial begun after `deadline`, and every trial but the first
/// charged to `meter`: the dots not tried by the deadline are left out, each with [`RAN_OUT`], and
/// those whose places the meter left untried with [`WORK_RAN_OUT`]. The first trial, of every dot,
/// and the record without any dot are tried all the same, since nothing is written that does not
/// read back as it was solved.
pub fn complete_what_can_be_by(
    ctx: &Context<'_>,
    written: &Written,
    deadline: Option<&Deadline>,
    meter: Option<&rnl_solver::WorkMeter<'_>>,
) -> Result<Partial, String> {
    let start = crate::solve::Stopwatch::start();
    // one meter for the trials of every stage, so that the work of a level's dots stays within a
    // share of its limit however many dots it has; the record without any dot is checked beyond it
    let mut trials = 0;
    let why = match complete_within(ctx, written, meter, true, &mut trials, deadline) {
        Ok(done) => return Ok(Partial::of(done, trials, start.elapsed(), Vec::new())),
        Err(why) => why,
    };
    let bare = match complete_within(ctx, &only(written, &[]), None, true, &mut 0, None) {
        Ok(bare) => bare,
        // objects lost on reading the record back are lost with the dots or without them
        Err(without) if without.ends_with(LOST) => return Err(without),
        Err(without) => return Err(format!("{why}; without any dot: {without}")),
    };
    // the dots one by one, in order, each beside those kept before it: a dot kept may leave no
    // place for a later one that could have been placed alone
    let mut kept: Vec<usize> = Vec::new();
    let mut last = None;
    let mut dropped = Vec::new();
    for index in 0..written.junctions.len() {
        if deadline.is_some_and(Deadline::passed) {
            dropped.push((index, RAN_OUT.to_string()));
            continue;
        }
        if meter.is_some_and(|meter| meter.report().reason != rnl_solver::StopReason::Complete) {
            dropped.push((index, WORK_RAN_OUT.to_string()));
            continue;
        }
        let mut with = kept.clone();
        with.push(index);
        match complete_within(ctx, &only(written, &with), meter, false, &mut trials, deadline) {
            Ok(done) => {
                kept = with;
                last = Some(done);
            }
            Err(why) => dropped.push((index, why)),
        }
    }
    Ok(Partial::of(last.unwrap_or(bare), trials, start.elapsed(), dropped))
}

impl Partial {
    fn of(done: Completion, trials: usize, elapsed: std::time::Duration, dropped: Vec<(usize, String)>) -> Partial {
        let Completion { record, numbered, reading, text, .. } = done;
        Partial { record, numbered, reading, text, trials, elapsed, dropped }
    }
}

/// The written record with only the junctions `keep`, by their index in [`Written::junctions`]:
/// the ATTACH statements of the others are taken out, with their separators.
pub fn only(written: &Written, keep: &[usize]) -> Written {
    const SEPARATOR: &str = ";\n  ";
    let mut out = written.clone();
    let mut cuts: Vec<std::ops::Range<usize>> = Vec::new();
    for (index, junction) in written.junctions.iter().enumerate() {
        if keep.contains(&index) {
            continue;
        }
        let span = junction.span.clone();
        let cut = if written.record.get(..span.start).is_some_and(|before| before.ends_with(SEPARATOR)) {
            span.start - SEPARATOR.len()..span.end
        } else if written.record.get(span.end..).is_some_and(|after| after.starts_with(SEPARATOR)) {
            span.start..span.end + SEPARATOR.len()
        } else {
            span
        };
        cuts.push(cut);
    }
    cuts.sort_by_key(|cut| std::cmp::Reverse(cut.start));
    for cut in &cuts {
        out.record.replace_range(cut.clone(), "");
    }
    // the only statement taken out leaves an empty body
    const EMPTY: &str = " {\n  \n}";
    if let Some(body) = out.record.find(EMPTY) {
        out.record.replace_range(body..body + EMPTY.len(), " {}");
    }
    out.junctions = Vec::new();
    for (index, junction) in written.junctions.iter().enumerate() {
        if !keep.contains(&index) {
            continue;
        }
        let shift: usize = cuts.iter().filter(|cut| cut.end <= junction.span.start).map(|cut| cut.len()).sum();
        let mut moved = junction.clone();
        moved.span = junction.span.start - shift..junction.span.end - shift;
        out.junctions.push(moved);
    }
    out
}

#[cfg(test)]
mod comparison_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn repeated_ids_and_literal_strings_keep_their_meaning() {
        let canonical = |a: &str, b: &str| {
            let mut ids = RunningIds::default();
            let mut pair = [a.to_owned(), b.to_owned()];
            for id in &mut pair {
                ids.object(id);
            }
            pair
        };
        assert_ne!(canonical("@12", "@12"), canonical("@7", "@8"));
        assert_eq!(canonical("@12", "@15"), canonical("@7", "@8"));
        assert_ne!(canonical("@123 alpha", ""), canonical("@456 alpha", ""));
        assert_ne!(canonical("@01-a.sp:10:1", ""), canonical("@02-a.sp:10:1", ""));
    }

    #[test]
    fn safety_deadline_tracks_the_callers_clock() {
        struct Steps(Cell<f64>);
        impl rnl_solver::Clock for Steps {
            fn elapsed(&self) -> f64 {
                self.0.get()
            }
        }
        let clock = Steps(Cell::new(40.));
        let deadline = Deadline::at(&clock, 41.);
        assert!(!deadline.passed());
        clock.0.set(41.);
        assert!(deadline.passed());
    }
}
