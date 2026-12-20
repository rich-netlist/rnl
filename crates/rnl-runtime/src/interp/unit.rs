//! Units of RNL text: host levels and packages (standard 2.7, 2.8, 6.1, 16.1–16.5).
//!
//! A unit has its own name table. Reading a unit parses its records, reads the header record
//! (version, aliases, terminal names, root packages) and collects the members of the others.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::diag::{codes, Code, Extra, Loc, Severity};
use crate::host::language::Languages;
use crate::host::{file_name, Level, LevelId, LevelKind};
use crate::records::{package_lines, scan_run};
use crate::source::{dirname, join, normalize};
use crate::syntax::{self, Member, ObjExpr, Params, RecordAst, SetExpr, Value};
use crate::words::{words, ParamType};

use super::obj::{Lit, MemberKey, Priority, RecId, UnitId};
use super::Interp;

/// The first correctly formed VERSION declaration of a header, without reporting diagnostics.
/// Carrier scanning uses the same declaration rules before interpreting a file's members.
pub(crate) fn declared_record_version(text: &str) -> Option<(String, usize)> {
    let ast = syntax::parse_record(text);
    if ast.error.is_some() || ast.header.as_ref().and_then(|h| h.get("type")) != Some(&Value::Str("header".into())) {
        return None;
    }
    let body = ast.body?;
    let (segment, call) = body.members.iter().find_map(|member| {
        if member.error.is_some() || member.segments.len() != 1 || member.bind().is_some() {
            return None;
        }
        let segment = &member.segments[0];
        segment.call.as_ref().filter(|call| call.kw == "VERSION").map(|call| (segment, call))
    })?;
    let params = params_by_name("VERSION", call.params.as_ref(), true, str::to_string).ok()?;
    if !segment.args.is_empty() {
        return None;
    }
    match params.get("version") {
        Some(Value::Str(version)) => Some((version.clone(), call.start)),
        _ => None,
    }
}

/// The names of the packages a header record uses: the `name` of each correctly formed USE-PACKAGE
/// of its body, in the order written, without reporting diagnostics (16.2). This lists them before
/// the file is interpreted; whether each is found, and in which version, the interpretation says.
pub fn header_packages(text: &str) -> Vec<String> {
    let ast = syntax::parse_record(text);
    if ast.error.is_some() || ast.header.as_ref().and_then(|h| h.get("type")) != Some(&Value::Str("header".into())) {
        return Vec::new();
    }
    let Some(body) = ast.body else { return Vec::new() };
    let mut names = Vec::new();
    for member in &body.members {
        if member.error.is_some() || member.segments.len() != 1 || member.bind().is_some() {
            continue;
        }
        let Some(call) = member.segments[0].call.as_ref().filter(|call| call.kw == "USE-PACKAGE") else { continue };
        let Ok(params) = params_by_name("USE-PACKAGE", call.params.as_ref(), true, str::to_string) else { continue };
        if let Some(name) = str_val(params.get("name")) {
            names.push(name);
        }
    }
    names
}

/// A package that a record names by path (16.2, 16.5), as [`package_paths`] gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct PackagePath {
    /// The `name` it is named by.
    pub name: String,
    /// The `version` it is named with, if any.
    pub version: Option<String>,
    /// The `path` as written; the reading joins it to the directory of the file that holds the
    /// record.
    pub path: String,
}

/// How a package candidate was resolved, used to enforce contextual conflict checks while
/// preserving RNL 0.4 `path=` cache sharing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PackageOrigin {
    Redirect,
    PathAttr,
    Search,
}

/// A package reference in a record (16.2, 16.5), with or without an explicit `path=`,
/// as [`package_refs`] gives it.
#[derive(Debug, Clone, PartialEq)]
pub struct PackageRef {
    /// The `name` it is named by.
    pub name: String,
    /// The `version` it is named with, if any.
    pub version: Option<String>,
    /// Optional `path=` as written; joined to the file's base directory when not redirected.
    pub path: Option<String>,
}

/// All non-inline `USE-PACKAGE` (and in header records, `USE-ALIASES`) references in a record,
/// with valid version syntax, in the order written. Used by outlines to pre-read explicit `path=`
/// and redirected package targets before full interpretation.
pub fn package_refs(text: &str) -> Vec<PackageRef> {
    let ast = syntax::parse_record(text);
    let Some(body) = ast.body.as_ref().filter(|_| ast.error.is_none()) else { return Vec::new() };
    let header = ast.header.as_ref().and_then(|h| h.get("type")) == Some(&Value::Str("header".into()));
    let mut out = Vec::new();
    for member in &body.members {
        if member.error.is_some() || member.segments.len() != 1 || member.bind().is_some() {
            continue;
        }
        let segment = &member.segments[0];
        let Some(call) = segment.call.as_ref() else { continue };
        let kw = call.kw.as_str();
        if !(kw == "USE-PACKAGE" || (header && kw == "USE-ALIASES")) || !segment.args.is_empty() {
            continue;
        }
        let Ok(params) = params_by_name(kw, call.params.as_ref(), header, str::to_string) else { continue };
        let version = str_val(params.get("version"));
        if version.as_deref().is_some_and(|v| !valid_package_version(v)) {
            continue;
        }
        if let Some(name) = str_val(params.get("name")) {
            out.push(PackageRef { name, version, path: str_val(params.get("path")) });
        }
    }
    out
}

/// The packages a record names by path, in the order written, without reporting diagnostics: each
/// USE-PACKAGE, and in a header record each USE-ALIASES too, written with `name` and `path`,
/// without a body and with no malformed version. These are the files the reading reads first for
/// them, before it looks a package up by name (16.2, 16.5). A USE-PACKAGE written in a level
/// counts when it is written with its own keyword: an alias of the keyword is known only once the
/// file is interpreted (16.5).
pub fn package_paths(text: &str) -> Vec<PackagePath> {
    package_refs(text)
        .into_iter()
        .filter_map(|r| r.path.map(|path| PackagePath { name: r.name, version: r.version, path }))
        .collect()
}

/// Whether a file read for a package reference matches its requested name and version (16.2).
pub fn is_package_ref_named(text: &str, name: &str, version: Option<&str>) -> bool {
    scan_package_decl(text).is_some_and(|(n, v)| n == name && version_ok(version, &v))
}

/// Whether a file read for a package named by path is that package, so that the reading reads
/// it (16.2): its PACKAGE declares the name, and a version the reference accepts.
pub fn is_package_named(text: &str, named: &PackagePath) -> bool {
    is_package_ref_named(text, &named.name, named.version.as_deref())
}

/// The versions of the language this implementation reads (16.1): 0.4 only. A file of 0.2 or 0.3
/// is a file of a version it does not read, none of whose RNL is interpreted; the cores of 0.5.x
/// read those versions, and their `rnl upgrade` writes such a file in 0.4 ([`unsupported_version`]).
pub const READ_VERSIONS: [&str; 1] = ["0.4"];
/// The version a main file, or a package file, without a header record is read in: the tool's
/// default (16.1). An included file without one follows the file that includes it.
pub const DEFAULT_VERSION: &str = "0.4";

/// The versions that the cores of 0.5.x read and this one does not: a file of one of them is
/// written in 0.4 by `rnl upgrade` of core 0.5.7 (`core-v0.5.7`), the last core that reads them.
pub const EARLIER_VERSIONS: [&str; 2] = ["0.2", "0.3"];

/// The error of a file whose version this implementation does not read (16.1): none of its RNL is
/// interpreted. A file of 0.2 or 0.3 is told how to convert it.
pub fn unsupported_version(version: &str) -> String {
    let reads = read_versions();
    let mut message = format!(
        "unsupported version {version}: no RNL of this file is interpreted (16.1; this implementation reads {reads})"
    );
    if EARLIER_VERSIONS.contains(&version) {
        message.push_str(&format!(
            "; core 0.5.7 reads {version}, and its `rnl upgrade` writes the file in {DEFAULT_VERSION}"
        ));
    }
    message
}

/// The versions this implementation reads, as a message lists them, such as "0.4".
fn read_versions() -> String {
    match READ_VERSIONS.split_last() {
        Some((last, [])) => last.to_string(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

/// Is `version` a language version this implementation reads (16.1)? A package file written in
/// another one is not read: reading it reports its version ([`unsupported_version`]).
pub fn is_read_version(version: &str) -> bool {
    READ_VERSIONS.contains(&version)
}

const HEADER_KW: [&str; 5] = ["VERSION", "PACKAGE", "ALIAS", "DEVICE", "USE-ALIASES"];
/// A second VERSION in a header record (16.1).
pub const SECOND_VERSION: &str =
    "a file declares its version once (16.1): this VERSION is ignored, and the first one stands";

/// The fields of a record header that only a comment record has (2.8, 2.10).
const COMMENT_FIELDS: [&str; 8] = ["text", "anchor", "id", "by", "time", "status", "reply", "layer"];
/// The fields of a record header that a comment record does not have (2.8, 2.10).
const NOT_IN_COMMENT: [&str; 5] = ["priority", "numbering", "circuit", "language", "hash"];

/// The fields of a record header that affect interpretation (2.8).
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub type_: String,
    pub priority: Option<Priority>,
    pub scope: Option<String>,
    /// The check of the numbers that the record of the solver uses, as written: a field only with
    /// `type="generated"` (5.9).
    pub numbering: Option<String>,
    /// The check of the circuit of its level that the record of the solver was made for, as
    /// written: a field only with `type="generated"` (17), and the offset of the field in the
    /// record, where the hint of a circuit that has changed is given.
    pub circuit: Option<(String, usize)>,
    /// Host sections on which this record acts (2.8); ALL when no field is written.
    pub languages: Languages,
    /// The fields of a comment record (2.10), those written right; None in another record.
    pub comment: Option<CommentHead>,
}

/// The fields of the head of a comment record that are written right (2.8, 2.10).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CommentHead {
    pub layer: Option<String>,
    pub modified: Option<String>,
    pub text: Option<String>,
    pub anchor: Option<String>,
    pub id: Option<String>,
    pub by: Option<String>,
    pub time: Option<String>,
    pub reply: Option<String>,
    /// `status="resolved"`.
    pub resolved: bool,
}

impl Default for Header {
    fn default() -> Header {
        Header {
            type_: "authored".into(),
            priority: None,
            scope: None,
            numbering: None,
            circuit: None,
            languages: Languages::ALL,
            comment: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitKind {
    Level,
    Package,
}

/// A name bound in a unit (6.6).
#[derive(Clone, Debug)]
pub struct Binding {
    pub prefix: char,
    pub name: String,
    pub member: Rc<Member>,
    pub rec: Option<RecId>,
    pub owner: UnitId,
    pub index: usize,
    pub embedded: bool,
    pub off: usize,
    /// As spelled, through a `$` alias (16.5).
    pub written: String,
    pub header: Rc<Header>,
}

impl Binding {
    pub fn key(&self) -> MemberKey {
        MemberKey::M { unit: self.owner, rec: self.rec.unwrap_or(usize::MAX), k: self.index, embedded: self.embedded }
    }
}

/// A member of a unit's records, with the header of its record.
#[derive(Clone, Debug)]
pub struct UnitMember {
    pub rec: Option<RecId>,
    pub k: usize,
    pub embedded: bool,
    pub m: Rc<Member>,
    pub header: Rc<Header>,
}

impl UnitMember {
    pub fn key(&self, unit: UnitId) -> MemberKey {
        MemberKey::M { unit, rec: self.rec.unwrap_or(usize::MAX), k: self.k, embedded: self.embedded }
    }
}

/// A USE-PACKAGE or USE-ALIASES (16.2, 16.5). In the header record of a package file, a
/// USE-PACKAGE is a reference to another package (16.2).
#[derive(Clone, Debug)]
pub struct UseDecl {
    /// At least one unqualified header declares this effective reference (14.10).
    pub solver_config: bool,
    pub name: String,
    pub version: Option<String>,
    pub path: Option<String>,
    pub body: Option<Rc<SetExpr>>,
    pub unit: UnitId,
    pub in_header: bool,
    pub languages: Languages,
    /// (record, member index): its place in the text.
    pub pos: (usize, usize),
    pub rec: Option<RecId>,
    pub offset: usize,
    pub pkg: Option<UnitId>,
}

impl UseDecl {
    /// Is it the same statement as `other`?
    pub fn same(&self, other: &UseDecl) -> bool {
        self.unit == other.unit && self.rec == other.rec && self.pos == other.pos && self.offset == other.offset
    }
}

/// The aliases scoped to one definition: (alias, (original, where it is declared)).
pub type ScopedAliases = Vec<(String, (String, Loc))>;

/// A DEVICE statement (6.12).

#[derive(Clone, Debug)]
pub struct DeviceDecl {
    pub name: String,
    pub model: Option<String>,
    pub terminals: Option<Vec<Lit>>,
    pub mtype: Option<String>,
    pub loc: Loc,
    pub package: String,
    pub languages: Languages,
}

#[derive(Clone, Debug)]
pub struct AliasDecl {
    pub alias: String,
    pub original: String,
    pub definition: Option<String>,
    pub loc: Loc,
}

#[derive(Debug)]
pub struct Unit {
    pub solver_config: Vec<crate::problem::SolverSetting>,
    pub kind: UnitKind,
    pub name: String,
    /// The host level of a level unit.
    pub level: Option<LevelId>,
    /// The package file level of a package read from a file (index into `pkg_levels`).
    pub pkg_level: Option<usize>,
    pub pkg_name: String,
    pub pkg_version: String,
    pub version: String,
    pub names: HashMap<(char, String), Binding>,
    /// For a name that a later file binds again in this level (6.6), each binding that takes effect
    /// from its place on, in the order of the text; `names` holds the last.
    pub epochs: HashMap<(char, String), Vec<Binding>>,
    pub name_order: Vec<(char, String)>,
    pub dups: Vec<Binding>,
    pub members: Vec<UnitMember>,
    pub uses: Vec<UseDecl>,
    /// A package file: the packages its header record references, in order (16.2).
    pub refs: Vec<UseDecl>,
    pub header_record: Option<RecId>,
    pub header_records: Vec<RecId>,
    /// alias -> original: keywords with "@", `$` names with "$", other standard words bare.
    pub aliases: HashMap<String, String>,
    pub alias_decls: Vec<AliasDecl>,
    pub alias_pending: Vec<(String, String, Loc)>,
    pub alias_rejected: HashMap<String, String>,
    /// The aliases its header record imports from alias packages with @USE-ALIASES (16.5).
    pub imported_aliases: Vec<super::ImportedAlias>,
    /// Definition-scoped aliases as declared: (definition, alias, original, loc, source package).
    pub scoped_raw: Vec<(String, String, String, Loc, String)>,
    /// "$NAME" -> [(alias, (original, loc))].
    pub scoped: HashMap<String, ScopedAliases>,
    pub header_kws: Vec<String>,
    pub other_records: usize,
    pub devices: Vec<DeviceDecl>,
    pub ok: bool,
    pub scope_records: Vec<(RecId, Rc<RecordAst>, Rc<Header>)>,
    /// The indexes in `scope_records` by the key of the subcircuit named in scope=, in order.
    pub scope_index: HashMap<String, Vec<usize>>,
    /// In a subcircuit's unit, the members of the records written above with scope= it, in the
    /// order they take effect after its own text (2.6). The names they bind are its own (6.7).
    pub scope_members: Vec<UnitMember>,
    /// Where each of those records takes effect: the outer ones later (2.6).
    pub scope_places: HashMap<RecId, i64>,
    pub classified: bool,
    /// An embedded package reads with the aliases of the file it is written in (16.5).
    pub alias_from: Option<UnitId>,
    pub embedded: bool,
}

impl Unit {
    pub fn new(kind: UnitKind, name: &str) -> Unit {
        Unit {
            solver_config: Vec::new(),
            kind,
            name: name.to_string(),
            level: None,
            pkg_level: None,
            pkg_name: String::new(),
            pkg_version: String::new(),
            version: String::new(),
            names: HashMap::new(),
            epochs: HashMap::new(),
            name_order: Vec::new(),
            dups: Vec::new(),
            members: Vec::new(),
            uses: Vec::new(),
            refs: Vec::new(),
            header_record: None,
            header_records: Vec::new(),
            aliases: HashMap::new(),
            alias_decls: Vec::new(),
            alias_pending: Vec::new(),
            alias_rejected: HashMap::new(),
            imported_aliases: Vec::new(),
            scoped_raw: Vec::new(),
            scoped: HashMap::new(),
            header_kws: Vec::new(),
            other_records: 0,
            devices: Vec::new(),
            ok: true,
            scope_records: Vec::new(),
            scope_index: HashMap::new(),
            scope_members: Vec::new(),
            scope_places: HashMap::new(),
            classified: false,
            alias_from: None,
            embedded: false,
        }
    }

    pub fn pkg(&self) -> &str {
        if self.kind == UnitKind::Package {
            &self.pkg_name
        } else {
            ""
        }
    }
}

/// Where an effective package sits (8.3, 16.2, 16.3). `j` is its place in what one USE-PACKAGE
/// brings in: the packages it references first, then the package itself (16.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// At the root: `k` counts the USE-PACKAGEs at the root that bring in packages not placed
    /// there yet, the standard package's first, then those of the header records (16.3).
    Root(usize, usize),
    /// At a USE-PACKAGE in a level: the level, the (record, member) position, and `j`.
    Level(LevelId, (usize, usize), usize),
}

/// A package in effect on a chain of levels.
#[derive(Clone, Debug)]
pub struct EffPackage {
    /// Reached by an effective use path with no host-language restriction (14.10).
    pub solver_config: bool,
    /// The USE-PACKAGE written in a file that brings it in; none for the standard package that the
    /// tool setting adds (16.3) and for a package checked on its own (2.7).
    pub decl: Option<UseDecl>,
    pub unit: UnitId,
    pub place: Place,
    pub languages: Languages,
}

/// The option most like `word`, ignoring case, when it is like enough; of options equally like it,
/// the first. The caller gives the options in a fixed order, so that the answer is the same every time.
pub fn closest<'a>(word: &str, options: impl IntoIterator<Item = &'a str>) -> Option<String> {
    let mut best = None;
    let mut score = 0.0;
    let w = word.to_lowercase();
    for o in options {
        let s = similarity(&w, &o.to_lowercase());
        if s > score {
            best = Some(o.to_string());
            score = s;
        }
    }
    if score >= 0.6 {
        best
    } else {
        None
    }
}

/// Ratcliff/Obershelp similarity, as Python's difflib computes it.
pub fn similarity(a: &str, b: &str) -> f64 {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    fn matches(a: &[char], b: &[char]) -> usize {
        if a.is_empty() || b.is_empty() {
            return 0;
        }
        let (mut best, mut bi, mut bj) = (0usize, 0usize, 0usize);
        for i in 0..a.len() {
            for j in 0..b.len() {
                let mut k = 0;
                while i + k < a.len() && j + k < b.len() && a[i + k] == b[j + k] {
                    k += 1;
                }
                if k > best {
                    best = k;
                    bi = i;
                    bj = j;
                }
            }
        }
        if best == 0 {
            return 0;
        }
        best + matches(&a[..bi], &b[..bj]) + matches(&a[bi + best..], &b[bj + best..])
    }
    2.0 * matches(&a, &b) as f64 / (a.len() + b.len()) as f64
}

fn str_val(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    }
}

pub(crate) fn version_key(v: &str) -> (i64, i64) {
    let mut it = v.split('.');
    match (it.next().and_then(|a| a.parse().ok()), it.next().and_then(|b| b.parse().ok()), it.next()) {
        (Some(a), Some(b), None) => (a, b),
        _ => (-1, -1),
    }
}

/// Decimal parts compared by length and digits, without a machine-integer limit (16.1).
type DecimalVersion<'a> = ((usize, &'a str), (usize, &'a str));

fn decimal_version(v: &str) -> Option<DecimalVersion<'_>> {
    let (a, b) = v.split_once('.')?;
    if [a, b].iter().any(|s| s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit())) {
        return None;
    }
    fn part(s: &str) -> (usize, &str) {
        let digits = s.trim_start_matches('0');
        (digits.len(), digits)
    }
    Some((part(a), part(b)))
}

