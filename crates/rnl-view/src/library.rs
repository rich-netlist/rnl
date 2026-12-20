//! The viewer's session index. Definitions are parsed when files enter the library, not when a
//! missing instance asks for them. Reload replaces the index, including removed definitions.
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{BuildHasher, RandomState};
use std::sync::{Arc, OnceLock};

use rnl_runtime::diag::{codes, Code, Loc, Severity, Sink};
use rnl_runtime::host::format::Reading;
use rnl_runtime::host::{HostDocument, LevelKind};
use rnl_runtime::source::{normalize, LibraryDefinition, LibraryLookup, MemoryProvider, Provider, RedirectedInclude};

#[derive(Clone)]
struct Entry {
    definitions: Vec<LibraryDefinition>,
    /// Definition indexes that require the section selected by this root's include tree.
    sectioned: HashSet<usize>,
    dependencies: HashMap<String, Fingerprint>,
}

#[derive(Clone, Default)]
pub struct LibraryIndex {
    entries: BTreeMap<String, Arc<Entry>>,
    // Standalone readings of the physical definition files reached through library roots.
    // These are import targets, not additional library roots or a second source of candidates.
    imports: BTreeMap<String, Arc<Entry>>,
    names: Arc<HashMap<String, Vec<LibraryDefinition>>>,
    dirty: bool,
    /// The formats set for files by path ([`crate::BuildOptions::formats`]), that the library
    /// files and their includes are read with ([`LibraryIndex::set_formats`]).
    formats: BTreeMap<String, String>,
    /// The paths whose format changed since the last update, as set: the entries that read them
    /// are read again, the paths compared by the key of the files they are read from.
    reformat: Vec<String>,
    /// Optional manifest metadata catalog (`path -> declared subcircuit definitions`): empty means
    /// explicitly no direct definitions; non-empty provides lazy candidate hints (`line == 0`) for
    /// files whose text has not been parsed yet. Real parsed entries always override catalog hints.
    catalog: BTreeMap<String, Vec<String>>,
}

/// What tells a text read from another: its length and two 64-bit SipHashes of it under keys
/// drawn once in the process, 128 bits in all. A text an entry was read from is not kept, as a
/// library file can be large; two texts are taken for the same when their fingerprints are.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Fingerprint {
    len: usize,
    hash: [u64; 2],
}

pub(crate) fn fingerprint(text: &str) -> Fingerprint {
    static KEYS: OnceLock<[RandomState; 2]> = OnceLock::new();
    let keys = KEYS.get_or_init(|| [RandomState::new(), RandomState::new()]);
    Fingerprint { len: text.len(), hash: [keys[0].hash_one(text), keys[1].hash_one(text)] }
}

impl LibraryIndex {
    /// Set manifest metadata catalog hints (`path -> definitions`). Parsed entries always take
    /// precedence over catalog metadata once a file's text has been read.
    pub fn set_catalog(&mut self, catalog: BTreeMap<String, Vec<String>>) {
        let normalized: BTreeMap<String, Vec<String>> =
            catalog.into_iter().map(|(p, defs)| (normalize(&p.replace('\\', "/")), defs)).collect();
        if normalized == self.catalog {
            return;
        }
        self.catalog = normalized;
        self.reindex();
    }

    /// Merge matching declarations from this reading only. Never promote
    /// arbitrary files or replace the index of a parsed library root.
    pub fn candidates_with(&self, name: &str, sensitive: bool, known: &[LibraryDefinition]) -> Vec<LibraryDefinition> {
        let mut found = self.candidates(name, sensitive);
        let mut replaced = HashSet::new();
        for d in known {
            if self.catalog.contains_key(&d.path)
                && !self.entries.contains_key(&d.path)
                && !self.imports.contains_key(&d.path)
            {
                replaced.insert(&d.path);
                found.push(d.clone());
            }
        }
        if !replaced.is_empty() {
            found.retain(|d| d.line != 0 || !replaced.contains(&d.path));
            found.sort_by(|a, b| a.path.cmp(&b.path).then(a.line.cmp(&b.line)));
            found.dedup();
        }
        found
    }

    /// Read the library files with the formats set for files by path, as a build reads them
    /// ([`crate::BuildOptions::formats`]); call it before [`LibraryIndex::update`]. The files whose
    /// format changed, and those that read them, are read again at the next update. A format name
    /// that is not known leaves its file as if none were set.
    pub fn set_formats(&mut self, formats: BTreeMap<String, String>) {
        if formats == self.formats {
            return;
        }
        let changed = formats.keys().chain(self.formats.keys()).filter(|p| formats.get(*p) != self.formats.get(*p));
        let changed: Vec<String> = changed.map(|p| normalize(&p.replace('\\', "/"))).collect();
        self.reformat.extend(changed);
        self.formats = formats;
    }

    /// Drop the entries that read a file whose format changed ([`LibraryIndex::set_formats`]),
    /// its path and theirs compared by [`Provider::path_key`] of `files`.
    fn drop_reformatted(&mut self, files: &dyn Provider) {
        if self.reformat.is_empty() {
            return;
        }
        let keys: HashSet<String> = self.reformat.drain(..).map(|p| files.path_key(&p)).collect();
        let reads = |entry: &Entry| entry.dependencies.keys().any(|p| keys.contains(&files.path_key(p)));
        let count = self.entries.len() + self.imports.len();
        self.entries.retain(|_, entry| !reads(entry));
        self.imports.retain(|_, entry| !reads(entry));
        self.dirty |= count != self.entries.len() + self.imports.len();
    }

    /// Replacing an existing Library item also invalidates roots that include that item.
    pub fn invalidate(&mut self, paths: &[String]) {
        let paths: HashSet<_> = paths.iter().map(|p| normalize(p)).collect();
        let count = self.entries.len();
        self.entries.retain(|_, entry| !entry.dependencies.keys().any(|p| paths.contains(p)));
        self.dirty |= count != self.entries.len();
        let count = self.imports.len();
        self.imports.retain(|_, entry| !entry.dependencies.keys().any(|p| paths.contains(p)));
        self.dirty |= count != self.imports.len();
    }

    /// Only new files are read normally. Reload reads every file, packages included. Failed reads
    /// remove stale definitions and are reported to the caller; subsequent updates may retry them.
    pub fn update(&mut self, paths: &[String], files: &dyn Provider, reload: bool) -> Vec<String> {
        self.drop_reformatted(files);
        let paths: HashSet<_> = paths.iter().map(|p| normalize(p)).collect();
        let count = self.entries.len();
        self.entries.retain(|p, _| paths.contains(p));
        self.dirty |= count != self.entries.len();
        let mut errors = Vec::new();
        for path in &paths {
            if !reload && self.entries.contains_key(path) {
                continue;
            }
            match Self::entry(path, files, &self.formats) {
                Some(entry) => {
                    self.dirty = true;
                    self.entries.insert(path.clone(), Arc::new(entry));
                }
                None => {
                    self.dirty |= self.entries.remove(path).is_some();
                    errors.push(format!("Cannot read library file {path}"));
                }
            }
        }
        if self.dirty {
            self.refresh_imports(files, reload);
            self.reindex();
        }
        errors.sort();
        errors
    }

