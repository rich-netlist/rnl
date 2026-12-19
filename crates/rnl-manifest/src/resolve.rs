//! Scope-isolated resolution, session overrides, transactional library dissolve and rules fingerprinting.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::error::ManifestError;
use crate::identity::{normalize_include_key, LogicalFileId, MountId};
use crate::merge::merge_path_entries;
use crate::ordered::OrderedMap;
use crate::schema::{
    CompatMode, Format3Limits, IncludeRedirectTarget, IncludeRule, Manifest, PackageRule, PathEntry, PathUsage,
    RedirectTable, SubcktRule, SubcktTarget,
};
use crate::validate::validate_manifest;

/// Session-scoped runtime overrides keyed by `(mountId, logicalPath)` (never mutates mounted manifests).
///
/// Unloading a mounted library clears its entries via [`SessionOverrides::clear_mount`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionOverrides {
    by_file: HashMap<LogicalFileId, RedirectTable>,
}

impl SessionOverrides {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.by_file.is_empty()
    }

    pub fn get(&self, id: &LogicalFileId) -> Option<&RedirectTable> {
        self.by_file.get(id)
    }

    pub fn set_include(&mut self, id: LogicalFileId, raw_match: &str, rule: IncludeRule) {
        let key = normalize_include_key(raw_match);
        self.by_file.entry(id).or_default().include.insert(key, rule);
    }

    pub fn clear_include(&mut self, id: &LogicalFileId, raw_match: &str) -> bool {
        let key = normalize_include_key(raw_match);
        let removed = self.by_file.get_mut(id).and_then(|t| t.include.remove(&key)).is_some();
        self.prune_if_empty(id);
        removed
    }

    pub fn set_package(&mut self, id: LogicalFileId, package_name: impl Into<String>, rule: PackageRule) {
        self.by_file.entry(id).or_default().package.insert(package_name.into(), rule);
    }

    pub fn clear_package(&mut self, id: &LogicalFileId, package_name: &str) -> bool {
        let removed = self.by_file.get_mut(id).and_then(|t| t.package.remove(package_name)).is_some();
        self.prune_if_empty(id);
        removed
    }

    pub fn set_subckt(&mut self, id: LogicalFileId, master: impl Into<String>, rule: SubcktRule) {
        self.by_file.entry(id).or_default().subckt.insert(master.into(), rule);
    }

    pub fn clear_subckt(&mut self, id: &LogicalFileId, master: &str) -> bool {
        let removed = self.by_file.get_mut(id).and_then(|t| t.subckt.remove(master)).is_some();
        self.prune_if_empty(id);
        removed
    }

    /// Remove all overrides attached to `mount_id` (called when unloading a mounted library).
    pub fn clear_mount(&mut self, mount_id: &MountId) {
        self.by_file.retain(|k, _| &k.mount_id != mount_id);
    }

    fn prune_if_empty(&mut self, id: &LogicalFileId) {
        if self.by_file.get(id).is_some_and(RedirectTable::is_empty) {
            self.by_file.remove(id);
        }
    }
}

/// Which precedence tier produced a resolved redirect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RuleOrigin {
    SessionOverride,
    FileRule,
    Format2UnitContext,
    ScopeRule,
}

/// Result of resolving an explicit `.include` / `.lib` / `ahdl_include` redirect (single-hop).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedIncludeRedirect {
    pub to: String,
    /// `None` = keep caller's section, `Some(None)` = strip section, `Some(Some(s))` = rewrite to `s`.
    pub section: Option<Option<String>>,
    pub origin: RuleOrigin,
}

/// Result of resolving a `@USE-PACKAGE` / `@USE-ALIASES` redirect (single-hop).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedPackageRedirect {
    pub to: String,
    pub origin: RuleOrigin,
}

/// One concrete subcircuit binding candidate with complete logical target identity.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BoundCandidate {
    pub mount_id: MountId,
    pub logical_path: String,
    pub definition: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Result of resolving a subcircuit instantiation binding.
///
/// `primary` is always the deterministic parent interface (first entry of a multi-version array);
/// `candidates` lists all choices when multi-version selection is available.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedSubcktBinding {
    pub primary: BoundCandidate,
    pub candidates: Vec<BoundCandidate>,
    pub origin: RuleOrigin,
}

