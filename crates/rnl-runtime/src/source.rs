//! Access to files without touching the file system (architecture 4.1): the embedding
//! application supplies a [`Provider`]; paths are `/`-separated strings.

use crate::diag::codes;
use std::collections::BTreeMap;

/// An opt-in viewer library lookup. Ordinary providers do not enable automatic includes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LibraryDefinition {
    pub name: String,
    pub path: String,
    pub file: String,
    /// User-facing source path, independent of a browser's internal pool namespace.
    pub source: String,
    pub line: u32,
}

pub trait LibraryLookup {
    fn candidates(&self, name: &str, case_sensitive: bool) -> Vec<LibraryDefinition>;
    fn definitions(&self, path: &str) -> Vec<LibraryDefinition>;

    /// Candidates for a missing subcircuit `name` instantiated inside file `from`.
    /// Providers with per-file search paths override this; the default delegates to [`Self::candidates`].
    fn candidates_from(&self, _from: &str, name: &str, case_sensitive: bool) -> Vec<LibraryDefinition> {
        self.candidates(name, case_sensitive)
    }

    /// Return ordered tiers so a reader can discard stale catalog entries
    /// before selecting the first nonempty tier.
    fn candidate_groups(&self, from: &str, name: &str, case_sensitive: bool) -> Vec<Vec<LibraryDefinition>> {
        vec![self.candidates_from(from, name, case_sensitive)]
    }

    /// Matching declarations seen in complete readings can fill gaps in a
    /// catalog. Only accept sources in the library, with the same visibility
    /// and priority as their hints. Other lookups keep their existing tiers.
    fn candidate_groups_with(
        &self,
        from: &str,
        name: &str,
        case_sensitive: bool,
        _known: &[LibraryDefinition],
    ) -> Vec<Vec<LibraryDefinition>> {
        self.candidate_groups(from, name, case_sensitive)
    }
}

/// Resolve a relative file reference using the same context for previews and interpretation.
pub fn relative_path(provider: &dyn Provider, from: &str, base: &str, target: &str) -> String {
    provider.relative_path(from, base, target).unwrap_or_else(|| join(base, target))
}

/// Result of a single-hop include redirection from [`Provider::redirect_include`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RedirectedInclude {
    /// Logical or physical target path to read instead of the written include target.
    pub path: String,
    /// Optional section override: `None` keeps the caller's section, `Some(None)` clears it
    /// (reading the whole file), and `Some(Some(s))` selects section `s`.
    pub section: Option<Option<String>>,
}

/// Outcome of resolving an include directive with full context ([`resolve_include_with_context`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedInclude {
    pub path: String,
    pub section: Option<String>,
    pub text: Option<String>,
    pub redirected: bool,
}

/// How large a file a reading reads may be, in bytes (1.6): 256 MiB, as large as the viewers
/// save. A larger file, or a device that does not end, is not read: [`Provider::read`] gives none,
/// and [`Provider::too_large`] says why. The largest real netlists and model libraries are tens of
/// MiB, and a reading keeps a few copies of each file's text.
pub const MOST_FILE_BYTES: usize = 256 << 20;

/// That `what`, the file at `path`, cannot be read, and that it is larger than
/// [`MOST_FILE_BYTES`] when `provider` says so.
pub fn cannot_read(provider: &dyn Provider, path: &str, what: &str) -> String {
    if provider.too_large(path) {
        format!("cannot read {what}: {}", too_large(MOST_FILE_BYTES))
    } else {
        format!("cannot read {what}")
    }
}

/// Why a file is not read when it is larger than `limit` bytes.
pub fn too_large(limit: usize) -> String {
    format!("it is larger than {} MiB, a limit of this implementation (1.6)", limit >> 20)
}

/// Supplies file contents and the tool's package directories (16.2).
pub trait Provider {
    /// The text of a file, or None when it does not exist, cannot be read, or is larger than
    /// [`MOST_FILE_BYTES`].
    fn read(&self, path: &str) -> Option<String>;

    /// Whether the file at `path` is there but larger than [`MOST_FILE_BYTES`], so that
    /// [`Provider::read`] gives none: asked only to say why a file is not read. A provider that
    /// wraps another gives its answer.
    fn too_large(&self, _path: &str) -> bool {
        false
    }

    /// The `.rnl` files in the tool's package directories, in directory order (16.2).
    fn package_files(&self) -> Vec<String> {
        Vec::new()
    }