/// The same numeric version denotes one package reading, whatever its leading zeroes (16.2).
pub(super) fn package_cache_key(name: String, version: String) -> (String, String) {
    let version = decimal_version(&version).map_or_else(
        || version.clone(),
        |(a, b)| format!("{}.{}", if a.1.is_empty() { "0" } else { a.1 }, if b.1.is_empty() { "0" } else { b.1 }),
    );
    (name, version)
}

pub(super) fn valid_package_version(v: &str) -> bool {
    decimal_version(v).is_some()
}

pub(super) fn package_version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    decimal_version(a).cmp(&decimal_version(b))
}

pub(super) fn same_package_major(a: &str, b: &str) -> bool {
    let (Some(ka), Some(kb)) = (decimal_version(a), decimal_version(b)) else { return false };
    if ka.0 .0 == 0 || kb.0 .0 == 0 {
        ka == kb
    } else {
        ka.0 == kb.0
    }
}

pub(super) fn version_ok(want: Option<&str>, have: &str) -> bool {
    match want {
        None => valid_package_version(have),
        Some(w) => same_package_major(w, have) && !package_version_cmp(have, w).is_lt(),
    }
}

/// What a package file's header record declares (2.7, 2.8): its PACKAGE, by name and version, and
/// its VERSION, the language version it is written in (16.1). The header record is the file's
/// first record, and its statements count as reading the file counts them (`Interp::read_header`):
/// a PACKAGE or a VERSION written in a comment or a string, such as an example in the file's header
/// comment, declares nothing; the first VERSION stands, and the first PACKAGE, when its version is
/// well formed (16.2).
fn header_decls(text: &str) -> (Option<(String, String)>, Option<String>) {
    let recs = scan_run(&package_lines(text), "", &mut crate::diag::Sink::new());
    let Some(first) = recs.first() else { return (None, None) };
    let ast = syntax::parse_record(&first.text);
    let header = ast.header.as_ref().and_then(|h| h.get("type"));
    let (None, Some(Value::Str(kind)), Some(body)) = (&ast.error, header, &ast.body) else { return (None, None) };
    if kind.as_str() != "header" {
        return (None, None);
    }
    let text_of = |v: Option<&Value>| match v {
        Some(Value::Str(s)) => Some(s.clone()),
        _ => None,
    };
    let (mut version, mut versions) = (None, 0);
    let (mut first_package, mut packages) = (None, 0);
    for m in &body.members {
        if m.error.is_some() || m.segments.len() != 1 || m.bind().is_some() {
            continue;
        }
        let seg = &m.segments[0];
        let Some(call) = &seg.call else { continue };
        let kw = call.kw.as_str();
        if kw == "VERSION" {
            versions += 1;
        } else if kw == "PACKAGE" {
            packages += 1;
        }
        if !(kw == "PACKAGE" || (kw == "VERSION" && versions == 1)) {
            continue;
        }
        let Ok(p) = params_by_name(kw, call.params.as_ref(), true, str::to_string) else { continue };
        if !seg.args.is_empty() {
            continue;
        }
        if kw == "VERSION" {
            version = text_of(p.get("version"));
        } else if packages == 1 {
            first_package = text_of(p.get("name")).zip(text_of(p.get("version")));
        }
    }
    (first_package.filter(|(_, v)| valid_package_version(v)), version)
}

/// "@PACKAGE(name="…", version="…")" in a package file's header record (2.7).
pub fn scan_package_decl(text: &str) -> Option<(String, String)> {
    header_decls(text).0
}

/// The language version a package file declares, "@VERSION(…)" in its header record, read as the
/// version of the file is (16.1); None when it declares none. The standard series a package is of
/// is written in this version (16.3).
pub fn scan_language_decl(text: &str) -> Option<String> {
    header_decls(text).1
}

/// The parameters of `@kw` by name, those written by position named in its signature's order;
/// nothing twice, none it does not have, and none it requires left out (4.2 rule 9, 5.3); or why
/// they cannot be read, with its kind. A header record is in the standard form (`std_form`);
/// elsewhere `word` gives the standard form of a name written unquoted, which may be an alias (16.5).
pub(crate) fn params_by_name(
    kw: &str,
    p: Option<&Params>,
    std_form: bool,
    word: impl Fn(&str) -> String,
) -> Result<HashMap<String, Value>, (Code, String)> {
    params_by_name_in(kw, p, std_form, word, DEFAULT_VERSION)
}

pub(super) fn params_by_name_in(
    kw: &str,
    p: Option<&Params>,
    std_form: bool,
    word: impl Fn(&str) -> String,
    version: &str,
) -> Result<HashMap<String, Value>, (Code, String)> {
    params_by_name_mode(kw, p, std_form, word, version, false)
}

/// Declaration headers in a body can receive arrays from enclosing parameters.
pub(super) fn definition_header_params(
    p: Option<&Params>,
    word: impl Fn(&str) -> String,
    version: &str,
) -> Result<HashMap<String, Value>, (Code, String)> {
    params_by_name_mode("DEFINE", p, false, word, version, true)
}

fn params_by_name_mode(
    kw: &str,
    p: Option<&Params>,
    std_form: bool,
    word: impl Fn(&str) -> String,
    version: &str,
    deferred: bool,
) -> Result<HashMap<String, Value>, (Code, String)> {
    let spec = words().keyword(kw).unwrap();
    let params = spec.params_in(version);
    let names: Vec<&str> = params.iter().map(|q| q.name.as_str()).collect();
    let order = &spec.positional;
    let site =
        crate::parameter_errors::Site::Header { standard: std_form, first: names.first().copied().unwrap_or("name") };
    let mut out = HashMap::new();
    if let Some(p) = p {
        if !p.positional.is_empty() {
            if order.is_empty() {
                return Err(crate::parameter_errors::positional(kw, site, true));
            }
            if p.positional.len() > order.len() {
                return Err(crate::parameter_errors::too_many(kw, order, p.positional.len()));
            }
            for (name, v) in order.iter().zip(&p.positional) {
                out.insert(name.clone(), v.clone());
            }
        }
        for n in &p.named {
            let std = if std_form || n.quoted { n.name.clone() } else { word(&n.name) };
            if !names.contains(&std.as_str()) {
                return Err(crate::parameter_errors::unknown(kw, n, &std, &names, site, true));
            }
            if out.contains_key(&std) {
                return Err(crate::parameter_errors::twice(kw, &std));
            }
            out.insert(std, n.value.clone());
        }
    }
    for q in &params {
        if q.required && !out.contains_key(&q.name) {
            return Err((codes::PARAM_MISSING_REQUIRED, format!("@{kw} lacks the parameter {} (5.3)", q.name)));
        }
        if let Some(value) = out.get(&q.name) {
            if deferred && matches!(value, Value::Hole(_)) {
                continue;
            }
            let valid = match q.ty {
                ParamType::String => matches!(value, Value::Str(_)),
                ParamType::Array => matches!(value, Value::Arr(_)),
                _ => true,
            };
            if !valid {
                return Err((codes::PARAM_WRONG_TYPE, parameter_type_message(kw, &q.name, &q.ty)));
            }
        }
    }
    Ok(out)
}

/// Share the expected-type description between headers and evaluated statements (5.3).
pub(super) fn parameter_type_message(kw: &str, name: &str, ty: &ParamType) -> String {
    let expected = match ty {
        ParamType::Number => "a number",
        ParamType::String => "a string",
        ParamType::Bool => "true or false",
        ParamType::Array => "an array",
        ParamType::Color => "a colour string, such as \"#RRGGBB\"",
        ParamType::Term if kw == "PIN" => "a positive terminal number, a terminal name or an array of them",
        ParamType::Term => "a positive terminal number or a terminal name",
        ParamType::Enum(_) => "one of the allowed values",
        ParamType::Any => "a literal value",
    };
    format!("the {name} of @{kw} must be {expected} (5.3)")
}

/// A record whose head writes `type="generated"`: the solver's result (2.8).
pub fn is_generated_record(ast: &RecordAst) -> bool {
    ast.header.as_ref().and_then(|h| h.get("type")).is_some_and(|v| *v == Value::Str("generated".into()))
}

/// An alias package: a package file whose header has only VERSION, PACKAGE and ALIAS, and no other
/// record (16.5).
pub fn is_alias_package(u: &Unit) -> bool {
    u.kind == UnitKind::Package
        && u.ok
        && u.pkg_level.is_some()
        && u.header_record.is_some()
        && !u.pkg_name.is_empty()
        && u.other_records == 0
        && u.header_kws.iter().all(|k| matches!(k.as_str(), "VERSION" | "PACKAGE" | "ALIAS"))
}

/// The local names visible at a member, for the free-word check (3.3): those that each nested
/// set or definition body adds over the names of the sets around it, less those it hides (a
/// definition's own name in its body, 6.9). A name added in a layer is visible there even if the
/// same layer hides it, as one put back after it was taken away.
#[derive(Default)]
struct Names<'a> {
    added: HashSet<String>,
    hidden: HashSet<String>,
    outer: Option<&'a Names<'a>>,
}

impl<'a> Names<'a> {
    fn within(outer: &'a Names<'a>) -> Names<'a> {
        Names { added: HashSet::new(), hidden: HashSet::new(), outer: Some(outer) }
    }

    fn add(&mut self, name: String) {
        self.added.insert(name);
    }

    fn hide(&mut self, name: &str) {
        self.added.remove(name);
        self.hidden.insert(name.to_string());
    }

    fn contains(&self, name: &str) -> bool {
        if self.added.contains(name) {
            return true;
        }
        if self.hidden.contains(name) {
            return false;
        }
        self.outer.is_some_and(|outer| outer.contains(name))
    }
}