    fn entry(path: &str, files: &dyn Provider, formats: &BTreeMap<String, String>) -> Option<Entry> {
        let text = files.read(path)?;
        let mut definitions = Vec::new();
        let mut sectioned = HashSet::new();
        let mut dependencies = HashMap::from([(path.to_string(), fingerprint(&text))]);
        // a library file is read on its own, by its format, its first line a statement; a package
        // file defines no subcircuit
        let set = crate::formats::known_formats(formats, files);
        let main = crate::formats::main_format(path, &text, None, &set, files);
        if crate::formats::name(main.0) != rnl_runtime::host::package::NAME {
            let mut sink = Sink::new();
            let doc = crate::formats::with(main, true, &set, files, |f| {
                Reading::read(path, files, &mut sink, f, &[], false)
            })?;
            for (id, lv) in doc.levels.iter().enumerate() {
                let source = normalize(&lv.path);
                if let std::collections::hash_map::Entry::Vacant(entry) = dependencies.entry(source) {
                    if let Some(text) = files.read(entry.key()) {
                        entry.insert(fingerprint(&text));
                    }
                }
                if lv.kind == LevelKind::Subckt {
                    let mut ancestor = Some(id);
                    while let Some(at) = ancestor {
                        if doc.levels[at].section.is_some() {
                            sectioned.insert(definitions.len());
                            break;
                        }
                        ancestor = doc.levels[at].parent;
                    }
                    definitions.push(LibraryDefinition {
                        name: lv.name.clone(),
                        path: path.to_string(),
                        file: normalize(&lv.path),
                        source: normalize(&lv.path),
                        line: lv.line,
                    });
                }
            }
        }
        Some(Entry { definitions, sectioned, dependencies })
    }

    fn refresh_imports(&mut self, files: &dyn Provider, reload: bool) {
        let paths: HashSet<_> = self.entries.values().flat_map(|e| e.definitions.iter().map(|d| &d.file)).collect();
        let mut imports = BTreeMap::new();
        for path in paths {
            let entry = self
                .entries
                .get(path)
                .cloned()
                .or_else(|| (!reload).then(|| self.imports.get(path).cloned()).flatten())
                .or_else(|| Self::entry(path, files, &self.formats).map(Arc::new));
            if let Some(entry) = entry {
                imports.insert(path.clone(), entry);
            }
        }
        self.imports = imports;
    }

    fn reindex(&mut self) {
        let mut names: HashMap<String, Vec<LibraryDefinition>> = HashMap::new();
        let direct: HashSet<_> = self
            .imports
            .iter()
            .flat_map(|(path, entry)| {
                entry
                    .definitions
                    .iter()
                    .filter(move |d| d.file == *path)
                    .map(|d| (d.file.as_str(), d.line, d.name.as_str()))
            })
            .collect();
        for entry in self.entries.values() {
            for (id, def) in entry.definitions.iter().enumerate() {
                let mut target = def.clone();
                // An umbrella/testbench can lead us to a definition without being its import
                // target. Import the defining file directly if it exposes this exact definition
                // on its own. Otherwise retain the wrapper (e.g. a selected .lib section).
                if !entry.sectioned.contains(&id) && direct.contains(&(def.file.as_str(), def.line, def.name.as_str()))
                {
                    target.path = def.file.clone();
                }
                names.entry(def.name.to_ascii_lowercase()).or_default().push(target);
            }
        }
        // Catalog metadata hints for files whose actual text has not been parsed into `entries`.
        // Empty `defs` declares that the file has no direct subcircuit definitions.
        for (path, defs) in &self.catalog {
            if self.entries.contains_key(path) || self.imports.contains_key(path) || defs.is_empty() {
                continue;
            }
            for name in defs {
                names.entry(name.to_ascii_lowercase()).or_default().push(LibraryDefinition {
                    name: name.clone(),
                    path: path.clone(),
                    file: path.clone(),
                    source: path.clone(),
                    line: 0,
                });
            }
        }
        // An included definition reached through several library roots is still one definition.
        // Prefer the defining file itself when it is independently importable, then stable path order.
        for definitions in names.values_mut() {
            definitions.sort_by_key(|d| (d.path != d.file, d.path.clone()));
            let mut seen = HashSet::new();
            definitions.retain(|d| seen.insert((d.file.clone(), d.line, d.name.clone())));
        }
        self.names = Arc::new(names);
        self.dirty = false;
    }

    /// Applied text takes precedence, including a changed dependency of an indexed library root.
    /// The stored index is not changed by unsaved text in one document.
    pub fn with_edits(&self, edits: &MemoryProvider, files: &dyn Provider) -> Self {
        let mut out = self.clone();
        let edits: HashMap<_, _> = edits.files.iter().map(|(p, t)| (p, fingerprint(t))).collect();
        let mut changed: Vec<_> = self
            .entries
            .iter()
            .filter_map(|(path, entry)| {
                let dirty =
                    edits.iter().any(|(p, hash)| entry.dependencies.get(*p).is_some_and(|previous| hash != previous));
                dirty.then_some(path.clone())
            })
            .collect();
        for path in self.catalog.keys() {
            if !self.entries.contains_key(path) && edits.contains_key(path) {
                changed.push(path.clone());
            }
        }
        for path in &changed {
            if let Some(entry) = Self::entry(path, files, &self.formats) {
                out.entries.insert(path.clone(), Arc::new(entry));
            } else {
                out.entries.remove(path);
            }
        }
        let count = out.imports.len();
        out.imports.retain(|_, entry| {
            !edits.iter().any(|(p, hash)| entry.dependencies.get(*p).is_some_and(|previous| hash != previous))
        });
        if !changed.is_empty() || count != out.imports.len() {
            out.refresh_imports(files, false);
            out.reindex();
        }
        out
    }
}