    /// Candidates for a named package, in search order. Implementations can prefer its filename
    /// within each directory; the runtime still checks PACKAGE and selects the version (16.2).
    fn package_candidates(&self, _name: &str) -> Vec<String> {
        self.package_files()
    }

    /// Fallback paths for a bare include filename, after the including file's directory.
    fn include_candidates(&self, _name: &str) -> Vec<String> {
        Vec::new()
    }

    /// Optional base directory used to resolve relative `.include`, `.lib`, `ahdl_include` and
    /// `path=` references written inside `from`. When `None`, `dirname(from)` is used.
    fn base_dir(&self, _from: &str) -> Option<String> {
        None
    }
    /// Does setting the rnl format also register the file for package lookup?
    /// A manifest can describe a file's syntax without changing its search priority.
    fn registers_package(&self, _path: &str) -> bool {
        true
    }

    /// May this source use an already named file (a bound unit, symbol or
    /// explicit package)? A host combining separate trust domains can veto it.
    fn allows_reference(&self, _from: &str, _to: &str) -> bool {
        true
    }

    /// Resolve an explicitly relative include or package path in its owner's namespace.
    /// None retains normal path joining. A host may return a private, unreadable path to deny access.
    fn relative_path(&self, _from: &str, _base: &str, _target: &str) -> Option<String> {
        None
    }

    /// Optional single-hop redirection for an explicit include/lib directive in `from`.
    /// Applied before path-separator checks and relative directory lookup.
    fn redirect_include(&self, _from: &str, _target: &str, _section: Option<&str>) -> Option<RedirectedInclude> {
        None
    }

    /// Contextual fallback paths for a bare include filename referenced from `from`, after
    /// `base_dir(from)` / `dirname(from)`. Defaults to [`Provider::include_candidates`].
    fn include_candidates_from(&self, _from: &str, name: &str) -> Vec<String> {
        self.include_candidates(name)
    }

    /// Optional single-hop redirection for a named package (`@USE-PACKAGE`, `@USE-ALIASES`,
    /// package header reference, or implicit `rnl-std-all`) requested from `from`.
    /// Applied after inline package bodies and before `path=` or directory search.
    fn redirect_package(&self, _from: &str, _name: &str, _version: Option<&str>) -> Option<String> {
        None
    }

    /// Contextual candidate package files for `name` requested from `from`.
    /// Defaults to [`Provider::package_candidates`].
    fn package_candidates_from(&self, _from: &str, name: &str) -> Vec<String> {
        self.package_candidates(name)
    }

    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        None
    }

    /// The key a path is compared by when a frontend sets something for a file by its path, such
    /// as its format: the path itself, or as a file system that ignores case compares it, such as
    /// in lower case. Both the path a frontend gives and the one the reading resolves, from an
    /// include written in another case, go through it. A provider that wraps another gives its key.
    fn path_key(&self, path: &str) -> String {
        path.to_string()
    }
}

/// Explicit files in a viewer's temporary file pool. Their original paths stay intact, so
/// relative references in a pool file continue to resolve beside that file.
pub struct FilePool<'a> {
    pub files: &'a dyn Provider,
    pub paths: &'a [String],
}

impl Provider for FilePool<'_> {
    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        self.files.auto_include()
    }
    fn path_key(&self, path: &str) -> String {
        self.files.path_key(path)
    }
    fn read(&self, path: &str) -> Option<String> {
        self.files.read(path)
    }
    fn too_large(&self, path: &str) -> bool {
        self.files.too_large(path)
    }
    fn package_files(&self) -> Vec<String> {
        let mut out: Vec<_> = self.paths.iter().filter(|p| p.to_ascii_lowercase().ends_with(".rnl")).cloned().collect();
        out.extend(self.files.package_files());
        out
    }
    fn package_candidates(&self, name: &str) -> Vec<String> {
        let mut out: Vec<_> = self.paths.iter().filter(|p| p.to_ascii_lowercase().ends_with(".rnl")).cloned().collect();
        prefer_filename(&mut out, name);
        out.extend(self.files.package_candidates(name));
        out
    }
    fn include_candidates(&self, name: &str) -> Vec<String> {
        let mut out: Vec<_> = self.paths.iter().filter(|p| p.rsplit('/').next() == Some(name)).cloned().collect();
        out.extend(self.files.include_candidates(name));
        out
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
        let mut out: Vec<_> = self.paths.iter().filter(|p| p.rsplit('/').next() == Some(name)).cloned().collect();
        out.extend(self.files.include_candidates_from(from, name));
        out
    }
    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.files.redirect_package(from, name, version)
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let mut out: Vec<_> = self.paths.iter().filter(|p| p.to_ascii_lowercase().ends_with(".rnl")).cloned().collect();
        prefer_filename(&mut out, name);
        out.extend(self.files.package_candidates_from(from, name));
        out
    }
}