/// Resolve an explicit include directive from `from` (single-hop; exact section wins over `"*"`).
///
/// Precedence: session override → file-level redirect → scope-level redirect.
pub fn resolve_include_redirect(
    mount_id: &MountId,
    manifest: &Manifest,
    overrides: &SessionOverrides,
    from: &str,
    raw_target: &str,
    section: Option<&str>,
) -> Option<ResolvedIncludeRedirect> {
    let key = normalize_include_key(raw_target);
    let file_id = LogicalFileId::new(mount_id.clone(), from);

    if let Some(table) = overrides.get(&file_id) {
        if let Some(hit) = match_include_rule(&table.include, &key, section) {
            return Some(ResolvedIncludeRedirect {
                to: hit.to.clone(),
                section: hit.section.clone(),
                origin: RuleOrigin::SessionOverride,
            });
        }
    }
    if let Some(entry) = manifest.files.get(from) {
        if let Some(hit) = match_include_rule(&entry.redirects.include, &key, section) {
            return Some(ResolvedIncludeRedirect {
                to: hit.to.clone(),
                section: hit.section.clone(),
                origin: RuleOrigin::FileRule,
            });
        }
    }
    if let Some(hit) = match_include_rule(&manifest.redirects.include, &key, section) {
        return Some(ResolvedIncludeRedirect {
            to: hit.to.clone(),
            section: hit.section.clone(),
            origin: RuleOrigin::ScopeRule,
        });
    }
    None
}

fn match_include_rule<'a>(
    map: &'a OrderedMap<IncludeRule>,
    key: &str,
    section: Option<&str>,
) -> Option<&'a IncludeRedirectTarget> {
    let rule = map.get(key)?;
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

/// Resolve a `@USE-PACKAGE` / `@USE-ALIASES` redirect from `from` (single-hop; exact version wins over `"*"`).
///
/// Precedence: session override → file-level redirect → scope-level redirect.
pub fn resolve_package_redirect(
    mount_id: &MountId,
    manifest: &Manifest,
    overrides: &SessionOverrides,
    from: &str,
    package_name: &str,
    version: Option<&str>,
) -> Option<ResolvedPackageRedirect> {
    let file_id = LogicalFileId::new(mount_id.clone(), from);

    if let Some(table) = overrides.get(&file_id) {
        if let Some(to) = match_package_rule(&table.package, package_name, version) {
            return Some(ResolvedPackageRedirect { to: to.to_string(), origin: RuleOrigin::SessionOverride });
        }
    }
    if let Some(entry) = manifest.files.get(from) {
        if let Some(to) = match_package_rule(&entry.redirects.package, package_name, version) {
            return Some(ResolvedPackageRedirect { to: to.to_string(), origin: RuleOrigin::FileRule });
        }
    }
    if let Some(to) = match_package_rule(&manifest.redirects.package, package_name, version) {
        return Some(ResolvedPackageRedirect { to: to.to_string(), origin: RuleOrigin::ScopeRule });
    }
    None
}

fn match_package_rule<'a>(map: &'a OrderedMap<PackageRule>, name: &str, version: Option<&str>) -> Option<&'a str> {
    let rule = map.get(name)?;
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

/// Resolve a subcircuit binding for an instance of `master` written in `from`.
///
/// Precedence (closing C02):
/// 1. Session override for `(mount_id, from)`
/// 2. File-level `redirects.subckt` of `from`
/// 3. Format 2 document-wide unit context `uses` (applies to entry AND all its `.include` files!)
/// 4. Scope top-level `redirects.subckt`
pub fn resolve_subckt_binding(
    mount_id: &MountId,
    manifest: &Manifest,
    overrides: &SessionOverrides,
    active_unit_id: Option<&str>,
    from: &str,
    master: &str,
    case_sensitive: bool,
) -> Option<ResolvedSubcktBinding> {
    let file_id = LogicalFileId::new(mount_id.clone(), from);

    if let Some(table) = overrides.get(&file_id) {
        if let Some(rule) = lookup_subckt_rule(&table.subckt, master, case_sensitive) {
            return Some(build_resolved_subckt(mount_id, manifest, master, rule, RuleOrigin::SessionOverride));
        }
    }
    if let Some(entry) = manifest.files.get(from) {
        if let Some(rule) = lookup_subckt_rule(&entry.redirects.subckt, master, case_sensitive) {
            return Some(build_resolved_subckt(mount_id, manifest, master, rule, RuleOrigin::FileRule));
        }
    }
    if let (Some(unit_id), CompatMode::Format2 { units, .. }) = (active_unit_id, &manifest.compat) {
        if let Some(unit) = units.get(unit_id) {
            let found = unit.uses.iter().find(|u| names_match(&u.name, master, case_sensitive));
            if let Some(u) = found {
                let target_entry = manifest.files.get(&u.target_logical_path);
                let cand = BoundCandidate {
                    mount_id: mount_id.clone(),
                    logical_path: u.target_logical_path.clone(),
                    definition: u.definition.clone(),
                    symbol: u.symbol.clone().or_else(|| target_entry.and_then(|e| e.symbol.clone())),
                    label: target_entry.and_then(|e| e.label.clone()),
                };
                return Some(ResolvedSubcktBinding {
                    primary: cand.clone(),
                    candidates: vec![cand],
                    origin: RuleOrigin::Format2UnitContext,
                });
            }
        }
    }
    if let Some(rule) = lookup_subckt_rule(&manifest.redirects.subckt, master, case_sensitive) {
        return Some(build_resolved_subckt(mount_id, manifest, master, rule, RuleOrigin::ScopeRule));
    }
    None
}

