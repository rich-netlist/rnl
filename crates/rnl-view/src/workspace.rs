//! The files a frontend holds for a build or a solve, and how they are searched: one reading of a
//! request's `files`, `pool`, `package_dirs`, `search_paths` and Auto Include, which the WebAssembly
//! core's builds, its solver module, the local viewer's solves and `rnl preview --request` share, so
//! that a solve finds what the build it follows found.
//!
//! The files are searched as the desktop viewer searches its own ([`crate::LibraryProvider`] over
//! the Library's files and the PATH folders): the pool first, every file of it alike; then the
//! package directories and the search paths in order ([`MemoryProvider`]); with Auto Include, the
//! subcircuits the pool's files define, from an index of them ([`LibraryIndex`]).

use std::collections::{BTreeMap, HashSet};

use rnl_manifest::{normalize_include_key, IncludeRule, PackageRule, PathUsage};
use rnl_runtime::source::{
    join, normalize, prefer_filename, relative_to, version_directory, FilePool, LibraryDefinition, LibraryLookup,
    MemoryProvider, Provider, RedirectedInclude,
};
use serde::Deserialize;

use crate::LibraryIndex;

/// One search path entry in a build or solve request (`file_paths` or `scope_paths`).
#[derive(Deserialize, serde::Serialize, Debug, Clone, PartialEq, Eq)]
pub struct RequestPathEntry {
    /// Directory path to search.
    pub path: String,
    /// Whether subdirectories are searched recursively.
    #[serde(default)]
    pub subfolders: bool,
    /// Which lookup kinds this path participates in (defaults to include, package, and autoInclude).
    #[serde(rename = "for", default = "default_path_usages")]
    pub for_usages: Vec<PathUsage>,
}

fn default_path_usages() -> Vec<PathUsage> {
    PathUsage::ALL.to_vec()
}

impl RequestPathEntry {
    pub fn new(path: impl Into<String>) -> Self {
        RequestPathEntry { path: path.into(), subfolders: false, for_usages: default_path_usages() }
    }

    pub fn supports(&self, usage: PathUsage) -> bool {
        self.for_usages.contains(&usage)
    }
}

impl From<rnl_manifest::PathEntry> for RequestPathEntry {
    fn from(e: rnl_manifest::PathEntry) -> Self {
        RequestPathEntry { path: e.anchored.unwrap_or(e.path), subfolders: e.subfolders, for_usages: e.for_usages }
    }
}

/// One candidate target of a multi-version [`RequestBinding`].
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
pub struct RequestBindingCandidate {
    pub entry: String,
    pub definition: String,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub label: Option<String>,
}

impl From<RequestBindingCandidate> for rnl_runtime::host::BindingCandidate {
    fn from(c: RequestBindingCandidate) -> rnl_runtime::host::BindingCandidate {
        rnl_runtime::host::BindingCandidate {
            entry: c.entry,
            definition: c.definition,
            symbol: c.symbol,
            label: c.label,
        }
    }
}

/// A binding of a name to a subcircuit of another file, as a build or a solve request gives it
/// ([`rnl_runtime::host::Binding`]): `bindings` of the WebAssembly core's build request, of its
/// solver module's request and of `rnl preview --request`.
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
pub struct RequestBinding {
    /// The name as the instances write it.
    pub name: String,
    /// Optional source file path this binding applies to; omitted for document-wide bindings
    /// (Format 2 unit-level `uses` and scope-level `redirects.subckt`).
    #[serde(default)]
    pub from: Option<String>,
    /// The file that defines the subcircuit, among the paths of the request's files.
    pub entry: String,
    /// The subcircuit of `entry` that `name` stands for.
    pub definition: String,
    /// The package file the bound instances are drawn with; not read yet.
    #[serde(default)]
    pub symbol: Option<String>,
    /// Optional display label for the primary target.
    #[serde(default)]
    pub label: Option<String>,
    /// Ordered multi-version candidates when a subcircuit redirect lists more than one target.
    #[serde(default)]
    pub candidates: Vec<RequestBindingCandidate>,
}