impl LibraryLookup for LibraryIndex {
    fn candidates(&self, name: &str, case_sensitive: bool) -> Vec<LibraryDefinition> {
        self.names
            .get(&name.to_ascii_lowercase())
            .into_iter()
            .flatten()
            .filter(|d| !case_sensitive || d.name == name)
            .cloned()
            .collect()
    }
    fn candidate_groups_with(
        &self,
        _from: &str,
        name: &str,
        sensitive: bool,
        known: &[LibraryDefinition],
    ) -> Vec<Vec<LibraryDefinition>> {
        vec![self.candidates_with(name, sensitive, known)]
    }
    fn definitions(&self, path: &str) -> Vec<LibraryDefinition> {
        if let Some(entry) = self.imports.get(path).or_else(|| self.entries.get(path)) {
            return entry.definitions.clone();
        }
        self.catalog
            .get(path)
            .map(|defs| {
                defs.iter()
                    .map(|name| LibraryDefinition {
                        name: name.clone(),
                        path: path.to_string(),
                        file: path.to_string(),
                        source: path.to_string(),
                        line: 0,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Enables the viewer's opt-in behavior over normal file access. With it off, all reads use the
/// ordinary host adapter, and there is no library lookup in the parser.
pub struct LibraryProvider<'a> {
    pub files: &'a dyn Provider,
    pub index: &'a LibraryIndex,
    pub enabled: bool,
}

impl Provider for LibraryProvider<'_> {
    fn read(&self, path: &str) -> Option<String> {
        self.files.read(path)
    }
    fn too_large(&self, path: &str) -> bool {
        self.files.too_large(path)
    }
    fn package_files(&self) -> Vec<String> {
        self.files.package_files()
    }
    fn package_candidates(&self, name: &str) -> Vec<String> {
        self.files.package_candidates(name)
    }
    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.files.include_candidates(name)
    }
    fn base_dir(&self, from: &str) -> Option<String> {
        self.files.base_dir(from)
    }
    fn registers_package(&self, path: &str) -> bool {
        self.files.registers_package(path)
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.files.allows_reference(from, to)
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.files.relative_path(from, base, target)
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        self.files.redirect_include(from, target, section)
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.files.include_candidates_from(from, name)
    }
    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.files.redirect_package(from, name, version)
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.files.package_candidates_from(from, name)
    }
    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        self.enabled.then_some(self.index)
    }
    fn path_key(&self, path: &str) -> String {
        self.files.path_key(path)
    }
}

type ConflictNote = (String, Code, Severity, String, Option<Loc>, ConflictEvidence);

#[derive(PartialEq, Eq, Hash)]
enum Blocker {
    Reserved(String),
    Read { source: String, name: String, section: Option<String> },
}

enum ConflictEvidence {
    Candidates(bool, Vec<LibraryDefinition>),
    // The requested model can differ from the name that blocked the file.
    Reservation { request: (bool, String), blockers: Vec<Blocker>, hints: Vec<(String, String)> },
}

fn request_key(name: &str, case: bool) -> (bool, String) {
    (case, if case { name.to_string() } else { name.to_ascii_lowercase() })
}

struct Demand {
    model: String,
    case_sensitive: bool,
    loc: Option<Loc>,
    by_file: Vec<Vec<LibraryDefinition>>,
}

/// Store the disproved (source, name) pairs by complement: once a file
/// has been read in full, every name absent from its declarations is
/// disproved, even if the file leaves the reading. This also covers hints
/// not yet requested without querying the library for unrelated files.
#[derive(Default)]
struct CatalogEvidence {
    complete: HashMap<String, FileDefinitions>,
    by_name: HashMap<String, Vec<String>>,
}

#[derive(Default)]
struct FileDefinitions {
    path: String,
    names: HashMap<String, Vec<(String, bool, u32)>>,
}

impl FileDefinitions {
    fn declaration(&self, name: &str, line: u32) -> LibraryDefinition {
        LibraryDefinition {
            name: name.to_string(),
            line,
            path: self.path.clone(),
            file: self.path.clone(),
            source: self.path.clone(),
        }
    }

    /// Re-entering a catalog file must check every actual definition, even
    /// those the catalog omitted. Keep diagnostics in source order.
    fn declarations(&self) -> Vec<LibraryDefinition> {
        let mut defs: Vec<_> =
            self.names.values().flatten().map(|(name, _, line)| self.declaration(name, *line)).collect();
        defs.sort_by_key(|d| d.line);
        defs.dedup();
        defs
    }
}

impl CatalogEvidence {
    fn observe(&mut self, doc: &HostDocument, files: &dyn Provider) {
        let mut new = HashMap::<String, FileDefinitions>::new();
        for level in &doc.levels {
            if level.kind == LevelKind::File && level.section.is_none() {
                let source = files.path_key(&normalize(&level.path));
                if !self.complete.contains_key(&source) {
                    new.entry(source)
                        .or_insert_with(|| FileDefinitions { path: normalize(&level.path), ..Default::default() });
                }
            }
        }
        if new.is_empty() {
            return;
        }
        for (id, level) in doc.levels.iter().enumerate() {
            if level.kind == LevelKind::Subckt && doc.levels[doc.file_level(id)].section.is_none() {
                if let Some(file) = new.get_mut(&files.path_key(&normalize(&level.path))) {
                    file.names.entry(level.name.to_ascii_lowercase()).or_default().push((
                        level.name.clone(),
                        doc.rules(&level.file).case_sensitive,
                        level.line,
                    ));
                }
            }
        }
        for (source, file) in new {
            for name in file.names.keys() {
                self.by_name.entry(name.clone()).or_default().push(source.clone());
            }
            self.complete.insert(source, file);
        }
    }

    fn matching(&self, name: &str, case: bool) -> Vec<LibraryDefinition> {
        let key = name.to_ascii_lowercase();
        let mut matching = Vec::new();
        for source in self.by_name.get(&key).into_iter().flatten() {
            let file = &self.complete[source];
            for (written, sensitive, line) in &file.names[&key] {
                if !case || !sensitive || written == name {
                    matching.push(file.declaration(written, *line));
                }
            }
        }
        matching.sort_by(|a, b| (&a.path, a.line).cmp(&(&b.path, b.line)));
        matching
    }