fn names_match(a: &str, b: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        a == b
    } else {
        a.eq_ignore_ascii_case(b)
    }
}

fn lookup_subckt_rule<'a>(
    map: &'a OrderedMap<SubcktRule>,
    master: &str,
    case_sensitive: bool,
) -> Option<&'a SubcktRule> {
    if let Some(exact) = map.get(master) {
        return Some(exact);
    }
    if case_sensitive {
        return None;
    }
    map.iter().find(|(k, _)| k.eq_ignore_ascii_case(master)).map(|(_, v)| v)
}

fn build_resolved_subckt(
    mount_id: &MountId,
    manifest: &Manifest,
    master: &str,
    rule: &SubcktRule,
    origin: RuleOrigin,
) -> ResolvedSubcktBinding {
    let candidates: Vec<BoundCandidate> = rule
        .targets()
        .iter()
        .map(|t| {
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
            BoundCandidate { mount_id: mount_id.clone(), logical_path: t.to.clone(), definition, symbol, label }
        })
        .collect();
    let primary = candidates[0].clone();
    ResolvedSubcktBinding { primary, candidates, origin }
}

/// Ordered effective search paths for `from` filtered by `usage` (file-specific paths before scope paths).
pub fn effective_paths<'a>(manifest: &'a Manifest, from: &str, usage: PathUsage) -> Vec<&'a PathEntry> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let file_paths = manifest.files.get(from).map(|f| f.paths.as_slice()).unwrap_or(&[]);
    for entry in file_paths.iter().chain(manifest.paths.iter()) {
        if !entry.supports(usage) {
            continue;
        }
        let key = (entry.anchored.as_deref().unwrap_or(&entry.path), entry.subfolders, &entry.for_usages);
        if seen.insert(key) {
            out.push(entry);
        }
    }
    out
}

/// Whether `from` is permitted by its immutable [`TrustOrigin`](crate::TrustOrigin) to fall back to
/// the host's global environment PATH (L3).
pub fn allows_global_env_fallback(manifest: &Manifest, from: &str) -> bool {
    manifest.files.get(from).map_or(manifest.trust, |f| f.trust).allows_global_env_fallback()
}

/// Conflict policy when dissolving a mounted library into the session layer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DissolveCollisionPolicy {
    /// If any logical path collides with an existing session file, prefix ALL dissolved library paths
    /// with a unique safe `<prefix>/` namespace (preserves internal directory structure).
    PrefixOnConflict { prefix: String },
    /// Overwrite colliding session files (caller must guard unsaved-edit conflicts first).
    Overwrite,
    /// Abort dissolve with [`ErrorKind::Conflict`](crate::ErrorKind::Conflict) on any logical path collision.
    Fail,
}

/// Output of a successful atomic [`dissolve_library`] transaction.
#[derive(Clone, Debug, PartialEq)]
pub struct DissolveOutcome {
    /// Updated session manifest with all dissolved files, paths, redirects and leaves.
    pub session: Manifest,
    /// Updated session overrides (overrides from the dissolved mount migrated to `session_mount`).
    pub overrides: SessionOverrides,
    /// Complete mapping from old library logical paths to their new logical paths in `session`.
    pub path_remap: HashMap<String, String>,
}

