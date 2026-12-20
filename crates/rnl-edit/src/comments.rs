//! Writing comment records (2.10) at the user's request: adding a comment or a reply, resolving or
//! reopening one, changing its text, deleting it, and making a comment file for a netlist.
//!
//! Each change is made to one file, the entry of the reading, and to its comment records alone:
//! every other byte of it stays as it is, line endings included, and no other file is touched. A
//! tool changes comments only when its user asks (17). A new comment goes at the end of the level's
//! own text, as any new record does ([`record_line`]), in the comment carrier of the file, in the
//! standard form (4.3), its lines at most [`LINE`] characters long; a file without a header record
//! gets one first, which stays the first record of the file (2.8). A comment that is changed keeps
//! its place, its `time` and any marks it does not replace; its head is written anew in the standard form, with
//! `modified=`, the time of the last change (2.8), set to the caller's time.
//!
//! The file is read again with the change, and nothing is written unless the comment reads back
//! with no new error in its lines. Only a header edit can retain an existing body error.
//! The caller supplies the time and randomness of a new `id` ([`Stamp`]), so the same request
//! writes the same text in a test and a web page can give its own.

use std::collections::BTreeMap;

use serde::Deserialize;

use rnl_runtime::diag::{codes, Code, Diag, Loc, Severity, Sink};
use rnl_runtime::host::{file_name, HostDocument, LevelId, LevelKind, Record};
use rnl_runtime::model::{CommentView, LevelView};
use rnl_runtime::source::{normalize, Layered, MemoryProvider, Provider};
use rnl_runtime::syntax::{parse_record_head, Coord, ObjExpr, Params, Value};
use rnl_runtime::writeback::{
    add_header, carried, carrier, carrier_in_mode, record_line, record_type, remove_records, Refused,
};
use rnl_runtime::{Interpretation, Options};

use crate::form::{quote, wrap};
use crate::replace::{Failure, Reading};
use crate::{LINE, VERSION};

/// A change to the comments of a file, as a request names it: `{"op": "add-comment", …}`.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "op", rename_all = "kebab-case", deny_unknown_fields)]
pub enum CommentOp {
    /// A new comment, at the end of a level of the file.
    AddComment {
        /// The title of the level the comment is written in, a subcircuit of the file by its name
        /// or the file by its file name; None for the file level.
        #[serde(default)]
        level: Option<String>,
        /// `scope=`: the subcircuit below the level that the comment is about (2.6), as a comment
        /// file, which has no subcircuit of its own, writes a comment on one of its source.
        #[serde(default)]
        scope: Option<String>,
        /// `anchor=`: what the comment is about, as a reference of RNL, such as `#M1`; None for
        /// the level itself.
        #[serde(default)]
        anchor: Option<String>,
        /// The words; a line break in them is written `\\`.
        #[serde(default)]
        text: String,
        #[serde(default)]
        layer: Option<String>,
        /// `by=`: who wrote it.
        #[serde(default)]
        by: Option<String>,
        /// The marks of its body, each a statement of RNL such as `@RECTANGLE {(-2, -3) (10, 6)}`.
        #[serde(default)]
        marks: Vec<String>,
        /// Where the points of `marks` are: "anchor", the default, offsets from where the anchor is
        /// drawn, as the record holds them (2.10); or "scene", the coordinates of the level, which
        /// the change makes offsets from where the anchor is drawn in this reading.
        #[serde(default)]
        marks_at: Option<String>,
    },
    /// An answer to the comment `to`, written after the last record of the level that holds it,
    /// with its `scope`.
    Reply {
        to: String,
        text: String,
        #[serde(default)]
        by: Option<String>,
    },
    /// `status=`: "resolved", or "open", which is the default and is written by leaving it out;
    /// `modified=` is set to the caller's time.
    SetStatus { id: String, status: String },
    /// New words for a comment; `modified=` is set to the caller's time.
    EditText { id: String, text: String },
    /// Omitted fields stay as written. An empty layer resets it; an empty marks list erases the drawing.
    UpdateComment {
        id: String,
        text: Option<String>,
        layer: Option<String>,
        marks: Option<Vec<String>>,
        marks_at: Option<String>,
    },
    /// Take a comment out of its file, with its thread: every comment record of the file that
    /// answers it, or answers one of those, and so on.
    DeleteComment { id: String },
}

/// What a change takes from its caller: the time, as `2026-12-07T10:02Z` ([`utc_minute`]), the
/// `time=` of a new comment and the `modified=` of a changed one; and a seed for a new `id`
/// ([`new_id`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    pub time: String,
    pub seed: u64,
}

/// The new text of the file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentWritten {
    /// The path of the file, as the reading names it, `/`-separated.
    pub path: String,
    /// Its new text.
    pub text: String,
    /// The `id` of the comment written or changed.
    pub id: String,
    /// The replies taken out with a comment deleted; 0 for every other change.
    pub replies: usize,
}