impl From<RequestBinding> for rnl_runtime::host::Binding {
    fn from(b: RequestBinding) -> rnl_runtime::host::Binding {
        rnl_runtime::host::Binding {
            name: b.name,
            from: b.from,
            entry: b.entry,
            definition: b.definition,
            symbol: b.symbol,
            label: b.label,
            candidates: b.candidates.into_iter().map(Into::into).collect(),
        }
    }
}

/// Unified serializable build/solve context shared across WASM, Local, Desktop, and CLI frontends.
pub type BuildContext = RequestFiles;

/// The files and contextual resolution rules of a build or a solve, as a request gives them.
/// Its fields are those of the WebAssembly core's build request, extended with Format 3
/// per-file and scope-level resolution rules (all optional for full backward compatibility).
#[derive(Deserialize, Default, Debug, Clone, PartialEq)]
pub struct RequestFiles {
    /// The texts by path, the entry's among them.
    #[serde(default)]
    pub files: BTreeMap<String, String>,
    /// Paths whose explicit rnl format also registers a package. Omitted means all such paths,
    /// empty means none. Normal package searches in the pool and directories are independent.
    #[serde(default)]
    pub registered_packages: Option<Vec<String>>,
    /// The paths, among those of `files`, of the Library's files: searched first, for packages by
    /// name and for bare includes, and indexed for Auto Include.
    #[serde(default)]
    pub pool: Vec<String>,
    /// The directories, among the paths of `files`, whose packages are found by name, in order,
    /// after the pool: in each, `NAME.rnl` first.
    #[serde(default)]
    pub package_dirs: Vec<String>,
    /// The directories, among the paths of `files`, searched in order for a bare include name that
    /// is not beside the file that includes it, after the pool: `DIR/NAME` in each.
    #[serde(default)]
    pub search_paths: Vec<String>,
    /// Whether a subcircuit that no file read defines is taken from the pool's files that define
    /// it (Auto Include).
    #[serde(default)]
    pub auto_include: bool,
    /// The start of the pool's paths that the index leaves out, so that it names each file as the
    /// Library does: a page that holds the pool's files under `/<pool>` keeps them apart from the
    /// files it opened.
    #[serde(default)]
    pub library_prefix: String,
    /// Texts applied over the pool's files that the index reads, by path without the prefix.
    #[serde(default)]
    pub library_edits: BTreeMap<String, String>,
    /// Per-file base directories for relative includes and `path=` packages (`from -> base_dir`).
    #[serde(default)]
    pub base_dirs: BTreeMap<String, String>,
    /// Per-file PATH entries searched before scope paths and pool (`from -> paths`).
    #[serde(default)]
    pub file_paths: BTreeMap<String, Vec<RequestPathEntry>>,
    /// Scope-level PATH entries with `subfolders` and `for` usage filters.
    #[serde(default)]
    pub scope_paths: Vec<RequestPathEntry>,
    /// Explicit include redirects keyed by source file path (`""` for scope-level fallback),
    /// then by normalized include target key.
    #[serde(default)]
    pub include_redirects: BTreeMap<String, BTreeMap<String, IncludeRule>>,
    /// Explicit package redirects keyed by source file path (`""` for scope-level fallback),
    /// then by package name.
    #[serde(default)]
    pub package_redirects: BTreeMap<String, BTreeMap<String, PackageRule>>,
    /// Manifest metadata catalog (`logical_path -> declared subcircuit definitions`).
    /// Parsed file text always overrides catalog hints once present in `files`.
    #[serde(default)]
    pub catalog: BTreeMap<String, Vec<String>>,
}

impl RequestFiles {
    /// The provider a build or a solve of the workspace reads, with the formats set for files by
    /// path (those of a build's options). Auto Include's index is made anew; it reads the pool's
    /// files only when Auto Include is on.
    pub fn open(self, formats: &BTreeMap<String, String>) -> Opened {
        self.open_with(formats, None)
    }