/// Transactionally dissolve a mounted library into `session`.
///
/// Guarantees:
/// - Atomic: on any failure, returns `Err` without mutating `session` or `overrides`.
/// - Physical `src` / `anchored_source`, `base_dir`, and `TrustOrigin` stay untouched (no privilege escalation!).
/// - Netlist text is never modified.
/// - Internal references (`entries`, `pool`, `symbol`, `redirects`, `config.file`, logical `paths`,
///   Format 2 `unit.uses` compiled onto each entry, and `overrides`) are remapped consistently.
pub fn dissolve_library(
    session: &Manifest,
    session_mount: &MountId,
    library: &Manifest,
    library_mount: &MountId,
    overrides: &SessionOverrides,
    policy: DissolveCollisionPolicy,
    limits: Format3Limits,
) -> Result<DissolveOutcome, ManifestError> {
    let colliding: Vec<&str> = library.files.keys().filter(|k| session.files.contains_key(k)).collect();

    let prefix_used: Option<String> = if colliding.is_empty() {
        None
    } else {
        match policy {
            DissolveCollisionPolicy::Fail => {
                return Err(ManifestError::conflict(format!(
                    "Dissolving library collides with existing session file {:?}.",
                    colliding[0]
                ))
                .with_file(colliding[0]));
            }
            DissolveCollisionPolicy::Overwrite => None,
            DissolveCollisionPolicy::PrefixOnConflict { prefix } => {
                let clean = sanitize_prefix(&prefix);
                let mut candidate = clean.clone();
                let mut n = 2usize;
                while library.files.keys().any(|k| session.files.contains_key(&format!("{candidate}/{k}"))) {
                    candidate = format!("{clean}_{n}");
                    n += 1;
                }
                Some(candidate)
            }
        }
    };

    let mut remap: HashMap<String, String> = HashMap::with_capacity(library.files.len());
    for old_path in library.files.keys() {
        let new_path = match &prefix_used {
            Some(pfx) => format!("{pfx}/{old_path}"),
            None => old_path.to_string(),
        };
        remap.insert(old_path.to_string(), new_path);
    }

    let map_logical = |p: &str| remap.get(p).cloned().unwrap_or_else(|| p.to_string());

    let mut next_session = session.clone();

    // Migrate files preserving physical source, base_dir and TrustOrigin.
    for (old_path, entry) in library.files.iter() {
        let mut moved = entry.clone();
        if let Some(sym) = &moved.symbol {
            moved.symbol = Some(map_logical(sym));
        }
        remap_redirect_table(&mut moved.redirects, &remap);
        if let Some(pfx) = &prefix_used {
            remap_logical_paths(&mut moved.paths, pfx);
        }
        // If adapted from Format 2, materialize that unit's `uses` onto the dissolved entry's `subckt` redirects
        // so bindings survive dissociation from CompatMode::Format2.
        if let (Some(unit_id), CompatMode::Format2 { units, .. }) = (&moved.origin_unit_id, &library.compat) {
            if let Some(unit) = units.get(unit_id) {
                for u in &unit.uses {
                    if !moved.redirects.subckt.contains_key(&u.name) {
                        moved.redirects.subckt.insert(
                            u.name.clone(),
                            SubcktRule::Single(SubcktTarget {
                                to: map_logical(&u.target_logical_path),
                                definition: Some(u.definition.clone()),
                                symbol: u.symbol.as_ref().map(|s| map_logical(s)),
                                label: None,
                            }),
                        );
                    }
                }
            }
        }
        next_session.files.insert(map_logical(old_path), moved);
    }

    // Merge leaves (ordered union).
    let mut seen_leaves: HashSet<String> = next_session.leaves.iter().cloned().collect();
    for leaf in &library.leaves {
        if seen_leaves.insert(leaf.clone()) {
            next_session.leaves.push(leaf.clone());
        }
    }

    // Append library entries (preserving existing session entries first).
    let mut seen_entries: HashSet<String> = next_session.entries.iter().cloned().collect();
    for entry in &library.entries {
        let mapped = map_logical(entry);
        if seen_entries.insert(mapped.clone()) {
            next_session.entries.push(mapped);
        }
    }

    // Append library pool entries (preserving session pool precedence).
    let mut seen_pool: HashSet<String> = next_session.pool.iter().cloned().collect();
    for p in &library.pool {
        let mapped = map_logical(p);
        if seen_pool.insert(mapped.clone()) {
            next_session.pool.push(mapped);
        }
    }

    // Merge library top-level paths after session paths (session keeps precedence).
    let mut lib_paths = library.paths.clone();
    if let Some(pfx) = &prefix_used {
        remap_logical_paths(&mut lib_paths, pfx);
    }
    if !lib_paths.is_empty() {
        next_session.paths = merge_path_entries(&lib_paths, next_session.paths.clone());
    }

    // Merge library top-level redirects (session rules win on key conflict).
    let mut lib_redirects = library.redirects.clone();
    remap_redirect_table(&mut lib_redirects, &remap);
    for (k, v) in lib_redirects.include {
        if !next_session.redirects.include.contains_key(&k) {
            next_session.redirects.include.insert(k, v);
        }
    }
    for (k, v) in lib_redirects.package {
        if !next_session.redirects.package.contains_key(&k) {
            next_session.redirects.package.insert(k, v);
        }
    }
    for (k, v) in lib_redirects.subckt {
        if !next_session.redirects.subckt.contains_key(&k) {
            next_session.redirects.subckt.insert(k, v);
        }
    }

    // Migrate session overrides targeting `library_mount` to `session_mount`.
    let mut next_overrides = overrides.clone();
    let migrated: Vec<(LogicalFileId, RedirectTable)> = next_overrides
        .by_file
        .iter()
        .filter(|(k, _)| &k.mount_id == library_mount)
        .map(|(k, v)| {
            let mut moved = v.clone();
            remap_redirect_table(&mut moved, &remap);
            (LogicalFileId::new(session_mount.clone(), map_logical(&k.path)), moved)
        })
        .collect();
    next_overrides.clear_mount(library_mount);
    for (new_id, table) in migrated {
        let slot = next_overrides.by_file.entry(new_id).or_default();
        for (k, v) in table.include {
            slot.include.insert(k, v);
        }
        for (k, v) in table.package {
            slot.package.insert(k, v);
        }
        for (k, v) in table.subckt {
            slot.subckt.insert(k, v);
        }
    }

    validate_manifest(&next_session, limits)?;

    Ok(DissolveOutcome { session: next_session, overrides: next_overrides, path_remap: remap })
}

