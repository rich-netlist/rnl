//! Parser for one record (standard chapters 3 and 4).
//!
//! The parser is scannerless: free text (3.3) and comments (3.4) are skipped between formal
//! tokens. A syntax error makes the current member fail (7.4); the parser resumes at the next `;`
//! or at the end of the enclosing set. Offsets are character indices into the record text.

use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;

use crate::diag::{codes, Code};

pub type Off = usize;

/// A node id, unique inside one record. Together with the record it identifies a member, segment
/// or reference for memoisation.
pub type NodeId = u32;

const NOT_FREE: &str = "@#&%$?\";={}()[]<>";

/// How deep sets and arrays may nest in a record, a limit of this implementation (1.6): the sets
/// written in a member, `{…}`, and the arrays of a parameter, `[…]`, counted together; the body of
/// the record is not one of them. A member that nests deeper fails, and the record's other members
/// are read. The lists of a TABLE, which may also nest through the names of sets, are held to it
/// too (14.11). Every shell reads this depth on the stack it gives the core.
pub const NESTING_LIMIT: usize = 100;
/// Glued to a reference these are probably part of a host name that needs quotes, such as `vdd!` (3.3).
const GLUED_NOTE: &str = "-!'+/*\\^~|";

pub fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn is_ascii_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// A name in role parentheses or at a parameter-name position: ASCII letters, digits, `_` and any
/// non-ASCII character (3.6, 16.5).
pub fn is_name_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric() || !c.is_ascii()
}