    /// [`RequestFiles::open`] with the index a frontend keeps from one build to the next, brought up to
    /// date with the pool and resolution rules. Unsaved library edits apply to this reading only.
    pub fn open_kept(self, formats: &BTreeMap<String, String>, index: &mut LibraryIndex) -> Opened {
        if self.library_edits.is_empty() {
            return self.open_with(formats, Some(index));
        }
        // The supplied files already contain the edits. Even a full reload under new rules
        // must leave both the retained definitions and their rules fingerprint untouched.
        let mut draft = self.auto_include.then(|| index.clone());
        self.open_with(formats, draft.as_mut())
    }

    fn rules_fingerprint(&self) -> crate::library::Fingerprint {
        let rules = (
            &self.library_prefix,
            &self.pool,
            &self.package_dirs,
            &self.search_paths,
            &self.registered_packages,
            &self.base_dirs,
            &self.file_paths,
            &self.scope_paths,
            &self.include_redirects,
            &self.package_redirects,
            &self.catalog,
        );
        crate::library::fingerprint(&serde_json::to_string(&rules).expect("workspace rules have string keys"))
    }

    #[inline(never)]
    fn open_with(self, formats: &BTreeMap<String, String>, kept: Option<&mut LibraryIndex>) -> Opened {
        // Only a retained index can have entries built under different rules. Formats already
        // have dependency-aware invalidation and unsaved edits apply to a copy below.
        let rules = kept.as_ref().map(|_| self.rules_fingerprint());
        let files: BTreeMap<String, String> = self.files.into_iter().map(|(p, t)| (normalize(&p), t)).collect();
        let pool: Vec<String> = self.pool.iter().map(|p| normalize(p)).collect();
        let prefix = self.library_prefix;
        let base_dirs: BTreeMap<String, String> =
            self.base_dirs.into_iter().map(|(k, v)| (normalize(&k), normalize(&v))).collect();
        let normalize_paths = |entries: Vec<RequestPathEntry>| -> Vec<RequestPathEntry> {
            entries
                .into_iter()
                .map(|e| RequestPathEntry {
                    path: normalize(&e.path.replace('\\', "/")),
                    subfolders: e.subfolders,
                    for_usages: e.for_usages,
                })
                .collect()
        };
        let file_paths: BTreeMap<String, Vec<RequestPathEntry>> =
            self.file_paths.into_iter().map(|(k, v)| (normalize(&k), normalize_paths(v))).collect();
        let scope_paths = normalize_paths(self.scope_paths);
        let include_redirects: BTreeMap<String, BTreeMap<String, IncludeRule>> = self
            .include_redirects
            .into_iter()
            .map(|(from, rules)| {
                let from_key = if from.is_empty() { String::new() } else { normalize(&from) };
                let norm_rules = rules.into_iter().map(|(k, r)| (normalize_include_key(&k), r)).collect();
                (from_key, norm_rules)
            })
            .collect();
        let package_redirects: BTreeMap<String, BTreeMap<String, PackageRule>> = self
            .package_redirects
            .into_iter()
            .map(|(from, rules)| {
                let from_key = if from.is_empty() { String::new() } else { normalize(&from) };
                (from_key, rules)
            })
            .collect();
        let catalog: BTreeMap<String, Vec<String>> =
            self.catalog.into_iter().map(|(k, v)| (normalize(&k), v)).collect();

        let scope_subckt_paths: Vec<RequestPathEntry> =
            scope_paths.iter().filter(|e| e.supports(PathUsage::AutoInclude)).cloned().collect();
        let file_subckt_paths: BTreeMap<String, Vec<RequestPathEntry>> = file_paths
            .iter()
            .filter_map(|(from, list)| {
                let filtered: Vec<RequestPathEntry> =
                    list.iter().filter(|e| e.supports(PathUsage::AutoInclude)).cloned().collect();
                (!filtered.is_empty()).then(|| (from.clone(), filtered))
            })
            .collect();

        // Collect all files to index: pool files, files under scope/per-file subckt PATHs, and
        // any catalog files whose texts are already loaded in `files` (so real text overrides catalog).
        let mut to_index: Vec<String> = pool.clone();
        let mut seen_index: HashSet<String> = to_index.iter().cloned().collect();
        for file_path in files.keys() {
            if seen_index.contains(file_path) {
                continue;
            }
            let in_scope = scope_subckt_paths.iter().any(|e| path_in_dir(file_path, &e.path, e.subfolders));
            let in_file = file_subckt_paths.values().flatten().any(|e| path_in_dir(file_path, &e.path, e.subfolders));
            let in_catalog = catalog.contains_key(file_path);
            if in_scope || in_file || in_catalog {
                seen_index.insert(file_path.clone());
                to_index.push(file_path.clone());
            }
        }
        let mut pool_or_catalog: HashSet<String> = pool.iter().cloned().collect();
        pool_or_catalog.extend(catalog.keys().cloned());

        let mem = MemoryProvider { files, package_dirs: self.package_dirs, search_paths: self.search_paths };
        let inner = Box::new(ContextProvider {
            files: mem,
            registered_packages: self.registered_packages.map(|paths| paths.iter().map(|p| normalize(p)).collect()),
            pool,
            base_dirs,
            file_paths,
            scope_paths,
            include_redirects,
            package_redirects,
        });

        let mut fresh: Option<Box<LibraryIndex>> = None;
        let index = match kept {
            Some(index) => Some(index),
            None => self.auto_include.then(|| fresh.insert(Box::new(LibraryIndex::default())).as_mut()),
        };
        let lookup = index.map(|index| {
            // the index reads the pool by the paths without the prefix, as the formats set for them name them
            let canonical: Vec<String> =
                to_index.iter().map(|p| p.strip_prefix(&prefix).unwrap_or(p).to_string()).collect();
            // The workspace already searches the pool after file-specific paths. Index roots
            // also include catalog and PATH entries, which must not become extra pool members.
            let read = Prefixed { files: inner.as_ref(), prefix: &prefix };
            let set =
                formats.iter().map(|(p, f)| (p.strip_prefix(prefix.as_str()).unwrap_or(p).to_string(), f.clone()));
            index.set_formats(set.collect());
            let index_catalog = catalog
                .iter()
                .map(|(p, defs)| (p.strip_prefix(prefix.as_str()).unwrap_or(p).to_string(), defs.clone()))
                .collect();
            index.set_catalog(index_catalog);
            index.update_with_rules(&canonical, &read, false, rules);
            // with Auto Include off nothing reads the index: the edits are not applied to a copy of it
            self.auto_include.then(|| {
                let edits = self.library_edits.iter().map(|(p, t)| (normalize(p), t.clone())).collect();
                index.with_edits(&MemoryProvider { files: edits, ..MemoryProvider::default() }, &read)
            })
        });
        let lookup = lookup.flatten().map(|index| {
            Box::new(Namespaced { index, prefix, scope_subckt_paths, file_subckt_paths, pool_or_catalog })
        });
        Opened { inner, lookup }
    }
}