fn remap_redirect_table(table: &mut RedirectTable, remap: &HashMap<String, String>) {
    let map = |s: &mut String| {
        if let Some(next) = remap.get(s.as_str()) {
            *s = next.clone();
        }
    };
    for rule in table.include.values_mut() {
        match rule {
            IncludeRule::Direct(t) => map(&mut t.to),
            IncludeRule::Sections { sections } => {
                for t in sections.values_mut() {
                    map(&mut t.to);
                }
            }
        }
    }
    for rule in table.package.values_mut() {
        match rule {
            PackageRule::Direct { to } => map(to),
            PackageRule::Versions { versions } => {
                for to in versions.values_mut() {
                    map(to);
                }
            }
        }
    }
    for rule in table.subckt.values_mut() {
        for target in rule.targets_mut() {
            map(&mut target.to);
            if let Some(sym) = &mut target.symbol {
                map(sym);
            }
        }
    }
}

fn remap_logical_paths(paths: &mut [PathEntry], prefix: &str) {
    for entry in paths {
        // Only logical (non-local-disk) paths get prefixed; anchored local disk directories stay put.
        if !entry.trust.allows_local_disk() {
            entry.path = format!("{prefix}/{}", entry.path);
            entry.anchored = Some(entry.path.clone());
        }
    }
}

fn sanitize_prefix(raw: &str) -> String {
    let mut out = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-') {
            out.push(ch);
        } else {
            out.push('_');
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "lib".to_string()
    } else {
        trimmed.to_string()
    }
}