/// Make the change `op` to the comments of the file `reading.entry`, read with `files`.
pub fn edit_comments(
    reading: &Reading,
    files: &dyn Provider,
    op: &CommentOp,
    stamp: &Stamp,
) -> Result<CommentWritten, Failure> {
    let mut sink = Sink::new();
    let doc =
        rnl_view::read_host_context(reading.entry, reading.dialect, reading.formats, files, reading.options, &mut sink)
            .map_err(Failure::Unreadable)?;
    let file = doc.main().file.clone();
    let path = normalize(&doc.main().path);
    let text = match doc.source(&file) {
        Some(text) => text.to_string(),
        None => files.read(&path).ok_or_else(|| Failure::Unreadable(format!("cannot read {path}")))?,
    };
    let options = Options { generated: true, problems: false, ..reading.options.clone() };
    let reread = |new: &str| {
        let memory = MemoryProvider::new().with(&path, new);
        let both = Layered { layers: vec![&memory, files] };
        rnl_view::interpret_with(reading.entry, reading.dialect, reading.formats, &both, &options)
            .map_err(Failure::Unreadable)
    };
    let shown = file_name(&file).to_string();

    let mut replies = 0;
    // the marks of a new comment, as many as it reads back with
    let mut given = None;
    let (id, updated, lines) = match op {
        CommentOp::AddComment { level, scope, anchor, text: words, by, layer, marks, marks_at } => {
            let scene = validate_marks(marks, marks_at.as_deref())?;
            given = Some(marks.len());
            let level = level_of(&doc, &file, level.as_deref())?;
            let id = new_id(stamp.seed, &ids(&doc));
            let fields = vec![
                ("type", Some("comment".to_string())),
                ("scope", scope.clone()),
                ("anchor", anchor.clone()),
                ("layer", layer.clone().filter(|v| !matches!(v.as_str(), "default" | "purple"))),
                ("id", Some(id.clone())),
                ("by", by.clone()),
                ("time", Some(stamp.time.clone())),
                ("text", if !marks.is_empty() && words.trim().is_empty() { None } else { Some(words_of(words)?) }),
            ];
            let head = written_fields(&fields);
            let (mut new, mut lines) = add(&doc, &file, &text, level, &head, marks, &reread)?;
            if scene && !marks.is_empty() {
                // where the anchor is drawn, as the file reads with the comment, and the marks
                // written again as offsets from it
                let (x, y) = origin(&reread(&new)?, &file, &id, anchor.as_deref())?;
                if (x, y) != (0.0, 0.0) {
                    let marks = marks.iter().map(|m| shifted(m, (-x, -y))).collect::<Result<Vec<_>, _>>()?;
                    (new, lines) = add(&doc, &file, &text, level, &head, &marks, &reread)?;
                }
            }
            (id, new, lines)
        }
        CommentOp::Reply { to, text: words, by } => {
            let (level, parent) = comment(&doc, &file, to)?;
            let id = new_id(stamp.seed, &ids(&doc));
            let scope = head_of(parent)?.get("scope").and_then(string).map(str::to_string);
            let fields = vec![
                ("type", Some("comment".to_string())),
                ("scope", scope),
                ("reply", Some(to.clone())),
                ("id", Some(id.clone())),
                ("by", by.clone()),
                ("time", Some(stamp.time.clone())),
                ("text", Some(words_of(words)?)),
            ];
            let head = written_fields(&fields);
            let (text, lines) = add(&doc, &file, &text, level, &head, &[], &reread)?;
            (id, text, lines)
        }
        CommentOp::SetStatus { id, status } => {
            let value = match status.as_str() {
                "resolved" => Some(quote("resolved")),
                "open" => None,
                other => {
                    return Err(refused(
                        codes::EDIT_FIELD_INVALID,
                        format!("status `{other}` is not open or resolved (2.10)"),
                    ))
                }
            };
            let (_, rec) = comment(&doc, &file, id)?;
            let modified = Some(quote(&stamp.time));
            let (text, lines) = change(&doc, &file, &text, rec, &[("status", value), ("modified", modified)], None)?;
            (id.clone(), text, lines)
        }
        CommentOp::EditText { id, text: words } => {
            let (_, rec) = comment(&doc, &file, id)?;
            let fields = [("text", optional_words(words)?), ("modified", Some(quote(&stamp.time)))];
            let (text, lines) = change(&doc, &file, &text, rec, &fields, None)?;
            (id.clone(), text, lines)
        }
        CommentOp::UpdateComment { id, text: words, layer, marks, marks_at } => {
            let (_, rec) = comment(&doc, &file, id)?;
            let old = head_of(rec)?;
            if (words.is_none() && layer.is_none() && marks.is_none()) || (marks_at.is_some() && marks.is_none()) {
                return Err(refused(codes::EDIT_FIELD_MISSING, "give text, layer or marks; marks_at needs marks"));
            }
            let mut fields = vec![("modified", Some(quote(&stamp.time)))];
            if let Some(layer) = layer {
                fields.push(("layer", (!matches!(layer.as_str(), "" | "default" | "purple")).then(|| quote(layer))));
            }
            if let Some(words) = words {
                fields.push(("text", optional_words(words)?));
            }
            let moved;
            let mut replacement = marks.as_deref();
            if let Some(marks) = replacement {
                given = Some(marks.len());
                if validate_marks(marks, marks_at.as_deref())? && !marks.is_empty() {
                    let (x, y) = origin(&reread(&text)?, &file, id, old.get("anchor").and_then(string))?;
                    moved = marks.iter().map(|m| shifted(m, (-x, -y))).collect::<Result<Vec<_>, _>>()?;
                    replacement = Some(&moved);
                }
            }
            let (text, lines) = change(&doc, &file, &text, rec, &fields, replacement)?;
            (id.clone(), text, lines)
        }
        CommentOp::DeleteComment { id } => {
            let (_, rec) = comment(&doc, &file, id)?;
            let thread = thread_of(&doc, &file, rec);
            replies = thread.len() - 1;
            let text = remove_records(&doc, &file, &text, |_, r| r.file == file && thread.contains(&r.lines));
            (id.clone(), text, None)
        }
    };

    // Re-read the entire result. Only consult a baseline when there is a failure to compare.
    let read = reread(&updated)?;
    if let Some((first, last)) = lines {
        let mut errors: Vec<_> = read
            .diagnostics()
            .into_iter()
            .filter(|d| d.severity == Severity::Error)
            .filter_map(|d| {
                d.loc.as_ref().filter(|l| l.file == file && (first..=last).contains(&l.line)).map(|l| (l, d))
            })
            .collect();
        if !errors.is_empty()
            && matches!(
                op,
                CommentOp::SetStatus { .. } | CommentOp::EditText { .. } | CommentOp::UpdateComment { marks: None, .. }
            )
        {
            let before = reread(&text)?;
            let old = comment(&before.doc, &file, &id)?.1;
            let new = comment(&read.doc, &file, &id)?.1;
            retain_new_errors(&before, old, new, &mut errors)?;
        }
        let mut problems: Vec<_> = errors.into_iter().map(|(loc, d)| (loc.line, d.message.clone())).collect();
        problems.sort();
        problems.dedup();
        if let Some((line, message)) = problems.first() {
            let more = if problems.len() > 1 { format!(", and {} more", problems.len() - 1) } else { String::new() };
            return Err(refused(
                codes::WRITEBACK_COMMENT_UNREAD,
                format!("the comment is not written: line {line} of {shown}: {message}{more}"),
            ));
        }
    }
    let found = comments_with(&read.doc, &file, &id).len();
    let expected = usize::from(lines.is_some());
    if found != expected {
        return Err(refused(
            codes::WRITEBACK_COMMENT_UNREAD,
            format!(
                "the comment is not written: {shown} reads back with {found} comment records of the id {id}, not \
                 {expected}"
            ),
        ));
    }
    if given.is_some() && read.model.levels.iter().any(over_budget) {
        let before = reread(&text)?;
        for level in read.model.levels.iter().filter(|l| over_budget(l)) {
            if level.comments.iter().any(|c| c.file == file && c.id.as_deref() == Some(&id))
                || !unchanged_budget(&before, level)
            {
                return Err(refused(
                    codes::WRITEBACK_COMMENT_UNREAD,
                    "a drawing level exceeds its comment point budget (1.6, 2.10)",
                ));
            }
        }
    }
    if matches!(op, CommentOp::UpdateComment { .. } | CommentOp::EditText { .. }) {
        for c in read
            .model
            .levels
            .iter()
            .flat_map(|l| &l.comments)
            .filter(|c| c.file == file && c.id.as_deref() == Some(id.as_str()))
        {
            if c.text.trim().is_empty() && (c.marks.is_empty() || c.reply.is_some()) {
                return Err(refused(
                    codes::EDIT_FIELD_MISSING,
                    "a comment needs text or marks; a reply needs text (2.10)",
                ));
            }
        }
    }
    // each mark given is drawn as one: none is a statement the reader takes for no mark, such as an
    // alias of another keyword
    if let Some(given) = given {
        let read: Vec<usize> = read
            .model
            .levels
            .iter()
            .flat_map(|l| &l.comments)
            .filter(|c| c.file == file && c.id.as_deref() == Some(id.as_str()))
            .map(|c| c.marks.len())
            .collect();
        if let Some(&marks) = read.iter().find(|&&n| n != given) {
            return Err(refused(
                codes::WRITEBACK_COMMENT_UNREAD,
                format!(
                    "the comment is not written: {shown} reads it back with {marks} marks, not the {given} given; each is one graphic of 2.10"
                ),
            ));
        }
    }
    Ok(CommentWritten { path, text: updated, id, replies })
}