struct ContextProvider {
    registered_packages: Option<HashSet<String>>,
    files: MemoryProvider,
    pool: Vec<String>,
    base_dirs: BTreeMap<String, String>,
    file_paths: BTreeMap<String, Vec<RequestPathEntry>>,
    scope_paths: Vec<RequestPathEntry>,
    include_redirects: BTreeMap<String, BTreeMap<String, IncludeRule>>,
    package_redirects: BTreeMap<String, BTreeMap<String, PackageRule>>,
}

impl ContextProvider {
    fn include_candidates_in(&self, entries: &[RequestPathEntry], name: &str, out: &mut Vec<String>) {
        for entry in entries {
            if !entry.supports(PathUsage::Include) {
                continue;
            }
            let direct = join(&entry.path, name);
            if !out.contains(&direct) {
                out.push(direct);
            }
            if entry.subfolders {
                for f in self.files.files.keys() {
                    if path_in_dir(f, &entry.path, true) && f.rsplit('/').next() == Some(name) && !out.contains(f) {
                        out.push(f.clone());
                    }
                }
            }
        }
    }

    fn package_candidates_in(&self, entries: &[RequestPathEntry], name: &str, out: &mut Vec<String>) {
        for entry in entries {
            if !entry.supports(PathUsage::Package) {
                continue;
            }
            let mut group: Vec<String> = self
                .files
                .files
                .keys()
                .filter(|f| package_in_path_entry(f, &entry.path, entry.subfolders))
                .cloned()
                .collect();
            prefer_filename(&mut group, name);
            let direct = join(&entry.path, &format!("{name}.rnl"));
            group.sort_by_key(|p| p != &direct);
            for p in group {
                if !out.contains(&p) {
                    out.push(p);
                }
            }
        }
    }
}