// ---------------------------------------------------------------------------- AST

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num {
        value: f64,
        text: String,
    },
    Str(String),
    Bool(bool),
    Arr(Vec<Value>),
    /// `?name` in a literal position (6.10).
    Hole(String),
    /// An unquoted word: an alias of `true` or `false`, or an error (enumerations are strings).
    Word(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Coord {
    Num(f64),
    /// `_`: the axis is free (3.8).
    Free,
    Hole(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum SubItem {
    One(u64),
    Range(u64, u64, u64),
}

/// A subscript `<…>` or `[…]` after a host name (6.11).
#[derive(Clone, Debug, PartialEq)]
pub struct Sub {
    pub bracket: char,
    pub items: Vec<SubItem>,
}

/// A place counted from the beginning or the end of a set (5.2.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberPlace {
    Index(u64),
    End(u64),
}

impl MemberPlace {
    fn value(self, len: usize) -> i128 {
        match self {
            Self::Index(n) => i128::from(n),
            Self::End(back) => len as i128 - i128::from(back),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PlaceItem {
    One(MemberPlace),
    Range(MemberPlace, MemberPlace, u64),
}

/// Member places in braces directly after a reference (5.2.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberPlaces {
    pub items: Vec<PlaceItem>,
}

impl MemberPlaces {
    pub fn single(&self) -> bool {
        matches!(self.items.as_slice(), [PlaceItem::One(_)])
    }

    /// Zero-based positions that exist, in written order, including repeats. Clip a range before
    /// walking it, so an out-of-range end cannot make the work exceed the set's own size.
    pub fn expand(&self, len: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let last = len as i128;
        for item in &self.items {
            match *item {
                PlaceItem::One(p) => {
                    let p = p.value(len);
                    if p >= 1 && p <= last {
                        out.push((p - 1) as usize);
                    }
                }
                PlaceItem::Range(a, b, step) => {
                    let (a, b, step) = (a.value(len), b.value(len), i128::from(step));
                    if a <= b {
                        let mut p = a + ((1 - a).max(0) + step - 1) / step * step;
                        while p <= b.min(last) {
                            out.push((p - 1) as usize);
                            p += step;
                        }
                    } else {
                        let mut p = a - ((a - last).max(0) + step - 1) / step * step;
                        while p >= b.max(1) {
                            out.push((p - 1) as usize);
                            p -= step;
                        }
                    }
                }
            }
        }
        out
    }
}

impl Sub {
    /// The one number of a subscript that names a single host name, such as `<3>`.
    pub fn single(&self) -> Option<u64> {
        match self.items.as_slice() {
            [SubItem::One(k)] => Some(*k),
            _ => None,
        }
    }

    /// The numbers a subscript expands to, in the written order (6.11).
    pub fn expand(&self) -> Vec<u64> {
        self.iter().collect()
    }

    /// The numbers of [`Sub::expand`], one at a time: a reader that stops at the first name that
    /// names nothing, as `#M<0:5000000>` where there is no `M<0>`, makes none of the others.
    pub fn iter(&self) -> impl Iterator<Item = u64> + '_ {
        self.items.iter().flat_map(|it| {
            // from a toward b by the step, never past b, on the whole range of u64: a step that
            // would pass b, or the end of the numbers, ends the range; one number is a range of one
            let (a, b, s) = match *it {
                SubItem::One(k) => (k, k, 0),
                SubItem::Range(a, b, s) => (a, b, s),
            };
            let mut next = Some(a);
            std::iter::from_fn(move || {
                let k = next?;
                next = if s == 0 || k.abs_diff(b) < s {
                    None
                } else if b >= a {
                    Some(k + s)
                } else {
                    Some(k - s)
                };
                Some(k)
            })
        })
    }

    pub fn text(&self, k: u64) -> String {
        if self.bracket == '<' {
            format!("<{k}>")
        } else {
            format!("[{k}]")
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sep {
    /// `:` a terminal (6.4).
    Term,
    /// `::` a sub-object (6.5).
    Sub,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PathItem {
    pub sep: Sep,
    pub name: String,
    pub quoted: bool,
    pub sub: Option<Sub>,
    pub number: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ref {
    pub id: NodeId,
    /// `#`, `&`, `%`, `$` or `?`.
    pub prefix: char,
    /// None: a bare `#` (this level) or a bare `?` (the symbol's owner), or a number.
    pub name: Option<String>,
    pub quoted: bool,
    pub sub: Option<Sub>,
    pub places: Option<MemberPlaces>,
    pub path: Vec<PathItem>,
    pub start: Off,
    pub end: Off,
    /// The spelling as written when a `$` alias was read as its original (16.5).
    pub written: Option<String>,
    /// `%#` and a number, such as `%#3`: an object without a name, which the record of the solver
    /// refers to by its number (the draft 0.3, 5.9). Read only in a file of the draft.
    pub number: Option<u64>,
}

impl Ref {
    pub fn text(&self) -> String {
        let mut s = String::new();
        s.push(self.prefix);
        if let Some(n) = &self.name {
            s.push_str(n);
        }
        if let Some(k) = self.number {
            s.push_str(&format!("#{k}"));
        }
        if self.sub.is_some() {
            s.push_str("<…>");
        }
        if self.places.is_some() {
            s.push_str("{…}");
        }
        for p in &self.path {
            s.push_str(if p.sep == Sep::Term { ":" } else { "::" });
            s.push_str(&p.name);
        }
        s
    }

    /// The bare `#`: this level (6.3).
    pub fn is_bare_level(&self) -> bool {
        self.prefix == '#' && self.name.is_none() && self.path.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Point {
    pub x: Coord,
    pub y: Coord,
    pub start: Off,
    pub end: Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SetExpr {
    pub id: NodeId,
    pub members: Vec<Rc<Member>>,
    pub start: Off,
    pub end: Off,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ObjExpr {
    Ref(Ref),
    Point(Point),
    Set(Rc<SetExpr>),
}

impl ObjExpr {
    pub fn start(&self) -> Off {
        match self {
            ObjExpr::Ref(r) => r.start,
            ObjExpr::Point(p) => p.start,
            ObjExpr::Set(s) => s.start,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arg {
    pub obj: ObjExpr,
    pub role: Option<String>,
    /// A role written in quotes is always the name itself, never an alias (16.5).
    pub role_quoted: bool,
    pub start: Off,
    pub end: Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub name: String,
    pub value: Value,
    pub quoted: bool,
    pub off: Off,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Params {
    pub positional: Vec<Value>,
    pub named: Vec<Named>,
    pub start: Off,
    pub end: Off,
}

impl Params {
    pub fn get(&self, name: &str) -> Option<&Value> {
        let mut fields = self.named.iter().filter(|n| n.name == name);
        let field = fields.next()?;
        // A repeated record-head field is absent, including for readers that classify
        // generated/header records before interpretation (2.8).
        fields.next().is_none().then_some(&field.value)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub kw: String,
    pub params: Option<Params>,
    pub start: Off,
    pub end: Off,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub id: NodeId,
    pub args: Vec<Arg>,
    pub call: Option<Call>,
    pub start: Off,
    pub end: Off,
    /// Not the first segment of its member.
    pub piped: bool,
}

/// A name bound by `%x =` (first token of a member) or `=> %x` (after a segment), 4.2 rules 3 and 8.
#[derive(Clone, Debug, PartialEq)]
pub struct Bind {
    pub prefix: char,
    pub name: String,
    pub off: Off,
    /// The index of the segment whose result the name binds.
    pub after: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub id: NodeId,
    pub binds: Vec<Bind>,
    pub segments: Vec<Segment>,
    pub start: Off,
    pub end: Off,
    pub error: Option<ParseError>,
    pub error_pos: Off,
    /// Free-text words with their offsets, for the recommended warnings of 3.3.
    pub free_words: Vec<(String, Off)>,
    /// The spelling of `$` names bound here when a `$` alias was read as its original (16.5).
    pub written: HashMap<String, String>,
}

impl Member {
    /// The last name of the member.
    pub fn bind(&self) -> Option<&Bind> {
        self.binds.last()
    }

    pub fn binds_after(&self, k: usize) -> impl Iterator<Item = &Bind> {
        self.binds.iter().filter(move |b| b.after == k)
    }

    /// Where the member's text begins: its first name or segment, not the free text before it.
    pub fn text_start(&self) -> Off {
        let first = self.segments.first().map(|s| s.start).unwrap_or(self.start);
        self.binds.iter().map(|b| b.off).chain(std::iter::once(first)).min().unwrap_or(first)
    }
}

/// A warning found while reading, with the keyword it concerns when there is one.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// Its kind ([`codes`]).
    pub code: Code,
    pub off: Off,
    pub message: String,
    pub kw: Option<String>,
}

/// A syntax error of a member or a record: its kind ([`codes`]) and its message.
#[derive(Clone, Debug, PartialEq)]
pub struct ParseError {
    pub code: Code,
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecordAst {
    pub header: Option<Params>,
    pub body: Option<Rc<SetExpr>>,
    pub error: Option<(ParseError, Off)>,
    pub notes: Vec<Note>,
}

#[derive(Debug)]
struct SyntaxErr {
    code: Code,
    msg: String,
    pos: Off,
    /// "Expected a …": a point replaces it with its own hint.
    expected: bool,
}

type PResult<T> = Result<T, SyntaxErr>;

// ---------------------------------------------------------------------------- parser

struct Parser {
    t: Vec<char>,
    i: usize,
    notes: Vec<Note>,
    next_id: NodeId,
    /// Read `%#` and a number as a reference, as a file of the draft 0.3 does (5.9); otherwise `%#`
    /// is a lexical error, as in 0.2.
    numbers: bool,
    member_places: bool,
    parameter_errors: bool,
    /// How many sets and arrays the parser is in, the body of the record aside ([`NESTING_LIMIT`]).
    depth: usize,
}

struct OpenSet {
    start: Off,
    id: NodeId,
    members: Vec<Rc<Member>>,
    resume: Option<Box<OpenMember>>,
}

struct OpenMember {
    m_start: Off,
    m_id: NodeId,
    words: Vec<(String, Off)>,
    binds: Vec<Bind>,
    front: Option<(char, String, Off)>,
    segments: Vec<Segment>,
    piped: bool,
    s_start: Off,
    s_id: NodeId,
    args: Vec<Arg>,
    call: Option<Call>,
    last_end: Option<usize>,
    a_start: Off,
}

enum MemberStep {
    PushSet(Off),
    Done(Member),
    Failed(SyntaxErr),
}

impl Parser {
    fn new(text: &str, numbers: bool) -> Parser {
        Parser {
            t: text.chars().collect(),
            i: 0,
            notes: Vec::new(),
            next_id: 0,
            numbers,
            member_places: false,
            parameter_errors: false,
            depth: 0,
        }
    }

    /// `read`, one level of sets and arrays deeper ([`NESTING_LIMIT`]); an error at this point when
    /// that is deeper than the limit.
    fn nested<T>(&mut self, read: impl FnOnce(&mut Parser) -> PResult<T>) -> PResult<T> {
        if self.depth >= NESTING_LIMIT {
            return self.err(
                codes::NESTING_TOO_DEEP,
                format!(
                    "sets and arrays nest more than {NESTING_LIMIT} deep here, a limit of this implementation; the member fails (1.6)"
                ),
            );
        }
        self.depth += 1;
        let read = read(self);
        self.depth -= 1;
        read
    }

    fn id(&mut self) -> NodeId {
        self.next_id += 1;
        self.next_id
    }

    fn n(&self) -> usize {
        self.t.len()
    }

    fn peek(&self) -> Option<char> {
        self.t.get(self.i).copied()
    }

    fn peek_at(&self, k: usize) -> Option<char> {
        self.t.get(self.i + k).copied()
    }

    fn starts_with(&self, s: &str) -> bool {
        self.starts_with_at(self.i, s)
    }

    fn starts_with_at(&self, at: usize, s: &str) -> bool {
        s.chars().enumerate().all(|(k, c)| self.t.get(at + k) == Some(&c))
    }

    fn peek_in(&self, set: &str) -> bool {
        matches!(self.peek(), Some(c) if set.contains(c))
    }

    fn at_end_of_member(&self) -> bool {
        matches!(self.peek(), None | Some(';') | Some('}'))
    }

    fn err<T>(&self, code: Code, msg: impl Into<String>) -> PResult<T> {
        Err(SyntaxErr { code, msg: msg.into(), pos: self.i, expected: false })
    }

    fn err_at<T>(&self, code: Code, msg: impl Into<String>, pos: Off) -> PResult<T> {
        Err(SyntaxErr { code, msg: msg.into(), pos, expected: false })
    }

    fn expected<T>(&self, code: Code, msg: impl Into<String>) -> PResult<T> {
        Err(SyntaxErr { code, msg: msg.into(), pos: self.i, expected: true })
    }

    // ---------------- low level

    /// Whitespace and comments only (3.4, 3.5).
    fn skip_ws(&mut self) -> PResult<()> {
        while let Some(c) = self.peek() {
            if c == ' ' || c == '\t' || c == '\n' || c == '\r' {
                self.i += 1;
            } else if self.starts_with("/*") {
                match self.find("*/", self.i + 2) {
                    Some(j) => self.i = j + 2,
                    None => return self.err(codes::SYNTAX_COMMENT_NOT_CLOSED, "comment not closed"),
                }
            } else {
                break;
            }
        }
        Ok(())
    }

    fn find(&self, s: &str, from: usize) -> Option<usize> {
        (from..self.n()).find(|&j| self.starts_with_at(j, s))
    }

    /// Free text (3.3), whitespace and comments, outside brackets.
    fn skip_free(&mut self, mut words: Option<&mut Vec<(String, Off)>>) -> PResult<()> {
        while self.i < self.n() {
            self.skip_ws()?;
            let Some(c) = self.peek() else { return Ok(()) };
            if is_word_char(c) {
                let j0 = self.i;
                let mut j = self.i;
                while j < self.n() && is_word_char(self.t[j]) {
                    j += 1;
                }
                if let Some(w) = words.as_deref_mut() {
                    w.push((self.t[j0..j].iter().collect(), j0));
                }
                self.i = j;
            } else if NOT_FREE.contains(c) {
                return Ok(());
            } else {
                if c == '|' && words.is_some() {
                    self.notes.push(Note {
                        code: codes::SYNTAX_PIPE_BAR,
                        off: self.i,
                        message: "`|` in free text: a pipe is written `=>` (4.2 rule 3; it was `|` before round D)"
                            .into(),
                        kw: None,
                    });
                }
                self.i += 1;
            }
        }
        Ok(())
    }

    // ---------------- record

    fn record(&mut self) -> RecordAst {
        debug_assert!(self.starts_with("@RNL"));
        let mut header = None;
        let r = (|| -> PResult<Rc<SetExpr>> {
            header = self.record_head()?;
            self.skip_ws()?;
            if self.peek() != Some('{') {
                return self.err(codes::SYNTAX_NO_BRACES, "the record has no braces: write @RNL {…} (2.4)");
            }
            Ok(Rc::new(self.set_expr()?))
        })();
        let notes = std::mem::take(&mut self.notes);
        match r {
            Ok(body) => RecordAst { header, body: Some(body), error: None, notes },
            Err(e) => RecordAst {
                header,
                body: None,
                error: Some((ParseError { code: e.code, message: e.msg }, e.pos)),
                notes,
            },
        }
    }

    /// The head of the record, `@RNL(…)`, read from after `@RNL`: None when it has none. The body
    /// is read after it ([`Parser::record`]), and nothing in the body changes it.
    fn record_head(&mut self) -> PResult<Option<Params>> {
        self.i = 4;
        self.skip_ws()?;
        if self.peek() == Some('(') {
            if self.i != 4 {
                return self.err(
                    codes::SYNTAX_HEAD_NOT_TOUCHING,
                    "the record head must touch @RNL; remove the white space or comment (2.4)",
                );
            }
            return Ok(Some(self.params(true, "RNL")?));
        }
        Ok(None)
    }

    // ---------------- sets and members

    #[inline(never)]
    fn set_expr(&mut self) -> PResult<SetExpr> {
        let mut frames: Vec<OpenSet> = Vec::new();
        let mut cur_start = self.i;
        let mut cur_id = self.id();
        self.i += 1; // `{`
        let mut cur_members: Vec<Rc<Member>> = Vec::new();
        let mut pending: Option<Box<OpenMember>> = None;
        let mut returned: Option<PResult<SetExpr>> = None;

        'outer: loop {
            let active = if let Some(mut om) = pending.take() {
                match returned.take().unwrap() {
                    Ok(inner_set) => match self.finish_arg(om.a_start, ObjExpr::Set(Rc::new(inner_set))) {
                        Ok(a) => {
                            om.last_end = Some(a.end);
                            om.args.push(a);
                            Some(om)
                        }
                        Err(e) => {
                            self.recover();
                            cur_members.push(Rc::new(failed_member(om.m_id, om.m_start, self.i, e, om.words)));
                            None
                        }
                    },
                    Err(e) => {
                        self.recover();
                        cur_members.push(Rc::new(failed_member(om.m_id, om.m_start, self.i, e, om.words)));
                        None
                    }
                }
            } else {
                let m_start = self.i;
                let m_id = self.id();
                let mut words = Vec::new();
                match self.start_member(&mut words) {
                    Ok(None) => None,
                    Ok(Some(front)) => {
                        let s_start = self.i;
                        let s_id = self.id();
                        Some(Box::new(OpenMember {
                            m_start,
                            m_id,
                            words,
                            binds: Vec::new(),
                            front,
                            segments: Vec::new(),
                            piped: false,
                            s_start,
                            s_id,
                            args: Vec::new(),
                            call: None,
                            last_end: None,
                            a_start: 0,
                        }))
                    }
                    Err(e) => {
                        self.recover();
                        cur_members.push(Rc::new(failed_member(m_id, m_start, self.i, e, words)));
                        None
                    }
                }
            };

            if let Some(mut om) = active {
                match self.drive_member(&mut om) {
                    MemberStep::PushSet(a_start) => {
                        if self.depth >= NESTING_LIMIT {
                            let e = SyntaxErr {
                                code: codes::NESTING_TOO_DEEP,
                                msg: format!(
                                    "sets and arrays nest more than {NESTING_LIMIT} deep here, a limit of this implementation; the member fails (1.6)"
                                ),
                                pos: self.i,
                                expected: false,
                            };
                            self.recover();
                            cur_members.push(Rc::new(failed_member(om.m_id, om.m_start, self.i, e, om.words)));
                        } else {
                            om.a_start = a_start;
                            self.depth += 1;
                            frames.push(OpenSet {
                                start: cur_start,
                                id: cur_id,
                                members: cur_members,
                                resume: Some(om),
                            });
                            cur_start = self.i;
                            cur_id = self.id();
                            self.i += 1; // `{`
                            cur_members = Vec::new();
                            continue 'outer;
                        }
                    }
                    MemberStep::Done(m) => {
                        cur_members.push(Rc::new(m));
                    }
                    MemberStep::Failed(e) => {
                        self.recover();
                        cur_members.push(Rc::new(failed_member(om.m_id, om.m_start, self.i, e, om.words)));
                    }
                }
            }

            let set_done: Option<PResult<SetExpr>> = match self.skip_ws() {
                Err(e) => Some(Err(e)),
                Ok(()) => match self.peek() {
                    Some(';') => {
                        self.i += 1;
                        None
                    }
                    Some('}') => {
                        self.i += 1;
                        Some(Ok(SetExpr {
                            id: cur_id,
                            members: std::mem::take(&mut cur_members),
                            start: cur_start,
                            end: self.i,
                        }))
                    }
                    // the scan of the records closes every set of a record it takes (2.4)
                    None => Some(self.err(
                        codes::RECORD_CUT_OFF,
                        "incomplete record: cut off by a blank line, a host statement or the end of the file (2.4)",
                    )),
                    // a member stopped on something unexpected: recover
                    Some(_) => {
                        self.i += 1;
                        None
                    }
                },
            };

            if let Some(res) = set_done {
                if let Some(outer) = frames.pop() {
                    self.depth -= 1;
                    cur_start = outer.start;
                    cur_id = outer.id;
                    cur_members = outer.members;
                    pending = outer.resume;
                    returned = Some(res);
                } else {
                    return res;
                }
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn start_member(&mut self, words: &mut Vec<(String, Off)>) -> PResult<Option<Option<(char, String, Off)>>> {
        self.skip_free(Some(words))?;
        if self.at_end_of_member() {
            return Ok(None);
        }
        let mut front = None;
        if self.peek_in("%$") && self.is_binding() {
            // `%x = …` binds the last handle of the member (4.2 rule 8, 5.5)
            let prefix = self.peek().unwrap();
            let off = self.i;
            self.i += 1;
            let (name, _q) = self.rnl_name()?;
            self.skip_ws()?;
            self.i += 1; // `=`
            front = Some((prefix, name, off));
        }
        Ok(Some(front))
    }

    #[inline(never)]
    fn drive_member(&mut self, om: &mut OpenMember) -> MemberStep {
        loop {
            loop {
                let gap_start = self.i;
                if let Err(e) = self.skip_free(Some(&mut om.words)) {
                    return MemberStep::Failed(e);
                }
                let Some(c) = self.peek() else { break };
                if c == ';' || c == '}' || self.starts_with("=>") {
                    break;
                }
                if c == '@' {
                    if self.i == 0 || self.t[self.i - 1] != ' ' {
                        return MemberStep::Failed(SyntaxErr {
                            code: codes::SYNTAX_KEYWORD_AT_NO_SPACE,
                            msg: "the `@` of a keyword must follow a space (2.3)".into(),
                            pos: self.i,
                            expected: false,
                        });
                    }
                    if om.call.is_some() {
                        return MemberStep::Failed(SyntaxErr {
                            code: codes::SYNTAX_TWO_KEYWORDS,
                            msg: "at most one keyword in a segment (4.2 rule 2)".into(),
                            pos: self.i,
                            expected: false,
                        });
                    }
                    let cl = match self.call() {
                        Ok(cl) => cl,
                        Err(e) => return MemberStep::Failed(e),
                    };
                    om.last_end = Some(cl.end);
                    om.call = Some(cl);
                    continue;
                }
                if "#&%$?({".contains(c) {
                    if c == '(' {
                        if let Some(cl) = &om.call {
                            let gap: String = self.t[gap_start..self.i].iter().collect();
                            if cl.params.is_none() && om.last_end == Some(cl.end) && gap.trim().is_empty() {
                                // carries the keyword: after AS, ATTACH a point is an ordinary object (`$GND @ATTACH (0, 0)`)
                                self.notes.push(Note {
                                    code: codes::SYNTAX_KEYWORD_SPACE_PAREN,
                                    off: self.i,
                                    message: format!(
                                        "@{} and the parenthesis after it are separated by whitespace: these parentheses are a point, not parameters; parameter parentheses touch the keyword (3.5)",
                                        cl.kw
                                    ),
                                    kw: Some(cl.kw.clone()),
                                });
                            }
                        }
                    }
                    if c == '{' {
                        return MemberStep::PushSet(self.i);
                    }
                    let a_start = self.i;
                    let obj = match self.obj_non_set() {
                        Ok(o) => o,
                        Err(e) => return MemberStep::Failed(e),
                    };
                    let a = match self.finish_arg(a_start, obj) {
                        Ok(a) => a,
                        Err(e) => return MemberStep::Failed(e),
                    };
                    om.last_end = Some(a.end);
                    om.args.push(a);
                    continue;
                }
                if c == '<' {
                    return MemberStep::Failed(SyntaxErr {
                        code: codes::SYNTAX_ANGLE_POINT,
                        msg: "a point is written `(x, y)` (3.8; it was `<x, y>` before round D)".into(),
                        pos: self.i,
                        expected: false,
                    });
                }
                if c == '=' {
                    return MemberStep::Failed(SyntaxErr {
                        code: codes::SYNTAX_STRAY_EQUALS,
                        msg: "`=` is only used in a naming `%name =` at the start of a member and in parameters; name in a pipe with `=> %name` (4.2 rule 8)".into(),
                        pos: self.i,
                        expected: false,
                    });
                }
                return MemberStep::Failed(SyntaxErr {
                    code: codes::SYNTAX_NOT_FORMAL_TOKEN,
                    msg: format!("`{c}` is neither free text nor a formal token (3.3)"),
                    pos: self.i,
                    expected: false,
                });
            }
            if om.args.is_empty() && om.call.is_none() {
                return MemberStep::Failed(SyntaxErr {
                    code: codes::SYNTAX_EMPTY_SEGMENT,
                    msg: "a segment cannot be empty (4.2 rule 1)".into(),
                    pos: om.s_start,
                    expected: false,
                });
            }
            om.segments.push(Segment {
                id: om.s_id,
                args: std::mem::take(&mut om.args),
                call: om.call.take(),
                start: om.s_start,
                end: self.i,
                piped: om.piped,
            });
            if let Err(e) = self.skip_free(Some(&mut om.words)) {
                return MemberStep::Failed(e);
            }
            let mut next_segment = false;
            while self.starts_with("=>") {
                self.i += 2;
                if let Err(e) = self.skip_free(Some(&mut om.words)) {
                    return MemberStep::Failed(e);
                }
                if self.peek_in("%$") && self.naming_ahead() {
                    let prefix = self.peek().unwrap();
                    let off = self.i;
                    self.i += 1;
                    let (name, _q) = match self.rnl_name() {
                        Ok(v) => v,
                        Err(e) => return MemberStep::Failed(e),
                    };
                    om.binds.push(Bind { prefix, name, off, after: om.segments.len() - 1 });
                    if let Err(e) = self.skip_free(Some(&mut om.words)) {
                        return MemberStep::Failed(e);
                    }
                    continue;
                }
                next_segment = true;
                break;
            }
            if next_segment {
                om.piped = true;
                om.s_start = self.i;
                om.s_id = self.id();
                om.last_end = None;
                continue;
            }
            if self.at_end_of_member() {
                if let Some((prefix, name, off)) = om.front.take() {
                    om.binds.insert(0, Bind { prefix, name, off, after: om.segments.len() - 1 });
                }
                let m = Member {
                    id: om.m_id,
                    binds: std::mem::take(&mut om.binds),
                    segments: std::mem::take(&mut om.segments),
                    start: om.m_start,
                    end: self.i,
                    error: None,
                    error_pos: 0,
                    free_words: std::mem::take(&mut om.words),
                    written: HashMap::new(),
                };
                return match check_member(&m, self.parameter_errors) {
                    Ok(()) => MemberStep::Done(m),
                    Err(e) => {
                        self.recover();
                        MemberStep::Done(failed_member(m.id, m.start, self.i, e, m.free_words))
                    }
                };
            }
            let c = self.peek().unwrap();
            return MemberStep::Failed(SyntaxErr {
                code: codes::SYNTAX_UNEXPECTED_CHAR,
                msg: format!("`{c}` cannot appear here"),
                pos: self.i,
                expected: false,
            });
        }
    }

    /// At `%` or `$` after `=>`: a single name followed by `=>`, `;`, `}` or the end of the member
    /// is a naming; anything else is the next segment (4.2 rule 3, round D W1).
    fn naming_ahead(&mut self) -> bool {
        let save = self.i;
        let r = (|| -> PResult<bool> {
            self.i += 1;
            match self.peek() {
                Some('"') => {}
                Some(c) if is_ascii_word(c) => {}
                _ => return Ok(false),
            }
            self.rnl_name()?;
            if self.peek_in(":<[(") {
                return Ok(false);
            }
            self.skip_free(None)?;
            Ok(self.at_end_of_member() || self.starts_with("=>"))
        })();
        self.i = save;
        r.unwrap_or(false)
    }

    fn is_binding(&self) -> bool {
        let n = self.n();
        let mut j = self.i + 1;
        if j < n && self.t[j] == '"' {
            j += 1;
            while j < n {
                if self.t[j] == '"' {
                    if j + 1 < n && self.t[j + 1] == '"' {
                        j += 2;
                        continue;
                    }
                    break;
                }
                j += 1;
            }
            j += 1;
        } else {
            let k = j;
            while j < n && is_ascii_word(self.t[j]) {
                j += 1;
            }
            if j == k {
                return false;
            }
        }
        while j < n && matches!(self.t[j], ' ' | '\t' | '\n') {
            j += 1;
        }
        j < n && self.t[j] == '=' && !(j + 1 < n && matches!(self.t[j + 1], '=' | '>'))
    }

    #[inline(never)]
    fn recover(&mut self) {
        let mut depth = 0usize;
        while self.i < self.n() {
            let c = self.t[self.i];
            if c == '"' {
                let mut j = self.i + 1;
                loop {
                    match self.t.get(j) {
                        None => {
                            j = self.n();
                            break;
                        }
                        Some('"') if self.t.get(j + 1) == Some(&'"') => j += 2,
                        Some('"') => {
                            j += 1;
                            break;
                        }
                        _ => j += 1,
                    }
                }
                self.i = j;
                continue;
            }
            if self.starts_with("/*") {
                self.i = self.find("*/", self.i + 2).map(|j| j + 2).unwrap_or(self.n());
                continue;
            }
            if c == '{' || c == '(' {
                depth += 1;
            } else if c == ')' && depth == 0 {
                // a stray `)` belongs to the failed member
            } else if c == '}' || c == ')' {
                if depth == 0 {
                    return;
                }
                depth -= 1;
            } else if c == ';' && depth == 0 {
                return;
            }
            self.i += 1;
        }
    }

    // ---------------- objects

    fn finish_arg(&mut self, start: Off, obj: ObjExpr) -> PResult<Arg> {
        let end = self.i;
        // role parentheses touch the object; parentheses after a space start a point (3.5)
        if self.peek() == Some('(') {
            self.i += 1;
            self.skip_ws()?;
            let (role, quoted) = if self.peek() == Some('"') {
                (self.string()?, true)
            } else {
                if matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                    return self
                        .err(codes::SYNTAX_ROLE_STARTS_DIGIT, "an unquoted role name cannot start with a digit (3.6)");
                }
                let w = self.name_word();
                if w.is_empty() {
                    return self.err(codes::SYNTAX_ROLE_MISSING, "write a role name in the role parentheses");
                }
                (w, false)
            };
            self.skip_ws()?;
            if self.peek() != Some(')') {
                return self.err(codes::SYNTAX_ROLE_NOT_CLOSED, "the role parentheses are not closed");
            }
            self.i += 1;
            return Ok(Arg { obj, role: Some(role), role_quoted: quoted, start, end: self.i });
        }
        if let ObjExpr::Ref(_) = obj {
            // recommended warning: `#M1.d` (3.3)
            if self.peek() == Some('.') && matches!(self.peek_at(1), Some(c) if is_word_char(c) && c != '_') {
                self.notes.push(Note {
                    code: codes::SYNTAX_DOT_AFTER_REFERENCE,
                    off: self.i,
                    message: "a reference followed by `.` and a name: terminals are written with `:`; this `.…` is free text (3.3)".into(),
                    kw: None,
                });
            }
            // a character glued to a reference, such as `&vdd!`: part of a name that needs quotes (3.3, TR4)
            if let Some(c) = self.peek() {
                if GLUED_NOTE.contains(c) {
                    self.notes.push(Note {
                        code: codes::SYNTAX_GLUED_CHARACTER,
                        off: self.i,
                        message: format!(
                            "a reference followed by `{c}`: a name with this character is written in quotes, such as `&\"vdd!\"`; here the `{c}` is free text (3.3)"
                        ),
                        kw: None,
                    });
                }
            }
        }
        Ok(Arg { obj, role: None, role_quoted: false, start, end })
    }

    fn obj_non_set(&mut self) -> PResult<ObjExpr> {
        match self.peek() {
            Some('(') => Ok(ObjExpr::Point(self.point()?)),
            Some(c) if "#&%$?".contains(c) => Ok(ObjExpr::Ref(self.reference()?)),
            _ => self.expected(codes::SYNTAX_EXPECTED_OBJECT, "expected an object here"),
        }
    }

    fn ascii_name(&mut self) -> Option<String> {
        let j0 = self.i;
        while self.i < self.n() && is_ascii_word(self.t[self.i]) {
            self.i += 1;
        }
        if self.i == j0 {
            None
        } else {
            Some(self.t[j0..self.i].iter().collect())
        }
    }

    #[inline(never)]
    fn reference(&mut self) -> PResult<Ref> {
        let start = self.i;
        let id = self.id();
        let prefix = self.peek().unwrap();
        self.i += 1;
        let mut name = None;
        let mut quoted = false;
        let mut sub = None;
        let mut number = None;
        match self.peek() {
            Some('"') => {
                name = Some(self.string()?);
                quoted = true;
            }
            Some(c) if is_ascii_word(c) => name = self.ascii_name(),
            Some('#') if prefix == '%' && self.numbers => number = Some(self.object_number()?),
            _ if prefix == '#' || prefix == '?' || (prefix == '&' && self.member_places) => {}
            _ => return self.err(codes::SYNTAX_NAME_MISSING_AFTER_PREFIX, format!("write a name after `{prefix}`")),
        }
        if name.is_some() && self.peek_in("<[") {
            if prefix == '#' || prefix == '&' {
                sub = Some(self.subscript()?);
            } else {
                return self.err(
                    codes::SYNTAX_RNL_NAME_SUBSCRIPT,
                    "RNL names take no subscript (6.11); a point is written `(x, y)`",
                );
            }
        }
        let places =
            if self.member_places && self.peek() == Some('{') && name.is_some() && matches!(prefix, '%' | '$' | '?') {
                let opening = self.i;
                match self.places() {
                    Ok(places) => Some(places),
                    Err(error) => {
                        // Recovery must see this opening brace, or its closing brace would end the
                        // surrounding record and discard the statements after the malformed places.
                        self.i = opening;
                        return Err(error);
                    }
                }
            } else {
                None
            };
        let mut path = Vec::new();
        loop {
            if self.starts_with("::") {
                self.i += 2;
                let (pn, pq) = if self.peek() == Some('"') {
                    (self.string()?, true)
                } else {
                    match self.ascii_name() {
                        Some(n) => (n, false),
                        None => {
                            return self.err(
                                codes::SYNTAX_SUB_NAME_MISSING,
                                "write a name after `::` (non-ASCII names and aliases in quotes, 16.5)",
                            )
                        }
                    }
                };
                if self.peek_in("<[") {
                    return self.err(codes::SYNTAX_SUB_NAME_SUBSCRIPT, "sub-object names take no subscript (6.11)");
                }
                path.push(PathItem { sep: Sep::Sub, name: pn, quoted: pq, sub: None, number: None });
                continue;
            }
            if self.peek() == Some(':') && self.peek_at(1) != Some(':') {
                match self.peek_at(1) {
                    Some('"') => {}
                    Some(c) if is_ascii_word(c) => {}
                    // a `:` without a terminal name after it is free text (3.3, TR4)
                    _ => break,
                }
                self.i += 1;
                let (pn, pq, num) = if self.peek() == Some('"') {
                    (self.string()?, true, None)
                } else {
                    let n = self.ascii_name().unwrap_or_default();
                    let num = if n.chars().all(|c| c.is_ascii_digit()) { n.parse::<u32>().ok() } else { None };
                    (n, false, num)
                };
                let mut psub = None;
                if self.peek_in("<[") {
                    if prefix == '#' {
                        psub = Some(self.subscript()?);
                    } else {
                        return self.err(
                            codes::SYNTAX_USAGE_TERMINAL_SUBSCRIPT,
                            "usage terminal names take no subscript (6.11)",
                        );
                    }
                }
                path.push(PathItem { sep: Sep::Term, name: pn, quoted: pq, sub: psub, number: num });
                continue;
            }
            break;
        }
        let expansions = usize::from(sub.as_ref().is_some_and(|s| s.single().is_none()))
            + path.iter().filter(|p| p.sub.as_ref().is_some_and(|s| s.single().is_none())).count();
        if expansions > 1 {
            return self.err_at(
                codes::SYNTAX_MULTIPLE_EXPANDING_SUBSCRIPTS,
                "only one subscript in a reference may expand to a group (6.11)",
                start,
            );
        }
        if self.member_places && self.peek() == Some('{') {
            return self.err(
                codes::SYNTAX_PLACES_TOUCHING_BRACES,
                "member places touch a named reference, before its path; write a space before a separate set (5.2.3)",
            );
        }
        Ok(Ref { id, prefix, name, quoted, sub, places, path, start, end: self.i, written: None, number })
    }

    #[inline(never)]
    fn places(&mut self) -> PResult<MemberPlaces> {
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws()?;
            if self.peek_in("#&%$?{(") {
                return self.err(
                    codes::SYNTAX_PLACES_TOUCHING_BRACES,
                    "braces touching a reference hold member places; write a space before a separate set (5.2.3)",
                );
            }
            let a = self.member_place()?;
            self.skip_ws()?;
            let item = if self.peek() == Some(':') {
                self.i += 1;
                self.skip_ws()?;
                let b = self.member_place()?;
                self.skip_ws()?;
                let step = if self.peek() == Some(':') {
                    self.i += 1;
                    self.skip_ws()?;
                    match self.number_u64() {
                        Some(n) if n > 0 => n,
                        _ => {
                            return self.err(
                                codes::SYNTAX_PLACES_INVALID,
                                "the step of member places is an integer of at least 1 (5.2.3)",
                            )
                        }
                    }
                } else {
                    1
                };
                PlaceItem::Range(a, b, step)
            } else {
                PlaceItem::One(a)
            };
            items.push(item);
            self.skip_ws()?;
            match self.peek() {
                Some(',') => self.i += 1,
                Some('}') => {
                    self.i += 1;
                    return Ok(MemberPlaces { items });
                }
                None => return self.err(codes::SYNTAX_PLACES_NOT_CLOSED, "the member places are not closed (5.2.3)"),
                _ => {
                    return self.err(
                        codes::SYNTAX_PLACES_INVALID,
                        "member places are i, a:b or a:b:s, separated by commas (5.2.3)",
                    )
                }
            }
        }
    }

    fn member_place(&mut self) -> PResult<MemberPlace> {
        if self.starts_with("end") {
            self.i += 3;
            self.skip_ws()?;
            let back = if self.peek() == Some('-') {
                self.i += 1;
                self.skip_ws()?;
                match self.number_u64() {
                    Some(n) => n,
                    None => {
                        return self
                            .err(codes::SYNTAX_PLACES_INVALID, "end- is followed by an unsigned integer (5.2.3)")
                    }
                }
            } else {
                0
            };
            return Ok(MemberPlace::End(back));
        }
        match self.number_u64() {
            Some(n) if n > 0 => Ok(MemberPlace::Index(n)),
            _ => self.err(codes::SYNTAX_PLACES_INVALID, "a member place is a positive integer, end or end-k (5.2.3)"),
        }
    }

    /// The number of `%#3`, at the `#` (the draft 0.3, 5.9): digits, which take no subscript and
    /// no letters after them.
    fn object_number(&mut self) -> PResult<u64> {
        self.i += 1;
        let j0 = self.i;
        while self.i < self.n() && self.t[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if self.i == j0 || matches!(self.peek(), Some(c) if is_word_char(c)) {
            return self.err(
                codes::SYNTAX_OBJECT_NUMBER_DIGITS,
                "write the number of an object after `%#`, in digits only, such as %#3 (5.9)",
            );
        }
        if self.peek_in("<[") {
            return self.err(
                codes::SYNTAX_NUMBER_SUBSCRIPT,
                "a number takes no subscript (6.11); a point is written `(x, y)`",
            );
        }
        let digits: String = self.t[j0..self.i].iter().collect();
        match digits.parse() {
            Ok(k) => Ok(k),
            Err(_) => self.err_at(
                codes::SYNTAX_NUMBER_TOO_LARGE,
                "this number is larger than this implementation can hold (3.7)",
                j0,
            ),
        }
    }

    fn number_u64(&mut self) -> Option<u64> {
        let j0 = self.i;
        while self.i < self.n() && self.t[self.i].is_ascii_digit() {
            self.i += 1;
        }
        if self.i == j0 {
            return None;
        }
        self.t[j0..self.i].iter().collect::<String>().parse().ok()
    }

    #[inline(never)]
    fn subscript(&mut self) -> PResult<Sub> {
        let bracket = self.peek().unwrap();
        let close = if bracket == '<' { '>' } else { ']' };
        self.i += 1;
        let mut items = Vec::new();
        loop {
            self.skip_ws()?;
            let mut nums = Vec::new();
            loop {
                match self.number_u64() {
                    Some(k) => nums.push(k),
                    None => {
                        return self.err(
                            codes::SYNTAX_SUBSCRIPT_NOT_INTEGER,
                            "a subscript holds unsigned integers, `,` and `:` only (6.11)",
                        )
                    }
                }
                self.skip_ws()?;
                if self.peek() == Some(':') {
                    self.i += 1;
                    self.skip_ws()?;
                    continue;
                }
                break;
            }
            if nums.len() > 3 || (nums.len() == 3 && nums[2] < 1) {
                return self
                    .err(codes::SYNTAX_SUBSCRIPT_ITEM, "a subscript item is i, a:b or a:b:s with s at least 1 (6.11)");
            }
            items.push(match nums.as_slice() {
                [k] => SubItem::One(*k),
                [a, b] => SubItem::Range(*a, *b, 1),
                [a, b, s] => SubItem::Range(*a, *b, *s),
                _ => unreachable!(),
            });
            if self.peek() == Some(',') {
                self.i += 1;
                continue;
            }
            if self.peek() == Some(close) {
                self.i += 1;
                break;
            }
            return self.err(codes::SYNTAX_SUBSCRIPT_NOT_CLOSED, "the subscript is not closed");
        }
        if self.peek_in("<[") {
            return self.err(codes::SYNTAX_TWO_SUBSCRIPTS, "a name takes one subscript only (6.11)");
        }
        Ok(Sub { bracket, items })
    }

    #[inline(never)]
    fn point(&mut self) -> PResult<Point> {
        let start = self.i;
        self.i += 1;
        let hint = "a point is written `(x, y)` (3.8); parameter parentheses touch the keyword and role parentheses touch the object, parentheses after whitespace are a point (3.5)";
        let r = (|| -> PResult<(Coord, Coord)> {
            let x = self.coord()?;
            self.skip_ws()?;
            if self.peek() != Some(',') {
                return self.err(codes::SYNTAX_POINT_MALFORMED, hint);
            }
            self.i += 1;
            let y = self.coord()?;
            self.skip_ws()?;
            if self.peek() != Some(')') {
                return self.err(codes::SYNTAX_POINT_MALFORMED, hint);
            }
            Ok((x, y))
        })();
        let (x, y) = match r {
            Ok(v) => v,
            Err(e) if e.expected => {
                return Err(SyntaxErr {
                    code: codes::SYNTAX_POINT_MALFORMED,
                    msg: hint.into(),
                    pos: e.pos,
                    expected: false,
                })
            }
            Err(e) => return Err(e),
        };
        self.i += 1;
        Ok(Point { x, y, start, end: self.i })
    }

    fn coord(&mut self) -> PResult<Coord> {
        self.skip_ws()?;
        match self.peek() {
            Some('_') if !matches!(self.peek_at(1), Some(c) if is_word_char(c)) => {
                self.i += 1;
                Ok(Coord::Free)
            }
            Some('?') => {
                self.i += 1;
                let (name, _q) = self.rnl_name()?;
                Ok(Coord::Hole(name))
            }
            _ => {
                let (v, _t) = self.number()?;
                Ok(Coord::Num(v))
            }
        }
    }

    // ---------------- calls and parameters

    #[inline(never)]
    fn call(&mut self) -> PResult<Call> {
        let start = self.i;
        self.i += 1;
        let mut j = self.i;
        let n = self.n();
        while j < n
            && (is_word_char(self.t[j]) || (self.t[j] == '-' && j > self.i && j + 1 < n && is_word_char(self.t[j + 1])))
        {
            j += 1;
        }
        if j == self.i {
            return self.err(codes::SYNTAX_KEYWORD_MISSING, "write a keyword after `@`");
        }
        let kw: String = self.t[self.i..j].iter().collect();
        self.i = j;
        let params = if self.peek() == Some('(') { Some(self.params(false, &kw)?) } else { None };
        Ok(Call { kw, params, start, end: self.i })
    }

    #[inline(never)]
    fn params(&mut self, record_head: bool, kw: &str) -> PResult<Params> {
        let start = self.i;
        self.i += 1;
        let mut p = Params { start, ..Params::default() };
        self.skip_ws()?;
        if self.peek() == Some(')') {
            self.i += 1;
            p.end = self.i;
            return Ok(p);
        }
        loop {
            self.skip_ws()?;
            let off = self.i;
            let mut name = None;
            let mut quoted = false;
            if self.peek() == Some('"') {
                let save = self.i;
                let s = self.string()?;
                self.skip_ws()?;
                if self.peek() == Some('=') {
                    name = Some(s);
                    quoted = true;
                    self.i += 1;
                } else {
                    self.i = save;
                }
            } else if matches!(self.peek(), Some(c) if is_name_char(c) && !c.is_ascii_digit()) {
                let save = self.i;
                let w = self.name_word();
                self.skip_ws()?;
                if self.peek() == Some('=') {
                    name = Some(w);
                    self.i += 1;
                } else {
                    self.i = save;
                }
            }
            let val = self.value()?;
            match name {
                None => {
                    // positional parameters come first; after the first `name=value` all are named (4.2 rule 9)
                    if !p.named.is_empty() {
                        return self.err_at(
                            codes::SYNTAX_POSITIONAL_AFTER_NAMED,
                            "parameters written by position come before the named ones: after one name, every parameter is named (4.2 rule 9)",
                            off,
                        );
                    }
                    p.positional.push(val);
                }
                Some(name) => {
                    if !record_head && p.named.iter().any(|x| x.name == name) {
                        if self.parameter_errors {
                            let (code, message) = crate::parameter_errors::twice(kw, &name);
                            return self.err_at(code, message, off);
                        }
                        return self.err_at(
                            codes::SYNTAX_PARAM_TWICE,
                            format!("parameter {name} is written twice (4.2 rule 9)"),
                            off,
                        );
                    }
                    p.named.push(Named { name, value: val, quoted, off });
                }
            }
            self.skip_ws()?;
            match self.peek() {
                Some(',') => {
                    self.i += 1;
                    continue;
                }
                Some(')') => {
                    self.i += 1;
                    break;
                }
                _ => {
                    return self.err(
                        codes::SYNTAX_PARAM_SEPARATOR,
                        "parameters are separated by `,`; there is no free text inside parentheses (3.3)",
                    )
                }
            }
        }
        p.end = self.i;
        Ok(p)
    }

    fn value(&mut self) -> PResult<Value> {
        self.skip_ws()?;
        match self.peek() {
            Some('"') => {
                // strings separated only by white space and comments are one string (3.7)
                let mut joined = self.string()?;
                loop {
                    let after = self.i;
                    self.skip_ws()?;
                    if self.peek() != Some('"') {
                        self.i = after;
                        return Ok(Value::Str(joined));
                    }
                    joined.push_str(&self.string()?);
                }
            }
            Some('[') => self.nested(Parser::array),
            Some('?') => {
                self.i += 1;
                let (name, _q) = self.rnl_name()?;
                Ok(Value::Hole(name))
            }
            Some(c) if c.is_ascii_digit() || c == '+' || c == '-' || c == '.' => {
                let (value, text) = self.number()?;
                Ok(Value::Num { value, text })
            }
            Some(c) if is_word_char(c) => {
                let w = self.word();
                Ok(match w.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => Value::Word(w),
                })
            }
            Some(c) if "#&%$({<".contains(c) => self.err(
                codes::SYNTAX_PARAM_OBJECT,
                "parameters hold literals only; objects are written outside the parentheses (4.4)",
            ),
            _ => self.expected(codes::SYNTAX_EXPECTED_VALUE, "expected a value here"),
        }
    }

    /// An array, `[value, value, …]`, read from its `[` (3.7).
    fn array(&mut self) -> PResult<Value> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws()?;
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Value::Arr(items));
        }
        loop {
            items.push(self.value()?);
            self.skip_ws()?;
            match self.peek() {
                Some(',') => self.i += 1,
                Some(']') => {
                    self.i += 1;
                    return Ok(Value::Arr(items));
                }
                _ => return self.err(codes::SYNTAX_ARRAY_NOT_CLOSED, "the array is not closed"),
            }
        }
    }

    /// A decimal number: sign, digits, an optional fraction and exponent (3.7).
    fn number(&mut self) -> PResult<(f64, String)> {
        let n = self.n();
        let s = self.i;
        let mut j = self.i;
        if j < n && (self.t[j] == '+' || self.t[j] == '-') {
            j += 1;
        }
        let digits = |j: &mut usize, t: &Vec<char>| {
            let k = *j;
            while *j < n && t[*j].is_ascii_digit() {
                *j += 1;
            }
            *j > k
        };
        let int = digits(&mut j, &self.t);
        let mut ok = int;
        if j < n && self.t[j] == '.' {
            let save = j;
            j += 1;
            let frac = digits(&mut j, &self.t);
            if !int && !frac {
                j = save;
            }
            ok = int || frac;
        }
        if !ok {
            return self.expected(codes::SYNTAX_EXPECTED_NUMBER, "expected a number here");
        }
        if j < n && (self.t[j] == 'e' || self.t[j] == 'E') {
            let save = j;
            j += 1;
            if j < n && (self.t[j] == '+' || self.t[j] == '-') {
                j += 1;
            }
            if !digits(&mut j, &self.t) {
                j = save;
            }
        }
        if j < n && is_word_char(self.t[j]) {
            return self.err_at(codes::SYNTAX_NUMBER_SUFFIX, "a number takes no unit or suffix (3.7)", s);
        }
        let text: String = self.t[s..j].iter().collect();
        self.i = j;
        let nonzero = text.split(['e', 'E']).next().unwrap().chars().any(|c| matches!(c, '1'..='9'));
        match text.parse::<f64>() {
            Ok(v) if v.is_finite() && (v != 0.0 || !nonzero) => Ok((v, text)),
            Ok(_) => self.err_at(
                codes::SYNTAX_NUMBER_OUT_OF_RANGE,
                "the number is outside this implementation's finite numeric range (3.7)",
                s,
            ),
            Err(_) => self.err_at(codes::SYNTAX_EXPECTED_NUMBER, "expected a number here", s),
        }
    }

    fn word(&mut self) -> String {
        let j0 = self.i;
        while self.i < self.n() && is_word_char(self.t[self.i]) {
            self.i += 1;
        }
        self.t[j0..self.i].iter().collect()
    }

    /// An unquoted role or parameter name; any non-ASCII character counts (3.6, 16.5).
    fn name_word(&mut self) -> String {
        let j0 = self.i;
        while self.i < self.n() && is_name_char(self.t[self.i]) {
            self.i += 1;
        }
        self.t[j0..self.i].iter().collect()
    }

    fn rnl_name(&mut self) -> PResult<(String, bool)> {
        if self.peek() == Some('"') {
            return Ok((self.string()?, true));
        }
        match self.ascii_name() {
            Some(n) => Ok((n, false)),
            None => self.expected(codes::SYNTAX_EXPECTED_NAME, "expected a name here (non-ASCII names in quotes, 3.6)"),
        }
    }

    /// One string as written, in its quotes on one line; [`Parser::value`] joins the pieces of a
    /// longer one (3.7).
    fn string(&mut self) -> PResult<String> {
        let mut j = self.i + 1;
        let mut out = String::new();
        loop {
            match self.t.get(j) {
                None | Some('\n') => {
                    return self.err(
                        codes::SYNTAX_STRING_NOT_CLOSED,
                        "the string is not closed on its line (a long string is written in pieces, 3.7)",
                    )
                }
                Some('"') => {
                    if self.t.get(j + 1) == Some(&'"') {
                        out.push('"');
                        j += 2;
                        continue;
                    }
                    break;
                }
                Some(&c) => {
                    out.push(c);
                    j += 1;
                }
            }
        }
        self.i = j + 1;
        Ok(out)
    }
}

fn failed_member(id: NodeId, start: Off, end: Off, e: SyntaxErr, words: Vec<(String, Off)>) -> Member {
    Member {
        id,
        binds: Vec::new(),
        segments: Vec::new(),
        start,
        end,
        error: Some(ParseError { code: e.code, message: e.msg }),
        error_pos: e.pos,
        free_words: words,
        written: HashMap::new(),
    }
}

#[inline(never)]
fn check_member(m: &Member, modern: bool) -> PResult<()> {
    let err = |code, msg: &str, pos| Err(SyntaxErr { code, msg: msg.into(), pos, expected: false });
    for (k, seg) in m.segments.iter().enumerate() {
        if k > 0 && seg.call.is_none() {
            return err(
                codes::SYNTAX_PIPE_SEGMENT_NO_KEYWORD,
                "a segment after a pipe has no keyword (4.2 rule 3)",
                seg.start,
            );
        }
        if seg.call.is_none() && k == 0 && m.segments.len() > 1 && seg.args.len() != 1 {
            return err(
                codes::SYNTAX_PIPE_FIRST_SEGMENT_OBJECTS,
                "the first segment of a pipe without a keyword holds one object (4.2 rule 3)",
                seg.start,
            );
        }
        if seg.call.is_none() && m.binds_after(k).next().is_some() && seg.args.len() != 1 {
            return err(
                codes::SYNTAX_NAMED_SEGMENT_OBJECTS,
                "a named segment without a keyword holds one object; write several objects as `{…}` (4.2 rule 4)",
                seg.start,
            );
        }
        for a in &seg.args {
            if a.role.is_some() && seg.call.is_none() {
                return err(
                    codes::SYNTAX_ROLE_WITHOUT_KEYWORD,
                    "roles are written only on the objects of a segment with a keyword (4.2 rule 5)",
                    a.start,
                );
            }
            if a.role.is_some() && k > 0 {
                return err(
                    codes::SYNTAX_ROLE_AFTER_PIPE,
                    "a segment after a pipe cannot label roles (4.2 rule 5)",
                    a.start,
                );
            }
        }
        if modern {
            let mut seen = Vec::new();
            for argument in &seg.args {
                if let Some(role) = &argument.role {
                    if seen.contains(&role) {
                        return err(
                            codes::KEYWORD_POSITION_LABELLED_TWICE,
                            &format!("role {role} is labelled more than once (4.2 rule 6)"),
                            argument.start,
                        );
                    }
                    seen.push(role);
                }
            }
        } else {
            let mut roles: Vec<&String> = seg.args.iter().filter_map(|a| a.role.as_ref()).collect();
            let n = roles.len();
            roles.sort();
            roles.dedup();
            if roles.len() != n {
                return err(
                    codes::KEYWORD_POSITION_LABELLED_TWICE,
                    "a role is labelled only once (4.2 rule 6)",
                    seg.start,
                );
            }
        }
    }
    Ok(())
}

/// Locate a named parameter's value in the original record, using the same string and
/// comment rules as the parser. Offsets count characters, including non-ASCII text.
pub(crate) fn named_value_offset(text: &str, field: &Named) -> Option<Off> {
    let mut parser = Parser::new(text, true);
    parser.member_places = true;
    parser.i = field.off;
    if field.quoted {
        parser.string().ok()?;
    } else {
        parser.name_word();
    }
    parser.skip_ws().ok()?;
    if parser.peek() != Some('=') {
        return None;
    }
    parser.i += 1;
    parser.skip_ws().ok()?;
    Some(parser.i)
}

/// Locate a positional value without splitting commas inside strings or arrays.
pub(crate) fn positional_value_offset(text: &str, params: &Params, index: usize) -> Option<Off> {
    if index >= params.positional.len() {
        return None;
    }
    let mut parser = Parser::new(text, true);
    parser.member_places = true;
    parser.i = params.start + 1;
    for _ in 0..index {
        parser.value().ok()?;
        parser.skip_ws().ok()?;
        if parser.peek() != Some(',') {
            return None;
        }
        parser.i += 1;
    }
    parser.skip_ws().ok()?;
    Some(parser.i)
}

/// Parse one record; `text` starts with `@RNL` and ends with the matching `}`.
pub fn parse_record(text: &str) -> RecordAst {
    parse_record_with(text, false)
}

/// The head of one record, `@RNL(…)`, as [`parse_record`] gives it ([`RecordAst::header`]),
/// without reading the body: None when the record has none, or when it does not read up to the end
/// of the head. `text` starts with `@RNL`.
///
/// A head touches `@RNL` (2.4): when anything else follows it, white space or a comment included,
/// the record has none. The head is read from the first [`HEAD_PREFIX`] bytes of the record first,
/// and from the whole record when it does not end in them: read to its `)` there, it is the head the
/// whole record gives, since the parser reads nothing after that `)`, and nothing before it differs.
/// A debug build reads it from the whole record too, and checks that the two are the same.
pub fn parse_record_head(text: &str) -> Option<Params> {
    let whole = || Parser::new(text, false).record_head().ok().flatten();
    let head = if text.get(4..5) != Some("(") {
        None
    } else {
        let mut end = text.len().min(HEAD_PREFIX);
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        let start = (end < text.len()).then(|| Parser::new(&text[..end], false).record_head().ok().flatten());
        start.flatten().or_else(whole)
    };
    debug_assert_eq!(head, whole(), "the head of a record read from its start");
    head
}

/// The bytes of a record that its head is read from first ([`parse_record_head`]): a head is
/// usually far shorter, and a record of the solver far longer.
const HEAD_PREFIX: usize = 4096;

/// Parse one record, with `numbers` reading `%#` and a number as a reference, as a file of the
/// draft 0.3 does (5.9); without, `%#` is a lexical error, as in 0.2.
pub fn parse_record_with(text: &str, numbers: bool) -> RecordAst {
    Parser::new(text, numbers).record()
}

/// Parse the versioned forms of references: object numbers since 0.3, member places since 0.4.
pub fn parse_record_features(text: &str, numbers: bool, member_places: bool) -> RecordAst {
    let mut parser = Parser::new(text, numbers);
    parser.member_places = member_places;
    parser.record()
}

/// Parse a file with its language's reference forms and parameter diagnostic kinds.
pub(crate) fn parse_record_language(text: &str, numbers: bool, modern: bool) -> RecordAst {
    let mut parser = Parser::new(text, numbers);
    parser.member_places = modern;
    parser.parameter_errors = modern;
    parser.record()
}

/// One complete definition name, optionally quoted, without a path or selector.
pub(crate) fn definition_name(text: &str, prefix: char) -> Option<(String, bool)> {
    if !text.starts_with(prefix) {
        return None;
    }
    let mut parser = Parser::new(text, true);
    let r = parser.reference().ok()?;
    if parser.i != parser.n()
        || r.prefix != prefix
        || !r.path.is_empty()
        || r.sub.is_some()
        || r.places.is_some()
        || r.number.is_some()
    {
        return None;
    }
    Some((r.name?, r.quoted))
}

/// Read the text inside parameter parentheses, with no trailing statement allowed.
pub(crate) fn parameter_text(text: &str) -> Result<Params, ParseError> {
    let wrapped = format!("({text})");
    let mut parser = Parser::new(&wrapped, true);
    parser.member_places = true;
    let mut params = parser.params(false, "").map_err(|e| ParseError { code: e.code, message: e.msg })?;
    if parser.i != parser.n() {
        return Err(ParseError {
            code: codes::SYNTAX_UNEXPECTED_CHAR,
            message: "only the text inside the parameter parentheses is allowed".into(),
        });
    }
    params.start = 0;
    params.end = text.chars().count();
    for named in &mut params.named {
        named.off = named.off.saturating_sub(1);
    }
    Ok(params)
}

/// Does a member use a number, such as `%#3`, anywhere in it, definition bodies included (the
/// draft 0.3, 5.9)?
pub fn uses_number(m: &Member) -> bool {
    fn obj(o: &ObjExpr) -> bool {
        match o {
            ObjExpr::Ref(r) => r.number.is_some(),
            ObjExpr::Point(_) => false,
            ObjExpr::Set(s) => s.members.iter().any(|m| uses_number(m)),
        }
    }
    m.segments.iter().any(|sg| sg.args.iter().any(|a| obj(&a.obj)))
}

/// The formal tokens of the characters `start..end` of a record (3.2), each as written, without
/// free text and comments (3.3, 3.4): what a line of the check of the numbers is made of (the
/// draft 0.3, 5.9). The text is a member that the parser read without an error.
///
/// - A keyword is a token; a reference is one token with its path, `#M1:1` or `%dp::mid`, and with
///   its subscript, the white space and comments in it left out, as in `&D<7:0>`.
/// - `{`, `}`, `;`, `=>` and `=` are tokens.
/// - In the brackets of a point, of parameters and of a role, and in arrays, each bracket, `,` and
///   `=` is a token, and so is each string (in its quotes, a `"` doubled as written), number,
///   name, `_` and placeholder, so the point `(_, _)` is `( _ , _ )`.
pub fn statement_tokens(t: &[char], start: usize, end: usize) -> Vec<String> {
    statement_tokens_features(t, start, end, false)
}

/// The tokens of a statement with the member-place parts of 0.4 included (5.9). Earlier files
/// keep their original checks: digits and `end` between ordinary set braces were free text.
pub fn statement_tokens_features(t: &[char], start: usize, end: usize, member_places: bool) -> Vec<String> {
    let end = end.min(t.len());
    let at = |j: usize| if j < end { Some(t[j]) } else { None };
    let text = |a: usize, b: usize| -> String { t[a..b].iter().collect() };
    let mut out = Vec::new();
    let mut i = start.min(end);
    // inside the brackets of a point, of parameters or of a role, where nothing is free text
    let mut depth = 0usize;
    let mut places = false;
    let mut after_reference = None;
    let mut after_places = None;
    while i < end {
        let c = t[i];
        if matches!(c, ' ' | '\t' | '\n' | '\r') {
            i += 1;
            continue;
        }
        if c == '/' && at(i + 1) == Some('*') {
            i = (i + 2..end.saturating_sub(1)).find(|&j| t[j] == '*' && t[j + 1] == '/').map_or(end, |j| j + 2);
            continue;
        }
        if member_places && c == '{' && after_reference == Some(i) {
            places = true;
            out.push("{".into());
            i += 1;
            continue;
        }
        if places {
            let j = if c.is_ascii_digit() || c.is_ascii_alphabetic() { word_end(t, i, end) } else { i + 1 };
            out.push(text(i, j));
            if c == '}' {
                places = false;
                after_places = Some(j);
            }
            i = j;
            continue;
        }
        if c == ':' && after_places == Some(i) {
            let mut j = i;
            while at(j) == Some(':') {
                j += 1;
                if at(j) == Some(':') {
                    j += 1;
                }
                j = if at(j) == Some('"') { string_end(t, j, end) } else { word_end(t, j, end) };
            }
            out.push(text(i, j));
            i = j;
            continue;
        }
        if c == '"' {
            let mut j = string_end(t, i, end);
            let mut token = text(i, j);
            // inside brackets, the pieces of a string are one string (3.7), and so one token
            if depth > 0 {
                let mut k = blank_end(t, j, end);
                while at(k) == Some('"') {
                    let next = string_end(t, k, end);
                    token.pop();
                    token.push_str(&text(k + 1, next));
                    j = next;
                    k = blank_end(t, j, end);
                }
            }
            out.push(token);
            i = j;
            continue;
        }
        if depth > 0 {
            let j = match c {
                '(' | ')' | '[' | ']' | ',' | '=' => {
                    if c == '(' {
                        depth += 1;
                    } else if c == ')' {
                        depth -= 1;
                    }
                    i + 1
                }
                '?' => match at(i + 1) {
                    Some('"') => string_end(t, i + 1, end),
                    _ => word_end(t, i + 1, end),
                },
                // a number, a name, `_`
                _ => (i..end)
                    .find(|&j| {
                        matches!(t[j], ' ' | '\t' | '\n' | '\r' | '(' | ')' | '[' | ']' | ',' | '=' | '"' | '?')
                            || (t[j] == '/' && at(j + 1) == Some('*'))
                    })
                    .unwrap_or(end)
                    .max(i + 1),
            };
            out.push(text(i, j));
            i = j;
            continue;
        }
        match c {
            '(' => {
                depth = 1;
                out.push("(".into());
                i += 1;
            }
            '{' | '}' | ';' => {
                out.push(c.to_string());
                i += 1;
            }
            '=' => {
                let j = if at(i + 1) == Some('>') { i + 2 } else { i + 1 };
                out.push(text(i, j));
                i = j;
            }
            '@' => {
                // a `-` belongs to the name of a keyword only between letters (3.3)
                let mut j = i + 1;
                while j < end
                    && (is_word_char(t[j]) || (t[j] == '-' && j > i + 1 && at(j + 1).is_some_and(is_word_char)))
                {
                    j += 1;
                }
                out.push(text(i, j));
                i = j;
            }
            '#' | '&' | '%' | '$' | '?' => {
                let (j, token) = reference_token(t, i, end);
                out.push(token);
                i = j;
                after_reference = Some(j);
            }
            // free text
            _ => i += 1,
        }
    }
    out
}

/// After a string that starts at `i`: its closing quote, a `""` inside it being one `"` (3.7).
fn string_end(t: &[char], i: usize, end: usize) -> usize {
    let mut j = i + 1;
    while j < end {
        if t[j] == '"' {
            if j + 1 < end && t[j + 1] == '"' {
                j += 2;
                continue;
            }
            return j + 1;
        }
        j += 1;
    }
    end
}

/// After the white space and the comments that start at `i` (3.4, 3.5).
fn blank_end(t: &[char], mut i: usize, end: usize) -> usize {
    while i < end {
        if matches!(t[i], ' ' | '\t' | '\n' | '\r') {
            i += 1;
        } else if t[i] == '/' && i + 1 < end && t[i + 1] == '*' {
            i = (i + 2..end.saturating_sub(1)).find(|&j| t[j] == '*' && t[j + 1] == '/').map_or(end, |j| j + 2);
        } else {
            break;
        }
    }
    i
}

/// After the unquoted ASCII name that starts at `i` (3.6).
fn word_end(t: &[char], i: usize, end: usize) -> usize {
    (i..end).find(|&j| !is_ascii_word(t[j])).unwrap_or(end)
}

/// A reference that starts at `i`, read as the parser reads it (`Parser::reference`): its end,
/// and its text as written, the white space and comments in a subscript left out.
fn reference_token(t: &[char], i: usize, end: usize) -> (usize, String) {
    let at = |j: usize| if j < end { Some(t[j]) } else { None };
    let prefix = t[i];
    let mut s = String::from(prefix);
    // a quoted or an unquoted name, written as it is
    let name = |j: usize, s: &mut String| -> Option<usize> {
        let k = match at(j)? {
            '"' => string_end(t, j, end),
            c if is_ascii_word(c) => word_end(t, j, end),
            _ => return None,
        };
        s.extend(&t[j..k]);
        Some(k)
    };
    // a subscript, without the white space and comments in it
    let subscript = |j: usize, s: &mut String| -> usize {
        let close = if t[j] == '<' { '>' } else { ']' };
        let mut k = j;
        while k < end {
            if t[k] == '/' && at(k + 1) == Some('*') {
                k = (k + 2..end.saturating_sub(1)).find(|&m| t[m] == '*' && t[m + 1] == '/').map_or(end, |m| m + 2);
                continue;
            }
            if !matches!(t[k], ' ' | '\t' | '\n' | '\r') {
                s.push(t[k]);
            }
            k += 1;
            if t[k - 1] == close {
                break;
            }
        }
        k
    };
    let mut j = i + 1;
    let mut named = false;
    if prefix == '%' && at(j) == Some('#') {
        s.push('#');
        j = (j + 1..end).find(|&k| !t[k].is_ascii_digit()).unwrap_or(end);
        s.extend(&t[i + 2..j]);
    } else if let Some(k) = name(j, &mut s) {
        j = k;
        named = true;
    }
    if named && (prefix == '#' || prefix == '&') && matches!(at(j), Some('<' | '[')) {
        j = subscript(j, &mut s);
    }
    loop {
        if at(j) == Some(':') && at(j + 1) == Some(':') {
            let mut item = String::from("::");
            let Some(k) = name(j + 2, &mut item) else { break };
            s.push_str(&item);
            j = k;
            continue;
        }
        if at(j) == Some(':') {
            // a `:` with no name after it is free text (3.3)
            let mut item = String::from(":");
            let Some(k) = name(j + 1, &mut item) else { break };
            s.push_str(&item);
            j = k;
            if prefix == '#' && matches!(at(j), Some('<' | '[')) {
                j = subscript(j, &mut s);
            }
            continue;
        }
        break;
    }
    (j, s)
}

/// A reference or a hole written in a definition body (9.4).
pub enum RefOrHole<'a> {
    Ref(&'a Ref),
    Hole(&'a str),
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The head of a record read alone is the head the whole record gives, whatever is wrong with
    /// the record: its body, its head, or both.
    #[test]
    fn the_head_of_a_record_read_alone_is_the_head_of_the_whole_record() {
        let records = [
            "@RNL",
            "@RNL {}",
            "@RNL { #R1 @PLACE(0, 0) }",
            // the body broken, the head fine
            "@RNL(type=\"generated\") { #R1 @PLACE(0, ; }",
            "@RNL(type=\"generated\") { #R1 @PLACE(0, 0)",
            "@RNL(type=\"generated\") { \"an unclosed string }",
            "@RNL(type=\"generated\") { %#1 @PLACE(0, 0) }",
            "@RNL(type=\"generated\") { <0, 0> }",
            "@RNL(type=\"header\") { @VERSION(\"0.4\") } trailing",
            "@RNL(type=\"generated\")",
            "@RNL(type=\"generated\") /* unclosed",
            // the head broken
            "@RNL(type=\"generated\" { }",
            "@RNL(type=\"generated\", { }",
            "@RNL(type=) { }",
            "@RNL(type=\"generated) { }",
            "@RNL (type=\"header\") { }",
            "@RNL/* c */(type=\"header\") { }",
            "@RNL /* unclosed",
            // no type, or not a string
            "@RNL() { }",
            "@RNL(priority=\"high\", author=\"x\") { }",
            "@RNL(type=1) { }",
            "@RNL(type=header) { }",
            "@RNL(type=[\"generated\"]) { }",
            "@RNL(type=\"header\", type=\"generated\") { }",
            "@RNL(type=\"a\\\"b\") { }",
            "@RNL(TYPE=\"generated\") { }",
            "@RNL(\n  type = \"generated\" ,\n  hash=\"x\"\n) {\n #R1 @PLACE(0, 0)\n}",
        ];
        for text in records {
            assert_eq!(parse_record_head(text), parse_record(text).header, "{text:?}");
        }
        assert_eq!(
            parse_record_head("@RNL(type=\"generated\") { #R1 @PLACE(0, ; }").and_then(|h| h.get("type").cloned()),
            Some(Value::Str("generated".into()))
        );
        assert_eq!(parse_record_head("@RNL(type=\"generated\" { }"), None);
    }

    /// A head read from the start of a long record is the head the whole record gives, wherever
    /// the start ends: in the head, in a string, a comment or a number of it, in a character of
    /// several bytes, or just after its `)`.
    #[test]
    fn the_head_of_a_long_record_read_from_its_start_is_the_head_of_the_whole_record() {
        let body = format!(" {{ #R1 @PLACE(0, 0); {} }}", "#R2 @PLACE(1, 1); ".repeat(400));
        for pad in HEAD_PREFIX - 40..HEAD_PREFIX + 10 {
            let fill = "x".repeat(pad.saturating_sub(40));
            let heads = [
                format!("@RNL(type=\"generated\", note=\"{fill}\")"),
                format!("@RNL(type=\"generated\" /* {fill} ) */, hash=\"h\")"),
                format!("@RNL(type=\"generated\", n={}1.5e3)", "0".repeat(pad.saturating_sub(40))),
                format!("@RNL(note=\"{fill}é\", type=\"generated\")"),
                format!("@RNL(type=\"generated\", note=\"{fill}\" "),
                format!("@RNL(type=\"generated\", note=\"{fill}"),
            ];
            for head in heads {
                let text = format!("{head}{body}");
                assert_eq!(parse_record_head(&text), parse_record(&text).header, "{pad} {}", &head[..40]);
            }
        }
        // the head ends at the start's last byte, or the one before
        for cut in [HEAD_PREFIX - 1, HEAD_PREFIX, HEAD_PREFIX + 1] {
            let head = format!("@RNL(type=\"generated\", note=\"{}\")", "y".repeat(cut - 35));
            let text = format!("{head}{body}");
            assert_eq!(parse_record_head(&text), parse_record(&text).header, "{cut}");
            assert!(parse_record_head(&text).is_some());
        }
        // a head that does not touch @RNL, in a long record
        let text = format!("@RNL /* x */ (type=\"generated\"){body}");
        assert_eq!(parse_record_head(&text), None);
        assert_eq!(parse_record(&text).header, None);
    }

    #[test]
    fn a_subscript_range_counts_on_the_whole_range_of_its_numbers() {
        let range = |a: u64, b: u64, s: u64| Sub { bracket: '<', items: vec![SubItem::Range(a, b, s)] }.expand();
        // past i64::MAX, both ways
        let top = 1u64 << 63;
        assert_eq!(range(top, top - 1, 1), [top, top - 1]);
        assert_eq!(range(top - 1, top, 1), [top - 1, top]);
        // to the end of the numbers and back from it, with a step that would pass it
        assert_eq!(range(u64::MAX - 1, u64::MAX, 1), [u64::MAX - 1, u64::MAX]);
        assert_eq!(range(u64::MAX, u64::MAX - 4, 3), [u64::MAX, u64::MAX - 3]);
        assert_eq!(range(1, 0, 1), [1, 0]);
        assert_eq!(range(0, 5, 2), [0, 2, 4]);
        assert_eq!(range(3, 3, 1), [3]);
        // one at a time: the first numbers of a range of all of them, with nothing made of the rest
        let all = Sub { bracket: '<', items: vec![SubItem::Range(0, u64::MAX, 1), SubItem::One(7)] };
        assert_eq!(all.iter().take(3).collect::<Vec<_>>(), [0, 1, 2]);
    }

    fn places(text: &str) -> MemberPlaces {
        let r = parse_record_features(&format!("@RNL {{ %a{{{text}}} }}"), true, true);
        assert!(r.error.is_none(), "{:?}", r.error);
        let body = r.body.unwrap();
        assert!(body.members[0].error.is_none(), "{:?}", body.members[0].error);
        let ObjExpr::Ref(r) = &body.members[0].segments[0].args[0].obj else { panic!() };
        r.places.clone().unwrap()
    }

    #[test]
    fn member_places_keep_order_repeats_and_clip_ranges_without_overflow() {
        assert_eq!(places("1, end, end-1, 3:1, 1:5:2").expand(4), [0, 3, 2, 2, 1, 0, 0, 2]);
        assert_eq!(places("end-9:2:2").expand(4), [0]);
        assert_eq!(places("18446744073709551615:1:2").expand(4), [2, 0]);
        assert_eq!(places("1:18446744073709551615:2").expand(4), [0, 2]);
        assert!(places("1, end, end-1, 3:1").expand(0).is_empty());
        assert!(places("5, end-5").expand(4).is_empty());
        assert!(places("end").single());
        assert!(!places("1:1").single());
        assert_eq!(places("1 /* comment */, end - 0").expand(3), [0, 2]);
    }

    #[test]
    fn member_places_are_only_read_when_enabled() {
        let source = "@RNL { %a{#b}; $S{#b}; ?ref{#b} }";
        for numbers in [false, true] {
            let old = parse_record_with(source, numbers);
            assert!(old.error.is_none(), "{:?}", old.error);
            assert!(old.body.unwrap().members.iter().all(|m| m.error.is_none()));
        }
        let new = parse_record_features(source, true, true);
        assert!(new.body.unwrap().members.iter().all(|m| m.error.is_some()));
        let new = parse_record_features("@RNL { %a {#b}; $S{1}; ?ref{end}::position; %\"a b\"{1:1} }", true, true);
        let body = new.body.unwrap();
        assert!(body.members.iter().all(|m| m.error.is_none()), "{body:?}");
        assert_eq!(body.members[0].segments[0].args.len(), 2);
        let ObjExpr::Ref(r) = &body.members[2].segments[0].args[0].obj else { panic!() };
        assert!(r.places.is_some());
        assert_eq!(r.path[0].name, "position");
    }

    #[test]
    fn malformed_member_places_fail_without_changing_the_next_statement() {
        for text in ["", "0", "-1", "1.5", "1,", "1:2:0", "1:2:-1", "1:2:3:4", "end-x", "end1", "#b", "1 2"] {
            let r = parse_record_features(&format!("@RNL {{ %a{{{text}}}; (0,0) @TEXT(\"kept\") }}"), true, true);
            let body = r.body.unwrap();
            assert!(body.members[0].error.is_some(), "{text}");
            assert!(body.members.last().unwrap().error.is_none(), "{text}: {body:?}");
        }
        let mut parser = Parser::new("{1, end", true);
        assert_eq!(parser.places().unwrap_err().code, codes::SYNTAX_PLACES_NOT_CLOSED);
    }

    fn body(text: &str) -> Rc<SetExpr> {
        let r = parse_record(text);
        assert!(r.error.is_none(), "{:?}", r.error);
        r.body.unwrap()
    }

    #[test]
    fn statements_pipes_and_names() {
        let b = body("@RNL {%g0 = $GND @ATTACH &vss => @PLACE(24, 38); #M1(in_p) #M2(in_n) @AS $DIFFPAIR => %dp}");
        assert_eq!(b.members.len(), 2);
        let m = &b.members[0];
        assert_eq!(m.binds.len(), 1);
        assert_eq!(m.binds[0].name, "g0");
        assert_eq!(m.binds[0].after, 1);
        assert_eq!(m.segments.len(), 2);
        assert_eq!(m.segments[1].call.as_ref().unwrap().kw, "PLACE");
        let m = &b.members[1];
        assert_eq!(m.segments[0].args[0].role.as_deref(), Some("in_p"));
        assert_eq!(m.binds[0].name, "dp");
    }

    #[test]
    fn free_text_and_points() {
        let b = body(
            "@RNL { the pair: {#M1 #M2} @ALIGN(\"y\"), i.e., same y; #M5 is at @PLACE(20, 6) => it @ORIENT(\"R0\")}",
        );
        assert_eq!(b.members.len(), 2);
        assert!(b.members[0].error.is_none());
        let b = body("@RNL {%p = (1.5, _); (0, -2.5E1) @TEXT(\"x\")}");
        let ObjExpr::Point(p) = &b.members[0].segments[0].args[0].obj else { panic!() };
        assert_eq!(p.x, Coord::Num(1.5));
        assert_eq!(p.y, Coord::Free);
    }

    #[test]
    fn errors_fail_one_member() {
        let b = body("@RNL {#M1 @PLACE (10, 20); #M2 @PLACE(1, 2); #M3 @PLACE(x=1, 2)}");
        assert!(b.members[0].error.is_none()); // a point after PLACE: the keyword fails later
        assert!(b.members[1].error.is_none());
        assert!(b.members[2].error.as_ref().unwrap().message.contains("by position"));
        let b = body("@RNL {#M1 => #M2; #M3}");
        assert!(b.members[0].error.as_ref().unwrap().message.contains("no keyword"));
        assert!(b.members[1].error.is_none());
    }

    #[test]
    fn subscripts() {
        let b = body("@RNL {&D<7:0> @WIRE {(0, 0) (1, 0)}; #XI0<0:6:2, 9>}");
        let ObjExpr::Ref(r) = &b.members[0].segments[0].args[0].obj else { panic!() };
        assert_eq!(r.sub.as_ref().unwrap().expand(), vec![7, 6, 5, 4, 3, 2, 1, 0]);
        let ObjExpr::Ref(r) = &b.members[1].segments[0].args[0].obj else { panic!() };
        assert_eq!(r.sub.as_ref().unwrap().expand(), vec![0, 2, 4, 6, 9]);
        let b = body("@RNL {#XI0<1:0>:D<1:0>}");
        assert!(b.members[0].error.is_some());
    }

    #[test]
    fn strings_and_names() {
        let b = body("@RNL {#M1 @TEXT(\"say \"\"hi\"\"\", key=\"k\"); %\"差分对\" = {#M1}}");
        let p = b.members[0].segments[0].call.as_ref().unwrap().params.as_ref().unwrap();
        assert_eq!(p.positional[0], Value::Str("say \"hi\"".into()));
        assert_eq!(b.members[1].binds[0].name, "差分对");
    }

    #[test]
    fn strings_separated_only_by_white_space_and_comments_are_one_string() {
        // in the body: across a line break, across a comment, in an array; a `""` in a piece
        let b = body(
            "@RNL {#M1 @TEXT(\"a long \"\n  \"text\", key=\"k\" /* key */ \"1\");\n\
             #M1 @ORIENT([\"M\" \"Y\", \"R0\"]);\n\
             #M1 @TEXT(\"say \"\"\" \"hi\"\"\")}",
        );
        assert!(b.members.iter().all(|m| m.error.is_none()));
        let params = |k: usize| b.members[k].segments[0].call.as_ref().unwrap().params.clone().unwrap();
        assert_eq!(params(0).positional, [Value::Str("a long text".into())]);
        assert_eq!(params(0).get("key"), Some(&Value::Str("k1".into())));
        assert_eq!(params(1).positional, [Value::Arr(vec![Value::Str("MY".into()), Value::Str("R0".into())])]);
        assert_eq!(params(2).positional, [Value::Str("say \"hi\"".into())]);
        // in the head, by the same rule, read with the record or alone
        let text = "@RNL(type=\"comm\"\n \"ent\", text=\"first, \" /* then */\n \"second\") {}";
        let head = parse_record(text).header.unwrap();
        assert_eq!(head.get("type"), Some(&Value::Str("comment".into())));
        assert_eq!(head.get("text"), Some(&Value::Str("first, second".into())));
        assert_eq!(parse_record_head(text), Some(head));
        // a token between two strings that is not a string is still an error
        for text in ["@RNL {#M1 @TEXT(\"a\" 1)}", "@RNL {#M1 @TEXT(\"a\" k=\"b\")}", "@RNL {#M1 @TEXT(\"a\" \"b\"=1)}"]
        {
            assert!(body(text).members[0].error.is_some(), "{text}");
        }
        // a quoted name is one piece: a role in pieces is an error too (3.7)
        let role = |label: &str| body(&format!("@RNL {{#M1({label}) #M2 @ALIGN(axis=\"y\")}}"));
        assert!(role("\"input\"").members[0].error.is_none());
        assert!(role("\"in\" \"put\"").members[0].error.is_some());
        // each piece is closed on its line
        let b = body("@RNL {#M1 @TEXT(\"a\" \"b\n\")}");
        assert!(b.members[0].error.as_ref().unwrap().message.contains("not closed"));
    }

    #[test]
    fn a_record_head_separated_from_the_entry_fails_the_whole_record() {
        for text in [
            "@RNL (priority=\"low\") {#M1 @PLACE(1, 2)}",
            "@RNL\t(priority=\"low\") {#M1 @PLACE(1, 2)}",
            "@RNL/* gap */(priority=\"low\") {#M1 @PLACE(1, 2)}",
        ] {
            let r = parse_record(text);
            assert!(r.error.as_ref().unwrap().0.message.contains("must touch @RNL"));
            assert!(r.body.is_none());
        }
        assert!(parse_record("@RNL(priority=\"low\") {#M1 @PLACE(1, 2)}").error.is_none());
        assert!(parse_record("@RNL {#M1 @PLACE(1, 2)}").error.is_none());
    }

    #[test]
    fn unclosed_record_body() {
        let r = parse_record("@RNL {#M1 @PLACE(1, 2)");
        assert!(r.error.is_some());
    }

    #[test]
    fn out_of_range_numbers_fail_the_member_without_becoming_infinite_or_zero() {
        let b = body(concat!(
            "@RNL {#M1 @PLACE(1e999, 0); %p = (-1e999, 0); ",
            "#M1 @PLACE(1e-999, 0); %q = (-1e-999, 0); ",
            "#M2 @PLACE(1e-300, -1e-300); #M3 @PLACE(0e999, -0e-999); #M4 @PLACE(5e-324, -5e-324)}"
        ));
        for m in &b.members[..4] {
            let error = &m.error.as_ref().unwrap().message;
            assert!(error.contains("implementation") && error.contains("numeric range"), "{error}");
        }
        for (m, expected) in b.members[4..].iter().zip([
            [(1e-300, "1e-300"), (-1e-300, "-1e-300")],
            [(0.0, "0e999"), (-0.0, "-0e-999")],
            [(5e-324, "5e-324"), (-5e-324, "-5e-324")],
        ]) {
            assert!(m.error.is_none());
            let p = m.segments[0].call.as_ref().unwrap().params.as_ref().unwrap();
            for (value, (number, text)) in p.positional.iter().zip(expected) {
                assert_eq!(*value, Value::Num { value: number, text: text.into() });
            }
        }
    }

    #[test]
    fn numbers_are_read_only_when_asked() {
        let text = "@RNL {%#3 @PLACE(1, 2); %#5:p %#5::mid @ALIGN(\"x\"); %#2a; %# @PLACE(1, 2); #M1}";
        // as in 0.2, `%#` is a lexical error: the member fails, the others are read
        let b = body(text);
        assert!(b.members[0].error.as_ref().unwrap().message.contains("write a name after `%`"));
        assert!(b.members[4].error.is_none());
        let r = parse_record_with(text, true);
        let b = r.body.unwrap();
        let ObjExpr::Ref(r0) = &b.members[0].segments[0].args[0].obj else { panic!() };
        assert_eq!((r0.prefix, r0.number, r0.name.as_ref()), ('%', Some(3), None));
        assert_eq!(r0.text(), "%#3");
        let ObjExpr::Ref(r1) = &b.members[1].segments[0].args[1].obj else { panic!() };
        assert_eq!((r1.number, r1.path[0].sep, r1.path[0].name.as_str()), (Some(5), Sep::Sub, "mid"));
        assert!(uses_number(&b.members[1]) && !uses_number(&b.members[4]));
        // digits only, and some of them
        assert!(b.members[2].error.as_ref().unwrap().message.contains("digits only"));
        assert!(b.members[3].error.as_ref().unwrap().message.contains("digits only"));
    }

    #[test]
    fn the_tokens_of_a_statement_are_as_written() {
        let tokens = |text: &str| {
            let chars: Vec<char> = text.chars().collect();
            statement_tokens(&chars, 0, chars.len()).join(" ")
        };
        assert_eq!(tokens("&out @WIRE {#M1:1 (_, _) #R1:2}"), "&out @WIRE { #M1:1 ( _ , _ ) #R1:2 }");
        assert_eq!(tokens("{#M1 #R1} @TEXT(\"${name}\")"), "{ #M1 #R1 } @TEXT ( \"${name}\" )");
        // free text and comments are left out; strings and numbers stay as written
        assert_eq!(
            tokens("the pair: /* M1, M2 */ #M1(in_p) #M2:d @PLACE(x=-2.5E1, priority=\"say \"\"hi\"\"\") => %p"),
            "#M1 ( in_p ) #M2:d @PLACE ( x = -2.5E1 , priority = \"say \"\"hi\"\"\" ) => %p"
        );
        // a subscript is part of its reference, without its white space; a placeholder and an array
        assert_eq!(
            tokens("&D<7: 0> @WIRE {#XI0:D<1 /* b */, 2> %\"a b\"::c}"),
            "&D<7:0> @WIRE { #XI0:D<1,2> %\"a b\"::c }"
        );
        assert_eq!(
            tokens("%g:p ?t @DISTANCE(\"bottom-to-top\", min=?gap)"),
            "%g:p ?t @DISTANCE ( \"bottom-to-top\" , min = ?gap )"
        );
        assert_eq!(
            tokens("%x = @DEFINE(roles=[[\"t\", \"terminal\"]]) {}"),
            "%x = @DEFINE ( roles = [ [ \"t\" , \"terminal\" ] ] ) { }"
        );
        // a `:` without a name, and a `-` that ends a keyword, are free text
        assert_eq!(tokens("#M1: the left one {#M1 #M2} @GROUP- the pair"), "#M1 { #M1 #M2 } @GROUP");
        assert_eq!(tokens("%#2 @WIRE {%#3::mid (12, 2)}"), "%#2 @WIRE { %#3::mid ( 12 , 2 ) }");
        // the pieces of a string are one token, as the string they make is written in one
        assert_eq!(
            tokens("#M1 @TEXT(\"say \"\"\"\n /* on */ \"hi\"\"\", key=\"a\" \"b\")"),
            tokens("#M1 @TEXT(\"say \"\"hi\"\"\", key=\"ab\")")
        );
    }

    #[test]
    fn member_place_tokens_are_versioned_and_keep_written_integers() {
        let t: Vec<_> = "%a{02 : end /* last */ - 1, 4:1:2}::position @TEXT(\"a\")".chars().collect();
        assert_eq!(
            statement_tokens_features(&t, 0, t.len(), true).join(" "),
            "%a { 02 : end - 1 , 4 : 1 : 2 } ::position @TEXT ( \"a\" )"
        );
        assert_eq!(statement_tokens(&t, 0, t.len()).join(" "), "%a { } @TEXT ( \"a\" )");
        let t: Vec<_> = "%a {end 1} @GROUP".chars().collect();
        assert_eq!(statement_tokens_features(&t, 0, t.len(), true).join(" "), "%a { } @GROUP");
    }
}