/// Match errors only inside the unchanged body. Wrapping a header can move the opening
/// brace across both columns and lines. Consume each prior error at most once.
fn retain_new_errors(
    before: &Interpretation,
    old: &Record,
    new: &Record,
    errors: &mut Vec<(&Loc, &Diag)>,
) -> Result<(), Failure> {
    fn body(rec: &Record) -> Result<(&str, Loc), Failure> {
        let head = head_of(rec)?;
        let end = rec.text.char_indices().nth(head.end).map_or(rec.text.len(), |(byte, _)| byte);
        let text = rec.text[end..].trim_start();
        Ok((text, rec.loc(head.end + rec.text[end..].chars().take_while(|c| c.is_whitespace()).count())))
    }

    let (old_body, from) = body(old)?;
    let (new_body, to) = body(new)?;
    if old_body != new_body {
        return Ok(());
    }
    let end = old.loc(old.text.chars().count());
    let start = old.loc(0);
    let mut known = BTreeMap::new();
    for d in before.diagnostics().into_iter().filter(|d| d.severity == Severity::Error) {
        let Some(at) = &d.loc else { continue };
        let (line, col) = if at >= &from && at < &end {
            let col = if at.line == from.line { to.col + (at.col - from.col) } else { at.col };
            (to.line + (at.line - from.line), col)
        } else if d.code == codes::COMMENT_BODY_STATEMENT && *at == start {
            // The per-level point limit is reported at the start of the record.
            let first = new.loc(0);
            (first.line, first.col)
        } else {
            continue;
        };
        *known.entry((line, col, d.code, d.message.as_str())).or_insert(0usize) += 1;
    }
    errors.retain(|(loc, d)| {
        let Some(n) = known.get_mut(&(loc.line, loc.col, d.code, d.message.as_str())) else { return true };
        if *n == 0 {
            return true;
        }
        *n -= 1;
        false
    });
    Ok(())
}

