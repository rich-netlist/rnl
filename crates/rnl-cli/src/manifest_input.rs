//! Unified manifest loading, Format 1/2/3 resolution, lazy on-demand `ManifestProvider`,
//! and safe `solve` output writing for `rnl-cli`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rnl_files::codec::{decode, encode, OutputEncoding};
use rnl_files::{path_str, FsProvider};
use rnl_manifest::{
    merge_patch_value, normalize_sha256, parse_manifest_str, resolve_include_redirect, resolve_package_redirect,
    BaseAnchor, CompatMode, FileEntry, FileSourceSpec, Manifest, ManifestError, MountId, ParseOptions, PathEntry,
    PathUsage, PhysicalSource, SessionOverrides, SubcktRule, TrustOrigin,
};
use rnl_net::{is_http_url, FetchError, FetchErrorKind, Fetcher, IntegrityCheck, NetworkPolicy};
use rnl_runtime::diag::codes;
use rnl_runtime::host::{Binding, BindingCandidate};
use rnl_runtime::numbering::{hex, sha256};
use rnl_runtime::source::{
    dirname, join, normalize, prefer_filename, relative_to, version_directory, FilePool, LibraryDefinition,
    LibraryLookup, MemoryProvider, Provider, RedirectedInclude,
};
use rnl_solve::solve::{SolveRun, Target, Writing};
use rnl_view::LibraryIndex;

use crate::zip_archive::{is_zip_bytes, ZipArchive, MAX_ARCHIVE_UNCOMPRESSED_BYTES, PROJECT_MANIFEST_MEMBER};
use crate::Said;

// Native local ZIPs may be stored without compression. Allow the full
// project payload plus one manifest and 64 MiB for ZIP structure/overhead.
// Network input remains subject to the independent fetch policy.
const MAX_ARCHIVE_COMPRESSED_BYTES: usize =
    MAX_ARCHIVE_UNCOMPRESSED_BYTES as usize + rnl_runtime::source::MOST_FILE_BYTES + 64 * 1024 * 1024;

fn read_spec_bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut magic = [0u8; 4];
    let n = file.read(&mut magic)?;
    let limit =
        if is_zip_bytes(&magic[..n]) { MAX_ARCHIVE_COMPRESSED_BYTES } else { rnl_runtime::source::MOST_FILE_BYTES };
    let mut out = Vec::from(&magic[..n]);
    let mut limited = file.take((limit.saturating_sub(n) + 1) as u64);
    limited.read_to_end(&mut out)?;
    if out.len() > limit {
        return Err(std::io::Error::new(
            std::io::ErrorKind::FileTooLarge,
            format!("file exceeds the {limit}-byte limit"),
        ));
    }
    Ok(out)
}

/// Result of opening one or more `--manifest` arguments into a ready-to-build CLI input.
pub(crate) struct LoadedManifest {
    pub entry: String,
    pub dialect: Option<String>,
    pub formats: BTreeMap<String, String>,
    pub std: bool,
    pub include_std: bool,
    pub bindings: Vec<Binding>,
    pub leaves: Vec<String>,
    pub provider: Box<ManifestProvider>,
}

/// Parameters controlling manifest loading from CLI flags.
pub(crate) struct LoadParams<'a> {
    pub catalog: bool,
    pub specs: &'a [String],
    pub entry_arg: Option<&'a str>,
    pub positional_entry: Option<&'a str>,
    pub confine: Option<&'a Path>,
    pub cli_package_dirs: &'a [PathBuf],
    pub cli_search_paths: &'a [PathBuf],
    pub cli_formats: &'a BTreeMap<String, String>,
    pub cli_dialect: Option<&'a str>,
    pub cli_std_explicit: bool,
    pub cli_std: bool,
    pub cli_include_std: bool,
    pub allow_network: bool,
    pub offline: bool,
}

#[derive(Clone, Debug)]
enum LoadFailure {
    NotFound,
    TooLarge,
    Fatal { code: rnl_runtime::diag::Code, message: String },
}

impl LoadFailure {
    fn from_fetch(err: FetchError) -> Self {
        match err.kind {
            FetchErrorKind::NotFound => Self::NotFound,
            FetchErrorKind::NetworkDenied => Self::Fatal { code: codes::CLI_NETWORK_DENIED, message: err.to_string() },
            FetchErrorKind::Offline => Self::Fatal { code: codes::CLI_OFFLINE, message: err.to_string() },
            FetchErrorKind::IntegrityMismatch => {
                Self::Fatal { code: codes::CLI_INTEGRITY_MISMATCH, message: err.to_string() }
            }
            FetchErrorKind::FetchFailed => Self::Fatal { code: codes::CLI_CANNOT_READ, message: err.to_string() },
        }
    }

    fn to_said(&self) -> Option<Said> {
        match self {
            Self::Fatal { code, message } => Some(Said::new(*code, message.clone())),
            Self::NotFound | Self::TooLarge => None,
        }
    }
}

fn manifest_err(spec: &str, err: ManifestError) -> Said {
    Said::new(codes::CLI_MANIFEST_INVALID, format!("{spec}: {err}"))
}

fn fetch_err_to_said(err: FetchError) -> Said {
    match err.kind {
        FetchErrorKind::NetworkDenied => Said::new(codes::CLI_NETWORK_DENIED, err.to_string()),
        FetchErrorKind::Offline => Said::new(codes::CLI_OFFLINE, err.to_string()),
        FetchErrorKind::IntegrityMismatch => Said::new(codes::CLI_INTEGRITY_MISMATCH, err.to_string()),
        FetchErrorKind::NotFound | FetchErrorKind::FetchFailed => Said::new(codes::CLI_CANNOT_READ, err.to_string()),
    }
}