impl Interp<'_> {
    // ------------------------------------------------------------------ records and diagnostics

    pub(crate) fn rec_loc(&self, rec: Option<RecId>, off: usize) -> Option<Loc> {
        rec.map(|r| self.recs[r].loc(off))
    }

    pub(crate) fn diag_in(
        &mut self,
        sev: Severity,
        code: Code,
        msg: impl Into<String>,
        loc: Option<Loc>,
        pkg: &str,
    ) -> crate::diag::DiagId {
        self.sink.add(sev, code, msg, loc, Extra { in_package: pkg.to_string(), ..Extra::default() })
    }

    /// Parse a record once: `%#3` is a number (5.9). A text parsed before on this thread, by an
    /// earlier reading or by the reading before this one that counts the objects (5.9), is not
    /// parsed again ([`parsed`]). Within a reading every record has a parse of its own, even when
    /// two records have the same text: statements, definitions and their errors are told apart by
    /// where their parse is.
    pub(crate) fn parse(&mut self, rec: RecId) -> Rc<RecordAst> {
        if let Some(a) = &self.asts[rec] {
            return a.clone();
        }
        self.places.enabled = true;
        let mut a = parsed(&self.recs[rec].text);
        if !self.kept_parses.insert(Rc::as_ptr(&a)) {
            a = Rc::new(syntax::parse_record_language(&self.recs[rec].text, true, true));
        }
        self.asts[rec] = Some(a.clone());
        a
    }

    /// Add a record written in the text of unit `u`.
    pub(crate) fn add_record(&mut self, r: crate::host::Record, u: UnitId) -> RecId {
        self.recs.push(r);
        self.rec_unit.push(u);
        self.asts.push(None);
        self.rec_chars.push(None);
        self.recs.len() - 1
    }

    /// The characters of a record's text, collected once: offsets into a record count characters.
    pub(crate) fn record_chars(&mut self, rec: RecId) -> Rc<[char]> {
        if let Some(c) = &self.rec_chars[rec] {
            return c.clone();
        }
        let c: Rc<[char]> = self.recs[rec].text.chars().collect();
        self.rec_chars[rec] = Some(c.clone());
        c
    }

    // ------------------------------------------------------------------ reading a unit

    /// Discover file versions before interpreting any file's header or body (16.1).
    /// Only the first correctly placed header contributes a version. Includes inherit the
    /// nearest declared version, but an explicit version starts a new boundary.
    pub(crate) fn read_file_versions(&mut self) {
        let files: Vec<_> =
            (0..self.doc.levels.len()).filter(|&lv| self.doc.levels[lv].kind == LevelKind::File).collect();
        let mut declarations = HashMap::new();
        for &lv in &files {
            let u = self.level_unit[lv];
            let Some(&rec) = self.unit_recs[u].first() else { continue };
            if self.after_a_record_of_its_file(u, rec) {
                continue;
            }
            if let Some((version, offset)) = declared_record_version(&self.recs[rec].text) {
                self.units[u].version = version;
                declarations.insert(lv, self.recs[rec].loc(offset));
            }
        }
        for lv in files {
            let u = self.level_unit[lv];
            let version = self.version_of(Some(u));
            if !READ_VERSIONS.contains(&version.as_str()) {
                self.units[u].ok = false;
                let loc = declarations.remove(&lv).unwrap_or_else(|| {
                    Loc::line(
                        &self.doc.levels[lv].file,
                        self.doc.levels[lv].section_lines.map_or(1, |(start, _)| start + 1),
                    )
                });
                self.sink.error(codes::VERSION_UNSUPPORTED, unsupported_version(&version), Some(loc));
            }
        }
    }

    /// The USE-PACKAGE statements of a subcircuit whose other records a reading of one file does not
    /// read ([`Interp::reads`]): the packages they bring into effect on it (16.2), and nothing else
    /// of its records. The first level a package is in effect on is the chain its statements read
    /// without a level take ([`Interp::set_home`]), as in the whole document. Only a record whose
    /// text names USE-PACKAGE is looked at, and only up to its last USE-PACKAGE ([`package_prefix`]),
    /// which is parsed as the whole record would be; in a file with keyword aliases, every record,
    /// whole. One with a body counts as well: the package it brings in may replace one of the same
    /// name on the subcircuit, as an empty body drops one (16.2), and so move that one's home.
    pub(crate) fn read_level_packages(&mut self, lv: LevelId) {
        if self.doc.levels[lv].kind != LevelKind::Subckt
            || !self.file_ok(lv)
            || self.doc.is_veriloga(&self.doc.levels[lv].file)
        {
            return;
        }
        let u = self.level_unit[lv];
        for rec in self.unit_order(u) {
            let tu = self.text_unit(u, Some(rec));
            let aliased =
                self.file_unit(tu).is_some_and(|f| self.units[f].aliases.keys().any(|alias| alias.starts_with('@')));
            let text = &self.recs[rec].text;
            if !aliased && !text.contains("USE-PACKAGE") {
                continue;
            }
            // with keyword aliases, a USE-PACKAGE may be written otherwise after the last one so
            // spelled: the whole record is parsed
            let prefix = (!aliased).then(|| package_prefix(text)).flatten();
            let ast = match prefix.map(|prefix| syntax::parse_record_language(&prefix, true, true)) {
                Some(ast) if ast.error.is_none() => Rc::new(ast),
                _ => parsed(text),
            };
            if ast.error.is_some() || (!self.read_generated && is_generated_record(&ast)) {
                continue;
            }
            // as `read_unit` reads it: a record of another language still brings its packages into
            // effect, and they still set a package's home
            let header = Rc::new(self.read_header_fields(&ast, rec, u));
            if header.languages == Languages::NONE
                || header.type_ == "header"
                || header.type_ == "comment"
                || header.scope.is_some()
            {
                continue;
            }
            self.rec_header.insert(rec, header);
            let Some(mut body) = ast.body.clone() else { continue };
            // a USE-PACKAGE with a body brings in a package of its own, which may replace one of the
            // same name in effect on the subcircuit, and so the home of that one (16.2): its body
            // is read with the `$` aliases of the file, as `read_unit` reads it
            if let Some(fu) = self.file_unit(tu) {
                let table: HashMap<String, String> = self.units[fu]
                    .aliases
                    .iter()
                    .filter(|(a, _)| a.starts_with('$'))
                    .map(|(a, o)| (a.clone(), o.clone()))
                    .collect();
                if !table.is_empty() {
                    let mut b = (*body).clone();
                    rename_dollar_set(&mut b, &table);
                    body = Rc::new(b);
                }
            }
            for (k, m) in body.members.iter().enumerate() {
                if m.error.is_some() {
                    continue;
                }
                if let [segment] = m.segments.as_slice() {
                    if segment.call.as_ref().is_some_and(|call| self.kw(&call.kw, tu) == "USE-PACKAGE") {
                        self.use_decl(u, Some(rec), k, segment, false);
                    }
                }
            }
        }
    }

    pub(crate) fn read_unit(&mut self, u: UnitId) {
        if self.units[u].kind == UnitKind::Level && self.units[u].level.is_some_and(|lv| !self.file_ok(lv)) {
            // An unread file contributes no names, rules, aliases, DEVICE declarations or
            // packages. Supported ancestors still contribute through the host hierarchy. Its level
            // is not interpreted, with the records spliced into it from the files it includes (6.1).
            self.units[u].ok = false;
            return;
        }
        let level_kind = self.unit_level_kind(u);
        let is_file_level = matches!(level_kind, Some(LevelKind::File) | Some(LevelKind::Package));
        let pkg = self.units[u].pkg().to_string();
        // the kind of the level when it is of a Verilog-A file: its file level or a module (2.9)
        let veriloga = self.units[u]
            .level
            .filter(|&lv| self.units[u].kind == UnitKind::Level && self.doc.is_veriloga(&self.doc.levels[lv].file))
            .and(level_kind);
        // the records of the solver of lower files in the include chain, left out (17)
        let lower = match self.units[u].level.filter(|_| self.units[u].kind == UnitKind::Level) {
            Some(lv) => self.generated_of_lower_files(u, lv),
            None => HashMap::new(),
        };
        // one hint for each lower file, at its first record left out
        let mut lower_hinted: HashSet<LevelId> = HashSet::new();
        for rec in self.unit_order(u) {
            let ast = self.parse(rec);
            if self.rec_unit[rec] == u && self.spliced_away(rec) {
                // a record of an included file's file level is read in the level that includes it,
                // as one of its records (6.1); it still comes before a header record written after it
                self.units[u].other_records += 1;
                continue;
            }
            // the unit whose file the record is written in: its aliases and its directory (16.5)
            let tu = self.text_unit(u, Some(rec));
            if !self.read_generated && self.units[u].kind == UnitKind::Level && is_generated_record(&ast) {
                // a solver does not read the solver's records, nor what they would report (2.8, 14.8)
                continue;
            }
            let header = Rc::new(self.read_header_fields(&ast, rec, u));
            self.rec_header.insert(rec, header.clone());
            if header.languages == Languages::NONE {
                self.units[u].other_records += 1;
                continue;
            }
            let deferred = self.units[u].kind == UnitKind::Package && self.checking_path.is_none();
            if deferred {
                self.pending_language_records.push(rec);
            }
            let dormant = deferred || !self.record_has_language(u, &header);
            if !self.check_record_before_read(u, rec, &ast, &header, dormant, &lower, &mut lower_hinted, &pkg) {
                continue;
            }
            let stale = self.check_stale_numbering(rec, &ast, &pkg);
            if header.type_ == "header" {
                if self.accept_header_record(u, rec, &header, is_file_level, &pkg) {
                    self.read_header(u, rec, &ast, false);
                }
                continue;
            }
            self.read_body_record(u, rec, tu, &ast, header, veriloga, dormant, stale, &pkg);
        }
        if is_file_level
            && self.units[u].header_record.is_none()
            && level_kind == Some(LevelKind::File)
            && self.units[u].level == Some(0)
            && self.doc.dialect.name != crate::host::text::NAME
        {
            self.hint_missing_main_header();
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn check_record_before_read(
        &mut self,
        u: UnitId,
        rec: RecId,
        ast: &RecordAst,
        header: &Header,
        dormant: bool,
        lower: &HashMap<RecId, LevelId>,
        lower_hinted: &mut HashSet<LevelId>,
        pkg: &str,
    ) -> bool {
        for note in ast.notes.iter().filter(|_| !dormant) {
            if let Some(kw) = &note.kw {
                let k = self.kw(kw, u);
                if k == "AS" || k == "ATTACH" {
                    continue; // `$GND @ATTACH (0, 0)`: the point is an object of AS, ATTACH (5.6)
                }
            }
            let loc = self.recs[rec].loc(note.off);
            self.diag_in(Severity::Warning, note.code, note.message.clone(), Some(loc), pkg);
        }
        if let Some((e, pos)) = &ast.error {
            if dormant {
                self.units[u].other_records += 1;
                return false;
            }
            let loc = self.recs[rec].loc(*pos);
            self.diag_in(Severity::Error, e.code, e.message.clone(), Some(loc), pkg);
            let n = self.recs[rec].text.chars().count();
            self.note_failed(Some(rec), 0, n, false);
            self.units[u].other_records += 1;
            return false;
        }
        // a record of the solver made for a circuit that has changed takes no effect, with
        // one hint (17); one with scope= is compared with each level it acts in, when it is
        // published there ([`Self::publish_scope_names`])
        if header.scope.is_none() {
            if let Some(lv) = self.units[u].level.filter(|_| self.units[u].kind == UnitKind::Level) {
                if self.circuit_changed(header, lv, rec, pkg) {
                    self.units[u].other_records += 1;
                    return false;
                }
            }
        }
        if let Some(&top) = lower.get(&rec) {
            let f = self.file_level_of(u, rec);
            if lower_hinted.insert(f) {
                let off =
                    ast.header.as_ref().and_then(|h| h.named.iter().find(|n| n.name == "type")).map_or(0, |n| n.off);
                let loc = self.recs[rec].loc(off);
                let n = lower.keys().filter(|&&r| self.file_level_of(u, r) == f).count();
                let message = format!(
                    "the records of the solver of {} take no effect in this level, {n} from this one on: {}, which includes it, has its own (17)",
                    self.doc.levels[f].name, self.doc.levels[top].name
                );
                self.diag_in(Severity::Hint, codes::GENERATED_OF_LOWER_FILE, message, Some(loc), pkg);
            }
            self.units[u].other_records += 1;
            return false;
        }
        true
    }

    #[inline(never)]
    fn check_stale_numbering(&mut self, rec: RecId, ast: &RecordAst, pkg: &str) -> bool {
        // the record of the solver whose numbering does not match the level: its statements
        // that use a number are left out, as if they were not written, with one hint (5.9)
        let stale = self.numbers.stale.contains(&rec);
        if stale {
            let off =
                ast.header.as_ref().and_then(|h| h.named.iter().find(|n| n.name == "numbering")).map_or(0, |n| n.off);
            let loc = self.recs[rec].loc(off);
            self.diag_in(Severity::Hint, codes::NUMBERING_RECORD_STALE, super::numbers::STALE_HINT, Some(loc), pkg);
        }
        stale
    }

    #[inline(never)]
    fn accept_header_record(&mut self, u: UnitId, rec: RecId, header: &Header, is_file_level: bool, pkg: &str) -> bool {
        let same_header = self.units[u].header_records.iter().any(|r| self.rec_header[r].languages == header.languages);
        let wrong = if !is_file_level {
            Some((
                codes::HEADER_RECORD_IN_SUBCIRCUIT,
                "a header record is written at the file level, not inside a subcircuit (2.8); this one is ignored",
            ))
        } else if same_header {
            Some((
                codes::HEADER_RECORD_SECOND,
                "a file has at most one header record without language and one per language (2.8); this one is ignored",
            ))
        } else if (self.units[u].other_records != 0 && self.splice_rank_in(u, rec).is_none())
            // the order of 2.8 is that of the file: records spliced into its level from the
            // files it includes do not come before its header records (6.1)
            || (header.languages == Languages::ALL && !self.units[u].header_records.is_empty())
            || self.after_a_record_of_its_file(u, rec)
        {
            Some((
                codes::HEADER_RECORD_NOT_FIRST,
                "header records precede all other records, with the one without language first (2.8); this one is ignored",
            ))
        } else {
            None
        };
        if let Some((code, msg)) = wrong {
            let loc = self.recs[rec].loc(0);
            self.diag_in(Severity::Error, code, msg, Some(loc), pkg);
            self.units[u].other_records += 1;
            return false;
        }
        if header.languages == Languages::ALL {
            self.units[u].header_record = Some(rec);
        }
        self.units[u].header_records.push(rec);
        true
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn read_body_record(
        &mut self,
        u: UnitId,
        rec: RecId,
        tu: UnitId,
        ast: &Rc<RecordAst>,
        header: Rc<Header>,
        veriloga: Option<LevelKind>,
        dormant: bool,
        stale: bool,
        pkg: &str,
    ) {
        self.units[u].other_records += 1;
        // outside its modules, a Verilog-A file holds only header records; a module holds no
        // record with scope and no record of the solver (2.9)
        let wrong = match veriloga {
            Some(LevelKind::File) => Some((
                codes::HOST_VERILOGA_FILE_RECORD,
                "outside its modules, a Verilog-A file holds only header records: this record fails (2.9)",
            )),
            Some(_) if header.scope.is_some() || header.type_ == "generated" => Some((
                codes::KEYWORD_NOT_IN_MODULE,
                "a module of Verilog-A holds only DEFINE-SYMBOL, DEFINE-STYLE and `# @SET-SYMBOL`, in records with no scope that are not the solver's: this record fails (2.9)",
            )),
            _ => None,
        };
        if let Some((code, message)) = wrong {
            let loc = self.recs[rec].loc(0);
            self.diag_in(Severity::Error, code, message, Some(loc), pkg);
            let n = self.recs[rec].text.chars().count();
            self.note_failed(Some(rec), 0, n, false);
            return;
        }
        if let Some(head) = header.comment.as_ref().filter(|_| header.type_ == "comment") {
            // a comment record is not interpreted as RNL of the level: it makes no objects,
            // binds no names and states no facts, so it is no input of the solver; it is read
            // for the comment list of its level (2.10)
            self.read_comment(u, rec, ast, header.scope.as_deref(), head);
            return;
        }
        // `$` aliases replace whole name tokens, in references and bindings alike (16.5)
        let mut ast_body = ast.body.clone().unwrap();
        if let Some(fu) = self.file_unit(tu) {
            let table: HashMap<String, String> = self.units[fu]
                .aliases
                .iter()
                .filter(|(a, _)| a.starts_with('$'))
                .map(|(a, o)| (a.clone(), o.clone()))
                .collect();
            if !table.is_empty() {
                let mut b = (*ast_body).clone();
                rename_dollar_set(&mut b, &table);
                ast_body = Rc::new(b);
                let mut a2 = (**ast).clone();
                a2.body = Some(ast_body.clone());
                self.asts[rec] = Some(Rc::new(a2));
            }
        }
        if let Some(target) = &header.scope {
            // a syntax error fails its member, as in the target's own records, and is reported
            // at its place in this file (7.4); the other members go to the target
            for m in ast_body.members.iter().filter(|m| m.error.is_some() && !dormant) {
                let loc = self.recs[rec].loc(m.error_pos);
                let e = m.error.as_ref().unwrap();
                self.diag_in(Severity::Error, e.code, e.message.clone(), Some(loc), pkg);
                self.note_failed(Some(rec), m.start, m.end, false);
            }
            let a = self.asts[rec].clone().unwrap();
            let key = self.doc.key(target);
            let unit = &mut self.units[u];
            unit.scope_index.entry(key).or_default().push(unit.scope_records.len());
            unit.scope_records.push((rec, a, header));
            return;
        }
        for (k, m) in ast_body.members.iter().enumerate() {
            if let Some(err) = &m.error {
                if dormant {
                    continue;
                }
                let loc = self.recs[rec].loc(m.error_pos);
                self.diag_in(Severity::Error, err.code, err.message.clone(), Some(loc), pkg);
                self.note_failed(Some(rec), m.start, m.end, false);
                continue;
            }
            if stale && syntax::uses_number(m) {
                continue;
            }
            if veriloga.is_some() && !self.module_statement(m, u) {
                let loc = self.recs[rec].loc(m.text_start());
                self.diag_in(
                    Severity::Error,
                    codes::KEYWORD_NOT_IN_MODULE,
                    "a module of Verilog-A holds only DEFINE-SYMBOL, DEFINE-STYLE and `# @SET-SYMBOL`: this statement fails (2.9)",
                    Some(loc),
                    pkg,
                );
                self.note_failed(Some(rec), m.start, m.end, false);
                continue;
            }
            self.units[u].members.push(UnitMember {
                rec: Some(rec),
                k,
                embedded: false,
                m: m.clone(),
                header: header.clone(),
            });
            self.declare(u, Some(rec), k, false, m, &header);
            // USE-PACKAGE written in the level (16.2)
            if m.segments.len() == 1 {
                if let Some(call) = &m.segments[0].call {
                    if self.kw(&call.kw, tu) == "USE-PACKAGE" {
                        let seg = m.segments[0].clone();
                        self.use_decl(u, Some(rec), k, &seg, false);
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn hint_missing_main_header(&mut self) {
        // the header record may be left out; tools write it when they save the file (16.1, TR5)
        let file = self.doc.levels[0].file.clone();
        self.sink.hint(
            codes::HEADER_RECORD_MISSING,
            format!("the main file has no header record: it is read in the tool's default version {DEFAULT_VERSION}, and tools add the header when they write the file (16.1)"),
            Some(Loc::line(file, 2)),
        );
    }

    /// Whether the member `m` of a module of Verilog-A is one that a module holds (2.9): a
    /// DEFINE-SYMBOL or a DEFINE-STYLE, bound to a name or not, or `# @SET-SYMBOL`.
    fn module_statement(&self, m: &syntax::Member, u: UnitId) -> bool {
        let [segment] = m.segments.as_slice() else { return false };
        let Some(call) = &segment.call else { return false };
        match self.kw(&call.kw, u).as_str() {
            "DEFINE-SYMBOL" | "DEFINE-STYLE" => true,
            "SET-SYMBOL" => {
                m.binds.is_empty()
                    && matches!(segment.args.first().map(|a| &a.obj), Some(syntax::ObjExpr::Ref(r)) if r.is_bare_level())
            }
            _ => false,
        }
    }

    /// Whether a record comes before this one in the file whose file level is the unit `u`: a
    /// record of that level or of a level below it in the same file, such as a subcircuit written
    /// above it. A section of `.lib` that is read counts as a file, with a file level of its own
    /// (2.8).
    fn after_a_record_of_its_file(&self, u: UnitId, rec: RecId) -> bool {
        let Some(top) = self.units[u].level else { return false };
        let at = self.recs[rec].loc(0);
        let in_file = |mut l: LevelId| loop {
            if self.doc.levels[l].kind == LevelKind::File {
                return l == top;
            }
            match self.doc.levels[l].parent {
                Some(p) => l = p,
                None => return false,
            }
        };
        self.doc.levels.iter().enumerate().any(|(l, lv)| {
            in_file(l)
                && lv.records.iter().any(|o| {
                    let p = o.loc(0);
                    (p.line, p.col) < (at.line, at.col)
                        && !self.units[u].header_records.iter().any(|r| {
                            let accepted = self.recs[*r].loc(0);
                            accepted.file == p.file && accepted.line == p.line && accepted.col == p.col
                        })
                })
        })
    }

    pub(crate) fn unit_level_kind(&self, u: UnitId) -> Option<LevelKind> {
        let unit = &self.units[u];
        if let Some(lv) = unit.level {
            return Some(self.doc.levels[lv].kind);
        }
        if unit.pkg_level.is_some() {
            return Some(LevelKind::Package);
        }
        None
    }

    /// Check free text only once all forward names, scope records and effective packages are
    /// known. This consults the same visibility rules as references, without evaluating them.
    pub(crate) fn check_free_words(&mut self) {
        for u in 0..self.units.len() {
            if !self.units[u].ok {
                continue;
            }
            let members: Vec<_> = self.units[u].members.iter().chain(&self.units[u].scope_members).cloned().collect();
            for m in members {
                if !self.record_has_language(u, &m.header) {
                    continue;
                }
                if let Some(rec) = m.rec {
                    self.free_word_warnings(u, rec, &m.m, &Names::default(), &Names::default());
                }
            }
        }
    }

    /// 3.3 recommended warning: a free word equal to an instance, a visible RNL name or keyword.
    #[inline(never)]
    fn free_word_warnings(&mut self, u: UnitId, rec: RecId, m: &Member, local: &Names, defining: &Names) {
        if m.error.is_some() {
            return;
        }
        let fu = self.file_unit(self.text_unit(u, Some(rec)));
        let aliases = fu.map(|f| self.units[f].aliases.clone()).unwrap_or_default();
        let pkg = self.units[u].pkg().to_string();
        for (word, off) in &m.free_words {
            let instance = self.units[u].level.filter(|_| self.units[u].kind == UnitKind::Level).is_some_and(|lv| {
                self.doc.levels[lv].instances.iter().any(|i| {
                    if i.case_sensitive {
                        i.name == *word
                    } else {
                        i.name.eq_ignore_ascii_case(word)
                    }
                })
            });
            let dollar = aliases.get(&format!("${word}")).and_then(|a| a.strip_prefix('$')).unwrap_or(word);
            let what = if instance {
                Some(format!("instance #{word}"))
            } else if words().is_keyword(word) || aliases.contains_key(&format!("@{word}")) {
                Some(format!("keyword @{word}"))
            } else if local.contains(word)
                || self.lookup_unit('%', word, u, defining.contains(word), None).is_some()
                || self.lookup_unit('$', dollar, u, defining.contains(dollar), None).is_some()
            {
                Some("an RNL name".to_string())
            } else {
                None
            };
            if let Some(what) = what {
                let loc = self.recs[rec].loc(*off);
                self.diag_in(
                    Severity::Warning,
                    codes::RECORD_FREE_WORD_LIKE_NAME,
                    format!("the free-text word {word} is spelled like {what}: is a prefix missing? (3.3)"),
                    Some(loc),
                    &pkg,
                );
            }
        }
        for (index, segment) in m.segments.iter().enumerate() {
            let keyword = segment.call.as_ref().map(|c| self.kw(&c.kw, self.text_unit(u, Some(rec))));
            // Inline package bodies have their own unit and are checked there. Its private
            // names must not leak into this enclosing lexical scope.
            if keyword.as_deref() == Some("USE-PACKAGE") {
                continue;
            }
            let mut nested = Names::within(local);
            let mut hidden = Names::within(defining);
            if matches!(keyword.as_deref(), Some("DEFINE" | "DEFINE-SYMBOL" | "DEFINE-STYLE")) {
                // A definition's own binding is not visible inside its body (6.9); an outer
                // binding with that spelling can still be visible through lookup_unit.
                for binding in m.binds.iter().filter(|b| b.after == index) {
                    nested.hide(&binding.name);
                    hidden.add(binding.name.clone());
                }
            }
            if keyword.as_deref() == Some("DEFINE") {
                if let Some(params) = segment.call.as_ref().and_then(|c| c.params.as_ref()) {
                    for parameter in &params.named {
                        if !matches!(
                            self.word(&parameter.name, self.text_unit(u, Some(rec))).as_str(),
                            "roles" | "parameters"
                        ) {
                            continue;
                        }
                        if let Value::Arr(items) = &parameter.value {
                            for item in items {
                                let name = match item {
                                    Value::Str(name) => Some(name),
                                    Value::Arr(pair) => {
                                        pair.first()
                                            .and_then(|v| if let Value::Str(name) = v { Some(name) } else { None })
                                    }
                                    _ => None,
                                };
                                if let Some(name) = name {
                                    nested.add(name.trim_matches(['{', '}']).to_string());
                                }
                            }
                        }
                    }
                }
            }
            for arg in &segment.args {
                if let ObjExpr::Set(body) = &arg.obj {
                    let mut visible = Names::within(&nested);
                    for name in
                        body.members.iter().filter(|m| m.error.is_none()).flat_map(|m| m.binds.iter().map(|b| &b.name))
                    {
                        visible.add(name.clone());
                    }
                    for member in &body.members {
                        self.free_word_warnings(u, rec, member, &visible, &hidden);
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn read_header_fields(&mut self, ast: &RecordAst, rec: RecId, u: UnitId) -> Header {
        let mut h = Header::default();
        let pkg = self.units[u].pkg().to_string();
        let Some(params) = &ast.header else { return h };
        if !params.positional.is_empty() {
            let loc = self.recs[rec].loc(params.start);
            self.diag_in(
                Severity::Error,
                codes::RECORD_HEADER_POSITIONAL,
                "record header fields are written by name; positional values are ignored (2.8)",
                Some(loc),
                &pkg,
            );
        }
        let (mut numbering_at, mut scope_at, mut language_value, mut circuit_at) = (None, None, None, None);
        // the fields only a comment record has, and those it does not have (2.8, 2.10): which are
        // errors is known once `type` is read
        let mut modified = None;
        let (mut comment_fields, mut not_in_comment) = (Vec::new(), Vec::new());
        for n in &params.named {
            let loc = self.recs[rec].loc(n.off);
            let fields = || words().header_fields.iter();
            let Some(spec) = fields().find(|f| f.name == n.name) else {
                let close = closest(&n.name, fields().map(|f| f.name.as_str()));
                let hint = close.map(|c| format!(", did you mean {c}?")).unwrap_or_default();
                self.diag_in(
                    Severity::Warning,
                    codes::RECORD_HEADER_FIELD_UNKNOWN,
                    format!("unknown record header field {} is ignored (2.8){hint}", n.name),
                    Some(loc),
                    &pkg,
                );
                continue;
            };
            let mut occurrences = params.named.iter().filter(|field| field.name == n.name);
            let first = occurrences.next().unwrap();
            if let Some(second) = occurrences.next() {
                if n.off == first.off {
                    self.diag_in(
                        Severity::Error,
                        codes::RECORD_HEADER_FIELD_TWICE,
                        format!(
                            "record header field {} is written more than once; treated as not written (2.8)",
                            n.name
                        ),
                        Some(self.recs[rec].loc(second.off)),
                        &pkg,
                    );
                }
                continue;
            }
            let Value::Str(v) = &n.value else {
                self.diag_in(
                    Severity::Error,
                    codes::RECORD_HEADER_FIELD_NOT_STRING,
                    format!("record header field {} takes a string; treated as not written (2.8)", n.name),
                    Some(loc),
                    &pkg,
                );
                continue;
            };
            if NOT_IN_COMMENT.contains(&n.name.as_str()) {
                not_in_comment.push((n.name.clone(), loc.clone()));
            }
            if n.name == "language" {
                language_value = Some((v.clone(), loc));
                continue;
            }
            if let Some(vals) = &spec.values {
                if !vals.contains(v) {
                    self.diag_in(
                        Severity::Error,
                        codes::RECORD_HEADER_FIELD_BAD_VALUE,
                        format!("record header field {} cannot be {v:?}; treated as not written (2.8)", n.name),
                        Some(loc),
                        &pkg,
                    );
                    continue;
                }
            }
            match n.name.as_str() {
                "type" => h.type_ = v.clone(),
                "priority" => h.priority = Priority::parse(v),
                "scope" => {
                    h.scope = Some(v.clone());
                    scope_at = Some(loc);
                }
                "numbering" => {
                    if v.chars().count() != 16 || !v.chars().all(|c| c.is_ascii_hexdigit()) {
                        self.diag_in(
                            Severity::Error,
                            codes::RECORD_HEADER_NUMBERING_MALFORMED, format!("record header field numbering holds a check of 16 hexadecimal digits (5.9), not {v:?}; treated as not written (2.8)"),
                            Some(loc),
                            &pkg,
                        );
                        continue;
                    }
                    h.numbering = Some(v.clone());
                    numbering_at = Some(loc);
                }
                "circuit" => {
                    if !crate::circuit::is_check(v) {
                        self.diag_in(
                            Severity::Error,
                            codes::RECORD_HEADER_CIRCUIT_MALFORMED,
                            format!("record header field circuit holds a check of 16 hexadecimal digits (17), not {v:?}; treated as not written (2.8)"),
                            Some(loc),
                            &pkg,
                        );
                        continue;
                    }
                    h.circuit = Some((v.clone(), n.off));
                    circuit_at = Some(loc);
                }
                "modified" => modified = Some(v.clone()),
                name if COMMENT_FIELDS.contains(&name) => comment_fields.push((n.name.clone(), v.clone(), loc)),
                _ => {}
            }
        }
        if h.type_ == "comment" {
            for (name, loc) in not_in_comment {
                self.diag_in(
                    Severity::Error,
                    codes::RECORD_HEADER_FIELD_IN_COMMENT,
                    format!(
                        "record header field {name} is not written in a comment record; treated as not written (2.8)"
                    ),
                    Some(loc),
                    &pkg,
                );
            }
            h.priority = None;
            (h.numbering, numbering_at, h.circuit, circuit_at, language_value) = (None, None, None, None, None);
            let mut head = CommentHead { modified, ..CommentHead::default() };
            for (name, value, loc) in comment_fields {
                let field = match name.as_str() {
                    "text" => &mut head.text,
                    "anchor" => &mut head.anchor,
                    "id" => &mut head.id,
                    "by" => &mut head.by,
                    "time" => &mut head.time,
                    "reply" => &mut head.reply,
                    "layer" if value.is_empty() || value.trim() != value || value.chars().any(char::is_control) => {
                        self.diag_in(Severity::Error, codes::RECORD_HEADER_FIELD_BAD_VALUE,
                            "a comment layer needs a nonempty name without surrounding whitespace or control characters (2.10)",
                            Some(loc), &pkg);
                        continue;
                    }
                    "layer" if value == "default" => continue,
                    "layer" => &mut head.layer,
                    _ => {
                        head.resolved = value == "resolved";
                        continue;
                    }
                };
                *field = Some(value);
            }
            h.comment = Some(head);
        } else {
            for (name, _, loc) in comment_fields {
                self.diag_in(
                    Severity::Error,
                    codes::RECORD_HEADER_COMMENT_FIELD,
                    format!("record header field {name} is written only with type=\"comment\", in a comment record; treated as not written (2.8)"),
                    Some(loc),
                    &pkg,
                );
            }
        }
        if let Some((value, loc)) = language_value {
            if h.type_ == "generated" {
                self.diag_in(
                    Severity::Error,
                    codes::RECORD_HEADER_LANGUAGE_GENERATED,
                    "record header field language is not written with type=\"generated\"; treated as not written (2.8)",
                    Some(loc),
                    &pkg,
                );
            } else {
                h.languages = Languages::parse(&value).unwrap_or_else(|| {
                    let close = closest(&value, ["spice", "spectre"]).unwrap_or("spice".into());
                    self.diag_in(Severity::Warning, codes::RECORD_HEADER_LANGUAGE_UNKNOWN,
                        format!("unknown record language {value:?}; this record acts on nothing (2.8), did you mean {close}?"),
                        Some(loc), &pkg);
                    Languages::NONE
                });
            }
        }
        // the RNL of a subcircuit covers only itself: scope written inside one is an error, and the
        // record is read as one of the subcircuit's own (2.6, 2.8); in a module of Verilog-A the
        // record fails ([`Self::read_unit`], 2.9)
        let module = self.units[u].level.is_some_and(|lv| self.doc.is_module(lv));
        if let (Some(loc), Some(LevelKind::Subckt), false) = (scope_at, self.unit_level_kind(u), module) {
            self.diag_in(
                Severity::Error,
                codes::RECORD_HEADER_SCOPE_IN_SUBCIRCUIT, "scope= is not written in a record inside a subcircuit, whose RNL covers only itself; treated as not written, so the record is the subcircuit's own (2.6, 2.8)",
                Some(loc),
                &pkg,
            );
            h.scope = None;
        }
        // numbering is written only in the record of the solver, which is in the level's own text
        let wrong = if h.type_ != "generated" {
            Some((codes::RECORD_HEADER_NUMBERING_NOT_GENERATED, "record header field numbering is written only with type=\"generated\", in the record of the solver; treated as not written (2.8, 5.9)"))
        } else if h.scope.is_some() {
            Some((codes::RECORD_HEADER_NUMBERING_WITH_SCOPE, "record header field numbering is not written in a record with scope=: the record of the solver is in the level's own text; treated as not written (2.6, 2.8, 5.9)"))
        } else {
            None
        };
        if let (Some(loc), Some((code, msg))) = (numbering_at, wrong) {
            self.diag_in(Severity::Error, code, msg, Some(loc), &pkg);
            h.numbering = None;
        }
        // circuit is written only in a record of the solver (2.8, 17)
        if let (Some(loc), false) = (circuit_at, h.type_ == "generated") {
            self.diag_in(
                Severity::Error,
                codes::RECORD_HEADER_CIRCUIT_NOT_GENERATED,
                "record header field circuit is written only with type=\"generated\", in a record of the solver; treated as not written (2.8, 17)",
                Some(loc),
                &pkg,
            );
            h.circuit = None;
        }
        if self.units[u].kind == UnitKind::Package && (h.scope.is_some() || h.type_ == "generated") {
            let loc = self.recs[rec].loc(0);
            self.diag_in(
                Severity::Error,
                codes::PACKAGE_RECORD_SCOPE_OR_GENERATED,
                "a package cannot use scope= or type=\"generated\" (16.2)",
                Some(loc),
                &pkg,
            );
            h.scope = None;
            h.type_ = "authored".into();
        }
        h
    }

    /// The header record is always read in the standard form, without aliases (16.5).
    fn read_header(&mut self, u: UnitId, rec: RecId, ast: &RecordAst, complete: bool) {
        let pkg = self.units[u].pkg().to_string();
        let body = ast.body.clone().unwrap();
        let deferred = self.pending_language_records.contains(&rec);
        let dormant = !self.record_has_language(u, &self.rec_header[&rec]);
        for (k, m) in body.members.iter().enumerate() {
            if !complete {
                let kw = if m.error.is_none() && m.segments.len() == 1 && m.bind().is_none() {
                    m.segments[0].call.as_ref().map(|call| call.kw.as_str()).unwrap_or("?")
                } else {
                    "?"
                };
                // Package classification depends on the written header, even when a
                // DEVICE declaration waits for a matching language section.
                self.units[u].header_kws.push(kw.into());
            }
            let early_declaration = m.error.is_none()
                && m.segments.len() == 1
                && m.bind().is_none()
                && m.segments[0].call.as_ref().is_some_and(|call| {
                    call.kw == "USE-PACKAGE"
                        || (self.rec_header[&rec].languages == Languages::ALL
                            && matches!(call.kw.as_str(), "VERSION" | "PACKAGE" | "ALIAS" | "USE-ALIASES"))
                });
            // Package names remain visible across sections. Read those dependencies now;
            // DEVICE and other checks wait for a matching host section, if there is one.
            if (complete && early_declaration) || (!complete && (deferred || dormant) && !early_declaration) {
                continue;
            }
            if let Some(err) = &m.error {
                let loc = self.recs[rec].loc(m.error_pos);
                self.diag_in(Severity::Error, err.code, err.message.clone(), Some(loc), &pkg);
                self.note_failed(Some(rec), m.start, m.end, false);
                continue;
            }
            if m.segments.len() != 1 || m.segments[0].call.is_none() || m.bind().is_some() {
                let loc = self.recs[rec].loc(m.start);
                self.diag_in(
                    Severity::Error,
                    codes::HEADER_MEMBER_NOT_STATEMENT,
                    "a header record holds only VERSION, PACKAGE, USE-PACKAGE, USE-ALIASES, ALIAS and DEVICE (2.8)",
                    Some(loc),
                    &pkg,
                );
                continue;
            }
            let seg = m.segments[0].clone();
            let call = seg.call.clone().unwrap();
            let kw = call.kw.clone();
            let loc = self.recs[rec].loc(call.start);
            if kw == "SOLVER-CONFIG" {
                self.header_solver_config(u, rec, &seg);
                continue;
            }
            if self.rec_header[&rec].languages != Languages::ALL && !matches!(kw.as_str(), "USE-PACKAGE" | "DEVICE") {
                self.diag_in(Severity::Error, codes::HEADER_KEYWORD_NOT_ALLOWED,
                    format!("@{kw} cannot be written in a header record with language; only USE-PACKAGE and DEVICE are allowed (2.8)"),
                    Some(loc), &pkg);
                continue;
            }
            if !HEADER_KW.contains(&kw.as_str()) && kw != "USE-PACKAGE" {
                self.diag_in(
                    Severity::Error,
                    codes::HEADER_KEYWORD_NOT_ALLOWED,
                    format!("@{kw} cannot be written in a header record (2.8)"),
                    Some(loc),
                    &pkg,
                );
                continue;
            }
            if kw == "USE-PACKAGE" {
                self.use_decl(u, Some(rec), k, &seg, true);
                continue;
            }
            self.read_header_directive(u, rec, &seg, &call, &kw, loc, &pkg);
        }
        self.finish_aliases(u);
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn read_header_directive(
        &mut self,
        u: UnitId,
        rec: RecId,
        seg: &syntax::Segment,
        call: &syntax::Call,
        kw: &str,
        loc: Loc,
        pkg: &str,
    ) {
        let Some(p) = self.header_params(kw, call.params.as_ref(), u, &loc, true) else { return };
        if !seg.args.is_empty() {
            self.diag_in(
                Severity::Error,
                codes::HEADER_STATEMENT_TAKES_NO_OBJECTS,
                format!("@{kw} takes no objects (2.8)"),
                Some(loc),
                pkg,
            );
            return;
        }
        match kw {
            // a file declares its version once (16.1): the first VERSION of its header
            // record stands, as the scan of the package directories takes it for a package file
            "VERSION" if self.units[u].header_kws.iter().filter(|k| *k == "VERSION").count() > 1 => {
                self.diag_in(Severity::Error, codes::VERSION_DECLARED_TWICE, SECOND_VERSION, Some(loc), pkg);
            }
            "VERSION" => {
                let Some(Value::Str(v)) = p.get("version") else {
                    self.diag_in(
                        Severity::Error,
                        codes::VERSION_NOT_STRING,
                        "@VERSION takes a string (16.1)",
                        Some(loc),
                        pkg,
                    );
                    return;
                };
                self.units[u].version = v.clone();
                if version_key(v).0 < 0 || !READ_VERSIONS.contains(&v.as_str()) {
                    self.diag_in(Severity::Error, codes::VERSION_UNSUPPORTED, unsupported_version(v), Some(loc), pkg);
                    self.units[u].ok = false;
                }
            }
            "PACKAGE" => {
                if self.units[u].kind != UnitKind::Package {
                    let message = "@PACKAGE is written only in the header record of a package file (2.7)";
                    self.sink.error(codes::PACKAGE_DECL_OUTSIDE_PACKAGE_FILE, message, Some(loc));
                    return;
                }
                if self.units[u].header_kws.iter().filter(|k| *k == "PACKAGE").count() > 1 {
                    self.diag_in(
                        Severity::Error,
                        codes::PACKAGE_DECLARED_TWICE,
                        "a package file declares PACKAGE only once; the first declaration stands (2.7, 16.2)",
                        Some(loc),
                        pkg,
                    );
                    return;
                }
                let name = str_val(p.get("name")).unwrap_or_default();
                let version = str_val(p.get("version")).unwrap_or_default();
                if !valid_package_version(&version) {
                    self.diag_in(Severity::Error, codes::PACKAGE_VERSION_MALFORMED,
                        format!("@PACKAGE version={version:?} must be two unsigned decimal integers separated by a dot; this file is not a package (16.1, 16.2)"), Some(loc), pkg);
                    self.units[u].ok = false;
                    return;
                }
                self.units[u].pkg_name = name.clone();
                self.units[u].pkg_version = version.clone();
                // a package checked on its own is the one that its references, and the
                // standard package's, find by its name and version; one that a USE-PACKAGE
                // or a reference found is there already (16.2)
                if !name.is_empty() {
                    self.packages.entry(package_cache_key(name, version)).or_insert(u);
                }
            }
            "USE-ALIASES" => self.use_aliases(u, &p, &loc),
            "ALIAS" => {
                let (Some(alias), Some(orig)) = (str_val(p.get("alias")), str_val(p.get("original"))) else {
                    self.diag_in(
                        Severity::Error,
                        codes::ALIAS_TAKES_STRINGS,
                        "@ALIAS takes two strings: the alias and the original; definition= is a string too (16.5)",
                        Some(loc),
                        pkg,
                    );
                    return;
                };
                let dfn = match p.get("definition") {
                    None => None,
                    Some(Value::Str(s)) => Some(s.clone()),
                    Some(_) => {
                        self.diag_in(
                            Severity::Error,
                            codes::ALIAS_TAKES_STRINGS,
                            "@ALIAS takes two strings: the alias and the original; definition= is a string too (16.5)",
                            Some(loc),
                            pkg,
                        );
                        return;
                    }
                };
                // a package used by another file is read in its own version, but whether an original is a
                // standard word is a question of the version of the file that uses it (16.5)
                let defer = self.units[u].kind == UnitKind::Package && !self.checking_package_unit(u);
                let version = self.version_of(Some(u));
                if let Some(decl) = self.check_alias(&alias, &orig, dfn.as_deref(), &loc, pkg, !defer, &version) {
                    let pending = defer && decl.2.is_none() && !decl.1.starts_with('$');
                    self.add_alias(u, decl.clone(), &loc, "");
                    if pending {
                        self.units[u].alias_pending.push((decl.0, decl.1, loc.clone()));
                    }
                }
            }
            "DEVICE" => {
                let name = str_val(p.get("name"));
                let model = str_val(p.get("model"));
                let mtype = str_val(p.get("type")).map(|s| s.to_lowercase());
                let terms = match p.get("terminals") {
                    Some(Value::Arr(items)) => Some(items.clone()),
                    _ => None,
                };
                if (name.is_none() && model.is_none()) || (terms.is_none() && mtype.is_none()) {
                    let message = "@DEVICE needs name or model, and terminals or type (6.12)";
                    self.diag_in(Severity::Error, codes::DEVICE_MISSING_PARAMS, message, Some(loc), pkg);
                    return;
                }
                if terms.as_ref().is_some_and(|a| a.iter().any(|t| !matches!(t, Value::Str(_)))) {
                    self.diag_in(
                        Severity::Error,
                        codes::DEVICE_TERMINALS_NOT_NAMES,
                        "the terminals of @DEVICE must be an array of names (strings) (6.12)",
                        Some(loc),
                        pkg,
                    );
                    return;
                }
                let cs = self.units[u].kind != UnitKind::Package && self.doc.rules(&loc.file).case_sensitive;
                let mut seen = HashSet::new();
                let invalid = terms.as_ref().is_some_and(|a| {
                    a.iter().any(|v| {
                        let Value::Str(n) = v else { return false };
                        let key = if cs { n.clone() } else { n.to_lowercase() };
                        (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) || !seen.insert(key)
                    })
                });
                if invalid {
                    self.diag_in(Severity::Error, codes::DEVICE_TERMINAL_NAMES_INVALID,
                        "the terminal names of @DEVICE must be distinct by the host's case rules and cannot be made only of digits (6.12)", Some(loc), pkg);
                    return;
                }
                let terminals = terms.map(|a| {
                    a.iter()
                        .filter_map(|x| match x {
                            Value::Str(s) => Some(Lit::Str(super::obj::WStr::new(s, None))),
                            _ => None,
                        })
                        .collect()
                });
                self.units[u].devices.push(DeviceDecl {
                    name: name.unwrap_or_else(|| "*".into()),
                    model,
                    terminals,
                    mtype,
                    loc,
                    package: pkg.to_string(),
                    languages: self.rec_header[&rec].languages,
                });
            }
            _ => {}
        }
    }

    /// The graph is now known, so qualified package records can be checked in their
    /// actual nominal scope. Inactive records retain declarations but no failed spans.
    pub(crate) fn check_language_records(&mut self) {
        for rec in std::mem::take(&mut self.pending_language_records) {
            let u = self.rec_unit[rec];
            if !self.record_has_language(u, &self.rec_header[&rec]) {
                continue;
            }
            let ast = self.parse(rec);
            let pkg = self.units[u].pkg().to_string();
            for note in &ast.notes {
                if note.kw.as_ref().is_some_and(|kw| matches!(self.kw(kw, u).as_str(), "AS" | "ATTACH")) {
                    continue;
                }
                self.diag_in(
                    Severity::Warning,
                    note.code,
                    note.message.clone(),
                    Some(self.recs[rec].loc(note.off)),
                    &pkg,
                );
            }
            if let Some((error, off)) = &ast.error {
                self.diag_in(Severity::Error, error.code, error.message.clone(), Some(self.recs[rec].loc(*off)), &pkg);
                self.note_failed(Some(rec), 0, self.recs[rec].text.chars().count(), false);
            } else if self.units[u].header_records.contains(&rec) {
                self.read_header(u, rec, &ast, true);
            } else if let Some(body) = &ast.body {
                for member in &body.members {
                    if let Some(error) = &member.error {
                        self.diag_in(
                            Severity::Error,
                            error.code,
                            error.message.clone(),
                            Some(self.recs[rec].loc(member.error_pos)),
                            &pkg,
                        );
                        self.note_failed(Some(rec), member.start, member.end, false);
                    }
                }
            }
        }
    }

    /// Is this package the document being checked on its own (2.7)?
    pub(crate) fn checking_package_unit(&self, u: UnitId) -> bool {
        match (self.units[u].pkg_level, &self.checking_path) {
            (Some(pl), Some(p)) => self.pkg_levels[pl].path == *p,
            _ => false,
        }
    }

    /// Parameters of a statement read when the file is read (header statements, USE-PACKAGE), as
    /// `params_by_name` reads them, each error reported at `loc`.
    pub(crate) fn header_params(
        &mut self,
        kw: &str,
        p: Option<&Params>,
        u: UnitId,
        loc: &Loc,
        std_form: bool,
    ) -> Option<HashMap<String, Value>> {
        match params_by_name_in(kw, p, std_form, |n| self.word(n, u), &self.version_of(Some(u))) {
            Ok(out) => Some(out),
            Err((code, msg)) => {
                let pkg = self.units[u].pkg().to_string();
                self.diag_in(Severity::Error, code, msg, Some(loc.clone()), &pkg);
                None
            }
        }
    }

    // ------------------------------------------------------------------ aliases (16.5)

    /// Check one ALIAS declaration on its own: (alias, original, definition), or None.
    #[allow(clippy::too_many_arguments)]
    fn check_alias(
        &mut self,
        alias: &str,
        orig: &str,
        definition: Option<&str>,
        loc: &Loc,
        pkg: &str,
        check_original: bool,
        version: &str,
    ) -> Option<(String, String, Option<String>)> {
        let bad = |s: &mut Self, code: Code, msg: String| {
            s.diag_in(Severity::Error, code, msg, Some(loc.clone()), pkg);
            None
        };
        if let Some(def) = definition {
            // a name inside a definition: role, parameter or local name, used where that definition is applied
            if !def.starts_with('$') || def.chars().count() < 2 {
                return bad(self, codes::ALIAS_DEFINITION_NOT_DOLLAR_NAME, format!("definition= names an ordinary definition by its `$` name, such as \"$DIFFPAIR\", not {def:?} (16.5)"));
            }
            let first_digit = alias.chars().next().is_some_and(|c| c.is_ascii_digit());
            if alias.is_empty() || !alias.chars().all(syntax::is_name_char) || first_digit {
                return bad(self, codes::ALIAS_SCOPED_MALFORMED, format!("alias {alias:?} is not well formed: an alias of a name in a definition must be writable unquoted in parentheses (16.5)"));
            }
            if orig.is_empty() || "@$%?#&".contains(orig.chars().next().unwrap()) {
                return bad(self, codes::ALIAS_SCOPED_ORIGINAL_PREFIXED, format!("with definition=, the original is a role, parameter or local name without a prefix, not {orig:?} (16.5)"));
            }
            return Some((alias.into(), orig.into(), Some(def.into())));
        }
        if alias.starts_with('$') || orig.starts_with('$') {
            if !(alias.starts_with('$') && orig.starts_with('$'))
                || alias.chars().count() < 2
                || orig.chars().count() < 2
            {
                return bad(self, codes::ALIAS_DOLLAR_MISMATCH, "the alias and the original of a name both carry `$`, such as @ALIAS(\"$DP\", \"$DIFFERENTIAL_PAIR\") (16.5)".into());
            }
            if alias == orig {
                return bad(
                    self,
                    codes::ALIAS_SAME_AS_ORIGINAL,
                    format!("the alias {alias} is the same as the original (16.5)"),
                );
            }
            return Some((alias.into(), orig.into(), None));
        }
        if orig.starts_with('@') != alias.starts_with('@') {
            return bad(
                self,
                codes::ALIAS_KEYWORD_MISMATCH,
                "the original and the alias of a keyword both carry `@`; other words carry neither (16.5)".into(),
            );
        }
        if let Some(base) = orig.strip_prefix('@') {
            if matches!(base, "RNL" | "VERSION" | "ALIAS") {
                return bad(
                    self,
                    codes::ALIAS_OF_OUTER_FORM_KEYWORD,
                    format!("{orig} belongs to the outer form and cannot have an alias (16.5)"),
                );
            }
            if base == "USE-ALIASES" {
                return bad(
                    self,
                    codes::ALIAS_OF_USE_ALIASES,
                    "@USE-ALIASES cannot have an alias: the aliases are not known before it is read (16.5)".into(),
                );
            }
            if check_original && !standard_original(orig) {
                return bad(
                    self,
                    codes::ALIAS_ORIGINAL_NOT_STANDARD,
                    format!("the original {orig} is not a standard keyword (16.5)"),
                );
            }
            let a = &alias[1..];
            if words().is_keyword(a) || a.is_empty() || !a.chars().all(syntax::is_word_char) {
                return bad(
                    self,
                    codes::ALIAS_MALFORMED_OR_KEYWORD,
                    format!("the alias {alias} is not well formed or is the name of a standard keyword (16.5)"),
                );
            }
        } else {
            if check_original && !standard_original(orig) {
                return bad(
                    self,
                    codes::ALIAS_ORIGINAL_NOT_STANDARD,
                    format!("the original {orig} is not a standard word (16.5)"),
                );
            }
            // a field of the record head, `numbering`, is a standard word too (2.8, 16.5)
            if words().all_words_in(version).contains(alias) || HEAD_WORDS.contains(&alias) {
                return bad(
                    self,
                    codes::ALIAS_IS_STANDARD_WORD,
                    format!("the alias {alias} is the name of a standard word (16.5)"),
                );
            }
        }
        Some((alias.into(), orig.into(), None))
    }

    /// Add a checked declaration to a file's aliases; together they keep one original per alias in
    /// its scope (16.5). `source` names the alias package it comes from.
    fn add_alias(&mut self, u: UnitId, decl: (String, String, Option<String>), loc: &Loc, source: &str) {
        let (alias, orig, definition) = decl;
        let package = self.units[u].pkg().to_string();
        let wher = if source.is_empty() { String::new() } else { format!("in alias package {source}, ") };
        if let Some(def) = definition {
            self.units[u].scoped_raw.push((def.clone(), alias.clone(), orig.clone(), loc.clone(), source.to_string()));
            self.units[u].alias_decls.push(AliasDecl {
                alias,
                original: orig,
                definition: Some(def),
                loc: loc.clone(),
            });
            return;
        }
        if let Some(old) = self.units[u].aliases.get(&alias).cloned() {
            if old != orig {
                self.diag_in(
                    Severity::Error,
                    codes::ALIAS_CONFLICT,
                    format!("{wher}the alias {alias} is already declared for {old} and cannot also be {orig} (16.5)"),
                    Some(loc.clone()),
                    &package,
                );
            }
            return;
        }
        if alias.starts_with('$') {
            if self.units[u].aliases.contains_key(&orig) {
                self.diag_in(
                    Severity::Error,
                    codes::ALIAS_ORIGINAL_IS_ALIAS,
                    format!("{wher}the alias {orig} cannot also be an original (16.5)"),
                    Some(loc.clone()),
                    &package,
                );
                return;
            }
            if self.units[u].aliases.values().any(|o| *o == alias) {
                self.diag_in(
                    Severity::Error,
                    codes::ALIAS_IS_ORIGINAL,
                    format!("{wher}{alias} is already the original of another alias and cannot be an alias (16.5)"),
                    Some(loc.clone()),
                    &package,
                );
                return;
            }
        }
        self.units[u].aliases.insert(alias.clone(), orig.clone());
        self.units[u].alias_decls.push(AliasDecl { alias, original: orig, definition: None, loc: loc.clone() });
    }

    /// Definition-scoped aliases by the definition's `$` name, read through the `$` aliases (16.5, D17).
    fn finish_aliases(&mut self, u: UnitId) {
        let package = self.units[u].pkg().to_string();
        self.units[u].scoped.clear();
        let mut prio: Vec<String> = vec!["priority".into()];
        prio.extend(self.units[u].aliases.iter().filter(|(_, o)| *o == "priority").map(|(a, _)| a.clone()));
        let raw = self.units[u].scoped_raw.clone();
        for (definition, alias, orig, loc, source) in raw {
            let wher = if source.is_empty() { String::new() } else { format!("in alias package {source}, ") };
            let key = self.units[u].aliases.get(&definition).cloned().unwrap_or(definition);
            if prio.contains(&alias) {
                // the standard parameter of AS, ATTACH (14.8) is there for every definition
                self.diag_in(Severity::Error, codes::ALIAS_SCOPED_LIKE_PRIORITY,
                    format!("{wher}the alias {alias} is spelled like the standard parameter priority of AS, ATTACH or its alias; its meaning is not unique (16.5)"),
                    Some(loc),
                    &package,
                );
                continue;
            }
            let table = self.units[u].scoped.entry(key.clone()).or_default();
            if let Some((_, (o, _))) = table.iter().find(|(a, _)| *a == alias) {
                if *o != orig {
                    let o = o.clone();
                    self.diag_in(Severity::Error, codes::ALIAS_SCOPED_CONFLICT, format!("{wher}the alias {alias} in {key} is already declared for {o} and cannot also be {orig} (16.5)"), Some(loc), &package);
                }
                continue;
            }
            table.push((alias, (orig, loc)));
        }
    }

    /// The definition-scoped aliases for a definition in the file of unit `u` (16.5, D17). An alias
    /// spelled like a role, parameter or local name the definition has is an error and is left out.
    pub(crate) fn scoped_for(&mut self, u: UnitId, dfn: super::obj::ObjId) -> Vec<(String, String)> {
        let Some(fu) = self.file_unit(u) else { return Vec::new() };
        let name = self.objs[dfn.0 as usize].name.clone();
        if !name.starts_with('$') {
            return Vec::new();
        }
        if let Some(v) = self.scoped_memo.get(&(fu, dfn)) {
            return v.clone();
        }
        let out = self.checked_scoped_aliases(fu, dfn, &name);
        self.scoped_memo.insert((fu, dfn), out.clone());
        out
    }

    fn checked_scoped_aliases(&mut self, fu: UnitId, dfn: super::obj::ObjId, name: &str) -> Vec<(String, String)> {
        let Some(table) = self.units[fu].scoped.get(name).cloned() else { return Vec::new() };
        let d = self.def(dfn).clone();
        let mut taken: Vec<String> = d.roles.iter().map(|r| r.name.clone()).collect();
        taken.extend(d.params.iter().map(|(n, _)| n.clone()));
        taken.extend(d.local_names());
        let mut out = Vec::new();
        for (alias, (orig, loc)) in table {
            if taken.contains(&alias) {
                let package = self.units[fu].pkg().to_string();
                self.diag_in(
                    Severity::Error,
                    codes::ALIAS_SCOPED_LIKE_OWN_NAME,
                    format!("the alias {alias} is spelled like a role, parameter or local name of the definition {name} itself; its meaning is not unique and the alias is not used (16.5)"),
                    Some(loc),
                    &package,
                );
                continue;
            }
            out.push((alias, orig));
        }
        out
    }

    /// A declaration must not hide an own name even when the definition is never applied
    /// (16.5). Inspect values that evaluation already produced; a missing definition or
    /// original is not looked up eagerly, and this check never creates usages.
    pub(crate) fn check_unused_scoped_aliases(&mut self) {
        for u in 0..self.units.len() {
            if !self.units[u].ok {
                continue;
            }
            let Some(fu) = self.file_unit(u) else { continue };
            let mut names: Vec<_> = self.units[fu].scoped.keys().cloned().collect();
            names.sort();
            let scene = self.home_scene(u);
            for name in names {
                let Some(bare) = name.strip_prefix('$') else { continue };
                let Some(binding) = self.lookup_unit('$', bare, u, false, scene) else { continue };
                let key = binding.key();
                let home = if self.places.rules.contains(&key) { scene } else { self.home_scene(binding.owner) };
                let Some(value) = self.evaluated_binding(&binding, home) else { continue };
                if matches!(self.objs[value.0 as usize].data, super::obj::ObjData::Definition(_)) {
                    self.checked_scoped_aliases(fu, value, &name);
                }
            }
        }
    }

    /// `@USE-ALIASES` in a header: load an alias package and add its aliases to this file's (16.5).
    fn use_aliases(&mut self, u: UnitId, p: &HashMap<String, Value>, loc: &Loc) {
        let pkg = self.units[u].pkg().to_string();
        let Some(name) = str_val(p.get("name")) else {
            self.diag_in(
                Severity::Error,
                codes::USE_ALIASES_MISSING_NAME,
                "@USE-ALIASES takes name (16.5)",
                Some(loc.clone()),
                &pkg,
            );
            return;
        };
        let decl = UseDecl {
            name: name.clone(),
            version: str_val(p.get("version")),
            path: str_val(p.get("path")),
            body: None,
            solver_config: true,
            unit: u,
            in_header: true,
            languages: Languages::ALL,
            pos: (0, 0),
            rec: None,
            offset: 0,
            pkg: None,
        };
        let base = self.file_dir(u);
        let Some(pk) = self.resolve_package(&decl, loc.clone(), Some(base), "USE-ALIASES") else { return };
        if !self.units[pk].ok {
            return;
        }
        if !is_alias_package(&self.units[pk]) {
            self.diag_in(
                Severity::Error,
                codes::USE_ALIASES_NOT_ALIAS_PACKAGE, format!("package {name} is not an alias package: its header has only @VERSION, @PACKAGE and @ALIAS and there is no other record; this USE-ALIASES fails (16.5)"),
                Some(loc.clone()),
                &pkg,
            );
            return;
        }
        let version = self.version_of(Some(u));
        let decls = self.units[pk].alias_decls.clone();
        let level = self.units[u].level;
        for d in decls {
            if d.definition.is_none() && !d.original.starts_with('$') && !standard_original(&d.original) {
                let what = if d.original.starts_with('@') { "standard keyword" } else { "standard word" };
                self.diag_in(
                    Severity::Error,
                    codes::USE_ALIASES_ORIGINAL_NOT_IN_VERSION, format!(
                        "in alias package {name}, the original {} of the alias {} is not a {what} in this file's language version {version}; the alias is not used (16.5)",
                        d.original, d.alias
                    ),
                    Some(loc.clone()),
                    &pkg,
                );
                self.units[u].alias_rejected.entry(d.alias.clone()).or_insert(name.clone());
                continue;
            }
            if let Some(level) = level {
                let imported = super::ImportedAlias {
                    level,
                    alias: d.alias.clone(),
                    original: d.original.clone(),
                    package: name.clone(),
                    loc: loc.clone(),
                };
                if !self.units[u].imported_aliases.contains(&imported) {
                    self.units[u].imported_aliases.push(imported);
                }
            }
            self.add_alias(u, (d.alias, d.original, d.definition), loc, &name);
        }
    }

    /// The standard keyword for a written keyword, through the file's aliases (16.5).
    pub(crate) fn kw(&self, written: &str, u: UnitId) -> String {
        if words().is_keyword(written) {
            return written.to_string();
        }
        if let Some(orig) = self.alias(u, &format!("@{written}")) {
            return orig[1..].to_string();
        }
        written.to_string()
    }

    /// The standard word for a written word, through the file's aliases (16.5).
    pub(crate) fn word(&self, written: &str, u: UnitId) -> String {
        self.alias(u, written).unwrap_or_else(|| written.to_string())
    }

    fn alias(&self, u: UnitId, written: &str) -> Option<String> {
        let fu = self.file_unit(u)?;
        self.units[fu].aliases.get(written).cloned()
    }

    /// The unit of the file whose text a unit is (aliases are per file, 16.5).
    pub(crate) fn file_unit(&self, u: UnitId) -> Option<UnitId> {
        let unit = &self.units[u];
        if unit.kind == UnitKind::Package {
            return Some(unit.alias_from.unwrap_or(u));
        }
        let mut lv = unit.level;
        while let Some(l) = lv {
            if self.doc.levels[l].kind == LevelKind::File {
                return Some(self.level_unit[l]);
            }
            lv = self.doc.levels[l].parent;
        }
        None
    }

    /// The full path of the file a unit's text is in, for contextual provider queries.
    pub(crate) fn file_path(&self, u: UnitId) -> String {
        let unit = &self.units[u];
        if let Some(pl) = unit.pkg_level {
            return self.pkg_levels[pl].path.clone();
        }
        let mut lv = unit.level;
        while let Some(l) = lv {
            let level = &self.doc.levels[l];
            if level.kind == LevelKind::File {
                return level.path.clone();
            }
            lv = level.parent;
        }
        self.doc.levels[0].path.clone()
    }

    /// The directory of the file a unit's text is in (path= of USE-PACKAGE and USE-ALIASES, 16.2, 16.5),
    /// respecting [`Provider::base_dir`] when configured.
    pub(crate) fn file_dir(&self, u: UnitId) -> String {
        let path = self.file_path(u);
        self.provider.base_dir(&path).unwrap_or_else(|| dirname(&path))
    }

    /// The language version a unit's file is read in (16.1): what its header record declares; for
    /// an included file without one, the version of the file that includes it; for the main file
    /// and a package file without one, the tool's default.
    pub(crate) fn version_of(&self, u: Option<UnitId>) -> String {
        let mut fu = u.and_then(|u| self.file_unit(u));
        while let Some(f) = fu {
            if !self.units[f].version.is_empty() {
                return self.units[f].version.clone();
            }
            let above = self.units[f].level.and_then(|l| self.doc.levels[l].parent);
            fu = above.and_then(|p| self.file_unit(self.level_unit[p]));
        }
        DEFAULT_VERSION.to_string()
    }

    /// A USE-PACKAGE written in a level or in a file's header record (16.2, 16.3), or, in the
    /// header record of a package file, a reference to another package (16.2).
    fn use_decl(&mut self, u: UnitId, rec: Option<RecId>, k: usize, seg: &syntax::Segment, in_header: bool) {
        let call = seg.call.as_ref().unwrap();
        let loc = self.rec_loc(rec, call.start).unwrap();
        let pkg = self.units[u].pkg().to_string();
        let reference = self.units[u].kind == UnitKind::Package;
        if reference && !in_header {
            self.diag_in(
                Severity::Error,
                codes::USE_PACKAGE_IN_PACKAGE_RECORDS, "USE-PACKAGE is not written in the records of a package other than its header record: a package file references other packages in its header record (16.2)",
                Some(loc),
                &pkg,
            );
            return;
        }
        let Some(p) = self.header_params("USE-PACKAGE", call.params.as_ref(), u, &loc, in_header) else { return };
        let Some(name) = str_val(p.get("name")) else {
            self.diag_in(
                Severity::Error,
                codes::USE_PACKAGE_MISSING_NAME,
                "@USE-PACKAGE takes name (16.2)",
                Some(loc),
                &pkg,
            );
            return;
        };
        let mut body = None;
        if !seg.args.is_empty() {
            if reference {
                // inline content has no version and cannot take part in choosing one (16.2)
                self.diag_in(
                    Severity::Error,
                    codes::PACKAGE_REFERENCE_WITH_BODY, "a reference to another package in the header record of a package file writes only name, version and path, without a body: this reference fails (16.2)",
                    Some(loc),
                    &pkg,
                );
                return;
            }
            match (seg.args.len(), &seg.args[0].obj) {
                (1, ObjExpr::Set(s)) => body = Some(s.clone()),
                _ => {
                    self.sink.error(
                        codes::USE_PACKAGE_BODY_NOT_ONE_SET,
                        "@USE-PACKAGE takes one set as its body (16.2)",
                        Some(loc),
                    );
                    return;
                }
            }
        }
        let mut decl = UseDecl {
            name: name.clone(),
            version: str_val(p.get("version")),
            path: str_val(p.get("path")),
            body: body.clone(),
            solver_config: rec.and_then(|r| self.rec_header.get(&r)).is_none_or(|h| h.languages == Languages::ALL),
            unit: u,
            in_header,
            languages: rec.and_then(|r| self.rec_header.get(&r)).map_or(Languages::ALL, |h| h.languages),
            pos: (rec.unwrap_or(0), k),
            rec,
            offset: call.start,
            pkg: None,
        };
        if decl.version.as_deref().is_some_and(|v| !valid_package_version(v)) {
            decl.pkg =
                self.resolve_package(&decl, loc.clone(), None, if reference { "reference" } else { "USE-PACKAGE" });
            if reference {
                self.units[u].refs.push(decl);
            } else {
                self.units[u].uses.push(decl);
            }
            return;
        }
        if in_header {
            let previous = if reference { &self.units[u].refs } else { &self.units[u].uses };
            let previous = previous.iter().position(|old| old.in_header && old.name == name && old.rec != rec);
            if let Some(index) = previous {
                let old = if reference { self.units[u].refs[index].clone() } else { self.units[u].uses[index].clone() };
                let body_tokens = |decl: &UseDecl| {
                    decl.body.as_ref().and_then(|body| {
                        decl.rec.map(|rec| {
                            let chars: Vec<char> = self.recs[rec].text.chars().collect();
                            syntax::statement_tokens_features(&chars, body.start, body.end, true)
                        })
                    })
                };
                let same_body = body_tokens(&old) == body_tokens(&decl);
                let old_version = old.version.clone().or_else(|| old.pkg.map(|p| self.units[p].pkg_version.clone()));
                let new_version = if decl.version.is_some() || decl.body.is_some() {
                    decl.version.clone()
                } else if old.path == decl.path
                    && (old.path.is_some() || old.version == decl.version)
                    && old.pkg.is_some()
                {
                    old_version.clone()
                } else {
                    decl.pkg = self.resolve_package(
                        &decl,
                        loc.clone(),
                        None,
                        if reference { "reference" } else { "USE-PACKAGE" },
                    );
                    let Some(p) = decl.pkg else { return };
                    Some(self.units[p].pkg_version.clone())
                };
                if (old_version
                    .as_ref()
                    .zip(new_version.as_ref())
                    .is_some_and(|(a, b)| !package_version_cmp(a, b).is_eq()))
                    || !same_body
                {
                    self.diag_in(Severity::Error, codes::HEADER_PACKAGE_LANGUAGE_CONFLICT,
                        format!("package {name} has different versions or inline content in header records; this language-qualified reference fails (2.8)"),
                        Some(loc), &pkg);
                    return;
                } else if old.pkg.is_some() {
                    let declarations = if reference { &mut self.units[u].refs } else { &mut self.units[u].uses };
                    declarations[index].languages = old.languages.union(decl.languages);
                    declarations[index].solver_config = old.solver_config || decl.solver_config;
                    return;
                }
            }
        }
        let what = if reference { "reference" } else { "USE-PACKAGE" };
        if decl.pkg.is_none() {
            decl.pkg = self.resolve_package(&decl, loc.clone(), None, what);
        }
        if let (Some(pk), None) = (decl.pkg, &body) {
            if is_alias_package(&self.units[pk]) {
                self.diag_in(
                    Severity::Error,
                    codes::USE_PACKAGE_ALIAS_PACKAGE, format!("package {name} is an alias package; load it with @USE-ALIASES(name=\"{name}\") in the header record. This {what} fails (16.5)"),
                    Some(loc),
                    &pkg,
                );
                decl.pkg = None;
            }
        }
        if reference {
            self.units[u].refs.push(decl);
        } else {
            self.units[u].uses.push(decl);
        }
    }

    // ------------------------------------------------------------------ packages (16.2)

    pub(crate) fn scan_packages(&mut self, from: &str, name: &str) {
        let cache_key = (self.provider.path_key(from), name.to_string());
        if self.pkg_files.contains_key(&cache_key) {
            return;
        }
        let mut out = Vec::new();
        for f in self.provider.package_candidates_from(from, name) {
            let header = if let Some(header) = self.pkg_headers.get(&f) {
                header.clone()
            } else {
                let text = self.provider.read(&f).unwrap_or_default();
                // the PACKAGE and the VERSION of its header, read once for both
                let (header, language) = header_decls(&text);
                let language = language.unwrap_or_else(|| DEFAULT_VERSION.to_string());
                self.pkg_languages.insert(f.clone(), language);
                self.pkg_headers.insert(f.clone(), header.clone());
                header
            };
            if file_name(&f) == format!("{name}.rnl") && header.as_ref().is_none_or(|(n, _)| n != name) {
                self.sink.warning(codes::PACKAGE_FILE_NAME_MISMATCH, format!("{f}: filename suggests package {name}, but its @PACKAGE header does not match; continuing package search"), Some(Loc::line(&f, 1)));
            }
            if let Some((n, v)) = header {
                out.push((n, v, f));
            }
        }
        self.pkg_files.insert(cache_key, out);
    }

    /// Return the loaded unit for `(name, version)` or load it from `path`, enforcing RNL 0.4
    /// document-wide uniqueness when contextual resolution (package redirects or differing
    /// per-file package PATH searches) resolves the same `(name, normalized_version)` to a
    /// different path with different content.
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn load_or_check_package_conflict(
        &mut self,
        name: String,
        version: String,
        path: &str,
        origin: PackageOrigin,
        kind: &str,
        loc: Option<Loc>,
        pkg: &str,
    ) -> Option<UnitId> {
        let key = package_cache_key(name.clone(), version.clone());
        if let Some(&u) = self.packages.get(&key) {
            let existing_origin = self.package_origins.get(&u).copied().unwrap_or(PackageOrigin::PathAttr);
            let check_conflict = matches!(origin, PackageOrigin::Redirect)
                || matches!(existing_origin, PackageOrigin::Redirect)
                || (existing_origin == PackageOrigin::Search && origin == PackageOrigin::Search);
            let existing_path = self.units[u].pkg_level.map(|pl| self.pkg_levels[pl].path.clone()).unwrap_or_default();
            let new_norm = normalize(&path.replace('\\', "/"));
            if check_conflict
                && !existing_path.is_empty()
                && self.provider.path_key(&existing_path) != self.provider.path_key(&new_norm)
            {
                let existing_key = self.provider.path_key(&existing_path);
                let existing_text = self
                    .package_files
                    .iter()
                    .find(|(p, _)| self.provider.path_key(p) == existing_key)
                    .map(|(_, t)| t.as_str());
                let new_text = self.provider.read(&new_norm);
                if existing_text != new_text.as_deref() {
                    self.diag_in(
                        Severity::Error,
                        codes::PACKAGE_CONTENT_CONFLICT,
                        format!(
                            "{kind} {name} {version} resolves to {new_norm}, which conflicts with {existing_path} already loaded in this build (16.2)"
                        ),
                        loc,
                        pkg,
                    );
                    return None;
                }
            }
            return Some(u);
        }
        let id = self.load_package_file(path, Some((name, version)));
        self.package_origins.insert(id, origin);
        Some(id)
    }

    /// Find a package by redirect, path=, or in the package directories (16.2). Inline bodies
    /// stay highest priority. `path=` is relative to the base directory of the file that writes
    /// the USE-PACKAGE, USE-ALIASES, or reference: `what` is "USE-PACKAGE", "USE-ALIASES" or
    /// "reference".
    pub(crate) fn resolve_package(
        &mut self,
        decl: &UseDecl,
        loc: Loc,
        base: Option<String>,
        what: &str,
    ) -> Option<UnitId> {
        // a reference in the header record of a package file is reported in that package (7.6)
        let pkg = if what == "reference" { self.units[decl.unit].pkg_name.clone() } else { String::new() };
        if decl.version.as_deref().is_some_and(|v| !valid_package_version(v)) {
            let version = decl.version.as_deref().unwrap();
            self.diag_in(Severity::Error, codes::PACKAGE_VERSION_MALFORMED,
                format!("@{what} version={version:?} must be two unsigned decimal integers separated by a dot; this reference fails without lookup (16.1, 16.2)"), Some(loc), &pkg);
            return None;
        }
        if let Some(body) = &decl.body {
            return Some(self.load_embedded_package(decl, body));
        }
        let kind = if what == "USE-ALIASES" { "alias package" } else { "package" };
        let (n, v, path, origin) = self.find_package_candidate(decl, loc.clone(), base, what)?;
        self.load_or_check_package_conflict(n, v, &path, origin, kind, Some(loc), &pkg)
    }

    #[inline(never)]
    fn load_embedded_package(&mut self, decl: &UseDecl, body: &Rc<SetExpr>) -> UnitId {
        let mut u = Unit::new(UnitKind::Package, &format!("{} (embedded)", decl.name));
        u.pkg_name = decl.name.clone();
        u.version = decl.version.clone().unwrap_or_default();
        // the body is the file's text: the file's aliases (16.5)
        u.alias_from = self.file_unit(self.text_unit(decl.unit, decl.rec));
        u.embedded = true;
        let id = self.units.len();
        self.units.push(u);
        self.unit_recs.push(Vec::new());
        self.read_embedded(id, body.clone(), decl.rec);
        id
    }

    #[inline(never)]
    fn resolve_redirected_package_candidate(
        &mut self,
        decl: &UseDecl,
        loc: Loc,
        what: &str,
        kind: &str,
        pkg: &str,
        raw_to: &str,
    ) -> Option<(String, String, String, PackageOrigin)> {
        let target = normalize(&raw_to.replace('\\', "/"));
        let requested = decl.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default();
        match self.path_header(&target) {
            None => {
                let reason = if self.provider.too_large(&target) {
                    format!("cannot be read: {}", crate::source::too_large(crate::source::MOST_FILE_BYTES))
                } else {
                    "cannot be read".to_string()
                };
                self.diag_in(
                    Severity::Error,
                    codes::PACKAGE_REDIRECT_FAILED,
                    format!(
                        "{kind} {}{requested} redirected to {target}, which {reason}; this {what} fails without falling back to search (16.2)",
                        decl.name
                    ),
                    Some(loc),
                    pkg,
                );
                None
            }
            Some(None) => {
                self.diag_in(
                    Severity::Error,
                    codes::PACKAGE_REDIRECT_FAILED,
                    format!(
                        "{kind} {}{requested} redirected to {target}, which has no valid PACKAGE declaration; this {what} fails without falling back to search (16.2)",
                        decl.name
                    ),
                    Some(loc),
                    pkg,
                );
                None
            }
            Some(Some((n, v))) => {
                if n != decl.name || !version_ok(decl.version.as_deref(), &v) {
                    self.diag_in(
                        Severity::Error,
                        codes::PACKAGE_REDIRECT_FAILED,
                        format!(
                            "{kind} {}{requested} redirected to {target}, which declares {kind} {n} {v}; this {what} fails without falling back to search (16.2)",
                            decl.name
                        ),
                        Some(loc),
                        pkg,
                    );
                    return None;
                }
                self.diag_in(
                    Severity::Hint,
                    codes::PACKAGE_REDIRECTED,
                    format!("{kind} {}{requested} redirected to {target}", decl.name),
                    Some(loc.clone()),
                    pkg,
                );
                if let Some(want) = &decl.version {
                    if *want != v {
                        self.diag_in(
                            Severity::Warning,
                            codes::PACKAGE_PATH_VERSION_DIFFERS,
                            format!(
                                "{target} is {kind} {} {v}, not {want}: a different version may draw differently (16.2)",
                                decl.name
                            ),
                            Some(loc),
                            pkg,
                        );
                    }
                }
                Some((n, v, target, PackageOrigin::Redirect))
            }
        }
    }

    #[inline(never)]
    fn find_package_candidate(
        &mut self,
        decl: &UseDecl,
        loc: Loc,
        base: Option<String>,
        what: &str,
    ) -> Option<(String, String, String, PackageOrigin)> {
        let sec = if what == "USE-ALIASES" { "16.5" } else { "16.2" };
        let kind = if what == "USE-ALIASES" { "alias package" } else { "package" };
        let pkg = if what == "reference" { self.units[decl.unit].pkg_name.clone() } else { String::new() };
        let from = self.file_path(self.text_unit(decl.unit, decl.rec));
        if let Some(raw_to) = self.provider.redirect_package(&from, &decl.name, decl.version.as_deref()) {
            return self.resolve_redirected_package_candidate(decl, loc, what, kind, &pkg, &raw_to);
        }
        let mut cand: Option<(String, String, String, PackageOrigin)> = None;
        if let Some(path) = &decl.path {
            let dir = base.unwrap_or_else(|| self.file_dir(self.text_unit(decl.unit, decl.rec)));
            let target = self.provider.relative_path(&from, &dir, path).unwrap_or_else(|| join(&dir, path));
            let mut reason = format!("path={path:?} for {kind} {} cannot be read", decl.name);
            if let Some(header) = self.path_header(&target) {
                if let Some((n, v)) = header {
                    let requested = decl.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default();
                    reason = format!(
                        "path={path:?} declares {kind} {n} {v}, but this reference requests {}{requested}",
                        decl.name
                    );
                    if n == decl.name && version_ok(decl.version.as_deref(), &v) {
                        if let Some(want) = &decl.version {
                            if *want != v {
                                self.diag_in(
                                    Severity::Warning,
                                    codes::PACKAGE_PATH_VERSION_DIFFERS, format!("{path} is {kind} {} {v}, not {want}: a different version may draw differently (16.2)", decl.name),
                                    Some(loc.clone()),
                                    &pkg,
                                );
                            }
                        }
                        cand = Some((n, v, target, PackageOrigin::PathAttr));
                    }
                } else {
                    self.diag_in(Severity::Error, codes::PACKAGE_PATH_NOT_PACKAGE,
                        format!("{path} has no valid PACKAGE declaration; this {what} fails without looking up another file (2.7, 16.2)"), Some(loc), &pkg);
                    return None;
                }
            }
            if cand.is_none() {
                self.diag_in(
                    Severity::Warning,
                    codes::PACKAGE_PATH_NOT_FOUND,
                    format!("{reason}; looking up {kind} {} by name ({sec})", decl.name),
                    Some(loc.clone()),
                    &pkg,
                );
            }
        }
        if cand.is_none() {
            self.scan_packages(&from, &decl.name);
            let cache_key = (self.provider.path_key(&from), decl.name.clone());
            let same: Vec<(String, String, String)> =
                self.pkg_files[&cache_key].iter().filter(|c| c.0 == decl.name).cloned().collect();
            // one of a version this implementation reads first; else one of another version,
            // which reports its version when it is read (16.1)
            let read = |c: &(String, String, String)| {
                is_read_version(self.pkg_languages.get(&c.2).map_or(DEFAULT_VERSION, String::as_str))
            };
            if let Some(want) = &decl.version {
                if let Some(c) = same.iter().find(|c| package_version_cmp(&c.1, want).is_eq()) {
                    cand = Some((c.0.clone(), c.1.clone(), c.2.clone(), PackageOrigin::Search));
                } else {
                    let mut newer: Vec<&(String, String, String)> = same
                        .iter()
                        .filter(|c| same_package_major(&c.1, want) && package_version_cmp(&c.1, want).is_gt())
                        .collect();
                    newer.sort_by(|a, b| package_version_cmp(&a.1, &b.1));
                    if let Some(c) = newer.first() {
                        self.diag_in(
                            Severity::Warning,
                            codes::PACKAGE_VERSION_SUBSTITUTED, format!("{kind} {} has no version {want}; using {}: a different version may draw differently (16.2)", decl.name, c.1),
                            Some(loc.clone()),
                            &pkg,
                        );
                        cand = Some((c.0.clone(), c.1.clone(), c.2.clone(), PackageOrigin::Search));
                    }
                }
            } else if let Some(c) = same
                .iter()
                .filter(|c| read(c))
                .min_by(|a, b| package_version_cmp(&b.1, &a.1))
                .or_else(|| same.iter().filter(|c| !read(c)).min_by(|a, b| package_version_cmp(&b.1, &a.1)))
            {
                // the newest found, and of its copies the one of the first package directory, as
                // for a version named (16.2)
                let this = if what == "reference" { "the reference to".to_string() } else { what.to_string() };
                self.diag_in(
                    Severity::Hint,
                    codes::PACKAGE_NO_VERSION_NEWEST,
                    format!("{this} {} names no version; using the newest found, {} ({sec})", decl.name, c.1),
                    Some(loc.clone()),
                    &pkg,
                );
                cand = Some((c.0.clone(), c.1.clone(), c.2.clone(), PackageOrigin::Search));
            }
        }
        if cand.is_none() {
            let then = match what {
                "USE-ALIASES" => "; statements using its aliases fail".to_string(),
                "reference" => format!(", and the statements of package {pkg} that use its names fail with it"),
                _ => String::new(),
            };
            let ver = decl.version.as_ref().map(|v| format!(" {v}")).unwrap_or_default();
            self.diag_in(
                Severity::Error,
                codes::PACKAGE_NOT_FOUND,
                format!("{kind} {}{ver} cannot be found: this {what} fails{then} ({sec})", decl.name),
                Some(loc),
                &pkg,
            );
        }
        cand
    }

    /// What reading the package file at `target`, named by path=, gives ([`Interp::path_headers`]):
    /// None when it cannot be read, else the PACKAGE its header declares, if any. Read once per
    /// reading; in debug builds, read again on each later call and checked.
    fn path_header(&mut self, target: &str) -> Option<Option<(String, String)>> {
        if let Some(header) = self.path_headers.get(target) {
            debug_assert_eq!(*header, self.provider.read(target).map(|text| scan_package_decl(&text)), "{target}");
            return header.clone();
        }
        let header = self.provider.read(target).map(|text| scan_package_decl(&text));
        self.path_headers.insert(target.to_string(), header.clone());
        header
    }

    pub(super) fn use_writer(&self, decl: &UseDecl) -> UnitId {
        decl.rec.map_or(decl.unit, |r| self.rec_unit[r])
    }

    /// Read a package file into a unit (2.7). `key`, the name and version it is found by, holds it
    /// before its header record is read, so that a reference back to it finds it (16.2).
    pub(crate) fn load_package_file(&mut self, path: &str, key: Option<(String, String)>) -> UnitId {
        let text = self.provider.read(path).unwrap_or_default();
        let language = scan_language_decl(&text).unwrap_or_else(|| DEFAULT_VERSION.to_string());
        let fname = file_name(path).to_string();
        let mut lv = Level::new(LevelKind::Package, &fname, &fname, normalize(path));
        let recs = scan_run(&package_lines(&text), &fname, &mut self.sink);
        lv.records = recs.clone();
        let pl = self.pkg_levels.len();
        self.pkg_levels.push(lv);
        // files of one name in two package directories, such as rnl-std.rnl of two standard series,
        // are two sources: the revision of a snapshot counts the text of every file read
        let read = normalize(path);
        if !self.package_files.iter().any(|(p, _)| *p == read) {
            self.package_files.push((read, text.clone()));
        }
        if !self.pkg_sources.iter().any(|(f, t)| *f == fname && *t == text) {
            self.pkg_sources.push((fname.clone(), text));
        }
        let mut u = Unit::new(UnitKind::Package, &fname);
        // its version is known before references written ahead of VERSION in the header are read
        u.version = language;
        u.pkg_level = Some(pl);
        let id = self.units.len();
        self.units.push(u);
        if let Some((name, version)) = key {
            self.packages.insert(package_cache_key(name, version), id);
        }
        let rec_ids: Vec<RecId> = recs.into_iter().map(|r| self.add_record(r, id)).collect();
        self.unit_recs.push(rec_ids);
        self.read_unit(id);
        if self.units[id].header_record.is_none() || self.units[id].pkg_name.is_empty() {
            self.sink.error(
                codes::PACKAGE_FILE_NO_HEADER,
                format!("{fname} has no header record with @PACKAGE and is not a package (2.7, 16.2)"),
                Some(Loc::line(fname.clone(), 1)),
            );
            self.units[id].ok = false;
        }
        if !self.units[id].alias_pending.is_empty() && !is_alias_package(&self.units[id]) {
            // a package's own aliases read its own text: their originals are checked in its own version (16.5)
            self.check_pending_originals(id);
        }
        id
    }

    fn check_pending_originals(&mut self, u: UnitId) {
        let pending = std::mem::take(&mut self.units[u].alias_pending);
        let pkg = self.units[u].pkg_name.clone();
        for (alias, orig, loc) in pending {
            if standard_original(&orig) {
                continue;
            }
            let what = if orig.starts_with('@') { "standard keyword" } else { "standard word" };
            self.diag_in(
                Severity::Error,
                codes::ALIAS_ORIGINAL_NOT_STANDARD,
                format!("the original {orig} is not a {what} (16.5)"),
                Some(loc),
                &pkg,
            );
            self.units[u].aliases.remove(&alias);
            self.units[u].alias_decls.retain(|d| !(d.alias == alias && d.definition.is_none()));
        }
    }

    fn read_embedded(&mut self, u: UnitId, body: Rc<SetExpr>, rec: Option<RecId>) {
        let header = Rc::new(Header::default());
        for (k, m) in body.members.iter().enumerate() {
            if let Some(err) = &m.error {
                let loc = self.rec_loc(rec, m.error_pos);
                self.sink.error(err.code, err.message.clone(), loc);
                self.note_failed(rec, m.start, m.end, false);
                continue;
            }
            // an inline package has no header record, so it references no other package (16.2)
            let call = m.segments.first().and_then(|s| s.call.as_ref()).filter(|_| m.segments.len() == 1);
            if let Some(call) = call.filter(|c| self.kw(&c.kw, u) == "USE-PACKAGE") {
                let loc = self.rec_loc(rec, call.start);
                self.sink.error(codes::INLINE_PACKAGE_REFERENCES_PACKAGE,
                    "an inline package has no header record and cannot reference other packages; to use the definitions of another package, write them into its body (16.2)",
                    loc,
                );
                self.note_failed(rec, m.start, m.end, false);
                continue;
            }
            self.units[u].members.push(UnitMember { rec, k, embedded: true, m: m.clone(), header: header.clone() });
            self.declare(u, rec, k, true, m, &header);
        }
    }

    /// Is the effective version of this level's own file supported (16.1)?
    pub(crate) fn file_ok(&self, level: LevelId) -> bool {
        self.unsupported_file(level).is_none()
    }

    /// The declaration supplying an unsupported version to this level's file. An explicit
    /// supported version stops inheritance, even below an unsupported ancestor. A file
    /// without a declaration inherits; subcircuits follow the file containing their text.
    pub(crate) fn unsupported_file(&self, level: LevelId) -> Option<(LevelId, String)> {
        let mut fu = self.file_unit(self.level_unit[level]);
        while let Some(u) = fu {
            let unit = &self.units[u];
            let lv = unit.level?;
            if !unit.version.is_empty() {
                return (!READ_VERSIONS.contains(&unit.version.as_str())).then(|| (lv, unit.version.clone()));
            }
            fu = self.doc.levels[lv].parent.and_then(|p| self.file_unit(self.level_unit[p]));
        }
        None
    }

    /// Whether the record of the solver `rec`, with `header`, was made for a circuit of the level
    /// `lv` that has changed: its `circuit` is not the check of the level as it is read now (17).
    /// Such a record takes no effect, and this gives its one hint; a record without `circuit` is
    /// not checked, and with [`super::Options::ignore_circuit`] none has changed.
    pub(crate) fn circuit_changed(&mut self, header: &Header, lv: LevelId, rec: RecId, pkg: &str) -> bool {
        let Some((written, off)) = header.circuit.clone().filter(|_| header.type_ == "generated") else {
            return false;
        };
        if self.ignore_circuit {
            return false;
        }
        let doc = &self.doc;
        let now = self.circuit_checks.entry(lv).or_insert_with(|| crate::circuit::check(doc, lv));
        if written.eq_ignore_ascii_case(now) {
            return false;
        }
        let loc = self.recs[rec].loc(off);
        self.diag_in(
            Severity::Hint,
            codes::GENERATED_CIRCUIT_CHANGED,
            "the circuit of the level has changed since it was solved: solve it again; this record of the solver takes no effect (17)",
            Some(loc),
            pkg,
        );
        true
    }

    // ------------------------------------------------------------------ names (6.6)

    /// The records written above a subcircuit with scope= commit their statements to it, and the
    /// names they bind are published there, in one name space with its own (2.6, 6.7). They come
    /// after its own text, the nearest level's first, as they take effect; a name bound again is
    /// the 6.6 error of the subcircuit's level, and the earlier binding is kept. Called once every
    /// level is read.
    pub(crate) fn publish_scope_names(&mut self) {
        for lv in 0..self.doc.levels.len() {
            let level = &self.doc.levels[lv];
            if level.kind != LevelKind::Subckt {
                continue;
            }
            let key = self.doc.key(&level.name);
            let unit = self.level_unit[lv];
            let above = self.doc.ancestors(lv);
            for (depth, a) in above.iter().enumerate() {
                let au = self.level_unit[*a];
                // the records whose scope= names it, by the rules of the file it is written in:
                // in a netlist of one dialect, those of its key
                let ks: Vec<usize> = if self.doc.mixed() {
                    let records = &self.units[au].scope_records;
                    let named = |i: &usize| records[*i].2.scope.as_deref().is_some_and(|t| self.doc.names_level(lv, t));
                    let mut ks: Vec<usize> =
                        self.units[au].scope_index.values().flatten().copied().filter(named).collect();
                    ks.sort_unstable();
                    ks
                } else {
                    match self.units[au].scope_index.get(&key) {
                        Some(ks) => ks.clone(),
                        None => continue,
                    }
                };
                let place = -((above.len() - depth) as i64);
                for i in ks {
                    let (rec, ast, header) = self.units[au].scope_records[i].clone();
                    // its statements act in this level, so its circuit is this level's (2.6, 17)
                    let pkg = self.units[au].pkg().to_string();
                    if self.circuit_changed(&header, lv, rec, &pkg) {
                        continue;
                    }
                    self.units[unit].scope_places.insert(rec, place);
                    for (k, m) in ast.body.as_ref().unwrap().members.iter().enumerate() {
                        if m.error.is_some() {
                            continue;
                        }
                        let member =
                            UnitMember { rec: Some(rec), k, embedded: false, m: m.clone(), header: header.clone() };
                        self.units[unit].scope_members.push(member);
                        self.declare(unit, Some(rec), k, false, m, &header);
                    }
                }
            }
        }
    }

    pub(crate) fn declare(
        &mut self,
        u: UnitId,
        rec: Option<RecId>,
        k: usize,
        embedded: bool,
        m: &Rc<Member>,
        header: &Rc<Header>,
    ) {
        for b in &m.binds {
            let key = (b.prefix, b.name.clone());
            let written = m
                .written
                .get(&format!("{}{}", b.prefix, b.name))
                .cloned()
                .unwrap_or_else(|| format!("{}{}", b.prefix, b.name));
            let binding = Binding {
                prefix: b.prefix,
                name: b.name.clone(),
                member: m.clone(),
                rec,
                owner: u,
                index: k,
                embedded,
                off: b.off,
                written,
                header: header.clone(),
            };
            if let Some(existing) = self.units[u].names.get(&key).cloned() {
                // a later file that binds the name again binds it anew from its place on (6.6)
                if let Some((other, at)) = self.rebinds_by_file(u, &existing, rec) {
                    let file = self.binding_file(u, rec);
                    let loc = self.rec_loc(rec, b.off);
                    let msg = format!(
                        "{}{} is bound again here, in {file}, after {other} bound it at {at}: this binding takes effect from here on (6.6)",
                        b.prefix, b.name
                    );
                    self.sink.hint(codes::NAME_REBOUND_BY_FILE, msg, loc);
                    let heads = self.units[u].epochs.entry(key.clone()).or_insert_with(|| vec![existing]);
                    heads.push(binding.clone());
                    self.units[u].names.insert(key, binding);
                    continue;
                }
                self.units[u].dups.push(binding);
                continue;
            }
            self.units[u].names.insert(key.clone(), binding);
            self.units[u].name_order.push(key);
        }
    }
}

/// The field of the record head `numbering` (2.8, 5.9): a standard word, which no alias may be
/// spelled as (16.5), although the other fields of the record head are not.
const HEAD_WORDS: [&str; 1] = ["numbering"];

/// Is an alias original a standard keyword (written with `@`) or a standard word (16.1, 16.5)?
pub fn standard_original(orig: &str) -> bool {
    match orig.strip_prefix('@') {
        Some(k) => words().is_keyword(k),
        None => words().all_words().contains(orig),
    }
}

/// Read `$` aliases as their originals, whole token, wherever a `$` name is written (16.5).
pub fn rename_dollar_set(set: &mut SetExpr, table: &HashMap<String, String>) {
    for m in &mut set.members {
        let m = Rc::make_mut(m);
        rename_dollar_member(m, table);
    }
}

fn rename_dollar_member(m: &mut Member, table: &HashMap<String, String>) {
    for b in &mut m.binds {
        if b.prefix == '$' {
            if let Some(orig) = table.get(&format!("${}", b.name)) {
                let written = format!("${}", b.name);
                b.name = orig[1..].to_string();
                m.written.insert(format!("${}", b.name), written);
            }
        }
    }
    for seg in &mut m.segments {
        for a in &mut seg.args {
            rename_dollar_obj(&mut a.obj, table);
        }
    }
}

fn rename_dollar_obj(o: &mut ObjExpr, table: &HashMap<String, String>) {
    match o {
        ObjExpr::Set(s) => rename_dollar_set(Rc::make_mut(s), table),
        ObjExpr::Ref(r) => {
            if r.prefix == '$' {
                if let Some(n) = &r.name {
                    if let Some(orig) = table.get(&format!("${n}")) {
                        r.written = Some(format!("${n}"));
                        r.name = Some(orig[1..].to_string());
                    }
                }
            }
        }
        ObjExpr::Point(_) => {}
    }
}

/// Check that a value fits a parameter type from the word list.
pub fn type_name(t: &ParamType) -> &'static str {
    match t {
        ParamType::Number => "a number",
        ParamType::String => "a string",
        ParamType::Bool => "true or false",
        ParamType::Array => "an array",
        ParamType::Term => "a terminal",
        ParamType::Color => "a colour",
        ParamType::Enum(_) => "one of the listed values",
        ParamType::Any => "a value",
    }
}

/// How much record text a generation of [`parsed`] holds, in bytes ([`ParsedRecords`]): it keeps at
/// most twice as much. The records of a large design are a few megabytes.
const PARSED_TEXT_LIMIT: usize = 16 << 20;

/// The records parsed on a thread, by their whole text, in two generations: those taken since the
/// newer one began, and how many bytes of text they are, and those of the generation before it.
/// When the newer one would hold more than its limit of text, it becomes the older one and the
/// older one is dropped. A parse of the older one taken again moves to the newer one, so the
/// records each reading reads stay, and those no reading reads any more, such as the trials of a
/// solve or the records of a document no longer read, go within two generations.
#[derive(Default)]
struct ParsedRecords {
    newer: HashMap<Rc<str>, Rc<RecordAst>>,
    bytes: usize,
    older: HashMap<Rc<str>, Rc<RecordAst>>,
}

impl ParsedRecords {
    /// The parse of `text`, the one kept when there is one, a generation holding at most `limit`
    /// bytes of text.
    fn take(&mut self, text: &str, limit: usize) -> Rc<RecordAst> {
        if let Some(a) = self.newer.get(text) {
            return a.clone();
        }
        let (key, a) = match self.older.remove_entry(text) {
            Some(kept) => kept,
            None => (Rc::from(text), Rc::new(syntax::parse_record_language(text, true, true))),
        };
        if self.bytes + text.len() > limit {
            self.older = std::mem::take(&mut self.newer);
            self.bytes = 0;
        }
        self.bytes += text.len();
        self.newer.insert(key, a.clone());
        a
    }
}

thread_local! {
    static PARSED: std::cell::RefCell<ParsedRecords> = std::cell::RefCell::new(ParsedRecords::default());
}

/// The text of a record up to the end of its last `@USE-PACKAGE(…)`, with the set of its body when
/// it has one and the `;` after it, closed with `}`: a record whose members after that statement
/// are left out, with the same offsets and the same members before it. None when the text has no
/// such statement, or one that does not end, or one whose member goes on after it, as with `=>`
/// (members end at `;` or `}`). A parse of it with an error, such as from a statement that is not
/// a member of the record's body, is not used: the whole record is parsed then.
fn package_prefix(text: &str) -> Option<String> {
    let start = text.rfind("@USE-PACKAGE(")?;
    let bytes = text.as_bytes();
    // the end of the bracket that opens at `open`, past quoted strings
    let close = |open: usize, left: u8, right: u8| -> Option<usize> {
        let (mut depth, mut quoted, mut k) = (0usize, false, open);
        while k < bytes.len() {
            let c = bytes[k];
            if quoted {
                if c == b'\\' {
                    k += 1;
                } else if c == b'"' {
                    quoted = false;
                }
            } else if c == b'"' {
                quoted = true;
            } else if c == left {
                depth += 1;
            } else if c == right {
                depth -= 1;
                if depth == 0 {
                    return Some(k + 1);
                }
            }
            k += 1;
        }
        None
    };
    let mut end = close(start + "@USE-PACKAGE".len(), b'(', b')')?;
    let rest = &text[end..];
    let body = rest.len() - rest.trim_start().len();
    if rest.trim_start().starts_with('{') {
        end = close(end + body, b'{', b'}')?;
    }
    // the statement must end its member there: past blanks and comments, a `;`, which its member
    // spans, or the `}` of the record's body; else what follows, such as `=> …`, is more of it
    let mut next = end;
    loop {
        let rest = &text[next..];
        let blank = rest.len() - rest.trim_start().len();
        next += blank;
        if text[next..].starts_with("/*") {
            next += 2 + text[next + 2..].find("*/")? + 2;
        } else if blank == 0 {
            break;
        }
    }
    match bytes.get(next) {
        Some(b';') => end = next + 1,
        Some(b'}') => {}
        _ => return None,
    }
    Some(format!("{}\n}}", &text[..end]))
}

/// A record's text parsed with numbers and the forms of 0.4 (5.9), as
/// [`syntax::parse_record_language`] parses it, kept on this thread by the whole text: a reading
/// of a document, a second reading of it that counts the objects of the records (5.9), and later
/// readings in the same Worker parse each text once. Parsing depends on the text alone, and a
/// reading never changes what it gets: it changes a copy. A text that differs in any character is
/// another key. A reading takes a kept parse for one record only ([`Interp::parse`]). What is kept
/// is bounded ([`ParsedRecords`]).
pub(crate) fn parsed(text: &str) -> Rc<RecordAst> {
    PARSED.with(|cell| cell.borrow_mut().take(text, PARSED_TEXT_LIMIT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_record_up_to_its_last_use_package_reads_as_its_first_members() {
        let text = "@RNL(author=\"a\") {\n  @USE-PACKAGE(name=\"p\", path=\"a(b).rnl\");\n  #R1 @PLACE(0, 0)\n}";
        let prefix = package_prefix(text).expect("a prefix");
        assert_eq!(prefix, "@RNL(author=\"a\") {\n  @USE-PACKAGE(name=\"p\", path=\"a(b).rnl\");\n}");
        let (whole, part) =
            (syntax::parse_record_language(text, true, true), syntax::parse_record_language(&prefix, true, true));
        assert!(part.error.is_none());
        let first = |a: &RecordAst| format!("{:?}", a.body.as_ref().unwrap().members[0]);
        assert_eq!(first(&whole), first(&part));
        // with a body, which goes with it
        let text = "@RNL { @USE-PACKAGE(name=\"p\") { $X = @DEFINE(roles=[]) {} }; #R1 @PLACE(0, 0) }";
        assert_eq!(package_prefix(text).unwrap(), "@RNL { @USE-PACKAGE(name=\"p\") { $X = @DEFINE(roles=[]) {} };\n}");
        // none, or one that does not end
        assert_eq!(package_prefix("@RNL { #R1 @PLACE(0, 0) }"), None);
        assert_eq!(package_prefix("@RNL { @USE-PACKAGE(name=\"p\" }"), None);
        // a member that goes on after the statement is not cut there; a comment before its end is
        assert_eq!(package_prefix("@RNL { @USE-PACKAGE(name=\"p\") => %u; #R1 @PLACE(0, 0) }"), None);
        assert_eq!(package_prefix("@RNL { @USE-PACKAGE(name=\"p\") @PLACE(0, 0) }"), None);
        assert_eq!(
            package_prefix("@RNL { @USE-PACKAGE(name=\"p\") /* c */ ; #R1 @PLACE(0, 0) }").unwrap(),
            "@RNL { @USE-PACKAGE(name=\"p\") /* c */ ;\n}"
        );
        assert_eq!(package_prefix("@RNL { @USE-PACKAGE(name=\"p\") }").unwrap(), "@RNL { @USE-PACKAGE(name=\"p\")\n}");
        // the last one in a comment, ended there: the cut leaves the comment open, its prefix does
        // not parse, and the whole record is parsed in its stead; ended otherwise, there is none
        assert_eq!(package_prefix("@RNL { /* not @USE-PACKAGE(name=\"q\") */ #R1 @PLACE(0, 0) }"), None);
        let text = "@RNL { @USE-PACKAGE(name=\"p\"); /* not @USE-PACKAGE(name=\"q\"); */ #R1 @PLACE(0, 0) }";
        let prefix = package_prefix(text).expect("a prefix");
        assert!(syntax::parse_record_language(&prefix, true, true).error.is_some(), "{prefix}");
        assert!(syntax::parse_record_language(text, true, true).error.is_none());
    }

    #[test]
    fn a_text_parsed_before_is_the_same_parse_and_another_text_is_parsed_again() {
        let text = "@RNL { #R1 @PLACE(0, 0); %#3 @SET-STYLE $grey }";
        let first = parsed(text);
        assert_eq!(*first, syntax::parse_record_language(text, true, true));
        assert!(Rc::ptr_eq(&first, &parsed(text)));
        // one character more is another text
        let other = parsed("@RNL { #R1 @PLACE(0, 1); %#3 @SET-STYLE $grey }");
        assert!(!Rc::ptr_eq(&first, &other));
        assert_eq!(
            *other,
            syntax::parse_record_language("@RNL { #R1 @PLACE(0, 1); %#3 @SET-STYLE $grey }", true, true)
        );
        assert_ne!(*first, *other);
    }

    #[test]
    fn a_parse_taken_again_stays_and_one_not_taken_for_a_generation_goes() {
        let text = |n: usize| format!("@RNL {{ #R{n} @PLACE(0, 0) }}");
        let len = text(1).len();
        // a generation of three texts
        let mut kept = ParsedRecords::default();
        let first = kept.take(&text(1), 3 * len);
        let second = kept.take(&text(2), 3 * len);
        kept.take(&text(3), 3 * len);
        // the fourth begins a new generation; the first is taken again and moves to it
        kept.take(&text(4), 3 * len);
        assert!(Rc::ptr_eq(&first, &kept.take(&text(1), 3 * len)));
        kept.take(&text(5), 3 * len);
        // the sixth begins another: the second, not taken in the last one, is parsed again
        kept.take(&text(6), 3 * len);
        let again = kept.take(&text(2), 3 * len);
        assert!(!Rc::ptr_eq(&second, &again));
        assert_eq!(*second, *again);
        assert!(Rc::ptr_eq(&first, &kept.take(&text(1), 3 * len)));
        // never more than two generations of text
        assert!(kept.newer.keys().chain(kept.older.keys()).map(|t| t.len()).sum::<usize>() <= 6 * len);
    }

    #[test]
    fn similarity_like_difflib() {
        assert!((similarity("alig", "align") - 0.888).abs() < 0.01);
        assert_eq!(closest("priorty", ["type", "scope", "priority", "author"]).as_deref(), Some("priority"));
        assert_eq!(
            scan_package_decl(
                "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"rnl-std-all\", version=\"0.4\")}"
            ),
            Some(("rnl-std-all".into(), "0.4".into()))
        );
    }
}