    fn disproves(&self, source: &str, name: &str, case_sensitive: bool) -> bool {
        self.complete.get(source).is_some_and(|file| {
            !file.names.get(&name.to_ascii_lowercase()).is_some_and(|defs| {
                defs.iter().any(|(written, sensitive, _)| !case_sensitive || !sensitive || written == name)
            })
        })
    }
}

/// First resolve normal includes. Add uniquely indexed library files until no new dependency can
/// be resolved. Each pass uses the host reader, so model cards, relative includes and line numbers
/// retain their normal meaning. Discard intermediate diagnostics; only the final reading is shown.
///
/// Subcircuits listed in `leaves` are skipped so leaf devices stay outside Auto Include.
/// When two files in the same document resolve the same missing subcircuit through their per-file
/// PATHs to different targets, neither is auto-included and [`codes::VIEW_AUTOINCLUDE_PATH_CONFLICT`]
/// is emitted.
pub(crate) fn resolve(
    path: &str,
    files: &dyn Provider,
    leaves: &[String],
    sink: &mut Sink,
    reader: impl Fn(&[String], &mut Sink) -> Option<HostDocument>,
) -> Option<HostDocument> {
    let Some(index) = files.auto_include() else { return reader(&[], sink) };
    let mut extra: Vec<String> = Vec::new();
    let mut conflicts: Vec<ConflictNote> = Vec::new();
    let mut automatic: Vec<(bool, String, String, Option<Loc>)> = Vec::new();
    let mut attempted: HashSet<(bool, String)> = HashSet::new();
    let mut approved_for: HashMap<(bool, String), String> = HashMap::new();
    let mut checked_files: HashSet<(String, (bool, String))> = HashSet::new();
    let mut path_conflicted: HashSet<(bool, String)> = HashSet::new();
    let mut catalog_chosen: HashMap<String, Vec<(bool, String)>> = HashMap::new();
    let mut catalog = CatalogEvidence::default();
    // A provider may return a candidate under a different name. Never
    // reselect a source that failed verification for this exact request.
    let mut withdrawn: HashMap<(bool, String), HashSet<String>> = HashMap::new();
    let claim = |d: &LibraryDefinition| (files.path_key(&normalize(&d.path)), d.name.clone());
    let main_norm = normalize(path);
    loop {
        let mut parsed = Sink::new();
        let mut doc = reader(&extra, &mut parsed)?;
        let read = std::cell::LazyCell::new(|| {
            catalog.observe(&doc, files);
            &catalog
        });
        let mixed = doc.mixed();
        let stale = |d: &LibraryDefinition, case: bool| {
            d.line == 0 && read.disproves(&files.path_key(&normalize(&d.path)), &d.name, case)
        };
        let definitions = |path: &str| {
            let defs = index.definitions(path);
            if defs.first().is_none_or(|d| d.line == 0) {
                if let Some(file) = read.complete.get(&files.path_key(&normalize(path))) {
                    return file.declarations();
                }
            }
            defs
        };

        // Verify each promised name against the file that claimed it. A
        // definition in another file cannot validate this catalog entry.
        let mut removed = false;
        catalog_chosen.retain(|path, models| {
            if !extra.contains(path) {
                return false;
            }
            let source = files.path_key(&normalize(path));
            models.retain(|(case, name)| {
                if !read.disproves(&source, name, *case) {
                    return true;
                }
                let key = request_key(name, *case);
                withdrawn.entry(key.clone()).or_default().insert(source.clone());
                if approved_for.get(&key) == Some(path) {
                    approved_for.remove(&key);
                    attempted.remove(&key);
                }
                // Do not credit this file when another one supplied the name.
                if !doc.subckt_candidates(name, *case).is_empty() {
                    automatic.retain(|(_, m, _, _)| m != name);
                }
                false
            });
            if models.is_empty() {
                extra.retain(|p| p != path);
                removed = true;
                return false;
            }
            true
        });
        // Reservations last only while their source stays selected. A true
        // collateral name is free on exit, but can conflict again on reentry.
        // Retry only on a disproved hint or the loss of a reservation.
        let declaration = |id: usize| {
            let lv = &doc.levels[id];
            Blocker::Read {
                source: files.path_key(&normalize(&lv.path)),
                name: lv.name.clone(),
                section: doc.levels[doc.file_level(id)].section.clone(),
            }
        };
        let active = std::cell::LazyCell::new(|| {
            let reserved = extra.iter().map(|path| Blocker::Reserved(files.path_key(&normalize(path))));
            doc.levels
                .iter()
                .enumerate()
                .filter(|(_, lv)| lv.kind == LevelKind::Subckt)
                .map(|(id, _)| declaration(id))
                .chain(reserved)
                .collect::<HashSet<_>>()
        });
        conflicts.retain(|(name, _, _, _, _, evidence)| {
            let key = match evidence {
                ConflictEvidence::Candidates(case, defs) => {
                    if !defs.iter().any(|d| stale(d, *case)) {
                        return true;
                    }
                    request_key(name, *case)
                }
                ConflictEvidence::Reservation { request, blockers, hints } => {
                    let left = blockers.iter().any(|source| !active.contains(source));
                    if !left
                        && !hints.iter().any(|(source, symbol)| {
                            read.disproves(source, symbol, !mixed && doc.dialect.case_sensitive)
                        })
                    {
                        return true;
                    }
                    request.clone()
                }
            };
            attempted.remove(&key);
            path_conflicted.remove(&key);
            false
        });
        if removed {
            continue;
        }

        let candidates = |from: &str, name: &str, key: &(bool, String)| {
            let case = key.0;
            let rejected = withdrawn.get(key);
            let mut known = read.matching(name, case);
            known.retain(|d| files.allows_reference(from, &d.path));
            index
                .candidate_groups_with(from, name, case, &known)
                .into_iter()
                .find_map(|mut group| {
                    group.retain(|d| {
                        !stale(d, case)
                            && files.allows_reference(from, &d.path)
                            && !rejected.is_some_and(|paths| paths.contains(&files.path_key(&normalize(&d.path))))
                    });
                    (!group.is_empty()).then_some(group)
                })
                .unwrap_or_default()
        };
        // Cross-pass check: if a newly auto-included file instantiates a subcircuit that an earlier
        // pass auto-included from another file's PATH, verify this file's PATH agrees.
        // A later discovery does not turn the original caller into a
        // second caller. Forget its decision when the selection is revoked.
        checked_files.retain(|(_, key)| approved_for.contains_key(key));
        let mut cross_pass_conflict = false;
        if !approved_for.is_empty() {
            for lv in &doc.levels {
                for inst in &lv.instances {
                    let Some(model) = inst.model.as_deref() else { continue };
                    if !inst.is_subckt || doc.bound_of(inst).is_some() {
                        continue;
                    }
                    let key = request_key(model, inst.case_sensitive);
                    let Some(chosen_path) = approved_for.get(&key).cloned() else {
                        continue;
                    };
                    let from = doc.instance_path(inst);
                    if !checked_files.insert((files.path_key(from), key.clone())) {
                        continue;
                    }
                    let cands = candidates(from, model, &key);
                    let disagrees = !cands.is_empty() && (cands.len() != 1 || cands[0].path != chosen_path);
                    if disagrees {
                        let mut union: Vec<LibraryDefinition> = Vec::new();
                        for d in definitions(&chosen_path) {
                            let same =
                                if inst.case_sensitive { d.name == model } else { d.name.eq_ignore_ascii_case(model) };
                            if same
                                && !stale(&d, inst.case_sensitive)
                                && !union.iter().any(|u| u.path == d.path && u.line == d.line)
                            {
                                union.push(d);
                            }
                        }
                        for d in cands {
                            if !union.iter().any(|u| u.path == d.path && u.line == d.line) {
                                union.push(d);
                            }
                        }
                        let names: Vec<_> = union.iter().map(|d| format!("{}:{}", d.source, d.line)).collect();
                        let message = format!(
                            "Auto Include: subcircuit {model} resolves to different definitions across per-file PATHs ({}); add an explicit subckt redirect in the manifest",
                            names.join(", ")
                        );
                        conflicts.push((
                            model.to_string(),
                            codes::VIEW_AUTOINCLUDE_PATH_CONFLICT,
                            Severity::Error,
                            message,
                            Some(Loc::line(&inst.file, inst.line)),
                            ConflictEvidence::Candidates(inst.case_sensitive, union),
                        ));
                        approved_for.remove(&key);
                        path_conflicted.insert(key);
                        automatic.retain(|(_, m, _, _)| {
                            !(if inst.case_sensitive { m == model } else { m.eq_ignore_ascii_case(model) })
                        });
                        if !approved_for.values().any(|p| p == &chosen_path) {
                            extra.retain(|p| p != &chosen_path);
                        }
                        cross_pass_conflict = true;
                        break;
                    }
                }
                if cross_pass_conflict {
                    break;
                }
            }
        }
        if cross_pass_conflict {
            continue;
        }

        // Gather unresolved subcircuit demands grouped across all instantiating files in this pass.
        let mut demand_order: Vec<(bool, String)> = Vec::new();
        let mut demands: HashMap<(bool, String), Demand> = HashMap::new();
        for lv in &doc.levels {
            for inst in &lv.instances {
                let Some(model) = inst.model.as_deref() else { continue };
                // a name some definition has, or more than one, is no subcircuit to look for, nor is
                // one bound to the interface of another file, nor one listed in leaves
                let case = doc.rules(&inst.file).case_sensitive && inst.case_sensitive;
                let is_leaf =
                    leaves.iter().any(|leaf| if case { leaf == model } else { leaf.eq_ignore_ascii_case(model) });
                let found = doc.subckt_candidates(model, doc.rules(&inst.file).case_sensitive);
                if !inst.is_subckt || !found.is_empty() || doc.bound_of(inst).is_some() || is_leaf {
                    continue;
                }
                let group_key = request_key(model, inst.case_sensitive);
                if attempted.contains(&group_key) || path_conflicted.contains(&group_key) {
                    continue;
                }
                let from = doc.instance_path(inst);
                let from_key = files.path_key(from);
                if !checked_files.insert((from_key, group_key.clone())) {
                    continue;
                }
                let candidates = candidates(from, model, &group_key);
                let entry = demands.entry(group_key.clone()).or_insert_with(|| {
                    demand_order.push(group_key);
                    Demand {
                        model: model.to_string(),
                        case_sensitive: inst.case_sensitive,
                        loc: Some(Loc::line(&inst.file, inst.line)),
                        by_file: Vec::new(),
                    }
                });
                entry.by_file.push(candidates);
            }
        }

        // A retry with candidates supersedes the earlier failed hint.
        automatic.retain(|(case, name, _, _)| {
            let key = request_key(name, *case);
            !demands.get(&key).is_some_and(|d| d.by_file.iter().any(|group| !group.is_empty()))
        });
        let mut next = Vec::new();
        let mut approved = HashSet::new();
        let mut reserved: HashMap<String, LibraryDefinition> = HashMap::new();
        for group_key in demand_order {
            attempted.insert(group_key.clone());
            let demand = demands.remove(&group_key).unwrap();
            let model = demand.model;
            let loc = demand.loc;
            let non_empty: Vec<&Vec<LibraryDefinition>> = demand.by_file.iter().filter(|v| !v.is_empty()).collect();
            if non_empty.is_empty() {
                continue;
            }
            // Check whether different files resolved this missing subcircuit to different candidate sets.
            let first_paths: Vec<&str> = non_empty[0].iter().map(|d| d.path.as_str()).collect();
            let differs_across_files = non_empty.iter().skip(1).any(|cands| {
                cands.len() != first_paths.len() || cands.iter().zip(&first_paths).any(|(d, p)| d.path.as_str() != *p)
            });
            if differs_across_files {
                let mut union: Vec<LibraryDefinition> = Vec::new();
                for cands in &non_empty {
                    for d in *cands {
                        if !union.iter().any(|u| u.path == d.path && u.file == d.file && u.line == d.line) {
                            union.push(d.clone());
                        }
                    }
                }
                let names: Vec<_> = union.iter().map(|d| format!("{}:{}", d.source, d.line)).collect();
                let message = format!(
                    "Auto Include: subcircuit {model} resolves to different definitions across per-file PATHs ({}); add an explicit subckt redirect in the manifest",
                    names.join(", ")
                );
                conflicts.push((
                    model,
                    codes::VIEW_AUTOINCLUDE_PATH_CONFLICT,
                    Severity::Error,
                    message,
                    loc,
                    ConflictEvidence::Candidates(demand.case_sensitive, union),
                ));
                path_conflicted.insert(group_key);
                continue;
            }
            let candidates = non_empty[0];
            if candidates.len() > 1 {
                let names: Vec<_> = candidates.iter().map(|d| format!("{}:{}", d.source, d.line)).collect();
                let message = format!(
                    "Auto Include: subcircuit {model} is defined {} times in the Library ({}); enter the instance to choose one, or add an explicit include",
                    candidates.len(),
                    names.join(", ")
                );
                let candidates = ConflictEvidence::Candidates(demand.case_sensitive, candidates.clone());
                conflicts.push((model, codes::VIEW_AUTOINCLUDE_AMBIGUOUS, Severity::Warning, message, loc, candidates));
            } else if let Some(def) = candidates.first() {
                if extra.contains(&def.path) || main_norm == def.path {
                    continue;
                }
                // A library can define thousands of missing masters. Validate its complete
                // definition list once per pass, not once per referenced master (quadratic).
                if approved.contains(&def.path) {
                    approved_for.insert(group_key.clone(), def.path.clone());
                    if def.line == 0 {
                        catalog_chosen
                            .entry(def.path.clone())
                            .or_default()
                            .push((demand.case_sensitive, model.clone()));
                    }
                    automatic.push((demand.case_sensitive, model, def.source.clone(), loc));
                    continue;
                }
                let definitions = definitions(&def.path);
                let mut own: HashMap<String, LibraryDefinition> = HashMap::new();
                // in a netlist whose files are of several formats, a library definition, whose
                // format the index does not keep, clashes with any of the same name in any case:
                // one format or the other may find both, and nothing is to change what a
                // reference finds without saying so
                let key_of = |name: &str| if mixed { name.to_ascii_lowercase() } else { doc.key(name) };
                let mut present = None;
                let conflict = definitions.iter().find(|d| {
                    let key = key_of(&d.name);
                    let other_place = |id: &usize| {
                        let existing = &doc.levels[*id];
                        normalize(&existing.path) != d.file || existing.line != d.line
                    };
                    present = if mixed {
                        doc.subckt_candidates(&d.name, false).into_iter().find(other_place)
                    } else {
                        doc.subckt(&d.name).filter(other_place)
                    };
                    let other = reserved.get(&key).or_else(|| own.get(&key));
                    let duplicate = other.is_some_and(|other| other.file != d.file || other.line != d.line);
                    own.insert(key, (*d).clone());
                    present.is_some() || duplicate
                });
                if let Some(other) = conflict {
                    let blocker = reserved.get(&key_of(&other.name));
                    let blockers = present
                        .map(declaration)
                        .into_iter()
                        .chain(blocker.map(|d| Blocker::Reserved(files.path_key(&normalize(&d.path)))))
                        .collect();
                    let hints = std::iter::once(other).chain(blocker).filter(|d| d.line == 0).map(claim).collect();
                    conflicts.push((
                        model.clone(),
                        codes::VIEW_AUTOINCLUDE_CONFLICT,
                        Severity::Warning,
                        format!(
                            "Auto Include: {} was not included for subcircuit {model} because its definition of {} conflicts with an existing definition",
                            def.source, other.name
                        ),
                        loc,
                        ConflictEvidence::Reservation { request: group_key, blockers, hints },
                    ));
                } else {
                    approved.insert(def.path.clone());
                    approved_for.insert(group_key.clone(), def.path.clone());
                    if def.line == 0 {
                        catalog_chosen
                            .entry(def.path.clone())
                            .or_default()
                            .push((demand.case_sensitive, model.clone()));
                    }
                    automatic.push((demand.case_sensitive, model, def.source.clone(), loc));
                    for d in definitions {
                        reserved.insert(key_of(&d.name), d);
                    }
                    if !next.contains(&def.path) {
                        next.push(def.path.clone());
                    }
                }
            }
        }
        if !next.is_empty() {
            extra.extend(next);
            continue;
        }
        *sink = parsed;
        for (model, code, severity, message, loc, evidence) in conflicts {
            if doc.subckt(&model).is_none() {
                match severity {
                    Severity::Error | Severity::Violation => {
                        sink.error(code, message, loc);
                    }
                    Severity::Warning => {
                        sink.warning(code, message, loc);
                    }
                    Severity::Hint => {
                        sink.hint(code, message, loc);
                    }
                }
                // for a viewer to offer the definitions when the instance is entered
                if let ConflictEvidence::Candidates(case_sensitive, candidates) = evidence {
                    doc.library_candidates.push((model, case_sensitive, candidates));
                }
            }
        }
        for (_, model, file, loc) in automatic {
            let (code, message) = if doc.subckt(&model).is_some() {
                (
                    codes::VIEW_AUTOINCLUDE_ADDED,
                    format!("Subcircuit {model} was not included; found in {file} and added by Auto Include"),
                )
            } else {
                (codes::VIEW_AUTOINCLUDE_UNRESOLVED, format!("Auto Include could not resolve subcircuit {model} from {file}; reload Library to refresh its definitions"))
            };
            let diagnostic = sink.warning(code, message, loc.clone());
            if code == codes::VIEW_AUTOINCLUDE_ADDED {
                // Versions belong to the file/section reading that needed the missing
                // subcircuit, not to the automatically loaded library or the main file.
                let readings: Vec<_> = doc
                    .levels
                    .iter()
                    .flat_map(|data| &data.instances)
                    .filter(|inst| loc.as_ref().is_some_and(|loc| inst.file == loc.file && inst.line == loc.line))
                    .filter_map(|inst| doc.file_level_of(inst))
                    .collect();
                for level in readings {
                    doc.note_diagnostic(
                        diagnostic,
                        &sink.all()[diagnostic.0 as usize],
                        level,
                        rnl_runtime::host::diagnostics::Detail::AutoIncluded {
                            model: model.clone(),
                            file: file.clone(),
                        },
                    );
                }
            }
        }
        return Some(doc);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rnl_runtime::source::Layered;

    fn index(files: &MemoryProvider, paths: &[&str]) -> LibraryIndex {
        let mut index = LibraryIndex::default();
        assert!(index.update(&paths.iter().map(|p| p.to_string()).collect::<Vec<_>>(), files, false).is_empty());
        index
    }

    fn host(files: &dyn Provider, index: &LibraryIndex, enabled: bool, path: &str) -> (HostDocument, Sink) {
        let provider = LibraryProvider { files, index, enabled };
        let mut sink = Sink::new();
        let doc = crate::read_host(path, None, &provider, &mut sink).unwrap();
        (doc, sink)
    }

    #[test]
    fn a_catalog_lookup_folds_only_ascii_and_terminates() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* top\nX1 p n \u{3c9}1\n.end\n")
            .with("/cell.sp", ".subckt \u{3a9}1 p n\n.ends\n");
        let mut index = LibraryIndex::default();
        index.set_catalog(BTreeMap::from([("/cell.sp".into(), vec!["\u{3a9}1".into()])]));
        let check = |index: &LibraryIndex, expected: usize| {
            let provider = LibraryProvider { files: &files, index, enabled: true };
            let set = crate::formats::known_formats(&BTreeMap::new(), &files);
            let main = crate::formats::main_format("/top.sp", &files.read("/top.sp").unwrap(), None, &set, &files);
            let rounds = std::cell::Cell::new(0);
            let doc = resolve("/top.sp", &provider, &[], &mut Sink::new(), |extra, sink| {
                rounds.set(rounds.get() + 1);
                assert!(rounds.get() <= 3, "repeated a withdrawn catalog choice");
                crate::formats::with(main, true, &set, &files, |f| {
                    Reading::read_resolved("/top.sp", &files, sink, f, extra, true)
                })
            })
            .unwrap();
            assert_eq!(rounds.get(), expected);
            assert_eq!(doc.main().instances[0].model.as_deref(), Some("\u{3c9}1"));
            assert!(doc.subckt("\u{3c9}1").is_none());
        };
        check(&index, 1);
        assert_eq!(index.candidates("\u{3a9}1", false).len(), 1);
        assert!(index.candidates("\u{3c9}1", false).is_empty());

        // Even a provider that incorrectly offers the uppercase name for
        // the lowercase request gets only one attempt at that source.
        let wrong = index.candidates("\u{3a9}1", false);
        Arc::make_mut(&mut index.names).insert("\u{3c9}1".into(), wrong);
        check(&index, 3);
        index.update(&["/cell.sp".into()], &files, true);
        check(&index, 1);
    }

    #[test]
    fn opt_in_preserves_source_text_lines_and_resolves_recursive_dependencies() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a 0 cell\n.end\n")
            .with("/lib/cell.inc", ".subckt cell p n\nX2 p n leaf\n.ends\n")
            .with("/lib/leaf.inc", ".subckt leaf p n\nR1 p n 1k\n.ends\n");
        let index = index(&files, &["/lib/cell.inc", "/lib/leaf.inc"]);
        let (off, warnings) = host(&files, &index, false, "/top.sp");
        assert!(off.subckt("cell").is_none());
        assert!(warnings.all().is_empty());
        let (doc, sink) = host(&files, &index, true, "/top.sp");
        assert!(doc.subckt("cell").is_some() && doc.subckt("leaf").is_some());
        assert_eq!(doc.main().instances[0].line, 2);
        assert_eq!(doc.sources[0].1, files.read("/top.sp").unwrap());
        assert_eq!(sink.all().iter().filter(|d| d.message.contains("added by Auto Include")).count(), 2);
        assert!(sink.all().iter().all(|d| d.severity == rnl_runtime::diag::Severity::Warning));
    }