impl Provider for ContextProvider {
    fn registers_package(&self, path: &str) -> bool {
        self.registered_packages.as_ref().is_none_or(|paths| paths.contains(&normalize(path)))
    }
    fn read(&self, path: &str) -> Option<String> {
        self.files.read(path)
    }
    fn too_large(&self, path: &str) -> bool {
        self.files.too_large(path)
    }
    fn package_files(&self) -> Vec<String> {
        let mut out = FilePool { files: &MemoryProvider::default(), paths: &self.pool }.package_files();
        self.package_candidates_in(&self.scope_paths, "", &mut out);
        for p in self.files.package_files() {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }

    fn package_candidates(&self, name: &str) -> Vec<String> {
        let mut out = FilePool { files: &MemoryProvider::default(), paths: &self.pool }.package_candidates(name);
        self.package_candidates_in(&self.scope_paths, name, &mut out);
        for p in self.files.package_candidates(name) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
    fn include_candidates(&self, name: &str) -> Vec<String> {
        let mut out = FilePool { files: &MemoryProvider::default(), paths: &self.pool }.include_candidates(name);
        self.include_candidates_in(&self.scope_paths, name, &mut out);
        for p in self.files.include_candidates(name) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
    fn base_dir(&self, from: &str) -> Option<String> {
        self.base_dirs.get(&normalize(from)).cloned()
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        let from_norm = normalize(from);
        let key = normalize_include_key(target);
        let hit =
            self.include_redirects.get(&from_norm).and_then(|rules| match_include_rule(rules, &key, section)).or_else(
                || self.include_redirects.get("").and_then(|rules| match_include_rule(rules, &key, section)),
            )?;
        Some(RedirectedInclude { path: normalize(&hit.to.replace('\\', "/")), section: hit.section.clone() })
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let from_norm = normalize(from);
        let mut out = Vec::new();
        if let Some(entries) = self.file_paths.get(&from_norm) {
            self.include_candidates_in(entries, name, &mut out);
        }
        for p in self.include_candidates(name) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        let from_norm = normalize(from);
        let hit =
            self.package_redirects.get(&from_norm).and_then(|rules| match_package_rule(rules, name, version)).or_else(
                || self.package_redirects.get("").and_then(|rules| match_package_rule(rules, name, version)),
            )?;
        Some(normalize(&hit.replace('\\', "/")))
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let from_norm = normalize(from);
        let mut out = Vec::new();
        if let Some(entries) = self.file_paths.get(&from_norm) {
            self.package_candidates_in(entries, name, &mut out);
        }
        for p in self.package_candidates(name) {
            if !out.contains(&p) {
                out.push(p);
            }
        }
        out
    }
    fn path_key(&self, path: &str) -> String {
        self.files.path_key(path)
    }
}

fn path_in_dir(file_path: &str, dir: &str, subfolders: bool) -> bool {
    if dir.is_empty() {
        subfolders || !file_path.contains('/')
    } else {
        relative_to(file_path, dir).is_some_and(|rest| subfolders || !rest.contains('/'))
    }
}

fn package_in_path_entry(file_path: &str, dir: &str, subfolders: bool) -> bool {
    if !file_path.to_ascii_lowercase().ends_with(".rnl") {
        return false;
    }
    let rest = if dir.is_empty() {
        file_path
    } else {
        let Some(r) = relative_to(file_path, dir) else { return false };
        r
    };
    if subfolders {
        return true;
    }
    match rest.split_once('/') {
        None => true,
        Some((version, file)) => version_directory(version) && !file.contains('/'),
    }
}

fn match_include_rule<'a>(
    rules: &'a BTreeMap<String, IncludeRule>,
    key: &str,
    section: Option<&str>,
) -> Option<&'a rnl_manifest::IncludeRedirectTarget> {
    let rule = rules.get(key)?;
    match rule {
        IncludeRule::Direct(t) => Some(t),
        IncludeRule::Sections { sections } => {
            if let Some(sec) = section {
                if let Some(exact) = sections.get(sec) {
                    return Some(exact);
                }
            }
            sections.get("*")
        }
    }
}

fn match_package_rule<'a>(
    rules: &'a BTreeMap<String, PackageRule>,
    name: &str,
    version: Option<&str>,
) -> Option<&'a str> {
    let rule = rules.get(name)?;
    match rule {
        PackageRule::Direct { to } => Some(to.as_str()),
        PackageRule::Versions { versions } => {
            if let Some(ver) = version {
                if let Some(exact) = versions.get(ver) {
                    return Some(exact.as_str());
                }
            }
            versions.get("*").map(String::as_str)
        }
    }
}