/// Whether a directory name follows the tool's numeric version convention.
pub fn version_directory(name: &str) -> bool {
    !name.is_empty() && name.split('.').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
}

fn package_in_directory(path: &str) -> bool {
    path.to_ascii_lowercase().ends_with(".rnl")
        && match path.split_once('/') {
            None => true,
            Some((version, file)) => version_directory(version) && !file.contains('/'),
        }
}

/// Prefer the conventional filename without dropping packages named differently.
pub fn prefer_filename(paths: &mut [String], name: &str) {
    let file = format!("{name}.rnl");
    paths.sort_by_key(|p| p.rsplit('/').next() != Some(file.as_str()));
}

/// Resolve a host include with full redirect, `base_dir`, per-file search path, and `section`
/// rewrite context.
///
/// Redirection via [`Provider::redirect_include`] runs first (even when `target` contains path
/// separators) and never falls back to relative or search-path lookup if its target cannot be
/// read. Without a redirect, relative paths resolve against `provider.base_dir(from)` (falling
/// back to `dirname(from)`), and bare filenames consult [`Provider::include_candidates_from`].
#[inline(never)]
pub fn resolve_include_with_context(
    provider: &dyn Provider,
    from: &str,
    target: &str,
    section: Option<&str>,
    sink: &mut crate::diag::Sink,
    loc: crate::diag::Loc,
) -> ResolvedInclude {
    if let Some(redir) = provider.redirect_include(from, target, section) {
        let path = normalize(&redir.path.replace('\\', "/"));
        let eff_section = match redir.section {
            None => section.map(String::from),
            Some(sec) => sec,
        };
        let suffix = match (&section, &eff_section) {
            (_, Some(s)) if section != Some(s.as_str()) => format!(" (section {s})"),
            (Some(_), None) => " (section cleared)".to_string(),
            _ => String::new(),
        };
        sink.hint(codes::HOST_INCLUDE_REDIRECTED, format!("include {target} redirected to {path}{suffix}"), Some(loc));
        let text = provider.read(&path);
        return ResolvedInclude { path, section: eff_section, text, redirected: true };
    }
    let base = provider.base_dir(from).unwrap_or_else(|| dirname(from));
    let relative = relative_path(provider, from, &base, target);
    let eff_section = section.map(String::from);
    if target.contains(['/', '\\', ':']) {
        return ResolvedInclude { path: relative, section: eff_section, text: None, redirected: false };
    }
    if let Some(text) = provider.read(&relative) {
        return ResolvedInclude { path: relative, section: eff_section, text: Some(text), redirected: false };
    }
    for candidate in provider.include_candidates_from(from, target) {
        if let Some(text) = provider.read(&candidate) {
            sink.hint(
                codes::HOST_INCLUDE_VIA_SEARCH_PATH,
                format!("include {target} resolved through the file pool or PATH to {candidate}"),
                Some(loc),
            );
            return ResolvedInclude { path: candidate, section: eff_section, text: Some(text), redirected: false };
        }
    }
    ResolvedInclude { path: relative, section: eff_section, text: None, redirected: false }
}

/// Resolve a host include, keeping relative paths authoritative. A fallback is a tool setting,
/// not a change to the meaning of a path containing directory components. With the path, the
/// text of the file when finding it read it, so that the file is not read again: none when the
/// path has directory components, which is taken without reading it, or when no file is found.
pub fn resolve_include(
    provider: &dyn Provider,
    from: &str,
    target: &str,
    sink: &mut crate::diag::Sink,
    loc: crate::diag::Loc,
) -> (String, Option<String>) {
    let resolved = resolve_include_with_context(provider, from, target, None, sink, loc);
    (resolved.path, resolved.text)
}

/// Files held in memory: for tests, WASM and bundled packages. Its directories are searched as
/// those of the file system are (`FsProvider` in `rnl-files`), so that a frontend that holds the files
/// of PATH finds what the desktop viewer and the CLI find.
#[derive(Default, Clone, Debug)]
pub struct MemoryProvider {
    pub files: BTreeMap<String, String>,
    /// The package directories, in order: in each, `NAME.rnl` first, then its other packages by
    /// path, those of its version folders among them (16.2).
    pub package_dirs: Vec<String>,
    /// The directories searched, in order, for a bare include name that is not beside the file that
    /// includes it: `DIR/NAME` in each, not in its sub-folders.
    pub search_paths: Vec<String>,
}