fn over_budget(level: &LevelView) -> bool {
    level.comments.iter().any(|c| c.over_budget)
}

/// A write can shift subsequent source lines. On an unrelated level the same comments
/// must still use the same numbers of points, with the same omissions, in the same order.
fn unchanged_budget(before: &Interpretation, level: &LevelView) -> bool {
    fn charge(c: &CommentView) -> (&str, Option<&str>, bool, usize) {
        (&c.file, c.id.as_deref(), c.over_budget, c.marks.iter().map(|m| m.points.len()).sum())
    }
    before
        .model
        .levels
        .iter()
        .find(|l| l.level == level.level && l.file == level.file && l.title == level.title)
        .is_some_and(|l| l.comments.iter().map(charge).eq(level.comments.iter().map(charge)))
}

fn validate_marks(marks: &[String], marks_at: Option<&str>) -> Result<bool, Failure> {
    let scene = match marks_at {
        None | Some("anchor") => false,
        Some("scene") => true,
        Some(other) => {
            return Err(refused(codes::EDIT_FIELD_INVALID, format!("marks_at `{other}` is not anchor or scene (2.10)")))
        }
    };
    for mark in marks {
        read_mark(mark)?;
    }
    Ok(scene)
}

/// Refuse the mark `mark` unless it reads as one statement of RNL, a graphic: not free text alone,
/// as a member of free text is empty (3.3, 4.1), and not two statements. That it is one of the
/// graphics of a comment's body, at literal points, is for the reading of the record (2.10).
fn read_mark(mark: &str) -> Result<(), Failure> {
    let ast = rnl_runtime::syntax::parse_record(&format!("@RNL {{ {mark} }}"));
    let error = match (&ast.error, &ast.body) {
        (Some((error, _)), _) => Some(error.message.clone()),
        (None, Some(body)) => body.members.iter().find_map(|m| mark_points(m, |_| {}).err()),
        (None, None) => Some("it has no body".to_string()),
    };
    if let Some(message) = error {
        return Err(refused(codes::EDIT_FIELD_INVALID, format!("the mark `{mark}` does not read: {message}")));
    }
    let statements = ast.body.as_ref().map_or(0, |b| {
        b.members.iter().filter(|m| !m.segments.is_empty() || !m.free_words.is_empty() || !m.binds.is_empty()).count()
    });
    let graphic =
        ast.body.as_ref().is_some_and(|b| b.members.iter().any(|m| m.segments.iter().any(|s| s.call.is_some())));
    if statements != 1 || !graphic {
        return Err(refused(
            codes::EDIT_FIELD_INVALID,
            format!(
                "the mark `{mark}` is not one graphic: a mark is one of TEXT, LINE, RECTANGLE, CIRCLE, ELLIPSE, ARC and BEZIER at literal points (2.10)"
            ),
        ));
    }
    Ok(())
}