    #[test]
    fn conflicts_are_not_arbitrarily_selected_and_explicit_include_wins() {
        let mut files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a 0 CELL\n")
            .with("/a.inc", ".subckt cell p n\n.ends\n")
            .with("/b.inc", ".subckt CELL p n\n.ends\n");
        let index = index(&files, &["/a.inc", "/b.inc"]);
        let (doc, sink) = host(&files, &index, true, "/top.sp");
        assert!(doc.subckt("cell").is_none());
        assert!(sink.all().iter().any(|d| d.message
            == "Auto Include: subcircuit CELL is defined 2 times in the Library (/a.inc:1, /b.inc:1); enter the instance to choose one, or add an explicit include"));
        let (model, case_sensitive, candidates) = &doc.library_candidates[0];
        assert_eq!((model.as_str(), *case_sensitive, candidates.len()), ("CELL", false, 2));
        files.insert("/top.sp", "* title\n.include \"/a.inc\"\nX1 a 0 CELL\n");
        let (doc, sink) = host(&files, &index, true, "/top.sp");
        assert!(doc.subckt("cell").is_some());
        assert!(!sink.all().iter().any(|d| d.message.contains("Auto Include")));
    }

    #[test]
    fn an_instance_of_a_subcircuit_defined_twice_offers_both_definitions() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a 0 CELL\nX2 a 0 cell\nX3 a 0 other\n.end\n")
            .with("/a.inc", "* a\n.subckt cell p n\n.ends\n")
            .with("/lib/b.lib", ".include \"/lib/b.inc\"\n")
            .with("/lib/b.inc", ".subckt CELL p n\n.ends\n");
        let index = index(&files, &["/a.inc", "/lib/b.lib"]);
        let provider = LibraryProvider { files: &files, index: &index, enabled: true };
        let d = crate::build("/top.sp", &provider, &crate::BuildOptions::default()).unwrap();
        let children = &d.levels[0].children;
        assert_eq!(children.len(), 3);
        let offered: Vec<(&str, &str, u32)> =
            children[0].candidates.iter().map(|c| (c.path.as_str(), c.file.as_str(), c.line)).collect();
        // the defining file itself is what is included, when it can be included on its own
        assert_eq!(offered, [("/a.inc", "/a.inc", 2), ("/lib/b.inc", "/lib/b.inc", 1)]);
        assert_eq!(children[0].level, None);
        // every instance of it, as SPICE compares names, and none of a subcircuit found nowhere
        assert_eq!(children[1].candidates, children[0].candidates);
        assert!(children[2].candidates.is_empty());
        let json = serde_json::to_value(&children[2]).unwrap();
        assert!(json.get("candidates").is_none());
        assert_eq!(d.diagnostics.iter().filter(|x| x.message.contains("is defined 2 times in the Library")).count(), 1);
    }

    #[test]
    fn same_file_duplicate_and_collateral_redefinition_are_conflicts() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\n.subckt known p n\n.ends\nX1 a 0 cell\n")
            .with("/dup.inc", ".subckt duplicate p n\n.ends\n.subckt duplicate p n\n.ends\n")
            .with("/cell.inc", ".subckt cell p n\n.ends\n.subckt known p n\n.ends\n");
        let index = index(&files, &["/dup.inc", "/cell.inc"]);
        assert_eq!(index.candidates("duplicate", false).len(), 2);
        let (doc, sink) = host(&files, &index, true, "/top.sp");
        assert!(doc.subckt("cell").is_none());
        assert!(sink.all().iter().any(|d| d.message.contains("known conflicts")));
    }

    #[test]
    fn spectre_is_case_sensitive_and_auto_imported_model_cards_are_resolved() {
        let files = MemoryProvider::new()
            .with("/top.scs", "simulator lang=spectre\nX1 (a 0) Cell\n")
            .with(
                "/cell.scs",
                "simulator lang=spectre\nmodel nch bsim4 type=n\nsubckt Cell (p n)\nM1 (p p n n) nch\nends Cell\n",
            )
            .with("/other.scs", "subckt cell (p n)\nends cell\n");
        let index = index(&files, &["/cell.scs", "/other.scs"]);
        let (doc, sink) = host(&files, &index, true, "/top.scs");
        let cell = &doc.levels[doc.subckt("Cell").unwrap()];
        assert_eq!(cell.instances[0].mtype.as_deref(), Some("nmos"));
        assert!(doc.subckt("cell").is_none());
        assert_eq!(sink.all().len(), 1);
    }

    #[test]
    fn reload_exclusion_and_failed_reads_remove_stale_definitions_and_read_packages() {
        let mut files =
            MemoryProvider::new().with("/cell.inc", ".subckt old p n\n.ends\n").with("/pack.rnl", "package");
        let mut index = index(&files, &["/cell.inc", "/pack.rnl"]);
        files.insert("/cell.inc", ".subckt new p n\n.ends\n");
        let paths = vec!["/cell.inc".to_string(), "/pack.rnl".to_string()];
        index.update(&paths, &files, false);
        assert_eq!(index.candidates("old", false).len(), 1);
        index.update(&paths, &files, true);
        assert!(index.candidates("old", false).is_empty());
        assert_eq!(index.candidates("new", false).len(), 1);
        files.files.remove("/cell.inc");
        files.files.remove("/pack.rnl");
        assert_eq!(index.update(&paths, &files, true).len(), 2);
        assert!(index.candidates("new", false).is_empty());
        files.insert("/cell.inc", ".subckt fresh p n\n.ends\n");
        index.update(&paths, &files, false);
        index.update(&[], &files, false);
        assert!(index.candidates("fresh", false).is_empty());
    }

    #[test]
    fn a_fingerprint_tells_texts_of_the_same_length_apart() {
        let text = ".subckt old p n
.ends
";
        let copy: String = text.chars().collect();
        assert_eq!(fingerprint(text), fingerprint(&copy));
        assert_ne!(
            fingerprint(text),
            fingerprint(
                ".subckt new p n
.ends
"
            )
        );
        assert_ne!(fingerprint(text), fingerprint(&format!("{text} ")));
        assert_eq!(fingerprint(text).len, text.len());
    }

    #[test]
    fn applied_library_edits_reindex_only_the_document_overlay() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a 0 new\n")
            .with("/cell.inc", ".subckt old p n\n.ends\n");
        let index = index(&files, &["/cell.inc"]);
        let edits = MemoryProvider::new().with("/cell.inc", ".subckt new p n\n.ends\n");
        let layered = Layered { layers: vec![&edits, &files] };
        let changed = index.with_edits(&edits, &layered);
        let (doc, _) = host(&layered, &changed, true, "/top.sp");
        assert!(doc.subckt("new").is_some());
        assert!(index.candidates("new", false).is_empty());
    }

    #[test]
    fn included_definition_is_not_a_conflict_when_reached_through_two_library_files() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a 0 cell\n")
            .with("/first.inc", ".include \"child.inc\"\n")
            .with("/second.inc", ".include \"child.inc\"\n")
            .with("/child.inc", ".subckt cell p n\n.ends\n");
        let index = index(&files, &["/first.inc", "/second.inc", "/child.inc"]);
        let defs = index.candidates("cell", false);
        assert_eq!(defs.len(), 1);
        assert_eq!(defs[0].path, "/child.inc");
        assert!(host(&files, &index, true, "/top.sp").0.subckt("cell").is_some());
    }

    #[test]
    fn nested_definition_imports_its_own_file_not_the_testbench_that_includes_the_entry() {
        for spectre in [false, true] {
            let (top, tb, child, leaf, ext) = if spectre {
                (
                    "simulator lang=spectre\nsubckt top (a b)\nX1 (a b) cell\nends top\n",
                    "include \"top.scs\"\ninclude \"cells/cell.scs\"\nXtb (a b) top\n",
                    "include \"leaf.scs\"\nsubckt cell (p n)\nX2 (p n) leaf\nends cell\n",
                    "subckt leaf (p n)\nends leaf\n",
                    "scs",
                )
            } else {
                (
                    "* title\n.subckt top a b\nX1 a b cell\n.ends\n",
                    ".include top.sp\n.include cells/cell.sp\nXtb a b top\n",
                    ".include leaf.sp\n.subckt cell p n\nX2 p n leaf\n.ends\n",
                    ".subckt leaf p n\n.ends\n",
                    "sp",
                )
            };
            let top_path = format!("/top.{ext}");
            let tb_path = format!("/tb.{ext}");
            let child_path = format!("/cells/cell.{ext}");
            let leaf_path = format!("/cells/leaf.{ext}");
            let files = MemoryProvider::new()
                .with(&top_path, top)
                .with(&tb_path, tb)
                .with(&child_path, child)
                .with(&leaf_path, leaf);
            // PATH exposes only the two root files; the cell is discovered through the TB.
            let index = index(&files, &[&top_path, &tb_path]);
            let defs = index.candidates("cell", spectre);
            assert_eq!(defs.len(), 1);
            assert_eq!(defs[0].path, child_path);
            assert_eq!(index.definitions(&child_path).len(), 2);
            let (doc, sink) = host(&files, &index, true, &top_path);
            assert!(doc.subckt("cell").is_some() && doc.subckt("leaf").is_some());
            assert!(doc.sources.iter().all(|(path, _)| !path.ends_with(&format!("tb.{ext}"))));
            assert!(sink.all().iter().all(|d| d.severity == rnl_runtime::diag::Severity::Warning), "{:?}", sink.all());
            assert_eq!(sink.all().len(), 1);
            assert!(host(&files, &index, false, &top_path).0.subckt("cell").is_none());
        }
    }

    #[test]
    fn nested_import_checks_collateral_conflicts_in_its_own_include_tree() {
        let files = MemoryProvider::new()
            .with("/top.sp", "* title\n.subckt known p n\n.ends\nX1 a 0 cell\n")
            .with("/tb.sp", ".include cells/cell.sp\n")
            .with("/cells/cell.sp", ".include other.sp\n.subckt cell p n\n.ends\n")
            .with("/cells/other.sp", ".subckt known p n\n.ends\n");
        let index = index(&files, &["/tb.sp"]);
        let (doc, sink) = host(&files, &index, true, "/top.sp");
        assert!(doc.subckt("cell").is_none());
        assert!(sink.all().iter().any(|d| d.message.contains("known conflicts")));
    }

    #[test]
    fn a_section_only_definition_keeps_its_selecting_wrapper() {
        for spectre in [false, true] {
            let (top, wrapper, sections, ext) = if spectre {
                ("simulator lang=spectre\nX1 (a b) cell\n",
                 "include \"cells.scs\" section=tt\n",
                 "library cells\nsection tt\nsubckt cell (p n)\nends cell\nendsection tt\nsection ff\nsubckt hidden (p n)\nends hidden\nendsection ff\nendlibrary cells\n", "scs")
            } else {
                (
                    "* title\nX1 a b cell\n",
                    ".lib cells.sp tt\n",
                    ".lib tt\n.subckt cell p n\n.ends\n.endl tt\n.lib ff\n.subckt hidden p n\n.ends\n.endl ff\n",
                    "sp",
                )
            };
            let top_path = format!("/top.{ext}");
            let wrapper_path = format!("/wrapper.{ext}");
            let files = MemoryProvider::new()
                .with(&top_path, top)
                .with(&wrapper_path, wrapper)
                .with(&format!("/cells.{ext}"), sections);
            let index = index(&files, &[&wrapper_path]);
            assert_eq!(index.candidates("cell", spectre)[0].path, wrapper_path);
            assert!(index.candidates("hidden", spectre).is_empty());
            let (doc, sink) = host(&files, &index, true, &top_path);
            assert!(doc.subckt("cell").is_some());
            assert!(doc.subckt("hidden").is_none());
            assert!(sink.all().iter().all(|d| d.severity == rnl_runtime::diag::Severity::Warning), "{:?}", sink.all());
        }
    }

    #[test]
    fn a_definition_included_by_a_selected_section_keeps_its_model_context() {
        for spectre in [false, true] {
            let (top, wrapper, sections, cell, ext) = if spectre {
                ("simulator lang=spectre\nX1 (a b) cell\n", "include \"corners.scs\" section=tt\n",
                 "library corners\nsection tt\nmodel nch bsim4 type=n\ninclude \"cell.scs\"\nendsection tt\nendlibrary corners\n",
                 "subckt cell (p n)\nM1 (p p n n) nch\nends cell\n", "scs")
            } else {
                (
                    "* title\nX1 a b cell\n",
                    ".lib corners.sp tt\n",
                    ".lib tt\n.model nch nmos\n.include cell.sp\n.endl tt\n",
                    ".subckt cell p n\nM1 p p n n nch\n.ends\n",
                    "sp",
                )
            };
            let top_path = format!("/top.{ext}");
            let wrapper_path = format!("/wrapper.{ext}");
            let files = MemoryProvider::new()
                .with(&top_path, top)
                .with(&wrapper_path, wrapper)
                .with(&format!("/corners.{ext}"), sections)
                .with(&format!("/cell.{ext}"), cell);
            let index = index(&files, &[&wrapper_path]);
            assert_eq!(index.candidates("cell", spectre)[0].path, wrapper_path);
            let (doc, _) = host(&files, &index, true, &top_path);
            let cell = &doc.levels[doc.subckt("cell").unwrap()];
            assert_eq!(cell.instances[0].mtype.as_deref(), Some("nmos"));
        }
    }

    #[test]
    fn nested_import_cache_tracks_edits_refresh_reload_and_library_removal() {
        let mut files = MemoryProvider::new()
            .with("/top.sp", "* title\nX1 a b cell\n")
            .with("/tb.sp", ".include cells/cell.sp\n")
            .with("/cells/cell.sp", ".subckt cell p n\n.ends\n");
        let mut index = index(&files, &["/tb.sp"]);
        let edits = MemoryProvider::new().with("/cells/cell.sp", ".subckt edited p n\n.ends\n");
        let layered = Layered { layers: vec![&edits, &files] };
        let overlay = index.with_edits(&edits, &layered);
        assert!(overlay.candidates("cell", false).is_empty());
        assert_eq!(overlay.candidates("edited", false)[0].path, "/cells/cell.sp");
        assert_eq!(overlay.definitions("/cells/cell.sp")[0].name, "edited");
        assert_eq!(index.candidates("cell", false).len(), 1);
        files.insert("/cells/cell.sp", ".subckt refreshed p n\n.ends\n");
        index.invalidate(&["/cells/cell.sp".into()]);
        index.update(&["/tb.sp".into()], &files, false);
        assert_eq!(index.candidates("refreshed", false)[0].path, "/cells/cell.sp");
        assert_eq!(index.definitions("/cells/cell.sp")[0].name, "refreshed");
        files.files.remove("/cells/cell.sp");
        index.update(&["/tb.sp".into()], &files, true);
        assert!(index.candidates("refreshed", false).is_empty());
        assert!(index.definitions("/cells/cell.sp").is_empty());
        files.insert("/cells/cell.sp", ".subckt restored p n\n.ends\n");
        index.update(&["/tb.sp".into()], &files, true);
        assert_eq!(index.candidates("restored", false).len(), 1);
        index.update(&[], &files, false);
        assert!(index.candidates("restored", false).is_empty());
        assert!(index.imports.is_empty());
    }

    #[test]
    fn many_missing_masters_validate_their_library_only_once() {
        use std::cell::Cell;
        struct Count<'a> {
            files: &'a MemoryProvider,
            index: &'a LibraryIndex,
            validations: Cell<usize>,
        }
        impl LibraryLookup for Count<'_> {
            fn candidates(&self, name: &str, sensitive: bool) -> Vec<LibraryDefinition> {
                self.index.candidates(name, sensitive)
            }
            fn definitions(&self, path: &str) -> Vec<LibraryDefinition> {
                self.validations.set(self.validations.get() + 1);
                self.index.definitions(path)
            }
        }
        impl Provider for Count<'_> {
            fn read(&self, path: &str) -> Option<String> {
                self.files.read(path)
            }
            fn auto_include(&self) -> Option<&dyn LibraryLookup> {
                Some(self)
            }
        }
        let mut top = "* top\n".to_string();
        let mut lib = String::new();
        for i in 0..200 {
            top.push_str(&format!("X{i} a 0 cell{i}\n"));
            lib.push_str(&format!(".subckt cell{i} p n\nR1 p n 1k\n.ends\n"));
        }
        let files = MemoryProvider::new().with("/top.sp", &top).with("/cells.inc", &lib);
        let index = index(&files, &["/cells.inc"]);
        let count = Count { files: &files, index: &index, validations: Cell::new(0) };
        let mut sink = Sink::new();
        let doc = crate::read_host("/top.sp", None, &count, &mut sink).unwrap();
        assert_eq!(doc.subckts.len(), 200);
        assert_eq!(count.validations.get(), 1);
        assert_eq!(sink.all().iter().filter(|d| d.message.contains("added by Auto Include")).count(), 200);
    }

    #[test]
    fn repeated_auto_include_uses_the_index_without_reading_unrelated_library_files() {
        use std::cell::RefCell;
        struct Count {
            files: MemoryProvider,
            reads: RefCell<HashMap<String, usize>>,
        }
        impl Provider for Count {
            fn read(&self, p: &str) -> Option<String> {
                *self.reads.borrow_mut().entry(p.to_string()).or_default() += 1;
                self.files.read(p)
            }
        }
        let files = Count {
            files: MemoryProvider::new()
                .with("/top.sp", "* title\nX1 a 0 cell\n")
                .with("/cell.inc", ".subckt cell p n\n.ends\n")
                .with("/unrelated.inc", ".subckt unused p n\n.ends\n"),
            reads: RefCell::default(),
        };
        let mut index = LibraryIndex::default();
        let paths = vec!["/cell.inc".to_string(), "/unrelated.inc".to_string()];
        index.update(&paths, &files, false);
        files.reads.borrow_mut().clear();
        for _ in 0..3 {
            index.update(&paths, &files, false);
            assert!(host(&files, &index, true, "/top.sp").0.subckt("cell").is_some());
        }
        assert!(!files.reads.borrow().contains_key("/unrelated.inc"));
    }
}