impl MemoryProvider {
    pub fn new() -> MemoryProvider {
        MemoryProvider::default()
    }

    pub fn with(mut self, path: &str, text: &str) -> MemoryProvider {
        self.files.insert(normalize(path), text.to_string());
        self
    }

    pub fn insert(&mut self, path: &str, text: &str) {
        self.files.insert(normalize(path), text.to_string());
    }
}

impl Provider for MemoryProvider {
    fn read(&self, path: &str) -> Option<String> {
        self.files.get(&normalize(path)).filter(|t| t.len() <= MOST_FILE_BYTES).cloned()
    }

    fn too_large(&self, path: &str) -> bool {
        self.files.get(&normalize(path)).is_some_and(|t| t.len() > MOST_FILE_BYTES)
    }

    fn package_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.package_dirs {
            let prefix = if d.is_empty() { String::new() } else { format!("{}/", normalize(d)) };
            for f in self.files.keys() {
                if f.starts_with(&prefix) && package_in_directory(&f[prefix.len()..]) {
                    out.push(f.clone());
                }
            }
        }
        out
    }

    fn package_candidates(&self, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        for d in &self.package_dirs {
            let prefix = if d.is_empty() { String::new() } else { format!("{}/", normalize(d)) };
            let mut group: Vec<_> = self
                .files
                .keys()
                .filter(|f| f.starts_with(&prefix) && package_in_directory(&f[prefix.len()..]))
                .cloned()
                .collect();
            prefer_filename(&mut group, name);
            // A direct match precedes matches in version subdirectories.
            let direct = join(d, &format!("{name}.rnl"));
            group.sort_by_key(|p| p != &direct);
            out.extend(group);
        }
        out
    }

    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.search_paths.iter().map(|d| join(d, name)).collect()
    }
}

/// A provider that tries several in order: the first that has the file wins; package files are
/// the concatenation of all of them.
pub struct Layered<'a> {
    pub layers: Vec<&'a dyn Provider>,
}

impl Provider for Layered<'_> {
    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        self.layers.iter().find_map(|p| p.auto_include())
    }
    /// The key of the last layer, the workspace under the others: the layers above it hold texts
    /// in memory over its files, such as edits, and the workspace's file system says how its paths
    /// compare.
    fn path_key(&self, path: &str) -> String {
        self.layers.last().map_or_else(|| path.to_string(), |p| p.path_key(path))
    }
    /// The text of the first layer that has the file; none when the first that has it has it
    /// larger than [`MOST_FILE_BYTES`].
    fn read(&self, path: &str) -> Option<String> {
        for p in &self.layers {
            if let Some(text) = p.read(path) {
                return Some(text);
            }
            if p.too_large(path) {
                return None;
            }
        }
        None
    }
    fn too_large(&self, path: &str) -> bool {
        self.layers.iter().any(|p| p.too_large(path))
    }

    fn package_files(&self) -> Vec<String> {
        self.layers.iter().flat_map(|p| p.package_files()).collect()
    }

    fn package_candidates(&self, name: &str) -> Vec<String> {
        self.layers.iter().flat_map(|p| p.package_candidates(name)).collect()
    }

    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.layers.iter().flat_map(|p| p.include_candidates(name)).collect()
    }

    fn base_dir(&self, from: &str) -> Option<String> {
        self.layers.iter().find_map(|p| p.base_dir(from))
    }
    fn registers_package(&self, path: &str) -> bool {
        self.layers.iter().all(|l| l.registers_package(path))
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.layers.iter().all(|l| l.allows_reference(from, to))
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        self.layers.iter().find_map(|layer| layer.relative_path(from, base, target))
    }

    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        self.layers.iter().find_map(|p| p.redirect_include(from, target, section))
    }

    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.layers.iter().flat_map(|p| p.include_candidates_from(from, name)).collect()
    }

    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        self.layers.iter().find_map(|p| p.redirect_package(from, name, version))
    }

    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        self.layers.iter().flat_map(|p| p.package_candidates_from(from, name)).collect()
    }
}

/// The directory part of a path, without the trailing `/`; "" for a bare file name.
pub fn dirname(path: &str) -> String {
    let p = path.replace('\\', "/");
    match p.rfind('/') {
        Some(0) => "/".to_string(),
        Some(k) => p[..k].to_string(),
        None => String::new(),
    }
}