/// Inspect nested point sets on the heap, both on validation and coordinate conversion.
fn mark_points<'a>(
    m: &'a rnl_runtime::syntax::Member,
    mut visit: impl FnMut(&'a rnl_runtime::syntax::Point),
) -> Result<(), String> {
    let mut stack = vec![m];
    while let Some(member) = stack.pop() {
        if let Some(error) = &member.error {
            return Err(error.message.clone());
        }
        for arg in member.segments.iter().flat_map(|s| &s.args).rev() {
            match &arg.obj {
                ObjExpr::Point(p) => visit(p),
                ObjExpr::Set(set) => stack.extend(set.members.iter().rev().map(|m| m.as_ref())),
                ObjExpr::Ref(_) => {}
            }
        }
    }
    Ok(())
}

/// The text of a comment file for the netlist `source`, a file name beside it, in `dialect`,
/// "spice" or "spectre": a title, the include of the source, so that its levels and records are
/// read as they are (6.1), and the header record (2.8). A Spectre comment file goes into Spectre's
/// language first, as a file that is not a `.scs` file starts in SPICE's (2.2).
pub fn comment_file(source: &str, dialect: &str) -> Result<String, Failure> {
    if source.is_empty() || source.contains(['"', '\n', '\r']) {
        return Err(refused(codes::EDIT_FIELD_INVALID, format!("`{source}` is not a file name a netlist includes")));
    }
    let header = crate::header(&[], "*", VERSION);
    let lines = match dialect {
        "spice" => vec![format!("* comments for {source}"), format!(".include \"{source}\""), format!("* {header}")],
        "spectre" => vec![
            format!("* comments for {source}"),
            "simulator lang=spectre".to_string(),
            format!("include \"{source}\""),
            format!("// {header}"),
        ],
        other => {
            return Err(refused(codes::EDIT_DIALECT_UNKNOWN, format!("dialect \"{other}\" is not spice or spectre")))
        }
    };
    Ok(lines.iter().map(|l| format!("{l}\n")).collect())
}

/// A new `id`: six characters of `0-9a-z`, drawn from `seed`, and none of `taken`.
pub fn new_id(seed: u64, taken: &[String]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut state = seed;
    loop {
        // splitmix64
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let id: String = (0..6).map(|k| DIGITS[((z >> (k * 8)) % 36) as usize] as char).collect();
        if !taken.contains(&id) {
            return id;
        }
    }
}

/// A time as `time=` writes it, UTC to the minute, such as `2026-12-07T10:02Z`, from seconds since
/// 1970-01-01 UTC.
pub fn utc_minute(seconds: i64) -> String {
    let (days, rest) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // the civil date of a day count (Howard Hinnant's days_from_civil, inverted)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{:02}:{:02}Z", rest / 3600, rest % 3600 / 60)
}

fn refused(code: Code, message: impl Into<String>) -> Failure {
    Failure::Refused(Refused { code, message: message.into() })
}

fn optional_words(words: &str) -> Result<Option<String>, Failure> {
    Ok(if words.trim().is_empty() { None } else { Some(quote(&words_of(words)?)) })
}

/// The words of a comment as `text=` holds them: a line break is `\\` (2.10, 13.6).
fn words_of(words: &str) -> Result<String, Failure> {
    let words = words.replace("\r\n", "\n").replace('\r', "\n");
    if words.trim().is_empty() {
        return Err(refused(codes::EDIT_FIELD_MISSING, "a comment has words: its text is empty (2.10)"));
    }
    Ok(words.split('\n').collect::<Vec<_>>().join("\\\\"))
}

/// The fields given, each as `name="value"`, in their order.
fn written_fields(fields: &[(&str, Option<String>)]) -> Vec<(String, String)> {
    fields.iter().filter_map(|(name, value)| Some((name.to_string(), quote(value.as_ref()?)))).collect()
}

fn string(v: &Value) -> Option<&str> {
    match v {
        Value::Str(s) => Some(s),
        _ => None,
    }
}