/// A workspace as a build or a solve reads it ([`RequestFiles::open`]).
pub struct Opened {
    inner: Box<ContextProvider>,
    lookup: Option<Box<Namespaced>>,
}

impl Provider for Opened {
    fn read(&self, path: &str) -> Option<String> {
        self.inner.read(path)
    }
    fn too_large(&self, path: &str) -> bool {
        self.inner.too_large(path)
    }
    fn package_files(&self) -> Vec<String> {
        self.inner.package_files()
    }
    fn package_candidates(&self, name: &str) -> Vec<String> {
        self.inner.package_candidates(name)
    }
    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.inner.include_candidates(name)
    }
    fn base_dir(&self, from: &str) -> Option<String> {
        self.inner.base_dir(from)
    }
    fn registers_package(&self, path: &str) -> bool {
        self.inner.registers_package(path)
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.inner.allows_reference(from, to)
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.inner.relative_path(from, base, target)
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        self.inner.redirect_include(from, target, section)
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.inner.include_candidates_from(from, name)
    }
    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.inner.redirect_package(from, name, version)
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.inner.package_candidates_from(from, name)
    }
    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        self.lookup.as_deref().map(|l| l as &dyn LibraryLookup)
    }
    fn path_key(&self, path: &str) -> String {
        self.inner.path_key(path)
    }
}

/// The pool's files by their paths without the prefix, as the index names them.
struct Prefixed<'a> {
    files: &'a dyn Provider,
    prefix: &'a str,
}

impl Prefixed<'_> {
    fn add(&self, path: &str) -> String {
        if self.prefix.is_empty() || path.starts_with(self.prefix) {
            path.to_string()
        } else {
            format!("{}{path}", self.prefix)
        }
    }

    fn strip(&self, path: String) -> String {
        if self.prefix.is_empty() {
            path
        } else {
            path.strip_prefix(self.prefix).map(String::from).unwrap_or(path)
        }
    }
}

impl Provider for Prefixed<'_> {
    fn read(&self, path: &str) -> Option<String> {
        self.files.read(&self.add(path))
    }
    fn too_large(&self, path: &str) -> bool {
        self.files.too_large(&self.add(path))
    }
    fn base_dir(&self, from: &str) -> Option<String> {
        self.files.base_dir(&self.add(from)).map(|d| self.strip(d))
    }
    fn registers_package(&self, path: &str) -> bool {
        self.files.registers_package(&self.add(path))
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.files.allows_reference(&self.add(from), &self.add(to))
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.files.relative_path(&self.add(from), &self.add(base), target).map(|p| self.strip(p))
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        self.files
            .redirect_include(&self.add(from), target, section)
            .map(|r| RedirectedInclude { path: self.strip(r.path), section: r.section })
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.files.include_candidates_from(&self.add(from), name).into_iter().map(|p| self.strip(p)).collect()
    }
    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.files.redirect_package(&self.add(from), name, version).map(|p| self.strip(p))
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.files.package_candidates_from(&self.add(from), name).into_iter().map(|p| self.strip(p)).collect()
    }
    fn path_key(&self, path: &str) -> String {
        self.files.path_key(path)
    }
}