/// `path` relative to the directory `dir` when it is in it or below, such as `sub/x.inc` for
/// `/w/sub/x.inc` in `/w`, or `x.inc` for `/x.inc` in the root `/`; None when it is not, as
/// `/../x.inc` is not in `/`, or when `dir` is "". Both are normalized paths ([`normalize`]).
pub fn relative_to<'a>(path: &'a str, dir: &str) -> Option<&'a str> {
    if dir.is_empty() {
        return None;
    }
    let rest = path.strip_prefix(dir.trim_end_matches('/'))?.strip_prefix('/')?;
    (rest != ".." && !rest.starts_with("../")).then_some(rest)
}

/// `rel` relative to the directory `base`; an absolute `rel` stands alone.
pub fn join(base: &str, rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') || (rel.len() > 1 && rel.as_bytes()[1] == b':') || base.is_empty() {
        return normalize(&rel);
    }
    normalize(&format!("{}/{}", base.trim_end_matches('/'), rel))
}

/// Remove `.` and `..` components and doubled separators. A `..` that climbs above the start of the
/// path stays, as in `../x.inc`, and in a rooted path too, as in `/../x.inc`: what is above the root
/// is for the provider to say. A file system reads `/../x.inc` as `/x.inc`; a workspace of files in
/// memory has nothing there.
pub fn normalize(path: &str) -> String {
    let p = path.replace('\\', "/");
    let absolute = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for c in p.split('/') {
        match c {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|l| *l != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            _ => parts.push(c),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else {
        joined
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(join("a/b", "../c.inc"), "a/c.inc");
        assert_eq!(join("", "x/y.sp"), "x/y.sp");
        assert_eq!(join("/p/q", "./r"), "/p/q/r");
        assert_eq!(join("D:/w", "lib/x.rnl"), "D:/w/lib/x.rnl");
        // a `..` above the start stays, of a rooted path too
        assert_eq!(join("a", "../../c.inc"), "../c.inc");
        assert_eq!(join("/", "../c.inc"), "/../c.inc");
        assert_eq!(join("/w", "../../c.inc"), "/../c.inc");
        assert_eq!(join("/w", "../w/./c.inc"), "/w/c.inc");
        assert_eq!(normalize("/../../c.inc"), "/../../c.inc");
        assert_eq!(dirname("a/b/c.sp"), "a/b");
        assert_eq!(dirname("c.sp"), "");
        assert_eq!(dirname("/c.sp"), "/");
        assert_eq!(relative_to("/w/sub/x.inc", "/w"), Some("sub/x.inc"));
        assert_eq!(relative_to("/x.inc", "/"), Some("x.inc"));
        assert_eq!(relative_to("/sub/x.inc", &dirname("/top.sp")), Some("sub/x.inc"));
        assert_eq!(relative_to("D:/w/x.inc", &dirname("D:/w/top.sp")), Some("x.inc"));
        assert_eq!(relative_to("/wx/a.inc", "/w"), None);
        assert_eq!(relative_to("/w", "/w"), None);
        assert_eq!(relative_to("/../x.inc", "/"), None);
        assert_eq!(relative_to("/..", "/"), None);
        assert_eq!(relative_to("x.inc", ""), None);
    }

    #[test]
    fn memory_packages() {
        let p = MemoryProvider { package_dirs: vec!["pk".into()], ..Default::default() }
            .with("pk/a.rnl", "x")
            .with("pk/sub/b.rnl", "y")
            .with("other.rnl", "z");
        assert_eq!(p.package_files(), vec!["pk/a.rnl".to_string()]);
    }

    #[test]
    fn memory_directories_are_searched_in_order_each_name_first() {
        let p = MemoryProvider {
            package_dirs: vec!["/a".into(), "/b".into()],
            search_paths: vec!["/a".into(), "/b".into()],
            ..Default::default()
        }
        .with("/a/lib.rnl", "x")
        .with("/a/1.0/acme.rnl", "x")
        .with("/b/acme.rnl", "y")
        .with("/a/1.0/part.inc", "z");
        // the directories in order; in each, NAME.rnl first
        assert_eq!(p.package_candidates("acme"), ["/a/1.0/acme.rnl", "/a/lib.rnl", "/b/acme.rnl"]);
        // a bare include is looked for in each directory itself, not in its version folders
        assert_eq!(p.include_candidates("part.inc"), ["/a/part.inc", "/b/part.inc"]);
        assert_eq!(MemoryProvider::new().include_candidates("part.inc"), Vec::<String>::new());
    }
}