/// The level of the file titled `title`, or its file level.
fn level_of(doc: &HostDocument, file: &str, title: Option<&str>) -> Result<LevelId, Failure> {
    let Some(title) = title else { return Ok(0) };
    let named = |lv: &rnl_runtime::host::Level| {
        lv.kind != LevelKind::Package
            && (lv.title() == title || (lv.kind == LevelKind::Subckt && lv.same_name(&lv.name, title)))
    };
    if let Some(k) = doc.levels.iter().position(|lv| lv.file == file && named(lv)) {
        return Ok(k);
    }
    let shown = file_name(file);
    match doc.levels.iter().find(|lv| named(lv)) {
        Some(lv) => Err(refused(
            codes::WRITEBACK_COMMENT_LEVEL_ELSEWHERE,
            format!(
                "the level {title} is in {}, not in {shown}: write the comment at a level of {shown}, with scope= for \
                 a subcircuit below it",
                file_name(&lv.file)
            ),
        )),
        None => {
            Err(refused(codes::WRITEBACK_REPLACE_LEVEL_NOT_FOUND, format!("no level of {shown} is titled {title}")))
        }
    }
}

/// The head of a record, which a record that was read has.
fn head_of(rec: &Record) -> Result<Params, Failure> {
    parse_record_head(&rec.text)
        .ok_or_else(|| refused(codes::WRITEBACK_COMMENT_UNREAD, "the comment record has no head it can be read by"))
}

/// The comment records of `file` whose `id` is `id`, each with its level.
fn comments_with<'a>(doc: &'a HostDocument, file: &str, id: &str) -> Vec<(LevelId, &'a Record)> {
    all_comments(doc).into_iter().filter(|(_, r)| r.file == file && id_of(r).as_deref() == Some(id)).collect()
}

/// The comment records of the reading, each once, with its level.
fn all_comments(doc: &HostDocument) -> Vec<(LevelId, &Record)> {
    let mut out: Vec<(LevelId, &Record)> = Vec::new();
    for (k, lv) in doc.levels.iter().enumerate() {
        for r in lv.records.iter().filter(|r| record_type(r) == "comment") {
            // a file read twice, such as a library section selected twice, has its records once
            if !out.iter().any(|(_, o)| (&o.file, o.lines) == (&r.file, r.lines)) {
                out.push((k, r));
            }
        }
    }
    out
}

fn id_of(rec: &Record) -> Option<String> {
    parse_record_head(&rec.text)?.get("id").and_then(string).map(str::to_string)
}

/// The `id`s of the comments of the reading, in all its files.
fn ids(doc: &HostDocument) -> Vec<String> {
    all_comments(doc).into_iter().filter_map(|(_, r)| id_of(r)).collect()
}

/// The lines of the comment record `rec` and of the thread under it: every comment record of `file`
/// that answers it, or answers one of those, and so on, each once, so that a cycle of replies ends.
fn thread_of(doc: &HostDocument, file: &str, rec: &Record) -> Vec<(u32, u32)> {
    let comments: Vec<&Record> = all_comments(doc).into_iter().map(|(_, r)| r).filter(|r| r.file == file).collect();
    let mut taken = vec![rec.lines];
    let mut answered: Vec<String> = id_of(rec).into_iter().collect();
    while let Some(id) = answered.pop() {
        for r in &comments {
            if !taken.contains(&r.lines) && reply_of(r).as_deref() == Some(id.as_str()) {
                taken.push(r.lines);
                answered.extend(id_of(r));
            }
        }
    }
    taken
}

fn reply_of(rec: &Record) -> Option<String> {
    parse_record_head(&rec.text)?.get("reply").and_then(string).map(str::to_string)
}

/// The comment `id` of `file`, with its level.
fn comment<'a>(doc: &'a HostDocument, file: &str, id: &str) -> Result<(LevelId, &'a Record), Failure> {
    if let Some(&found) = comments_with(doc, file, id).first() {
        return Ok(found);
    }
    let shown = file_name(file);
    match all_comments(doc).into_iter().find(|(_, r)| id_of(r).as_deref() == Some(id)) {
        Some((_, r)) => Err(refused(
            codes::WRITEBACK_COMMENT_ELSEWHERE,
            format!(
                "the comment {id} is in {}, not in {shown}: a comment is changed in the file that holds it",
                file_name(&r.file)
            ),
        )),
        None => {
            Err(refused(codes::WRITEBACK_COMMENT_NOT_FOUND, format!("no comment record has the id {id} in {shown}")))
        }
    }
}

/// The refusal of a comment whose `part` has a token that no line holds: only a string value is
/// written in pieces, and a tool does not write a longer line (2.2, 3.7).
fn token_too_long(part: &str) -> Failure {
    refused(
        codes::WRITEBACK_COMMENT_TOKEN_TOO_LONG,
        format!(
            "the comment is not written: its {part} has a token that does not fit on a line of {LINE} characters, \
             and only a string value is written in pieces (2.2, 3.7)"
        ),
    )
}