/// Deterministic 128-bit hex fingerprint of all resolution-affecting rules in a scope + its overrides.
///
/// Any change to PATH order/subfolders/usage, redirects, `baseDir`, `leaves`, `pool`, file `format`,
/// `definitions` catalog, physical source/integrity, `autoInclude`/`includeStd`, or session overrides
/// changes this fingerprint; pure display `order` changes do NOT affect it.
pub fn effective_rules_fingerprint(mount_id: &MountId, manifest: &Manifest, overrides: &SessionOverrides) -> String {
    let mut h = Hasher128::new();
    h.str(mount_id.as_str());
    h.u8(manifest.kind as u8);
    h.u8(manifest.trust as u8);
    h.opt_bool(manifest.config.auto_include);
    h.opt_bool(manifest.config.include_std);

    h.usize(manifest.leaves.len());
    for leaf in &manifest.leaves {
        h.str(leaf);
    }
    h.usize(manifest.pool.len());
    for p in &manifest.pool {
        h.str(p);
    }
    hash_paths(&mut h, &manifest.paths);
    hash_redirects(&mut h, &manifest.redirects);

    // Hash files sorted by logical path so pure display drag-reordering does not invalidate caches.
    let mut file_keys: Vec<&str> = manifest.files.keys().collect();
    file_keys.sort_unstable();
    h.usize(file_keys.len());
    for key in file_keys {
        let f = manifest.files.get(key).expect("key exists");
        h.str(key);
        h.u8(f.trust as u8);
        h.opt_str(f.base_dir.as_deref());
        h.opt_str(f.sha256.as_deref());
        h.opt_u64(f.size);
        h.opt_str(f.format.as_deref());
        h.opt_str(f.symbol.as_deref());
        h.opt_str(f.origin_unit_id.as_deref());
        if let Some(src) = &f.anchored_source {
            let encoded = serde_json::to_string(src).unwrap_or_default();
            h.str(&encoded);
        } else {
            h.u8(0);
        }
        match &f.definitions {
            None => h.u8(0),
            Some(defs) => {
                h.u8(1);
                h.usize(defs.len());
                for d in defs {
                    h.str(d);
                }
            }
        }
        hash_paths(&mut h, &f.paths);
        hash_redirects(&mut h, &f.redirects);
    }

    // Hash CompatMode (F1 flags / F2 unit contexts).
    let compat_json = serde_json::to_string(&manifest.compat).unwrap_or_default();
    h.str(&compat_json);

    // Hash overrides for this mount_id in deterministic sorted key order.
    let mut ov_keys: Vec<&LogicalFileId> = overrides.by_file.keys().filter(|k| &k.mount_id == mount_id).collect();
    ov_keys.sort();
    h.usize(ov_keys.len());
    for id in ov_keys {
        h.str(&id.path);
        hash_redirects(&mut h, &overrides.by_file[id]);
    }

    h.finish_hex()
}

fn hash_paths(h: &mut Hasher128, paths: &[PathEntry]) {
    h.usize(paths.len());
    for p in paths {
        h.str(&p.path);
        h.opt_str(p.anchored.as_deref());
        h.u8(u8::from(p.subfolders));
        h.u8(p.trust as u8);
        h.usize(p.for_usages.len());
        for u in &p.for_usages {
            h.u8(*u as u8);
        }
    }
}

fn hash_redirects(h: &mut Hasher128, table: &RedirectTable) {
    let encoded = serde_json::to_string(table).unwrap_or_default();
    h.str(&encoded);
}

/// Deterministic two-lane 64-bit FNV-1a hasher (identical across Native and WASM).
struct Hasher128 {
    a: u64,
    b: u64,
}

impl Hasher128 {
    fn new() -> Self {
        Self { a: 0xcbf2_9ce4_8422_2325, b: 0x8422_2325_cbf2_9ce4 }
    }

    fn bytes(&mut self, data: &[u8]) {
        for &byte in data {
            self.a ^= u64::from(byte);
            self.a = self.a.wrapping_mul(0x0000_0100_0000_01b3);
            self.b = self.b.wrapping_mul(0x0000_0100_0000_01b3);
            self.b ^= u64::from(byte.wrapping_add(0x9e));
        }
    }

    fn u8(&mut self, v: u8) {
        self.bytes(&[v]);
    }

    fn usize(&mut self, v: usize) {
        self.bytes(&(v as u64).to_le_bytes());
    }

    fn opt_u64(&mut self, v: Option<u64>) {
        match v {
            None => self.u8(0),
            Some(n) => {
                self.u8(1);
                self.bytes(&n.to_le_bytes());
            }
        }
    }

    fn opt_bool(&mut self, v: Option<bool>) {
        match v {
            None => self.u8(0),
            Some(false) => self.u8(1),
            Some(true) => self.u8(2),
        }
    }

    fn str(&mut self, s: &str) {
        self.usize(s.len());
        self.bytes(s.as_bytes());
    }

    fn opt_str(&mut self, s: Option<&str>) {
        match s {
            None => self.u8(0),
            Some(v) => {
                self.u8(1);
                self.str(v);
            }
        }
    }

    fn finish_hex(self) -> String {
        format!("{:016x}{:016x}", self.a, self.b)
    }
}