/// The index of the pool, its definitions named by the paths of the workspace, the prefix put back.
struct Namespaced {
    index: LibraryIndex,
    prefix: String,
    scope_subckt_paths: Vec<RequestPathEntry>,
    file_subckt_paths: BTreeMap<String, Vec<RequestPathEntry>>,
    pool_or_catalog: HashSet<String>,
}

impl Namespaced {
    fn map(&self, mut d: LibraryDefinition) -> LibraryDefinition {
        if !self.prefix.is_empty() && !d.path.starts_with(&self.prefix) {
            d.path = format!("{}{}", self.prefix, d.path);
        }
        if !self.prefix.is_empty() && !d.file.starts_with(&self.prefix) {
            d.file = format!("{}{}", self.prefix, d.file);
        }
        d
    }

    fn in_scope(&self, path: &str) -> bool {
        self.pool_or_catalog.contains(path)
            || self.scope_subckt_paths.iter().any(|e| path_in_dir(path, &e.path, e.subfolders))
    }
}

impl LibraryLookup for Namespaced {
    fn candidates(&self, name: &str, sensitive: bool) -> Vec<LibraryDefinition> {
        let all: Vec<LibraryDefinition> =
            self.index.candidates(name, sensitive).into_iter().map(|d| self.map(d)).collect();
        if self.file_subckt_paths.is_empty() && self.scope_subckt_paths.is_empty() {
            return all;
        }
        all.into_iter().filter(|d| self.in_scope(&d.path)).collect()
    }
    fn candidates_from(&self, from: &str, name: &str, sensitive: bool) -> Vec<LibraryDefinition> {
        self.candidate_groups(from, name, sensitive).into_iter().find(|g| !g.is_empty()).unwrap_or_default()
    }
    fn candidate_groups(&self, from: &str, name: &str, sensitive: bool) -> Vec<Vec<LibraryDefinition>> {
        let mut groups = Vec::new();
        let from_norm = normalize(&from.replace('\\', "/"));
        let all: Vec<LibraryDefinition> =
            self.index.candidates(name, sensitive).into_iter().map(|d| self.map(d)).collect();
        let file_entries = self.file_subckt_paths.get(&from_norm).or_else(|| {
            (!self.prefix.is_empty())
                .then(|| from_norm.strip_prefix(self.prefix.as_str()))
                .flatten()
                .and_then(|stripped| self.file_subckt_paths.get(stripped))
        });
        if let Some(entries) = file_entries {
            let mut matched = Vec::new();
            for entry in entries {
                for d in &all {
                    if path_in_dir(&d.path, &entry.path, entry.subfolders)
                        && !matched.iter().any(|m: &LibraryDefinition| m.path == d.path && m.line == d.line)
                    {
                        matched.push(d.clone());
                    }
                }
            }
            if !matched.is_empty() {
                groups.push(matched);
            }
        }
        if self.file_subckt_paths.is_empty() && self.scope_subckt_paths.is_empty() {
            return vec![all];
        }
        groups.push(all.into_iter().filter(|d| self.in_scope(&d.path)).collect());
        groups
    }
    fn definitions(&self, path: &str) -> Vec<LibraryDefinition> {
        let path = path.strip_prefix(self.prefix.as_str()).unwrap_or(path);
        self.index.definitions(path).into_iter().map(|d| self.map(d)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CELL: &str = "* cell\n.subckt cell a b\nR1 a b 1k\n.ends\n";

    fn workspace(auto_include: bool) -> RequestFiles {
        RequestFiles {
            files: BTreeMap::from([
                ("/top.sp".to_string(), "* top\nX1 a 0 cell\n.end\n".to_string()),
                ("/<pool>/lib/cell.inc".to_string(), CELL.to_string()),
            ]),
            pool: vec!["/<pool>/lib/cell.inc".into()],
            auto_include,
            library_prefix: "/<pool>".into(),
            ..RequestFiles::default()
        }
    }

    #[test]
    fn auto_include_takes_a_subcircuit_from_the_pool_when_it_is_on() {
        let none = BTreeMap::new();
        let on = workspace(true).open(&none);
        let found = on.auto_include().expect("an index").candidates("cell", false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, "/<pool>/lib/cell.inc");
        assert!(workspace(false).open(&none).auto_include().is_none());
        // a kept index is brought up to date, and still gives nothing with Auto Include off
        let mut kept = LibraryIndex::default();
        assert!(workspace(false).open_kept(&none, &mut kept).auto_include().is_none());
        assert_eq!(kept.candidates("cell", false).len(), 1);
    }

    #[test]
    fn an_edited_workspace_never_updates_the_retained_index() {
        let formats = BTreeMap::new();
        let mut kept = LibraryIndex::default();
        workspace(true).open_kept(&formats, &mut kept);
        for auto_include in [false, true] {
            let mut draft = workspace(auto_include);
            draft.search_paths.push("/models".into());
            let text = CELL.replace("cell", "edited");
            draft.files.insert("/<pool>/lib/cell.inc".into(), text.clone());
            draft.library_edits.insert("/lib/cell.inc".into(), text);
            let opened = draft.open_kept(&formats, &mut kept);
            assert_eq!(opened.auto_include().map(|i| i.candidates("edited", false).len()), auto_include.then_some(1));
            assert_eq!(kept.candidates("cell", false).len(), 1);
            assert!(kept.candidates("edited", false).is_empty());
        }
    }

    #[test]
    fn indexed_includes_follow_the_same_file_pool_and_scope_order_as_direct_reads() {
        let root = "/index/lib.sp";
        let includes =
            |dir: &str| RequestPathEntry { path: dir.into(), for_usages: vec![PathUsage::Include], subfolders: false };
        let mut request = RequestFiles {
            files: BTreeMap::from([
                (root.into(), "* library\n.include part.inc\n".into()),
                ("/local/part.inc".into(), CELL.into()),
                ("/pool/part.inc".into(), CELL.replace("cell", "pooled")),
                ("/scope/part.inc".into(), CELL.replace("cell", "scoped")),
            ]),
            pool: vec![root.into(), "/pool/part.inc".into()],
            file_paths: BTreeMap::from([(root.into(), vec![includes("/local")])]),
            scope_paths: vec![includes("/scope")],
            auto_include: true,
            ..Default::default()
        };
        let mut index = LibraryIndex::default();
        for (name, expected) in
            [("cell", "/local/part.inc"), ("pooled", "/pool/part.inc"), ("scoped", "/scope/part.inc")]
        {
            let opened = request.clone().open_kept(&BTreeMap::new(), &mut index);
            let doc = crate::build(root, &opened, &crate::BuildOptions::default()).unwrap();
            assert!(doc.levels.iter().any(|level| level.title == name));
            let found = opened.auto_include().unwrap().definitions(root);
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].name, name);
            assert_eq!(found[0].file, expected);
            if request.file_paths.is_empty() {
                request.pool.truncate(1);
            }
            request.file_paths.clear();
        }
    }

    #[test]
    fn the_pool_is_searched_before_the_directories() {
        let files = RequestFiles {
            files: BTreeMap::from([
                ("/pool/part.inc".to_string(), "R1 a 0 1k\n".to_string()),
                ("/A/part.inc".to_string(), "R2 a 0 1k\n".to_string()),
            ]),
            pool: vec!["/pool/part.inc".into()],
            search_paths: vec!["/A".into()],
            ..RequestFiles::default()
        }
        .open(&BTreeMap::new());
        assert_eq!(files.include_candidates("part.inc"), ["/pool/part.inc", "/A/part.inc"]);
    }
}