/// A comment record in the standard form, for the carrier `marker`: its head on one line when it
/// fits, else broken after its commas, a long string value in pieces; its marks one a line.
fn record(head: &[(String, String)], marks: &[String], marker: &str) -> Result<String, Failure> {
    // "* " carries the record
    let width = LINE.saturating_sub(marker.len() + 1);
    let fields: Vec<String> = head.iter().map(|(name, value)| format!("{name}={value}")).collect();
    let open = format!("@RNL({}) {}", fields.join(", "), if marks.is_empty() { "{}" } else { "{" });
    // a long string value is written in pieces (3.7)
    let mut out = wrap(&open, width, 2);
    if out.iter().any(|l| l.chars().count() > width) {
        return Err(token_too_long("head"));
    }
    for (k, mark) in marks.iter().enumerate() {
        let mark = if k + 1 < marks.len() { format!("{};", mark.trim()) } else { mark.trim().to_string() };
        let lines = wrap(&mark, width.saturating_sub(2), 4);
        if lines.iter().any(|l| l.chars().count() + 2 > width) {
            return Err(token_too_long(&format!("mark `{mark}`")));
        }
        out.extend(lines.into_iter().map(|l| format!("  {l}")));
    }
    if !marks.is_empty() {
        out.push("}".into());
    }
    Ok(out.join("\n"))
}

/// Where the marks of the comment `id`, as the file `read` reads with it, start: where its anchor is
/// drawn. Refused when the anchor is not found or has no position, or the comment is about levels
/// where it is drawn in different places (2.6, 2.10).
fn origin(
    read: &rnl_runtime::Interpretation,
    file: &str,
    id: &str,
    anchor: Option<&str>,
) -> Result<(f64, f64), Failure> {
    let what = anchor.map_or_else(|| "the level".to_string(), |a| format!("the anchor {a}"));
    let listed: Vec<Option<(f64, f64)>> = read
        .model
        .levels
        .iter()
        .flat_map(|l| &l.comments)
        .filter(|c| c.file == file && c.id.as_deref() == Some(id))
        .map(|c| c.origin)
        .collect();
    let refuse = |why: &str| {
        refused(
            codes::WRITEBACK_COMMENT_NO_ORIGIN,
            format!(
                "the comment is not written: its marks are in the coordinates of the level, and {what} {why} (2.10)"
            ),
        )
    };
    match listed.as_slice() {
        [] => Err(refuse("is in no level drawn")),
        all if all.iter().any(Option::is_none) => {
            Err(refuse("is not found or has no position yet, which they would be offsets from"))
        }
        [first, rest @ ..] if rest.iter().any(|o| o != first) => {
            Err(refuse("is drawn at different places in the levels the comment is about"))
        }
        [first, ..] => Ok(first.expect("a position")),
    }
}

/// The mark `mark`, a statement of RNL, with each of its points moved by `by`; the rest of it as it
/// is written, a reference too. Refused when a point is not two numbers, as it could not be moved.
fn shifted(mark: &str, by: (f64, f64)) -> Result<String, Failure> {
    const OPEN: &str = "@RNL { ";
    let wrapped = format!("{OPEN}{mark} }}");
    let ast = rnl_runtime::syntax::parse_record(&wrapped);
    let not_a_mark = || {
        refused(
            codes::EDIT_FIELD_INVALID,
            format!("the mark `{mark}` does not read as a statement of RNL: its points cannot be moved (2.10)"),
        )
    };
    let body = ast.body.as_ref().filter(|_| ast.error.is_none()).ok_or_else(not_a_mark)?;
    let mut points = Vec::new();
    for m in &body.members {
        // a point the reader cannot read, such as `(10, $Y)`, is an error of its member
        mark_points(m, |p|points.push(p)).map_err(|message| {
            refused(
                codes::EDIT_FIELD_INVALID,
                format!(
                    "a point of the mark `{mark}` is not two numbers: with marks_at scene its place cannot be moved: {message} (2.10)"
                ),
            )
        })?;
    }
    // the spans are of characters, as the reader counts them
    let chars: Vec<char> = wrapped.chars().collect();
    let mut out = String::new();
    let mut at = OPEN.chars().count();
    points.sort_by_key(|p| p.start);
    for p in points {
        let (Coord::Num(x), Coord::Num(y)) = (&p.x, &p.y) else {
            let written: String = chars[p.start..p.end].iter().collect();
            return Err(refused(
                codes::EDIT_FIELD_INVALID,
                format!(
                    "the point {written} of the mark `{mark}` is not two numbers: with marks_at scene its place cannot be moved (2.10)"
                ),
            ));
        };
        out.extend(&chars[at..p.start]);
        out.push_str(&crate::form::point([x + by.0, y + by.1]));
        at = p.end;
    }
    let end = chars.len() - " }".chars().count();
    out.extend(&chars[at..end]);
    Ok(out)
}