fn allow_loopback_http_from_env() -> bool {
    std::env::var("RNL_ALLOW_LOOPBACK_HTTP").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

fn check_confine(confine: Option<&Path>, path: &Path) -> Result<(), String> {
    let Some(root) = confine else { return Ok(()) };
    let real = std::fs::canonicalize(path).map_err(|e| format!("cannot resolve {}: {e}", path.display()))?;
    if !real.starts_with(root) {
        return Err(format!("{} is outside --confine {}", path.display(), root.display()));
    }
    Ok(())
}

// Physical parents must preserve the platform root. Normalizing a logical
// name would turn a Windows drive root into a drive-relative path.
fn local_options(path: &Path) -> ParseOptions {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    ParseOptions::local_user(absolute.parent().map(path_str).unwrap_or_default())
}

/// Load and merge all `--manifest` specs into a unified [`LoadedManifest`].
pub(crate) fn load_manifests(params: &LoadParams<'_>) -> Result<LoadedManifest, Said> {
    let confine_root = match params.confine {
        Some(dir) => Some(
            std::fs::canonicalize(dir)
                .map_err(|e| Said::new(codes::CLI_CANNOT_RESOLVE_PATH, format!("--confine {}: {e}", dir.display())))?,
        ),
        None => None,
    };

    let allow_loopback_parse = allow_loopback_http_from_env();
    let allow_loopback_fetch = params.allow_network && !params.offline && allow_loopback_parse;
    let policy = if params.offline {
        NetworkPolicy::offline()
    } else if params.allow_network {
        NetworkPolicy::allowed().with_loopback_http(allow_loopback_fetch)
    } else {
        NetworkPolicy::disabled()
    };
    let fetcher = Fetcher::new(policy);

    let mut manifest: Option<Manifest> = None;
    let mut archives: Vec<Arc<ZipArchive>> = Vec::new();
    let mut origins = Origins::default();
    let mut format1 = None;

    for spec in params.specs {
        let (text, opts) = if is_http_url(spec) {
            let text = fetcher.fetch_text(spec, None).map_err(fetch_err_to_said)?;
            let mut opts = ParseOptions::remote(spec);
            opts.allow_loopback_http = allow_loopback_parse;
            (text, opts)
        } else {
            let path = PathBuf::from(spec);
            origins.manifests.push(path.clone());
            if let Err(reason) = check_confine(confine_root.as_deref(), &path) {
                return Err(Said::new(codes::CLI_CANNOT_READ, format!("cannot read {spec}: {reason}")));
            }
            let bytes = read_spec_bytes(&path)
                .map_err(|e| Said::new(codes::CLI_CANNOT_READ, format!("cannot read {spec}: {e}")))?;
            if is_zip_bytes(&bytes) {
                let zip = ZipArchive::parse(bytes)
                    .map_err(|e| Said::new(codes::CLI_MANIFEST_INVALID, format!("{spec}: {e}")))?;
                let raw = zip.read_member(PROJECT_MANIFEST_MEMBER).map_err(|e| {
                    Said::new(codes::CLI_MANIFEST_INVALID, format!("{spec}: missing {PROJECT_MANIFEST_MEMBER}: {e}"))
                })?;
                let text = decode(&raw);
                archives.push(Arc::new(zip));
                let mut opts = ParseOptions::archive();
                opts.archive_id = archives.len() - 1;
                (text, opts)
            } else {
                let text = decode(&bytes);
                let mut opts = local_options(&path);
                opts.allow_loopback_http = allow_loopback_parse;
                (text, opts)
            }
        };

        let value: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .map_err(|e| Said::new(codes::CLI_MANIFEST_INVALID, format!("{spec}: {e}")))?;
        let mut loaded = match manifest {
            None => parse_manifest_str(&text, &opts).map_err(|e| manifest_err(spec, e))?,
            Some(base) => merge_patch_value(&base, &value, &opts).map_err(|e| manifest_err(spec, e))?,
        };
        if let CompatMode::Format1 { apply_auto_include_setting, .. } = loaded.compat {
            if !apply_auto_include_setting {
                loaded.config.auto_include = None;
            }
            format1 = Some(loaded.clone());
        }
        origins.record(&loaded, &value, &opts);
        manifest = Some(loaded);
    }
    let manifest = manifest.ok_or_else(|| Said::new(codes::CLI_MANIFEST_INVALID, "no manifest was given"))?;

    // Resolve the entry logical path (and Format 2 unit id when applicable).
    let requested = params.entry_arg.or(params.positional_entry);
    let (entry, active_unit_id, entry_trust) = if params.catalog && requested.is_none() && manifest.entries.is_empty() {
        (String::new(), None, manifest.trust)
    } else {
        let (entry, unit) = select_entry(&manifest, requested)?;
        let trust = manifest
            .files
            .get(&entry)
            .ok_or_else(|| {
                Said::new(codes::CLI_MANIFEST_INVALID, format!("entry {entry:?} is not among the manifest files"))
            })?
            .trust;
        (entry, unit, trust)
    };

    // Build effective formats (manifest defaults overridden by explicit CLI --format flags).
    let mut formats = BTreeMap::new();
    for (logical, file_entry) in manifest.files.iter() {
        if let Some(fmt) = &file_entry.format {
            formats.insert(logical.to_string(), fmt.clone());
        }
    }
    if params.cli_dialect.is_some() {
        formats.remove(&entry);
    }
    let mut registered = HashSet::new();
    for (path, fmt) in params.cli_formats {
        if fmt == rnl_runtime::host::package::NAME {
            registered.insert(normalize(&path.replace('\\', "/")));
        }
        formats.insert(normalize(&path.replace('\\', "/")), fmt.clone());
    }

    // CLI explicit dialect overrides manifest entry format; otherwise leave None so formats/detect decides.
    let dialect = params.cli_dialect.map(String::from);

    // CLI explicit --no-std / --include-std overrides manifest config.include_std.
    let (std, include_std) = if params.cli_std_explicit {
        (params.cli_std, params.cli_include_std)
    } else if let Some(inc) = manifest.config.include_std {
        (if inc { true } else { params.cli_std }, inc)
    } else {
        (params.cli_std, params.cli_include_std)
    };

    let auto_include = manifest.config.auto_include.unwrap_or(false);
    let bindings = collect_bindings(&manifest, active_unit_id.as_deref());
    let leaves = manifest.leaves.clone();

    let abs_pkg_dirs: Vec<PathBuf> =
        params.cli_package_dirs.iter().map(|d| std::path::absolute(d).unwrap_or_else(|_| d.clone())).collect();
    let abs_search_paths: Vec<PathBuf> =
        params.cli_search_paths.iter().map(|d| std::path::absolute(d).unwrap_or_else(|_| d.clone())).collect();
    let mut cli_fs = FsProvider::new(&abs_pkg_dirs).with_search_paths(&abs_search_paths);
    if let Some(root) = &confine_root {
        cli_fs = cli_fs
            .confined_to(root)
            .map_err(|e| Said::new(codes::CLI_CANNOT_RESOLVE_PATH, format!("--confine {}: {e}", root.display())))?;
    }

    let provider = Box::new(ManifestProvider::new(
        manifest,
        entry_trust,
        archives,
        origins,
        abs_search_paths,
        fetcher,
        confine_root,
        cli_fs,
        auto_include,
        formats.clone(),
        registered,
        matches!(format1.as_ref().map(|f| &f.compat), Some(CompatMode::Format1 { external_cross_search: true, .. })),
    ));

    // Format 1 requires full upfront reading and SHA-256 + size verification before opening (§5, §8).
    if let Some(original) = format1 {
        provider.preload_and_verify_format1(&original)?;
    }

    Ok(LoadedManifest { entry, dialect, formats, std, include_std, bindings, leaves, provider })
}

fn select_entry(manifest: &Manifest, requested: Option<&str>) -> Result<(String, Option<String>), Said> {
    if let Some(raw) = requested {
        let norm = normalize(&raw.replace('\\', "/"));
        if manifest.files.contains_key(&norm) {
            let unit_id = find_unit_by_logical_path(manifest, &norm);
            return Ok((norm, unit_id));
        }
        if let CompatMode::Format2 { units, .. } = &manifest.compat {
            if let Some(unit) = units.get(raw) {
                return Ok((unit.logical_path.clone(), Some(raw.to_string())));
            }
        }
        let mut available: Vec<String> = manifest.entries.clone();
        if let CompatMode::Format2 { entry_unit_ids, .. } = &manifest.compat {
            for id in entry_unit_ids {
                if !available.contains(id) {
                    available.push(id.clone());
                }
            }
        }
        if available.is_empty() {
            available = manifest.files.keys().take(10).map(str::to_string).collect();
        }
        return Err(Said::new(
            codes::CLI_MANIFEST_INVALID,
            format!("--entry {raw:?} is not in the manifest; available entries: {}", available.join(", ")),
        ));
    }

    if let Some(first) = manifest.entries.first() {
        let unit_id = find_unit_by_logical_path(manifest, first);
        return Ok((first.clone(), unit_id));
    }
    Err(Said::new(codes::CLI_MANIFEST_INVALID, "manifest defines no default entry; pass --entry LOGICAL_PATH"))
}

fn find_unit_by_logical_path(manifest: &Manifest, logical_path: &str) -> Option<String> {
    let CompatMode::Format2 { units, entry_unit_ids } = &manifest.compat else { return None };
    for id in entry_unit_ids {
        if units.get(id).is_some_and(|u| u.logical_path == logical_path) {
            return Some(id.clone());
        }
    }
    units.iter().find(|(_, u)| u.logical_path == logical_path).map(|(id, _)| id.to_string())
}

fn collect_bindings(manifest: &Manifest, active_unit_id: Option<&str>) -> Vec<Binding> {
    let mut out = Vec::new();
    let convert_rule = |from: Option<String>, master: &str, rule: &SubcktRule| -> Binding {
        let targets = rule.targets();
        let make_cand = |t: &rnl_manifest::SubcktTarget| -> BindingCandidate {
            let dest = manifest.files.get(&t.to);
            let definition = t
                .definition
                .clone()
                .or_else(|| {
                    dest.and_then(|e| e.definitions.as_ref()).and_then(|defs| {
                        if defs.len() == 1 {
                            Some(defs[0].clone())
                        } else {
                            None
                        }
                    })
                })
                .unwrap_or_else(|| master.to_string());
            let symbol = t.symbol.clone().or_else(|| dest.and_then(|e| e.symbol.clone()));
            let label = t.label.clone().or_else(|| dest.and_then(|e| e.label.clone()));
            BindingCandidate { entry: t.to.clone(), definition, symbol, label }
        };
        let cands: Vec<BindingCandidate> = targets.iter().map(make_cand).collect();
        let primary = &cands[0];
        Binding {
            name: master.to_string(),
            from,
            entry: primary.entry.clone(),
            definition: primary.definition.clone(),
            symbol: primary.symbol.clone(),
            label: primary.label.clone(),
            candidates: if cands.len() > 1 { cands } else { Vec::new() },
        }
    };

    // 1. Per-file subcircuit redirects (`from: Some(logical_path)`).
    for (logical, entry) in manifest.files.iter() {
        for (master, rule) in entry.redirects.subckt.iter() {
            out.push(convert_rule(Some(logical.to_string()), master, rule));
        }
    }

    // 2. Format 2 active unit document-wide `uses` (`from: None`), ahead of scope-level rules.
    if let (Some(unit_id), CompatMode::Format2 { units, .. }) = (active_unit_id, &manifest.compat) {
        if let Some(unit) = units.get(unit_id) {
            for u in &unit.uses {
                let target_entry = manifest.files.get(&u.target_logical_path);
                let symbol = u.symbol.clone().or_else(|| target_entry.and_then(|e| e.symbol.clone()));
                let label = target_entry.and_then(|e| e.label.clone());
                out.push(Binding {
                    name: u.name.clone(),
                    from: None,
                    entry: u.target_logical_path.clone(),
                    definition: u.definition.clone(),
                    symbol,
                    label,
                    candidates: Vec::new(),
                });
            }
        }
    }

    // 3. Scope-level subcircuit redirects (`from: None`).
    for (master, rule) in manifest.redirects.subckt.iter() {
        out.push(convert_rule(None, master, rule));
    }

    out
}

#[derive(Default)]
struct Origins {
    roots: HashMap<String, String>,
    bases: HashMap<String, String>,
    manifests: Vec<PathBuf>,
}
impl Origins {
    fn record(&mut self, manifest: &Manifest, patch: &serde_json::Value, opts: &ParseOptions) {
        self.roots.retain(|path, _| manifest.files.contains_key(path));
        self.bases.retain(|path, _| manifest.files.contains_key(path));
        for (path, entry) in manifest.files.iter() {
            let change = &patch["files"][path];
            if !self.roots.contains_key(path) || ["src", "text", "member"].iter().any(|k| change.get(*k).is_some()) {
                self.roots.remove(path);
                self.bases.remove(path);
                if let BaseAnchor::LocalDir { dir } = &opts.base {
                    if entry.trust.allows_local_disk() {
                        self.roots.insert(path.into(), dir.clone());
                    }
                }
            }
            if let Some(b) = change.get("baseDir") {
                self.bases.remove(path);
                if let Some(raw) = b.as_str() {
                    self.bases.insert(path.into(), normalize(raw));
                }
            }
        }
    }
}

// Holding every source open would exceed typical descriptor limits
// for large projects on Unix. The metadata already carries the ID.
#[cfg(unix)]
fn identity(p: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(p)?;
    Ok((meta.dev(), meta.ino()))
}
#[cfg(not(unix))]
fn identity(p: &Path) -> std::io::Result<same_file::Handle> {
    same_file::Handle::from_path(p)
}

pub(crate) struct OutputPlan {
    writes: Vec<PathBuf>,
    copies: Vec<(PathBuf, Vec<u8>)>,
    outside: Vec<String>,
}
impl OutputPlan {
    pub(crate) fn destinations(&self) -> Vec<PathBuf> {
        self.writes.iter().chain(self.copies.iter().map(|(p, _)| p)).cloned().collect()
    }
}
fn output_error(path: &Path, why: &str) -> Said {
    Said::new(codes::CLI_PREVIEW_OVER_READ_FILE, format!("{}: {why}", path.display()))
}

/// On-demand contextual [`Provider`] and [`LibraryLookup`] backed by a merged [`Manifest`].
pub(crate) struct ManifestProvider {
    manifest: Manifest,
    entry_trust: TrustOrigin,
    registered: HashSet<String>,
    external_cross_search: bool,
    mount_id: MountId,
    overrides: SessionOverrides,
    archives: Vec<Arc<ZipArchive>>,
    origins: Origins,
    global_paths: Vec<PathBuf>,
    /// Map from canonical physical identity key to declared logical path for local files,
    /// preventing duplicate identities when local PATH directories overlap declared `files`.
    local_file_keys: HashMap<String, String>,
    /// Specific disk paths explicitly authorized by candidate lookups on behalf of trusted files.
    authorized_disk_paths: RefCell<HashMap<String, PathBuf>>,
    fetcher: Fetcher,
    confine: Option<PathBuf>,
    cli_fs: FsProvider,
    auto_include: bool,
    formats: BTreeMap<String, String>,
    /// Cached raw bytes for logical manifest paths and local disk files read during this run.
    bytes_cache: RefCell<HashMap<String, Result<Vec<u8>, LoadFailure>>>,
    /// First fatal error (network-denied / offline / integrity-mismatch / fetch-failed) encountered
    /// during on-demand loading so the CLI surfaces the exact failure instead of a generic read error.
    fatal_error: RefCell<Option<LoadFailure>>,
    /// Lazily constructed Auto Include index (seeded with manifest `definitions` catalog hints).
    auto_index: RefCell<HashMap<TrustOrigin, ManifestAutoIndex>>,
}

struct ManifestAutoIndex {
    index: LibraryIndex,
    global: HashSet<String>,
    /// Local disk files discovered under `PathUsage::AutoInclude` directories (`path -> text`),
    /// kept separate from logical manifest files.
    disk_files: HashMap<String, Vec<String>>,
}

impl ManifestProvider {
    #[allow(clippy::too_many_arguments)]
    fn new(
        manifest: Manifest,
        entry_trust: TrustOrigin,
        archives: Vec<Arc<ZipArchive>>,
        origins: Origins,
        global_paths: Vec<PathBuf>,
        fetcher: Fetcher,
        confine: Option<PathBuf>,
        cli_fs: FsProvider,
        auto_include: bool,
        formats: BTreeMap<String, String>,
        registered: HashSet<String>,
        external_cross_search: bool,
    ) -> Self {
        let mut local_file_keys = HashMap::new();
        for (logical, entry) in manifest.files.iter() {
            if let Some(PhysicalSource::Local { path }) = &entry.anchored_source {
                if entry.trust.allows_local_disk() && check_confine(confine.as_deref(), Path::new(path)).is_ok() {
                    local_file_keys
                        .entry(Self::physical_identity_key(Path::new(path)))
                        .or_insert_with(|| logical.to_string());
                }
            }
        }
        Self {
            manifest,
            entry_trust,
            registered,
            external_cross_search,
            mount_id: MountId::session(),
            overrides: SessionOverrides::new(),
            archives,
            origins,
            global_paths,
            local_file_keys,

            authorized_disk_paths: RefCell::default(),
            fetcher,
            confine,
            cli_fs,
            auto_include,
            formats,
            bytes_cache: RefCell::new(HashMap::new()),
            fatal_error: RefCell::new(None),
            auto_index: RefCell::default(),
        }
    }

    /// Return any fatal fetch/integrity/offline/denied error recorded during resolution.
    pub(crate) fn fatal_error(&self) -> Option<Said> {
        self.fatal_error.borrow().as_ref().and_then(LoadFailure::to_said)
    }

    /// Upfront verify every file of a Format 1 manifest or Format 1 archive (SHA-256 + size).
    fn preload_and_verify_format1(&self, original: &Manifest) -> Result<(), Said> {
        let mut remote_jobs: Vec<(String, String, Option<IntegrityCheck>)> = Vec::new();
        for (logical, entry) in original.files.iter() {
            if let Some(PhysicalSource::Remote { url }) = &entry.anchored_source {
                remote_jobs.push((
                    logical.to_string(),
                    url.clone(),
                    Some(IntegrityCheck { sha256: entry.sha256.clone(), size: entry.size }),
                ));
            } else {
                match self.load_entry_bytes(logical, entry) {
                    Ok(bytes) => {
                        if self.manifest.files.get(logical) == Some(entry) {
                            self.bytes_cache.borrow_mut().insert(logical.to_string(), Ok(bytes));
                        }
                    }
                    Err(fail) => {
                        if let Some(said) = fail.to_said() {
                            return Err(said);
                        }
                        return Err(Said::new(codes::CLI_CANNOT_READ, format!("cannot read {logical}")));
                    }
                }
            }
        }
        if !remote_jobs.is_empty() {
            let fetch_reqs: Vec<(String, Option<IntegrityCheck>)> =
                remote_jobs.iter().map(|(_, u, c)| (u.clone(), c.clone())).collect();
            let results = self.fetcher.fetch_many(&fetch_reqs);
            for ((logical, _, _), res) in remote_jobs.into_iter().zip(results) {
                match res {
                    Ok(resp) => {
                        if self.manifest.files.get(&logical) == original.files.get(&logical) {
                            self.bytes_cache.borrow_mut().insert(logical, Ok(resp.bytes));
                        }
                    }
                    Err(err) => {
                        return Err(fetch_err_to_said(err));
                    }
                }
            }
        }
        Ok(())
    }

    fn note_fatal(&self, fail: &LoadFailure) {
        if matches!(fail, LoadFailure::Fatal { .. }) {
            let mut slot = self.fatal_error.borrow_mut();
            if slot.is_none() {
                *slot = Some(fail.clone());
            }
        }
    }

    fn verify_local_integrity(path_label: &str, entry: &FileEntry, bytes: &[u8]) -> Result<(), LoadFailure> {
        if let Some(expected_size) = entry.size {
            if bytes.len() as u64 != expected_size {
                return Err(LoadFailure::Fatal {
                    code: codes::CLI_INTEGRITY_MISMATCH,
                    message: format!("{path_label}: expected {expected_size} bytes, got {}", bytes.len()),
                });
            }
        }
        if let Some(expected_hash) = &entry.sha256 {
            let expected = normalize_sha256(expected_hash, Some(path_label))
                .map_err(|e| LoadFailure::Fatal { code: codes::CLI_INTEGRITY_MISMATCH, message: e.to_string() })?;
            let actual = hex(&sha256(bytes));
            if actual != expected {
                return Err(LoadFailure::Fatal {
                    code: codes::CLI_INTEGRITY_MISMATCH,
                    message: format!("{path_label}: SHA-256 mismatch (expected {expected}, got {actual})"),
                });
            }
        }
        Ok(())
    }

    fn load_entry_bytes(&self, logical: &str, entry: &FileEntry) -> Result<Vec<u8>, LoadFailure> {
        // Inline text takes precedence when declared as Inline source.
        if let FileSourceSpec::Text { text } = &entry.source {
            let bytes = text.as_bytes().to_vec();
            Self::verify_local_integrity(logical, entry, &bytes)?;
            return Ok(bytes);
        }
        let Some(phys) = &entry.anchored_source else {
            return Err(LoadFailure::NotFound);
        };
        match phys {
            PhysicalSource::Local { path } => {
                if !entry.trust.allows_local_disk() {
                    return Err(LoadFailure::Fatal {
                        code: codes::CLI_NETWORK_DENIED,
                        message: format!("{logical}: untrusted manifest cannot read local path {path:?}"),
                    });
                }
                let p = Path::new(path);
                if check_confine(self.confine.as_deref(), p).is_err() {
                    return Err(LoadFailure::NotFound);
                }
                match rnl_files::read_bounded(p) {
                    Ok(bytes) => {
                        Self::verify_local_integrity(logical, entry, &bytes)?;
                        Ok(bytes)
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Err(LoadFailure::TooLarge),
                    Err(_) => Err(LoadFailure::NotFound),
                }
            }
            PhysicalSource::Remote { url } => {
                if !entry.trust.allows_remote_urls() {
                    return Err(LoadFailure::Fatal {
                        code: codes::CLI_OFFLINE,
                        message: format!("{logical}: offline archive cannot fetch remote URL {url}"),
                    });
                }
                let check = IntegrityCheck { sha256: entry.sha256.clone(), size: entry.size };
                let check_opt = (!check.is_empty()).then_some(&check);
                self.fetcher.fetch_bytes(url, check_opt).map(|r| r.bytes).map_err(LoadFailure::from_fetch)
            }
            PhysicalSource::Archive { archive_id, member, .. } => {
                let zip = self.archives.get(*archive_id).ok_or(LoadFailure::NotFound)?;
                let bytes = zip.read_member(member).map_err(|e| LoadFailure::Fatal {
                    code: codes::CLI_CANNOT_READ,
                    message: format!("{logical}: {e}"),
                })?;
                Self::verify_local_integrity(logical, entry, &bytes)?;
                Ok(bytes)
            }
            PhysicalSource::Inline { .. } => {
                if let FileSourceSpec::Text { text } = &entry.source {
                    let bytes = text.as_bytes().to_vec();
                    Self::verify_local_integrity(logical, entry, &bytes)?;
                    Ok(bytes)
                } else {
                    Err(LoadFailure::NotFound)
                }
            }
            PhysicalSource::Builtin { path } => {
                rnl_view::bundled().read(path).map(|s| s.into_bytes()).ok_or(LoadFailure::NotFound)
            }
        }
    }

    fn read_disk_path_bytes(&self, disk_path: &Path) -> Result<Vec<u8>, LoadFailure> {
        if check_confine(self.confine.as_deref(), disk_path).is_err() {
            return Err(LoadFailure::NotFound);
        }
        match rnl_files::read_bounded(disk_path) {
            Ok(bytes) => Ok(bytes),
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => Err(LoadFailure::TooLarge),
            Err(_) => Err(LoadFailure::NotFound),
        }
    }

    fn authorize_disk_path(&self, disk_path: &Path) -> String {
        let key = Self::physical_identity_key(disk_path);
        if let Some(logical) = self.local_file_keys.get(&key) {
            return logical.clone();
        }
        let s = normalize(&path_str(disk_path));
        self.authorized_disk_paths.borrow_mut().insert(s.clone(), disk_path.into());
        s
    }

    fn trust(&self, from: &str) -> TrustOrigin {
        if let Some(f) = self.manifest.files.get(from) {
            f.trust
        } else if self.authorized_disk_paths.borrow().contains_key(from) {
            TrustOrigin::LocalUser
        } else {
            self.entry_trust
        }
    }
    fn visible(&self, from: &str, to: &str) -> bool {
        let trust = self.trust(from);
        trust.allows_local_disk() || self.manifest.files.get(to).is_some_and(|file| file.trust == trust)
    }

    fn load_path_bytes(&self, raw_path: &str) -> Result<Vec<u8>, LoadFailure> {
        let norm = normalize(&raw_path.replace('\\', "/"));
        if !self.visible("", &norm) {
            return Err(LoadFailure::NotFound);
        }
        if let Some(cached) = self.bytes_cache.borrow().get(&norm) {
            return cached.clone();
        }
        let result = if let Some(entry) = self.manifest.files.get(&norm) {
            self.load_entry_bytes(&norm, entry)
        } else if let Some(path) = self.authorized_disk_paths.borrow().get(&norm) {
            self.read_disk_path_bytes(path)
        } else {
            Err(LoadFailure::NotFound)
        };
        if let Err(ref fail) = result {
            self.note_fatal(fail);
        }
        self.bytes_cache.borrow_mut().insert(norm, result.clone());
        result
    }

    pub(crate) fn cached_raw_bytes(&self, path: &str) -> Option<Vec<u8>> {
        let norm = normalize(&path.replace('\\', "/"));
        self.bytes_cache.borrow().get(&norm).and_then(|r| r.as_ref().ok()).cloned()
    }

    /// Resolve a logical path to its unique physical local path on disk, if backed by `PhysicalSource::Local`.
    pub(crate) fn physical_local_path(&self, path: &str) -> Option<PathBuf> {
        let norm = normalize(&path.replace('\\', "/"));
        if let Some(entry) = self.manifest.files.get(&norm) {
            match &entry.anchored_source {
                Some(PhysicalSource::Local { path }) if entry.trust.allows_local_disk() => Some(PathBuf::from(path)),
                _ => None,
            }
        } else {
            self.authorized_disk_paths.borrow().get(&norm).cloned()
        }
    }

    fn physical_identity_key(p: &Path) -> String {
        let resolved =
            std::fs::canonicalize(p).unwrap_or_else(|_| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
        let s = normalize(&path_str(&resolved));
        if cfg!(any(windows, target_os = "macos")) {
            s.to_lowercase()
        } else {
            s
        }
    }

    /// Verify whether `solve --in-place` is allowed for `written_logical_paths`, returning the mapped
    /// physical destination paths or a `CLI_IN_PLACE_FORBIDDEN` error.
    pub(crate) fn resolve_in_place_targets(&self, written_logical_paths: &[String]) -> Result<Vec<PathBuf>, Said> {
        // Different names can denote the same file even after canonicalization.
        // Remember both the namespace key and the OS identity before any write.
        let mut names = HashMap::new();
        let mut physical = HashMap::new();
        let mut shared = HashSet::new();
        let mut seen_ids = HashSet::new();
        let disk = self.authorized_disk_paths.borrow();
        for logical in self.manifest.files.keys().chain(disk.keys().map(String::as_str)) {
            let Some(path) = self.physical_local_path(logical) else { continue };
            let key = Self::physical_identity_key(&path);
            if let Some(previous) = names.insert(key, logical) {
                shared.extend([previous, logical]);
            }
            match identity(&path) {
                Ok(id) => {
                    if let Some(previous) = physical.insert(id, logical) {
                        shared.extend([previous, logical]);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => {
                    return Err(Said::new(
                        codes::CLI_IN_PLACE_FORBIDDEN,
                        format!("--in-place cannot verify {}: {err}", path.display()),
                    ))
                }
            }
        }

        // Check every written file for non-local sources, shared physical files, and --confine.
        let mut out = Vec::with_capacity(written_logical_paths.len());
        let mut seen_dest: HashSet<String> = HashSet::new();
        for logical in written_logical_paths {
            let norm = normalize(&logical.replace('\\', "/"));
            if shared.contains(norm.as_str()) {
                let reason = format!(
                    "--in-place cannot overwrite {logical} shared by multiple manifest entries; use -o DIR instead"
                );
                return Err(Said::new(codes::CLI_IN_PLACE_FORBIDDEN, reason));
            }
            let p = if let Some(entry) = self.manifest.files.get(&norm) {
                match &entry.anchored_source {
                    Some(PhysicalSource::Local { path }) if entry.trust.allows_local_disk() => PathBuf::from(path),
                    Some(PhysicalSource::Remote { url }) => {
                        return Err(Said::new(
                            codes::CLI_IN_PLACE_FORBIDDEN,
                            format!("--in-place is not allowed for remote file {logical} ({url}); use -o DIR instead"),
                        ));
                    }
                    Some(PhysicalSource::Archive { member, .. }) => {
                        return Err(Said::new(
                            codes::CLI_IN_PLACE_FORBIDDEN,
                            format!(
                                "--in-place is not allowed for archive member {logical} ({member}); use -o DIR instead"
                            ),
                        ));
                    }
                    _ => {
                        return Err(Said::new(
                            codes::CLI_IN_PLACE_FORBIDDEN,
                            format!("--in-place is not allowed for virtual file {logical}; use -o DIR instead"),
                        ));
                    }
                }
            } else {
                self.physical_local_path(&norm).ok_or_else(|| {
                    Said::new(
                        codes::CLI_IN_PLACE_FORBIDDEN,
                        format!("--in-place cannot resolve a writable local file for {logical}; use -o DIR instead"),
                    )
                })?
            };
            check_confine(self.confine.as_deref(), &p).map_err(|reason| {
                Said::new(codes::CLI_IN_PLACE_FORBIDDEN, format!("--in-place refused for {logical}: {reason}"))
            })?;
            let id = identity(&p).map_err(|e| {
                Said::new(codes::CLI_IN_PLACE_FORBIDDEN, format!("--in-place cannot verify {logical}: {e}"))
            })?;
            // Other names of this file may not appear in the manifest at all.
            #[cfg(unix)]
            let links = {
                use std::os::unix::fs::MetadataExt;
                std::fs::metadata(&p).map(|meta| meta.nlink())
            };
            #[cfg(windows)]
            let links = winapi_util::file::information(id.as_file()).map(|info| info.number_of_links());
            #[cfg(any(unix, windows))]
            if links.map_err(|e| {
                Said::new(
                    codes::CLI_IN_PLACE_FORBIDDEN,
                    format!("--in-place cannot check hard links for {logical}: {e}"),
                )
            })? > 1
            {
                return Err(Said::new(
                    codes::CLI_IN_PLACE_FORBIDDEN,
                    format!("--in-place refused for {logical}: multiple hard links; use -o DIR instead"),
                ));
            }
            if !seen_dest.insert(Self::physical_identity_key(&p)) || !seen_ids.insert(id) {
                return Err(Said::new(
                    codes::CLI_IN_PLACE_FORBIDDEN,
                    format!("--in-place would write {} more than once; use -o DIR instead", p.display()),
                ));
            }
            out.push(p);
        }
        Ok(out)
    }

    /// Pre-check `--in-place` on the entry before running the solver so remote, archive, virtual,
    /// or shared-physical manifests fail immediately without wasting solver work.
    pub(crate) fn check_in_place_entry(&self, entry: &str) -> Result<(), Said> {
        let _ = self.resolve_in_place_targets(&[entry.to_string()])?;
        Ok(())
    }

    /// Resolve every destination, including unchanged dependencies, before creating any directory.
    pub(crate) fn plan(&self, run: &SolveRun, target: &Target, comments: bool) -> Result<OutputPlan, Said> {
        let paths: Vec<_> = run.files.iter().map(|f| f.path.clone()).collect();
        let mut plan = OutputPlan { writes: Vec::new(), copies: Vec::new(), outside: Vec::new() };
        let Target::Dir(dir) = target else {
            plan.writes = self.resolve_in_place_targets(&paths)?;
            return Ok(plan);
        };
        if paths.is_empty() {
            return Ok(plan);
        }
        let mut inputs = self.origins.manifests.clone();
        inputs.extend(self.manifest.files.keys().filter_map(|p| self.physical_local_path(p)));
        inputs.extend(self.bytes_cache.borrow().keys().filter_map(|p| self.physical_local_path(p)));
        let mut seen = HashSet::new();
        for path in paths.iter().chain(run.read.iter()) {
            if !seen.insert(path) {
                continue;
            }
            let Some(rel) = safe_relative_output(path, &run.entry) else {
                if paths.contains(path) {
                    return Err(Said::new(
                        codes::SOLVE_DESTINATION_OUTSIDE_DIR,
                        format!("{path} has no relative destination under {}", dir.display()),
                    ));
                }
                plan.outside.push(path.clone());
                continue;
            };
            let dest = dir.join(&rel);
            if paths.contains(path) {
                plan.writes.push(dest.clone());
            } else if let Some(raw) = self.cached_raw_bytes(path) {
                plan.copies.push((dest.clone(), raw));
            } else {
                plan.outside.push(path.clone());
                continue;
            }
            if comments {
                if let Some(source) = self.physical_local_path(path) {
                    plan.sidecars(&source, &dest, &mut inputs)?;
                }
            }
        }
        let mut identities = HashSet::new();
        let mut names = HashSet::new();
        for path in inputs {
            if !names.insert(Self::physical_identity_key(&path)) {
                continue;
            }
            match identity(&path) {
                Ok(id) => {
                    identities.insert(id);
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(output_error(&path, &e.to_string())),
            }
        }
        let mut destinations = HashSet::new();
        for dest in plan.destinations() {
            let mut parent = dest.as_path();
            while !parent.exists() {
                if parent.is_symlink() {
                    return Err(output_error(&dest, "unresolved output link"));
                }
                let Some(up) = parent.parent().filter(|p| !p.as_os_str().is_empty()) else {
                    parent = Path::new(".");
                    break;
                };
                parent = up;
            }
            if (parent == dest && !parent.is_file()) || (parent != dest && !parent.is_dir()) {
                return Err(output_error(&dest, "invalid output path"));
            }
            let key = if parent == Path::new(".") {
                Self::physical_identity_key(&dest)
            } else {
                Self::physical_identity_key(
                    &std::fs::canonicalize(parent)
                        .map_err(|e| output_error(&dest, &e.to_string()))?
                        .join(dest.strip_prefix(parent).unwrap()),
                )
            };
            if names.contains(&key)
                || !destinations.insert(key)
                || (dest.exists()
                    && !identities.insert(identity(&dest).map_err(|e| output_error(&dest, &e.to_string()))?))
            {
                return Err(output_error(&dest, "destination is an input file or another output"));
            }
        }
        for key in &destinations {
            if Path::new(key).ancestors().skip(1).any(|p| destinations.contains(&path_str(p))) {
                return Err(output_error(Path::new(key), "a parent is also an output"));
            }
        }
        Ok(plan)
    }

    pub(crate) fn write_solve(
        &self,
        run: &SolveRun,
        plan: OutputPlan,
        encoding: OutputEncoding,
    ) -> Result<Writing, Said> {
        let mut out = Writing { outside: plan.outside, ..Writing::default() };
        let encoded = run
            .files
            .iter()
            .map(|f| {
                encode(self.cached_raw_bytes(&f.path).as_deref(), &f.text, encoding)
                    .map_err(|e| Said::new(codes::CODEC_LATIN1_UNREPRESENTABLE, format!("{}: {e}", f.path)))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let writes = plan.writes.into_iter().zip(encoded).map(|(dest, bytes)| (dest, bytes, true));
        for (dest, bytes, changed) in writes.chain(plan.copies.into_iter().map(|(p, b)| (p, b, false))) {
            let parent = dest.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            if let Err(e) = std::fs::create_dir_all(parent).and_then(|()| rnl_files::atomic::write(&dest, &bytes)) {
                out.error = Some(format!("cannot write {}: {e}", dest.display()));
                break;
            }
            if changed {
                out.written.push(dest)
            } else {
                out.copied.push(dest)
            }
        }
        Ok(out)
    }

    fn paths(&self, from: &str, usage: PathUsage, local: bool) -> Vec<&PathEntry> {
        let paths = if local {
            self.manifest.files.get(from).map_or(&[][..], |f| f.paths.as_slice())
        } else {
            &self.manifest.paths
        };
        let trust = self.trust(from);
        paths.iter().filter(|p| p.supports(usage) && (trust.allows_local_disk() || p.trust == trust)).collect()
    }
    fn in_directory(&self, logical: &str, directory: &PathEntry) -> bool {
        if let (Some(root), Some(anchored)) = (self.origins.roots.get(logical), directory.anchored.as_ref()) {
            if directory.trust.allows_local_disk() {
                return join(root, &directory.path) == *anchored;
            }
        }
        true
    }

    fn include_candidates_for_entries(&self, entries: &[&PathEntry], name: &str, out: &mut Vec<String>) {
        for entry in entries {
            // 1. Match declared logical manifest files under `entry.path`.
            let logical_dir = normalize(&entry.path.replace('\\', "/"));
            let direct_logical = join(&logical_dir, name);
            if self.in_directory(&direct_logical, entry)
                && self.manifest.files.contains_key(&direct_logical)
                && !out.contains(&direct_logical)
            {
                out.push(direct_logical);
            }
            if entry.subfolders {
                for f in self.manifest.files.keys() {
                    if self.in_directory(f, entry)
                        && path_in_dir(f, &logical_dir, true)
                        && f.rsplit('/').next() == Some(name)
                    {
                        let s = f.to_string();
                        if !out.contains(&s) {
                            out.push(s);
                        }
                    }
                }
            }
            // 2. Match local disk directories when trust allows local disk.
            if entry.trust.allows_local_disk() {
                if let Some(anchored) = &entry.anchored {
                    let dir_path = Path::new(anchored);
                    if dir_path.is_dir() && check_confine(self.confine.as_deref(), dir_path).is_ok() {
                        let mut dirs = vec![dir_path.to_path_buf()];
                        if entry.subfolders {
                            dirs.extend(rnl_files::walk::subfolders(dir_path, rnl_files::walk::PATH_SUBFOLDERS).0);
                        }
                        for d in dirs {
                            let cand = d.join(name);
                            if cand.is_file() && check_confine(self.confine.as_deref(), &cand).is_ok() {
                                let s = self.authorize_disk_path(&cand);
                                if !out.contains(&s) {
                                    out.push(s);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn package_candidates_for_entries(&self, entries: &[&PathEntry], name: &str, out: &mut Vec<String>) {
        for entry in entries {
            let logical_dir = normalize(&entry.path.replace('\\', "/"));
            let mut group: Vec<String> = self
                .manifest
                .files
                .keys()
                .filter(|f| self.in_directory(f, entry) && package_in_path_entry(f, &logical_dir, entry.subfolders))
                .map(str::to_string)
                .collect();
            prefer_filename(&mut group, name);
            let direct = join(&logical_dir, &format!("{name}.rnl"));
            group.sort_by_key(|p| p != &direct);
            for p in group {
                if !out.contains(&p) {
                    out.push(p);
                }
            }

            if entry.trust.allows_local_disk() {
                if let Some(anchored) = &entry.anchored {
                    let dir_path = Path::new(anchored);
                    if dir_path.is_dir() && check_confine(self.confine.as_deref(), dir_path).is_ok() {
                        let mut dirs = vec![dir_path.to_path_buf()];
                        if entry.subfolders {
                            dirs.extend(rnl_files::walk::subfolders(dir_path, rnl_files::walk::PATH_SUBFOLDERS).0);
                        }
                        for d in dirs {
                            let mut files = rnl_files::provider::directory_packages(&d);
                            files.retain(|p| check_confine(self.confine.as_deref(), Path::new(p)).is_ok());
                            prefer_filename(&mut files, name);
                            let direct = path_str(&d.join(format!("{name}.rnl")));
                            files.sort_by_key(|p| p != &direct);
                            for p in files {
                                let s = self.authorize_disk_path(Path::new(&p));
                                if !out.contains(&s) {
                                    out.push(s);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    fn pool_include_candidates(&self, name: &str, out: &mut Vec<String>) {
        for p in &self.manifest.pool {
            if p.rsplit('/').next() == Some(name) && !out.contains(p) {
                out.push(p.clone());
            }
        }
        if self.external_cross_search {
            for p in self.manifest.files.keys() {
                if p.rsplit('/').next() == Some(name) {
                    let s = p.to_string();
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
            }
        }
    }

    fn pool_package_candidates(&self, name: &str, out: &mut Vec<String>) {
        let mut group: Vec<String> =
            self.manifest.pool.iter().filter(|p| p.to_ascii_lowercase().ends_with(".rnl")).cloned().collect();
        if self.external_cross_search {
            for p in self.manifest.files.keys() {
                if p.to_ascii_lowercase().ends_with(".rnl") {
                    let s = p.to_string();
                    if !group.contains(&s) {
                        group.push(s);
                    }
                }
            }
        }
        prefer_filename(&mut group, name);
        for p in group {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }

    fn ensure_auto_index(&self, from: &str) {
        let trust = self.trust(from);
        if self.auto_index.borrow().contains_key(&trust) {
            return;
        }
        let mut index = LibraryIndex::default();
        index.set_formats(self.formats.clone());

        // Seed metadata catalog from manifest `definitions` (lazy: no network fetch for cataloged files!).
        let mut catalog: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (logical, entry) in self.manifest.files.iter() {
            if let Some(defs) = &entry.definitions {
                catalog.insert(logical.to_string(), defs.clone());
            }
        }
        index.set_catalog(catalog);

        // Index only already-local / archive / inline / preloaded pool & subckt-PATH files (never eager-fetch remote!).
        let mut to_index: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        let mut push_if_indexable = |logical: &str| {
            if !self.visible(from, logical) || !seen.insert(logical.to_string()) {
                return;
            }
            if let Some(entry) = self.manifest.files.get(logical) {
                if entry.definitions.is_some() {
                    return;
                }
                let is_uncached_remote = matches!(entry.anchored_source, Some(PhysicalSource::Remote { .. }))
                    && !self.bytes_cache.borrow().contains_key(logical);
                if is_uncached_remote {
                    return;
                }
            }
            to_index.push(logical.to_string());
        };

        for p in &self.manifest.pool {
            push_if_indexable(p);
        }
        for (logical, entry) in self.manifest.files.iter() {
            if entry.definitions.is_none() {
                let in_scope = self
                    .manifest
                    .paths
                    .iter()
                    .any(|e| e.supports(PathUsage::AutoInclude) && path_in_dir(logical, &e.path, e.subfolders));
                let in_file = self.manifest.files.values().any(|f| {
                    f.paths
                        .iter()
                        .any(|e| e.supports(PathUsage::AutoInclude) && path_in_dir(logical, &e.path, e.subfolders))
                });
                if in_scope || in_file {
                    push_if_indexable(logical);
                }
            }
        }

        // Collect local disk files from `PathUsage::AutoInclude` PathEntries (subject to TrustOrigin & --confine).
        let mut disk_files: HashMap<String, Vec<String>> = HashMap::new();
        let mut all_auto_paths: Vec<&PathEntry> =
            self.manifest.paths.iter().filter(|e| e.supports(PathUsage::AutoInclude)).collect();
        for f in self.manifest.files.values() {
            all_auto_paths.extend(f.paths.iter().filter(|e| e.supports(PathUsage::AutoInclude)));
        }
        for pe in all_auto_paths {
            if !trust.allows_local_disk() || !pe.trust.allows_local_disk() {
                continue;
            }
            let Some(anchored) = &pe.anchored else { continue };
            let key = format!("{}#{}", anchored, pe.subfolders);
            if disk_files.contains_key(&key) {
                continue;
            }
            let dir = Path::new(anchored);
            if !dir.is_dir() || check_confine(self.confine.as_deref(), dir).is_err() {
                disk_files.insert(key, Vec::new());
                continue;
            }
            let listed = rnl_files::walk::path_listing(dir, pe.subfolders)
                .map(|l| {
                    l.files
                        .into_iter()
                        .filter(|p| check_confine(self.confine.as_deref(), p).is_ok())
                        .map(|p| self.authorize_disk_path(&p))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            for f in &listed {
                push_if_indexable(f);
            }
            disk_files.insert(key, listed);
        }

        // Read texts for `to_index` via a temporary MemoryProvider so `index.update` does not re-enter `auto_index`.
        let mut global = HashSet::new();
        if trust.allows_global_env_fallback() {
            for dir in &self.global_paths {
                if check_confine(self.confine.as_deref(), dir).is_err() {
                    continue;
                }
                if let Ok(list) = rnl_files::walk::path_listing(dir, false) {
                    for p in list.files {
                        if check_confine(self.confine.as_deref(), &p).is_ok() {
                            let path = self.authorize_disk_path(&p);
                            push_if_indexable(&path);
                            global.insert(path);
                        }
                    }
                }
            }
        }
        let mut mem = MemoryProvider::default();
        for p in &to_index {
            if let Ok(bytes) = self.load_path_bytes(p) {
                mem.insert(p, &decode(&bytes));
            }
        }
        let pool = FilePool { files: &mem, paths: &to_index };
        index.update(&to_index, &pool, false);

        self.auto_index.borrow_mut().insert(trust, ManifestAutoIndex { index, disk_files, global });
    }
}

impl Provider for ManifestProvider {
    fn read(&self, path: &str) -> Option<String> {
        self.load_path_bytes(path).ok().map(|b| decode(&b))
    }

    fn too_large(&self, path: &str) -> bool {
        matches!(self.load_path_bytes(path), Err(LoadFailure::TooLarge))
    }

    fn base_dir(&self, from: &str) -> Option<String> {
        // Format 2 stores an absolute physical parent for nested units.
        // Keep that for disk fallback only, never as a logical output path.
        self.origins
            .bases
            .get(from)
            .cloned()
            .or_else(|| self.manifest.files.get(from)?.base_dir.clone().filter(|p| !Path::new(p).is_absolute()))
    }
    fn registers_package(&self, path: &str) -> bool {
        self.registered.contains(path)
    }
    fn allows_reference(&self, from: &str, to: &str) -> bool {
        self.visible(from, to)
    }
    fn relative_path(&self, from: &str, base: &str, target: &str) -> Option<String> {
        let logical = join(base, target);
        // Explicit mappings survive a patch that moves the physical source.
        if self.manifest.files.contains_key(&logical) {
            return Some(if self.visible(from, &logical) { logical } else { String::new() });
        }
        if !self.trust(from).allows_local_disk() {
            return Some(String::new());
        }
        let file = self.manifest.files.get(from);
        let physical = if let Some(dir) = file.and_then(|f| f.base_dir.as_ref()).filter(|d| Path::new(d).is_absolute())
        {
            join(dir, target)
        } else if let Some(PhysicalSource::Local { path }) =
            file.filter(|f| f.base_dir.is_none()).and_then(|f| f.anchored_source.as_ref())
        {
            join(&dirname(path), target)
        } else if let Some(parent) = self.authorized_disk_paths.borrow().get(from) {
            join(&dirname(&path_str(parent)), target)
        } else if let Some(root) = self.origins.roots.get(from) {
            join(root, &logical)
        } else {
            logical.clone()
        };
        if Path::new(&physical).is_absolute() && check_confine(self.confine.as_deref(), Path::new(&physical)).is_ok() {
            // Keep an unlisted relative dependency under its logical name for
            // solve copies. Never retarget another root's existing mapping.
            let disk = Path::new(&physical);
            if !self.manifest.files.contains_key(&logical)
                && disk.is_file()
                && safe_relative_output(&logical, "").is_some()
                && !self.local_file_keys.contains_key(&Self::physical_identity_key(disk))
            {
                let mut paths = self.authorized_disk_paths.borrow_mut();
                if paths.entry(logical.clone()).or_insert_with(|| disk.into()) == disk {
                    return Some(logical);
                }
            }
            return Some(self.authorize_disk_path(disk));
        }
        Some(String::new())
    }
    fn redirect_include(&self, from: &str, target: &str, section: Option<&str>) -> Option<RedirectedInclude> {
        let norm = normalize(&from.replace('\\', "/"));
        let hit = resolve_include_redirect(&self.mount_id, &self.manifest, &self.overrides, &norm, target, section)?;
        if !self.visible(from, &hit.to) {
            return Some(RedirectedInclude { path: String::new(), section: None });
        }
        Some(RedirectedInclude { path: normalize(&hit.to.replace('\\', "/")), section: hit.section })
    }

    fn include_candidates(&self, name: &str) -> Vec<String> {
        self.include_candidates_from("", name)
    }
    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.include_candidates_for_entries(&self.paths(from, PathUsage::Include, true), name, &mut out);
        self.pool_include_candidates(name, &mut out);
        self.include_candidates_for_entries(&self.paths(from, PathUsage::Include, false), name, &mut out);
        if self.trust(from).allows_global_env_fallback() {
            for path in self.cli_fs.include_candidates(name) {
                if check_confine(self.confine.as_deref(), Path::new(&path)).is_ok() {
                    let path = self.authorize_disk_path(Path::new(&path));
                    if !out.contains(&path) {
                        out.push(path);
                    }
                }
            }
        }
        out.retain(|p| self.visible(from, p));
        out
    }

    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        let norm = normalize(&from.replace('\\', "/"));
        let hit = resolve_package_redirect(&self.mount_id, &self.manifest, &self.overrides, &norm, name, version)?;
        if !self.visible(from, &hit.to) {
            return Some(String::new());
        }
        Some(normalize(&hit.to.replace('\\', "/")))
    }

    fn package_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for rule in self.manifest.redirects.package.values() {
            match rule {
                rnl_manifest::PackageRule::Direct { to } => {
                    let s = normalize(&to.replace('\\', "/"));
                    if !out.contains(&s) {
                        out.push(s);
                    }
                }
                rnl_manifest::PackageRule::Versions { versions } => {
                    for to in versions.values() {
                        let s = normalize(&to.replace('\\', "/"));
                        if !out.contains(&s) {
                            out.push(s);
                        }
                    }
                }
            }
        }
        let scope_entries = self.paths("", PathUsage::Package, false);
        self.pool_package_candidates("", &mut out);
        self.package_candidates_for_entries(&scope_entries, "", &mut out);
        if self.entry_trust.allows_global_env_fallback() {
            for p in self.cli_fs.package_files() {
                let s = self.authorize_disk_path(Path::new(&p));
                if !out.contains(&s) {
                    out.push(s);
                }
            }
        }
        out.retain(|p| self.visible("", p));
        out
    }

    fn package_candidates(&self, name: &str) -> Vec<String> {
        self.package_candidates_from("", name)
    }
    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.package_candidates_for_entries(&self.paths(from, PathUsage::Package, true), name, &mut out);
        self.pool_package_candidates(name, &mut out);
        self.package_candidates_for_entries(&self.paths(from, PathUsage::Package, false), name, &mut out);
        if self.trust(from).allows_global_env_fallback() {
            for path in self.cli_fs.package_candidates(name) {
                if check_confine(self.confine.as_deref(), Path::new(&path)).is_ok() {
                    let path = self.authorize_disk_path(Path::new(&path));
                    if !out.contains(&path) {
                        out.push(path);
                    }
                }
            }
        }
        out.retain(|p| self.visible(from, p));
        out
    }

    fn auto_include(&self) -> Option<&dyn LibraryLookup> {
        self.auto_include.then_some(self as &dyn LibraryLookup)
    }

    fn path_key(&self, path: &str) -> String {
        let norm = normalize(&path.replace('\\', "/"));
        // Logical manifest paths are always case-sensitive across platforms; local absolute paths follow OS.
        if self.manifest.files.contains_key(&norm) {
            norm
        } else {
            self.cli_fs.path_key(&norm)
        }
    }
}

impl LibraryLookup for ManifestProvider {
    fn candidates(&self, name: &str, case_sensitive: bool) -> Vec<LibraryDefinition> {
        self.candidates_from("", name, case_sensitive)
    }
    fn candidates_from(&self, from: &str, name: &str, case_sensitive: bool) -> Vec<LibraryDefinition> {
        self.candidate_groups(from, name, case_sensitive).into_iter().find(|g| !g.is_empty()).unwrap_or_default()
    }
    fn candidate_groups(&self, from: &str, name: &str, case_sensitive: bool) -> Vec<Vec<LibraryDefinition>> {
        self.candidate_groups_with(from, name, case_sensitive, &[])
    }
    fn candidate_groups_with(
        &self,
        from: &str,
        name: &str,
        case_sensitive: bool,
        known: &[LibraryDefinition],
    ) -> Vec<Vec<LibraryDefinition>> {
        self.ensure_auto_index(from);
        let indexes = self.auto_index.borrow();
        let state = &indexes[&self.trust(from)];
        let all: Vec<_> = state
            .index
            .candidates_with(name, case_sensitive, known)
            .into_iter()
            .filter(|d| self.visible(from, &d.path))
            .collect();
        let matches = |d: &LibraryDefinition, p: &PathEntry| {
            (self.in_directory(&d.path, p) && path_in_dir(&d.path, &p.path, p.subfolders))
                || p.anchored.as_ref().is_some_and(|dir| {
                    state
                        .disk_files
                        .get(&format!("{}#{}", dir, p.subfolders))
                        .is_some_and(|files| files.contains(&d.path))
                })
        };
        let local = self.paths(from, PathUsage::AutoInclude, true);
        let scope = self.paths(from, PathUsage::AutoInclude, false);
        let rank = |d: &LibraryDefinition| {
            if local.iter().any(|p| matches(d, p)) {
                0
            } else if self.manifest.pool.contains(&d.path)
                || self.manifest.files.get(&d.path).is_some_and(|f| f.definitions.is_some())
                || scope.iter().any(|p| matches(d, p))
            {
                1
            } else if state.global.contains(&d.path) {
                2
            } else {
                3
            }
        };
        let mut groups = vec![Vec::new(), Vec::new(), Vec::new()];
        for d in all {
            if let Some(group) = groups.get_mut(rank(&d)) {
                group.push(d);
            }
        }
        groups
    }
    fn definitions(&self, path: &str) -> Vec<LibraryDefinition> {
        self.ensure_auto_index(path);
        self.auto_index.borrow()[&self.trust(path)].index.definitions(path)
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

fn safe_relative_output(path: &str, entry: &str) -> Option<String> {
    let norm = normalize(&path.replace('\\', "/"));
    let is_safe_rel = |p: &str| {
        !p.is_empty()
            && !p.starts_with('/')
            && p.as_bytes().get(1) != Some(&b':')
            && !p.split('/').any(|s| s.is_empty() || s == "." || s == "..")
    };
    if is_safe_rel(&norm) {
        return Some(norm);
    }
    let base = dirname(&normalize(&entry.replace('\\', "/")));
    if !base.is_empty() {
        if let Some(rel) = relative_to(&norm, &base) {
            if is_safe_rel(rel) {
                return Some(rel.to_string());
            }
        }
    }
    None
}

impl OutputPlan {
    fn sidecars(&mut self, source: &Path, dest: &Path, inputs: &mut Vec<PathBuf>) -> Result<(), Said> {
        let Some(dir) = source.parent() else { return Ok(()) };
        let Some(name) = source.file_name().and_then(|s| s.to_str()) else { return Ok(()) };
        const END: &str = ".comment.rnl";
        if name.to_ascii_lowercase().ends_with(END) {
            return Ok(());
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return Ok(()) };
        let mut names: std::collections::BTreeSet<_> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| {
                n.to_ascii_lowercase().ends_with(END)
                    && n.get(..name.len()).is_some_and(|p| {
                        if cfg!(any(windows, target_os = "macos")) {
                            p.eq_ignore_ascii_case(name)
                        } else {
                            p == name
                        }
                    })
                    && n[name.len()..].starts_with('.')
            })
            .collect();
        while names.len() > 1000 {
            names.pop_last();
        }
        for n in names {
            let src = dir.join(&n);
            if src.is_symlink() || !src.is_file() {
                continue;
            }
            let suffix = &n[name.len()..];
            if !suffix.eq_ignore_ascii_case(END)
                && !crate::solver_args::comment_file_confirms(
                    &src,
                    &std::fs::canonicalize(source).unwrap_or(source.into()),
                )
            {
                continue;
            }
            // The comment body is copied byte for byte. Renaming the sibling
            // would leave its original include pointing at another file.
            if source.file_name() != dest.file_name() {
                let reason = format!(
                    "--with-comments cannot preserve the reference to {name} when copying to {}; \
                     use the same filename or omit --with-comments",
                    dest.display()
                );
                return Err(output_error(&src, &reason));
            }
            let to = dest.with_file_name(&n);
            let bytes = rnl_files::read_bounded(&src).map_err(|e| output_error(&src, &e.to_string()))?;
            self.copies.push((to, bytes));
            inputs.push(src);
        }
        Ok(())
    }
}

#[cfg(all(test, windows))]
#[test]
fn patch_at_a_drive_root_keeps_its_physical_anchor() {
    let base =
        parse_manifest_str(r#"{"format":3,"files":{"top.sp":{}}}"#, &ParseOptions::local_user("C:/old")).unwrap();
    let opts = local_options(Path::new("D:/patch.json"));
    let patch = serde_json::json!({"format":3,"files":{"top.sp":{"baseDir":""}}});
    let merged = merge_patch_value(&base, &patch, &opts).unwrap();
    let mut origins = Origins::default();
    origins.record(&merged, &patch, &opts);
    assert_eq!(origins.bases["top.sp"], "");
    let dir = merged.files.get("top.sp").unwrap().base_dir.as_deref().unwrap();
    assert_eq!(dir, "D:/");
    assert!(Path::new(dir).is_absolute());
    assert_eq!(join(dir, "dep.sp"), "D:/dep.sp");
}