/// The lines a change writes, the first and the last, 1-based.
type Written = (String, Option<(u32, u32)>);

/// Add a comment record at the end of `level`, giving the file a header record first when it has
/// none.
fn add(
    doc: &HostDocument,
    file: &str,
    text: &str,
    level: LevelId,
    head: &[(String, String)],
    marks: &[String],
    reread: &dyn Fn(&str) -> Result<rnl_runtime::Interpretation, Failure>,
) -> Result<Written, Failure> {
    let with_header = add_header(doc, file, text, |marker| crate::header(&[], marker, VERSION));
    let reading;
    let doc = if with_header == text {
        doc
    } else {
        reading = reread(&with_header)?;
        &reading.doc
    };
    let text = with_header;
    let at = record_line(doc, level, &text).map_err(|(a, b)| {
        refused(
            codes::WRITEBACK_COMMENT_NO_PLACE,
            format!(
                "the comment is not written: {} has no place for a record, lines {a} to {b} of {} (2.2)",
                doc.levels[level].title(),
                file_name(file)
            ),
        )
    })?;
    let marker = carrier_in_mode(doc, file, at, carrier(doc, file, &text));
    let written = record(head, marks, marker)?;
    let count = carried(&written, marker).len() as u32;
    let new = rnl_runtime::writeback::append_record(doc, level, &text, &written);
    Ok((new, Some((at, at + count - 1))))
}

// Keep extension values even when this core does not interpret their fields.
fn header_value(value: &Value) -> String {
    match value {
        Value::Str(s) => quote(s),
        Value::Num { text, .. } => text.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Word(w) => w.clone(),
        Value::Hole(w) => format!("?{w}"),
        Value::Arr(a) => format!("[{}]", a.iter().map(header_value).collect::<Vec<_>>().join(", ")),
    }
}

/// Write the record `rec` again with each field of `set` given its value, or left out when None.
fn change(
    doc: &HostDocument,
    file: &str,
    text: &str,
    rec: &Record,
    set: &[(&str, Option<String>)],
    marks: Option<&[String]>,
) -> Result<Written, Failure> {
    let params = head_of(rec)?;
    let mut head: Vec<(String, String)> = Vec::new();
    for named in &params.named {
        let name = if named.quoted { quote(&named.name) } else { named.name.clone() };
        head.push((name, header_value(&named.value)));
    }
    for (name, value) in set {
        let at = head.iter().position(|(n, _)| n == name);
        match (at, value) {
            (Some(k), Some(v)) => head[k].1 = v.clone(),
            (Some(k), None) => {
                head.remove(k);
            }
            // a new field goes before `text`, as the standard form writes it, or last
            (None, Some(v)) => {
                let k = head.iter().position(|(n, _)| n == "text").unwrap_or(head.len());
                head.insert(k, (name.to_string(), v.clone()));
            }
            (None, None) => {}
        }
    }
    const ORDER: [&str; 10] = ["type", "scope", "anchor", "reply", "layer", "id", "by", "time", "status", "modified"];
    head.sort_by_key(|(n, _)| ORDER.iter().position(|k| k == n).unwrap_or(ORDER.len() + usize::from(n == "text")));
    let line = rec.lines.0;
    let marker = carrier_in_mode(doc, file, line, carrier(doc, file, text));
    if let Some(marks) = marks {
        let new = record(&head, marks, marker)?;
        let count = new.lines().count() as u32;
        let text = rnl_runtime::writeback::rewrite_record(doc, file, text, rec, Some(&new));
        return Ok((text, Some((line, line + count - 1))));
    }
    // the body as it is written, from its `{`; the head ends at a character, not a byte
    let end = rec.text.char_indices().nth(params.end).map_or(rec.text.len(), |(byte, _)| byte);
    let body = rec.text[end..].trim_start();
    let fields: Vec<String> = head.iter().map(|(name, value)| format!("{name}={value}")).collect();
    let width = LINE.saturating_sub(marker.len() + 1);
    let mut first = wrap(&format!("@RNL({})", fields.join(", ")), width, 2);
    if first.iter().any(|l| l.chars().count() > width) {
        return Err(token_too_long("head"));
    }
    let mut body_lines = body.split('\n');
    let opening = body_lines.next().unwrap_or("{}");
    let last = first.pop().unwrap_or_default();
    first.push(format!("{last} {opening}"));
    // the lines after the first keep what follows their carrier, less the one space after it
    first.extend(body_lines.map(|l| l.strip_prefix(' ').unwrap_or(l).to_string()));
    let new = first.join("\n");
    let count = new.lines().count() as u32;
    let text = rnl_runtime::writeback::rewrite_record(doc, file, text, rec, Some(&new));
    Ok((text, Some((line, line + count - 1))))
}
