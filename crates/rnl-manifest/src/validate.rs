//! Format 3 parsing, anchoring, validation and unified F1/F2/F3 entry point.

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::compat::{parse_format1_value, parse_format2_value};
use crate::error::ManifestError;
use crate::identity::{
    dirname, has_scheme_or_drive, is_hex_color, join_rel_path, normalize_include_key, normalize_sha256,
    resolve_url_relative, validate_https_url, validate_local_src_path, validate_logical_path, validate_manifest_id,
    web_link, BaseAnchor, PhysicalSource, TrustOrigin,
};
use crate::ordered::OrderedMap;
use crate::schema::{
    CompatMode, Config, DisplaySettings, FileEntry, FileSourceSpec, Format1Limits, Format2Limits, Format3Limits,
    IncludeRedirectTarget, IncludeRule, LocalizedText, Manifest, ManifestKind, Meta, PackageRule, PathEntry, PathUsage,
    RedirectTable, SubcktRule, SubcktTarget, FORMAT_1, FORMAT_2, FORMAT_3,
};

const BOOLEAN_DISPLAY_KEYS: &[&str] = &[
    "names",
    "roles",
    "usages",
    "currents",
    "origins",
    "flylines",
    "net-labels",
    "layout",
    "skeleton-parts",
    "skeleton-wires",
];

/// Options controlling how a manifest JSON document is parsed, anchored and validated.
#[derive(Clone, Debug)]
pub struct ParseOptions {
    pub trust: TrustOrigin,
    pub base: BaseAnchor,
    /// Explicitly opt into development `http://localhost|127.0.0.1|[::1]|*.localhost` URLs.
    pub allow_loopback_http: bool,
    /// True when reading a Format 1 manifest from inside a project ZIP archive.
    pub archive: bool,
    /// Host-assigned archive slot. Independent archives can have identical member names.
    pub archive_id: usize,
    pub format1_limits: Format1Limits,
    pub format2_limits: Format2Limits,
    pub format3_limits: Format3Limits,
}

impl ParseOptions {
    pub(crate) fn anchor(&self, logical_path: &str, source: &FileSourceSpec) -> Result<PhysicalSource, ManifestError> {
        let mut anchored = anchor_file_source(logical_path, source, &self.base, self.trust, self.allow_loopback_http)?;
        if let PhysicalSource::Archive { archive_id, .. } = &mut anchored {
            *archive_id = self.archive_id;
        }
        Ok(anchored)
    }
    pub fn local_user(dir: impl Into<String>) -> Self {
        Self {
            trust: TrustOrigin::LocalUser,
            base: BaseAnchor::LocalDir { dir: dir.into() },
            allow_loopback_http: false,
            archive: false,
            archive_id: 0,
            format1_limits: Format1Limits::default(),
            format2_limits: Format2Limits::default(),
            format3_limits: Format3Limits::default(),
        }
    }

    pub fn local_agent(dir: impl Into<String>) -> Self {
        Self { trust: TrustOrigin::LocalAgent, ..Self::local_user(dir) }
    }

    pub fn remote(url: impl Into<String>) -> Self {
        Self {
            trust: TrustOrigin::Remote,
            base: BaseAnchor::RemoteUrl { url: url.into() },
            allow_loopback_http: false,
            archive: false,
            archive_id: 0,
            format1_limits: Format1Limits::default(),
            format2_limits: Format2Limits::default(),
            format3_limits: Format3Limits::default(),
        }
    }

    pub fn archive() -> Self {
        Self {
            trust: TrustOrigin::OfflineArchive,
            base: BaseAnchor::Archive,
            allow_loopback_http: false,
            archive: true,
            archive_id: 0,
            format1_limits: Format1Limits::default(),
            format2_limits: Format2Limits::default(),
            format3_limits: Format3Limits::default(),
        }
    }

    pub fn embed_inline() -> Self {
        Self {
            trust: TrustOrigin::EmbedInline,
            base: BaseAnchor::Inline,
            allow_loopback_http: false,
            archive: false,
            archive_id: 0,
            format1_limits: Format1Limits::default(),
            format2_limits: Format2Limits::default(),
            format3_limits: Format3Limits::default(),
        }
    }

    pub fn panel_snapshot() -> Self {
        Self {
            trust: TrustOrigin::PanelSnapshot,
            base: BaseAnchor::Inline,
            allow_loopback_http: false,
            archive: false,
            archive_id: 0,
            format1_limits: Format1Limits::default(),
            format2_limits: Format2Limits::default(),
            format3_limits: Format3Limits::default(),
        }
    }
}

/// Parse any supported RNL manifest text (Format 1, Format 2, or Format 3) into a unified [`Manifest`].
pub fn parse_manifest_str(text: &str, options: &ParseOptions) -> Result<Manifest, ManifestError> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Value = serde_json::from_str(text)
        .map_err(|e| ManifestError::invalid_json(format!("The manifest is not JSON: {e}")))?;
    parse_manifest_value(&value, options)
}

/// Parse any supported RNL manifest JSON value (Format 1, Format 2, or Format 3) into a unified [`Manifest`].
pub fn parse_manifest_value(value: &Value, options: &ParseOptions) -> Result<Manifest, ManifestError> {
    let obj = value.as_object().ok_or_else(|| ManifestError::schema("The manifest is not a JSON object."))?;
    let Some(format_val) = obj.get("format") else {
        return Err(ManifestError::schema("The manifest has no format."));
    };
    let Some(format) = format_val.as_u64() else {
        return Err(ManifestError::schema("The manifest's format must be a positive integer."));
    };
    match format {
        FORMAT_1 => parse_format1_value(obj, options),
        FORMAT_2 => parse_format2_value(obj, options),
        FORMAT_3 => parse_format3_value(obj, options),
        other if other > FORMAT_3 => Err(ManifestError::unsupported_format(format!(
            "The manifest is of format {other}, newer than this viewer reads ({FORMAT_3}): update the viewer."
        ))),
        other => Err(ManifestError::unsupported_format(format!(
            "The manifest's format {other} is not one this viewer reads."
        ))),
    }
}

/// Parse a Format 3 JSON object into a validated [`Manifest`].
pub fn parse_format3_value(obj: &Map<String, Value>, options: &ParseOptions) -> Result<Manifest, ManifestError> {
    match obj.get("format").and_then(Value::as_u64) {
        Some(FORMAT_3) => {}
        Some(other) => {
            return Err(ManifestError::unsupported_format(format!("Expected a format 3 manifest, got {other}.")));
        }
        None => return Err(ManifestError::schema("The manifest has no format.")),
    }

    let kind = match obj.get("kind") {
        None => ManifestKind::Session,
        Some(Value::String(s)) if s == "library" => ManifestKind::Library,
        Some(Value::String(s)) if s == "session" => ManifestKind::Session,
        Some(other) => {
            return Err(ManifestError::schema(format!(
                "The manifest's kind must be \"library\" or \"session\", not {other}."
            )));
        }
    };

    let id = match obj.get("id") {
        None => None,
        Some(Value::String(s)) => Some(validate_manifest_id(s)?),
        Some(other) => {
            return Err(ManifestError::schema(format!("The manifest's id is not a string: {other}")));
        }
    };

    let name = match obj.get("name").or_else(|| obj.get("title")) {
        None => None,
        Some(v) => Some(parse_localized_text(v, "The manifest's name")?),
    };

    let meta = parse_meta(obj)?;
    let entries = parse_string_list(obj.get("entries"), "The manifest's entries", |s| {
        validate_logical_path(s, "An entry path", true)
    })?;
    let leaves = parse_string_list(obj.get("leaves"), "The manifest's leaves", |s| Ok(s.to_string()))?;
    let pool = parse_string_list(obj.get("pool"), "The manifest's pool", |s| {
        validate_logical_path(s, "A path of the pool", true)
    })?;
    let paths = parse_path_entries(obj.get("paths"), "The manifest's paths", options)?;
    let redirects = parse_redirect_table(obj.get("redirects"), "The manifest's redirects")?;
    let order = match obj.get("order") {
        None => None,
        Some(v) => Some(parse_string_list(Some(v), "The manifest's order", |s| {
            validate_logical_path(s, "An order path", true)
        })?),
    };

    let mut files = OrderedMap::new();
    if let Some(files_val) = obj.get("files") {
        let map =
            files_val.as_object().ok_or_else(|| ManifestError::schema("The manifest's files must be an object."))?;
        if map.len() > options.format3_limits.files {
            return Err(ManifestError::limit(format!(
                "The manifest lists {} files, more than {}.",
                map.len(),
                options.format3_limits.files
            )));
        }
        for (raw_path, entry_val) in map {
            let logical = validate_logical_path(raw_path, "A file's path", true)?;
            if entry_val.is_null() {
                return Err(ManifestError::schema(format!(
                    "File {logical:?} is null; null deletion is only allowed in merge patches."
                ))
                .with_file(logical));
            }
            let entry = parse_file_entry(&logical, entry_val, options)?;
            files.insert(logical, entry);
        }
    }

    let config = parse_config(obj.get("config"))?;

    let manifest = Manifest {
        format: FORMAT_3,
        kind,
        id,
        name,
        meta,
        entries,
        leaves,
        pool,
        paths,
        redirects,
        files,
        order,
        config,
        compat: CompatMode::NativeFormat3,
        trust: options.trust,
    };

    validate_manifest(&manifest, options.format3_limits)?;
    Ok(manifest)
}

/// Validate a [`Manifest`]'s complete internal reference graph, cycle freedom, and structural limits.
pub fn validate_manifest(manifest: &Manifest, limits: Format3Limits) -> Result<(), ManifestError> {
    if manifest.files.len() > limits.files {
        return Err(ManifestError::limit(format!(
            "The manifest lists {} files, more than {}.",
            manifest.files.len(),
            limits.files
        )));
    }

    // Entries must exist in files and have no duplicates.
    let mut seen_entries = HashSet::with_capacity(manifest.entries.len());
    for entry in &manifest.entries {
        if !seen_entries.insert(entry.as_str()) {
            return Err(ManifestError::schema(format!("The manifest's entries lists {entry:?} twice."))
                .with_file(entry.clone()));
        }
        if !manifest.files.contains_key(entry) {
            return Err(ManifestError::reference(format!("The entry {entry:?} is not among the manifest's files."))
                .with_file(entry.clone()));
        }
    }

    let mut unit_edges: HashMap<&str, Vec<&str>> = HashMap::new();
    // A patch can remove a non-entry file still named by a Format 2
    // context. Validate the retained contexts before committing the merge.
    if let CompatMode::Format2 { units, entry_unit_ids } = &manifest.compat {
        for id in entry_unit_ids {
            if !units.contains_key(id) {
                return Err(ManifestError::reference(format!("Unknown entry unit {id:?}.")));
            }
        }
        for (id, unit) in units.iter() {
            let check = |path: &str| {
                if !manifest.files.contains_key(path) {
                    return Err(ManifestError::reference(format!("Unit {id:?} refers to missing file {path:?}."))
                        .with_file(path));
                }
                Ok(())
            };
            check(&unit.logical_path)?;
            if let Some(symbol) = &unit.symbol {
                check(symbol)?;
            }
            for binding in &unit.uses {
                let target = &binding.target_unit_id;
                if units.get(target).is_none_or(|other| other.logical_path != binding.target_logical_path) {
                    return Err(ManifestError::reference(format!("Unit {id:?} has an invalid binding to {target:?}.")));
                }
                check(&binding.target_logical_path)?;
                unit_edges.entry(unit.logical_path.as_str()).or_default().push(binding.target_logical_path.as_str());
                if let Some(symbol) = &binding.symbol {
                    check(symbol)?;
                }
            }
        }
    }

    // Pool entries must exist in files and have no duplicates.
    let mut seen_pool = HashSet::with_capacity(manifest.pool.len());
    for p in &manifest.pool {
        if !seen_pool.insert(p.as_str()) {
            return Err(ManifestError::schema(format!("The manifest's pool lists {p:?} twice.")).with_file(p.clone()));
        }
        if !manifest.files.contains_key(p) {
            return Err(ManifestError::reference(format!("The pool's {p:?} is not among the manifest's files."))
                .with_file(p.clone()));
        }
    }

    // config.file must exist in files when specified.
    if let Some(shown) = &manifest.config.file {
        if !manifest.files.contains_key(shown) {
            return Err(ManifestError::reference(format!(
                "The file shown {shown:?} is not among the manifest's files."
            ))
            .with_file(shown.clone()));
        }
    }

    // Archive member names must be unique across archive files.
    let mut archive_members = HashSet::new();
    let mut total_redirects = manifest.redirects.rule_count();
    for (path, entry) in manifest.files.iter() {
        total_redirects += entry.redirects.rule_count();
        if let Some(PhysicalSource::Archive { archive_id, member, .. }) = &entry.anchored_source {
            if !archive_members.insert((*archive_id, member.as_str())) {
                return Err(ManifestError::schema(format!("The manifest names archive member {member:?} twice."))
                    .with_file(path));
            }
        }
        if let Some(sym) = &entry.symbol {
            if !manifest.files.contains_key(sym) {
                return Err(ManifestError::reference(format!(
                    "The symbol {sym:?} of {path:?} is not among the manifest's files."
                ))
                .with_file(path));
            }
        }
        validate_redirect_table_targets(&entry.redirects, &manifest.files, Some(path))?;
    }

    if total_redirects > limits.redirects {
        return Err(ManifestError::limit(format!(
            "The manifest defines {total_redirects} redirects, more than {}.",
            limits.redirects
        )));
    }
    validate_redirect_table_targets(&manifest.redirects, &manifest.files, None)?;

    // Check one graph for retained unit uses and all file-level redirect candidates.
    let ids: Vec<&str> = manifest.files.keys().collect();
    if let Some(cycle) = find_cycle(&ids, |from| {
        let mut next = unit_edges.get(from).cloned().unwrap_or_default();
        if let Some(entry) = manifest.files.get(from) {
            for rule in entry.redirects.subckt.values() {
                for target in rule.targets() {
                    next.push(target.to.as_str());
                }
            }
        }
        next
    }) {
        let chain = cycle.iter().map(|id| format!("{id:?}")).collect::<Vec<_>>().join(" → ");
        return Err(ManifestError::cycle(format!("Subcircuit redirects form a cycle: {chain}.")));
    }

    Ok(())
}

/// Iterative DFS cycle detector (safe for 10,000+ node graphs without stack overflow).
pub(crate) fn find_cycle<'a>(
    nodes: &[&'a str],
    mut neighbors: impl FnMut(&'a str) -> Vec<&'a str>,
) -> Option<Vec<&'a str>> {
    // 1 = on active path, 2 = completely explored (no cycle reachable)
    let mut state: HashMap<&'a str, u8> = HashMap::with_capacity(nodes.len());
    for &start in nodes {
        if state.contains_key(start) {
            continue;
        }
        let mut path: Vec<&'a str> = vec![start];
        let mut stack: Vec<std::vec::IntoIter<&'a str>> = vec![neighbors(start).into_iter()];
        state.insert(start, 1);
        while let Some(iter) = stack.last_mut() {
            if let Some(next) = iter.next() {
                match state.get(next).copied() {
                    Some(1) => {
                        let pos = path.iter().position(|&n| n == next).unwrap_or(0);
                        let mut cycle = path[pos..].to_vec();
                        cycle.push(next);
                        return Some(cycle);
                    }
                    Some(_) => continue,
                    None => {
                        state.insert(next, 1);
                        path.push(next);
                        stack.push(neighbors(next).into_iter());
                    }
                }
            } else {
                stack.pop();
                if let Some(done) = path.pop() {
                    state.insert(done, 2);
                }
            }
        }
    }
    None
}

fn validate_redirect_table_targets(
    table: &RedirectTable,
    files: &OrderedMap<FileEntry>,
    owner: Option<&str>,
) -> Result<(), ManifestError> {
    let ctx = owner.map(|o| format!(" of {o:?}")).unwrap_or_default();
    for (k, rule) in table.include.iter() {
        let targets: Vec<&str> = match rule {
            IncludeRule::Direct(t) => vec![t.to.as_str()],
            IncludeRule::Sections { sections } => sections.values().map(|t| t.to.as_str()).collect(),
        };
        for to in targets {
            if !files.contains_key(to) {
                return Err(ManifestError::reference(format!(
                    "Include redirect {k:?}{ctx} targets {to:?}, which is not among the manifest's files."
                ))
                .with_opt_file(owner.map(str::to_string)));
            }
        }
    }
    for (k, rule) in table.package.iter() {
        let targets: Vec<&str> = match rule {
            PackageRule::Direct { to } => vec![to.as_str()],
            PackageRule::Versions { versions } => versions.values().map(String::as_str).collect(),
        };
        for to in targets {
            if !files.contains_key(to) {
                return Err(ManifestError::reference(format!(
                    "Package redirect {k:?}{ctx} targets {to:?}, which is not among the manifest's files."
                ))
                .with_opt_file(owner.map(str::to_string)));
            }
        }
    }
    for (master, rule) in table.subckt.iter() {
        for target in rule.targets() {
            let Some(dest) = files.get(&target.to) else {
                return Err(ManifestError::reference(format!(
                    "Subcircuit redirect {master:?}{ctx} targets {:?}, which is not among the manifest's files.",
                    target.to
                ))
                .with_opt_file(owner.map(str::to_string)));
            };
            if let (Some(def), Some(defs)) = (&target.definition, &dest.definitions) {
                if !defs.iter().any(|d| d == def) {
                    return Err(ManifestError::reference(format!(
                        "Subcircuit redirect {master:?}{ctx} targets definition {def:?} of {:?}, which does not declare it.",
                        target.to
                    ))
                    .with_opt_file(owner.map(str::to_string)));
                }
            }
            if let Some(sym) = &target.symbol {
                if !files.contains_key(sym) {
                    return Err(ManifestError::reference(format!(
                        "Subcircuit redirect {master:?}{ctx} uses symbol {sym:?}, which is not among the manifest's files."
                    ))
                    .with_opt_file(owner.map(str::to_string)));
                }
            }
        }
    }
    Ok(())
}

pub(crate) fn parse_file_entry(
    logical_path: &str,
    val: &Value,
    options: &ParseOptions,
) -> Result<FileEntry, ManifestError> {
    let obj = val.as_object().ok_or_else(|| {
        ManifestError::schema(format!("File {logical_path:?} is not a JSON object.")).with_file(logical_path)
    })?;

    let source = parse_file_source_spec(logical_path, obj, options)?;
    let anchored_source = Some(options.anchor(logical_path, &source)?);

    let sha256 = match obj.get("sha256") {
        None => None,
        Some(Value::String(s)) => Some(normalize_sha256(s, Some(logical_path))?),
        Some(other) => {
            return Err(ManifestError::schema(format!("{logical_path:?} has a non-string sha256: {other}"))
                .with_file(logical_path));
        }
    };

    let size = match obj.get("size") {
        None => None,
        Some(v) => match v.as_u64() {
            Some(n) => Some(n),
            None => {
                return Err(
                    ManifestError::schema(format!("{logical_path:?} has an invalid size: {v}")).with_file(logical_path)
                );
            }
        },
    };

    let format = match obj.get("format") {
        None => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        Some(other) => {
            return Err(ManifestError::schema(format!(
                "The format of {logical_path:?} is not a format's name: {other}"
            ))
            .with_file(logical_path));
        }
    };

    let definitions = match obj.get("definitions") {
        None => None,
        Some(v) => {
            Some(parse_string_list(Some(v), &format!("The definitions of {logical_path:?}"), |s| Ok(s.to_string()))?)
        }
    };

    let symbol = match obj.get("symbol") {
        None => None,
        Some(Value::String(s)) => Some(validate_logical_path(s, &format!("The symbol of {logical_path:?}"), true)?),
        Some(other) => {
            return Err(ManifestError::schema(format!("The symbol of {logical_path:?} is not a path: {other}"))
                .with_file(logical_path));
        }
    };

    let label = match obj.get("label") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => {
            return Err(ManifestError::schema(format!("The label of {logical_path:?} is not text: {other}"))
                .with_file(logical_path));
        }
    };

    let base_dir = match obj.get("baseDir") {
        None => None,
        Some(Value::String(s)) => Some(anchor_base_dir(s, logical_path, options)?),
        Some(other) => {
            return Err(ManifestError::schema(format!("The baseDir of {logical_path:?} is not text: {other}"))
                .with_file(logical_path));
        }
    };

    let paths = parse_path_entries(obj.get("paths"), &format!("The paths of {logical_path:?}"), options)?;
    let redirects = parse_redirect_table(obj.get("redirects"), &format!("The redirects of {logical_path:?}"))?;

    Ok(FileEntry {
        source,
        anchored_source,
        trust: options.trust,
        base_dir,
        sha256,
        size,
        format,
        definitions,
        symbol,
        label,
        paths,
        redirects,
        origin_unit_id: None,
    })
}

pub(crate) fn parse_file_source_spec(
    logical_path: &str,
    obj: &Map<String, Value>,
    options: &ParseOptions,
) -> Result<FileSourceSpec, ManifestError> {
    let has_src = obj.contains_key("src");
    let has_text = obj.contains_key("text");
    let has_member = obj.contains_key("member");

    if has_text && (has_src || has_member) {
        return Err(ManifestError::schema(format!(
            "File {logical_path:?} cannot combine \"text\" with \"src\" or \"member\"."
        ))
        .with_file(logical_path));
    }

    if has_text {
        let text = obj.get("text").and_then(Value::as_str).ok_or_else(|| {
            ManifestError::schema(format!("The text of {logical_path:?} is not a string.")).with_file(logical_path)
        })?;
        return Ok(FileSourceSpec::Text { text: text.to_string() });
    }

    if has_member {
        let member = obj.get("member").and_then(Value::as_str).ok_or_else(|| {
            ManifestError::schema(format!("The member of {logical_path:?} is not a string.")).with_file(logical_path)
        })?;
        let member = validate_logical_path(member, &format!("The archive member of {logical_path:?}"), true)?;
        let origin_url = match obj.get("src") {
            None => None,
            Some(Value::String(s)) => {
                Some(validate_https_url(s, options.allow_loopback_http, &format!("The src of {logical_path:?}"))?)
            }
            Some(other) => {
                return Err(ManifestError::schema(format!("The src of {logical_path:?} is not a string: {other}"))
                    .with_file(logical_path));
            }
        };
        return Ok(FileSourceSpec::Member { member, origin_url });
    }

    if has_src {
        let src = obj.get("src").and_then(Value::as_str).ok_or_else(|| {
            ManifestError::schema(format!("The src of {logical_path:?} is not a string.")).with_file(logical_path)
        })?;
        return Ok(FileSourceSpec::Src { value: src.to_string() });
    }

    Ok(FileSourceSpec::Default)
}

/// Anchor a [`FileSourceSpec`] against a [`BaseAnchor`] while enforcing [`TrustOrigin`] permissions.
pub fn anchor_file_source(
    logical_path: &str,
    spec: &FileSourceSpec,
    base: &BaseAnchor,
    trust: TrustOrigin,
    allow_loopback_http: bool,
) -> Result<PhysicalSource, ManifestError> {
    match spec {
        FileSourceSpec::Text { .. } => {
            if !trust.allows_inline_text() {
                return Err(ManifestError::trust(format!(
                    "Inline text for {logical_path:?} is not permitted for trust origin {trust:?}."
                ))
                .with_file(logical_path));
            }
            Ok(PhysicalSource::Inline { key: logical_path.to_string() })
        }
        FileSourceSpec::Member { member, origin_url } => {
            if !matches!(base, BaseAnchor::Archive) && trust != TrustOrigin::OfflineArchive {
                return Err(ManifestError::schema(format!(
                    "Archive member {member:?} for {logical_path:?} is only valid inside a project archive."
                ))
                .with_file(logical_path));
            }
            Ok(PhysicalSource::Archive { archive_id: 0, member: member.clone(), origin_url: origin_url.clone() })
        }
        FileSourceSpec::Src { value } => {
            if has_scheme_or_drive(value) {
                if !trust.allows_remote_urls() {
                    return Err(ManifestError::trust(format!(
                        "Remote URL {value:?} for {logical_path:?} is not allowed for offline/trusted origin {trust:?}."
                    ))
                    .with_file(logical_path));
                }
                let url = validate_https_url(value, allow_loopback_http, &format!("The src of {logical_path:?}"))
                    .map_err(|e| e.with_file(logical_path))?;
                return Ok(PhysicalSource::Remote { url });
            }
            match base {
                BaseAnchor::LocalDir { dir } => {
                    if !trust.allows_local_disk() {
                        return Err(ManifestError::trust(format!(
                            "Local path {value:?} for {logical_path:?} is not allowed for origin {trust:?}."
                        ))
                        .with_file(logical_path));
                    }
                    let rel = validate_local_src_path(
                        value,
                        &format!("The src of {logical_path:?}"),
                        trust.allows_leading_parent_dir(),
                    )?;
                    Ok(PhysicalSource::Local { path: join_rel_path(dir, &rel) })
                }
                BaseAnchor::RemoteUrl { url } => {
                    if !trust.allows_remote_urls() {
                        return Err(ManifestError::trust(format!(
                            "Remote relative src {value:?} for {logical_path:?} is not allowed for origin {trust:?}."
                        ))
                        .with_file(logical_path));
                    }
                    let stripped = value.strip_prefix("./").unwrap_or(value);
                    let resolved = resolve_url_relative(url, stripped, allow_loopback_http)
                        .map_err(|e| e.with_file(logical_path))?;
                    Ok(PhysicalSource::Remote { url: resolved })
                }
                BaseAnchor::Archive => {
                    let clean = validate_logical_path(
                        value.strip_prefix("./").unwrap_or(value),
                        &format!("The archive src of {logical_path:?}"),
                        true,
                    )?;
                    Ok(PhysicalSource::Archive { archive_id: 0, member: clean, origin_url: None })
                }
                BaseAnchor::Inline => Err(ManifestError::trust(format!(
                    "Inline manifest cannot resolve relative src {value:?} for {logical_path:?} without a base."
                ))
                .with_file(logical_path)),
            }
        }
        FileSourceSpec::Default => match base {
            BaseAnchor::LocalDir { dir } => {
                if !trust.allows_local_disk() {
                    return Err(ManifestError::trust(format!(
                        "Default local path for {logical_path:?} is not allowed for origin {trust:?}."
                    ))
                    .with_file(logical_path));
                }
                let rel = validate_local_src_path(logical_path, &format!("The path of {logical_path:?}"), false)?;
                Ok(PhysicalSource::Local { path: join_rel_path(dir, &rel) })
            }
            BaseAnchor::RemoteUrl { url } => {
                if !trust.allows_remote_urls() {
                    return Err(ManifestError::trust(format!(
                        "Remote source for {logical_path:?} is not allowed for origin {trust:?}."
                    ))
                    .with_file(logical_path));
                }
                let resolved = resolve_url_relative(url, logical_path, allow_loopback_http)
                    .map_err(|e| e.with_file(logical_path))?;
                Ok(PhysicalSource::Remote { url: resolved })
            }
            BaseAnchor::Archive => {
                Ok(PhysicalSource::Archive { archive_id: 0, member: logical_path.to_string(), origin_url: None })
            }
            BaseAnchor::Inline => Err(ManifestError::schema(format!(
                "File {logical_path:?} in an inline manifest must specify \"text\" or an \"https://\" \"src\"."
            ))
            .with_file(logical_path)),
        },
    }
}

pub(crate) fn anchor_base_dir(raw: &str, logical_path: &str, options: &ParseOptions) -> Result<String, ManifestError> {
    if raw.is_empty() {
        // An explicit root belongs to the declaring manifest, including in a patch.
        return Ok(match &options.base {
            BaseAnchor::LocalDir { dir } if options.trust.allows_local_disk() => dir.clone(),
            _ => String::new(),
        });
    }
    match &options.base {
        BaseAnchor::LocalDir { dir } if options.trust.allows_local_disk() => {
            let rel = validate_local_src_path(
                raw,
                &format!("The baseDir of {logical_path:?}"),
                options.trust.allows_leading_parent_dir(),
            )?;
            Ok(join_rel_path(dir, &rel))
        }
        _ => validate_logical_path(
            raw.strip_prefix("./").unwrap_or(raw),
            &format!("The baseDir of {logical_path:?}"),
            true,
        ),
    }
}

pub(crate) fn parse_path_entries(
    val: Option<&Value>,
    what: &str,
    options: &ParseOptions,
) -> Result<Vec<PathEntry>, ManifestError> {
    let Some(val) = val else { return Ok(Vec::new()) };
    let list = val.as_array().ok_or_else(|| ManifestError::schema(format!("{what} is not a list.")))?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        match item {
            Value::String(raw) => {
                out.push(build_path_entry(raw, false, PathUsage::ALL.to_vec(), what, options)?);
            }
            Value::Object(obj) => {
                let raw = obj
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| ManifestError::schema(format!("{what} entry is missing string \"path\".")))?;
                let subfolders = match obj.get("subfolders") {
                    None => false,
                    Some(Value::Bool(b)) => *b,
                    Some(other) => {
                        return Err(ManifestError::schema(format!(
                            "{what} entry has non-boolean \"subfolders\": {other}"
                        )));
                    }
                };
                let for_usages = match obj.get("for") {
                    None => PathUsage::ALL.to_vec(),
                    Some(Value::Array(arr)) => {
                        if arr.is_empty() {
                            return Err(ManifestError::schema(format!("{what} entry \"for\" must not be empty.")));
                        }
                        let mut usages = Vec::with_capacity(arr.len());
                        for u in arr {
                            let parsed = match u.as_str() {
                                Some("include") => PathUsage::Include,
                                Some("package") => PathUsage::Package,
                                Some("autoInclude") => PathUsage::AutoInclude,
                                _ => {
                                    return Err(ManifestError::schema(format!(
                                        "{what} entry \"for\" holds unknown usage: {u}"
                                    )));
                                }
                            };
                            if !usages.contains(&parsed) {
                                usages.push(parsed);
                            }
                        }
                        usages.sort();
                        usages
                    }
                    Some(other) => {
                        return Err(ManifestError::schema(format!("{what} entry \"for\" is not a list: {other}")));
                    }
                };
                out.push(build_path_entry(raw, subfolders, for_usages, what, options)?);
            }
            other => {
                return Err(ManifestError::schema(format!("{what} entry must be a string or object, not {other}.")));
            }
        }
    }
    Ok(out)
}

fn build_path_entry(
    raw: &str,
    subfolders: bool,
    for_usages: Vec<PathUsage>,
    what: &str,
    options: &ParseOptions,
) -> Result<PathEntry, ManifestError> {
    let trimmed = raw.strip_prefix("./").unwrap_or(raw);
    let anchored = match &options.base {
        BaseAnchor::LocalDir { dir } if options.trust.allows_local_disk() => {
            let rel = validate_local_src_path(trimmed, what, options.trust.allows_leading_parent_dir())?;
            Some(join_rel_path(dir, &rel))
        }
        _ => {
            // Remote / Archive / Inline manifests must never escape with `..` or reference local disk paths.
            if trimmed.starts_with("..") || trimmed.starts_with('/') || has_scheme_or_drive(trimmed) {
                return Err(ManifestError::trust(format!(
                    "{what} cannot reference local or parent directory {raw:?} from origin {:?}.",
                    options.trust
                )));
            }
            let clean = validate_logical_path(trimmed, what, true)?;
            Some(clean)
        }
    };
    Ok(PathEntry { path: trimmed.to_string(), anchored, subfolders, for_usages, trust: options.trust })
}

pub(crate) fn parse_redirect_table(val: Option<&Value>, what: &str) -> Result<RedirectTable, ManifestError> {
    let Some(val) = val else { return Ok(RedirectTable::default()) };
    let obj = val.as_object().ok_or_else(|| ManifestError::schema(format!("{what} is not an object.")))?;
    let mut table = RedirectTable::default();

    if let Some(inc) = obj.get("include") {
        let map = inc.as_object().ok_or_else(|| ManifestError::schema(format!("{what}.include is not an object.")))?;
        for (raw_k, v) in map {
            let key = normalize_include_key(raw_k);
            if key.is_empty() {
                return Err(ManifestError::schema(format!("{what}.include has an empty match key.")));
            }
            table.include.insert(key, parse_include_rule(v, &format!("{what}.include[{raw_k:?}]"))?);
        }
    }

    if let Some(pkg) = obj.get("package") {
        let map = pkg.as_object().ok_or_else(|| ManifestError::schema(format!("{what}.package is not an object.")))?;
        for (name, v) in map {
            if name.is_empty() {
                return Err(ManifestError::schema(format!("{what}.package has an empty package name.")));
            }
            table.package.insert(name.clone(), parse_package_rule(v, &format!("{what}.package[{name:?}]"))?);
        }
    }

    if let Some(sub) = obj.get("subckt") {
        let map = sub.as_object().ok_or_else(|| ManifestError::schema(format!("{what}.subckt is not an object.")))?;
        for (master, v) in map {
            if master.is_empty() {
                return Err(ManifestError::schema(format!("{what}.subckt has an empty master name.")));
            }
            table.subckt.insert(master.clone(), parse_subckt_rule(v, &format!("{what}.subckt[{master:?}]"))?);
        }
    }

    Ok(table)
}

pub(crate) fn parse_include_rule(val: &Value, what: &str) -> Result<IncludeRule, ManifestError> {
    match val {
        Value::String(to) => {
            Ok(IncludeRule::Direct(IncludeRedirectTarget { to: validate_logical_path(to, what, true)?, section: None }))
        }
        Value::Object(obj) => {
            if let Some(sec_val) = obj.get("sections") {
                if obj.contains_key("to") {
                    return Err(ManifestError::schema(format!("{what} cannot combine \"to\" and \"sections\".")));
                }
                let sec_map = sec_val
                    .as_object()
                    .ok_or_else(|| ManifestError::schema(format!("{what}.sections is not an object.")))?;
                if sec_map.is_empty() {
                    return Err(ManifestError::schema(format!("{what}.sections must not be empty.")));
                }
                let mut sections = OrderedMap::with_capacity(sec_map.len());
                for (sec_key, target_val) in sec_map {
                    if sec_key.is_empty() {
                        return Err(ManifestError::schema(format!("{what}.sections has an empty section name.")));
                    }
                    sections.insert(
                        sec_key.clone(),
                        parse_include_target(target_val, &format!("{what}.sections[{sec_key:?}]"))?,
                    );
                }
                Ok(IncludeRule::Sections { sections })
            } else {
                Ok(IncludeRule::Direct(parse_include_target(val, what)?))
            }
        }
        other => Err(ManifestError::schema(format!("{what} must be a path string or object, not {other}."))),
    }
}

pub(crate) fn parse_include_target(val: &Value, what: &str) -> Result<IncludeRedirectTarget, ManifestError> {
    match val {
        Value::String(to) => Ok(IncludeRedirectTarget { to: validate_logical_path(to, what, true)?, section: None }),
        Value::Object(obj) => {
            let to = obj
                .get("to")
                .and_then(Value::as_str)
                .ok_or_else(|| ManifestError::schema(format!("{what} is missing string \"to\".")))?;
            let to = validate_logical_path(to, &format!("{what}.to"), true)?;
            let section = match obj.get("section") {
                None => None,
                Some(Value::Null) => Some(None),
                Some(Value::String(s)) if !s.is_empty() => Some(Some(s.clone())),
                Some(other) => {
                    return Err(ManifestError::schema(format!(
                        "{what}.section must be a non-empty string or null, not {other}."
                    )));
                }
            };
            Ok(IncludeRedirectTarget { to, section })
        }
        other => Err(ManifestError::schema(format!("{what} must be a path string or object, not {other}."))),
    }
}

pub(crate) fn parse_package_rule(val: &Value, what: &str) -> Result<PackageRule, ManifestError> {
    match val {
        Value::String(to) => Ok(PackageRule::Direct { to: validate_logical_path(to, what, true)? }),
        Value::Object(obj) => {
            if let Some(vers_val) = obj.get("versions") {
                if obj.contains_key("to") {
                    return Err(ManifestError::schema(format!("{what} cannot combine \"to\" and \"versions\".")));
                }
                let vers_map = vers_val
                    .as_object()
                    .ok_or_else(|| ManifestError::schema(format!("{what}.versions is not an object.")))?;
                if vers_map.is_empty() {
                    return Err(ManifestError::schema(format!("{what}.versions must not be empty.")));
                }
                let mut versions = OrderedMap::with_capacity(vers_map.len());
                for (ver, target_val) in vers_map {
                    if ver.is_empty() {
                        return Err(ManifestError::schema(format!("{what}.versions has an empty version key.")));
                    }
                    let to = target_val.as_str().ok_or_else(|| {
                        ManifestError::schema(format!("{what}.versions[{ver:?}] must be a path string."))
                    })?;
                    versions
                        .insert(ver.clone(), validate_logical_path(to, &format!("{what}.versions[{ver:?}]"), true)?);
                }
                Ok(PackageRule::Versions { versions })
            } else if let Some(to) = obj.get("to").and_then(Value::as_str) {
                Ok(PackageRule::Direct { to: validate_logical_path(to, &format!("{what}.to"), true)? })
            } else {
                Err(ManifestError::schema(format!("{what} must specify \"to\" or \"versions\".")))
            }
        }
        other => Err(ManifestError::schema(format!("{what} must be a path string or object, not {other}."))),
    }
}

pub(crate) fn parse_subckt_rule(val: &Value, what: &str) -> Result<SubcktRule, ManifestError> {
    match val {
        Value::Array(arr) => {
            if arr.is_empty() {
                return Err(ManifestError::schema(format!("{what} candidate array must not be empty.")));
            }
            let mut candidates = Vec::with_capacity(arr.len());
            for (idx, item) in arr.iter().enumerate() {
                candidates.push(parse_subckt_target(item, &format!("{what}[{idx}]"))?);
            }
            if candidates.len() == 1 {
                Ok(SubcktRule::Single(candidates.pop().expect("len 1")))
            } else {
                Ok(SubcktRule::Multi { candidates })
            }
        }
        other => Ok(SubcktRule::Single(parse_subckt_target(other, what)?)),
    }
}

pub(crate) fn parse_subckt_target(val: &Value, what: &str) -> Result<SubcktTarget, ManifestError> {
    match val {
        Value::String(to) => {
            Ok(SubcktTarget { to: validate_logical_path(to, what, true)?, definition: None, symbol: None, label: None })
        }
        Value::Object(obj) => {
            let to = obj
                .get("to")
                .and_then(Value::as_str)
                .ok_or_else(|| ManifestError::schema(format!("{what} is missing string \"to\".")))?;
            let to = validate_logical_path(to, &format!("{what}.to"), true)?;
            let definition = match obj.get("definition") {
                None => None,
                Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
                Some(other) => {
                    return Err(ManifestError::schema(format!(
                        "{what}.definition must be a non-empty string, not {other}."
                    )));
                }
            };
            let symbol = match obj.get("symbol") {
                None => None,
                Some(Value::String(s)) => Some(validate_logical_path(s, &format!("{what}.symbol"), true)?),
                Some(other) => {
                    return Err(ManifestError::schema(format!("{what}.symbol must be a path string, not {other}.")));
                }
            };
            let label = match obj.get("label") {
                None => None,
                Some(Value::String(s)) => Some(s.clone()),
                Some(other) => {
                    return Err(ManifestError::schema(format!("{what}.label must be text, not {other}.")));
                }
            };
            Ok(SubcktTarget { to, definition, symbol, label })
        }
        other => Err(ManifestError::schema(format!("{what} must be a path string, object, or array, not {other}."))),
    }
}

pub(crate) fn parse_config(val: Option<&Value>) -> Result<Config, ManifestError> {
    let Some(val) = val else { return Ok(Config::default()) };
    let obj = val.as_object().ok_or_else(|| ManifestError::schema("The manifest's config is not an object."))?;
    let file = match obj.get("file") {
        None => None,
        Some(Value::String(s)) => Some(validate_logical_path(s, "The file shown", true)?),
        Some(other) => return Err(ManifestError::schema(format!("config.file is not a path: {other}"))),
    };
    let level = match obj.get("level") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => return Err(ManifestError::schema(format!("config.level is not a name: {other}"))),
    };
    let auto_include = match obj.get("autoInclude") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(other) => return Err(ManifestError::schema(format!("config.autoInclude is not true or false: {other}"))),
    };
    let include_std = match obj.get("includeStd") {
        None => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(other) => return Err(ManifestError::schema(format!("config.includeStd is not true or false: {other}"))),
    };
    let (display, display_ignored) = parse_display_settings(obj.get("display"));
    Ok(Config { file, level, auto_include, include_std, display, display_ignored })
}

/// Validate and filter `display` settings exactly as `bindings/runtime-wasm/js/manifest.js` does:
/// known invalid keys are dropped and listed in `ignored`; unknown keys are preserved and listed in `ignored`.
pub fn parse_display_settings(val: Option<&Value>) -> (DisplaySettings, Vec<String>) {
    let mut out = OrderedMap::new();
    let mut ignored = Vec::new();
    let Some(val) = val else { return (DisplaySettings { values: out }, ignored) };
    let Some(obj) = val.as_object() else {
        ignored.push("display".to_string());
        return (DisplaySettings { values: out }, ignored);
    };
    for (key, value) in obj {
        let mut ok = false;
        match key.as_str() {
            "view" => {
                if let Some(vobj) = value.as_object() {
                    if vobj.get("fit") == Some(&Value::Bool(true)) {
                        let mut view = Map::new();
                        view.insert("fit".to_string(), Value::Bool(true));
                        out.insert(key.clone(), Value::Object(view));
                        ok = true;
                    } else if let (Some(center), Some(scale)) =
                        (vobj.get("center").and_then(Value::as_array), vobj.get("scale").and_then(Value::as_f64))
                    {
                        if center.len() == 2 && scale.is_finite() && scale > 0.0 {
                            if let (Some(cx), Some(cy)) = (center[0].as_f64(), center[1].as_f64()) {
                                if cx.is_finite() && cy.is_finite() {
                                    let mut view = Map::new();
                                    view.insert(
                                        "center".to_string(),
                                        Value::Array(vec![center[0].clone(), center[1].clone()]),
                                    );
                                    view.insert("scale".to_string(), vobj.get("scale").unwrap().clone());
                                    out.insert(key.clone(), Value::Object(view));
                                    ok = true;
                                }
                            }
                        }
                    }
                }
            }
            "background" => {
                if matches!(value.as_str(), Some("light" | "dark")) {
                    out.insert(key.clone(), value.clone());
                    ok = true;
                }
            }
            "colors" => {
                if let Some(cobj) = value.as_object() {
                    let mut valid_colors = Map::new();
                    for (name, cval) in cobj {
                        if cval.as_str().is_some_and(is_hex_color) {
                            valid_colors.insert(name.clone(), cval.clone());
                        } else {
                            ignored.push(format!("colors.{name}"));
                        }
                    }
                    if !valid_colors.is_empty() {
                        out.insert(key.clone(), Value::Object(valid_colors));
                    }
                    ok = true;
                }
            }
            "grid" => {
                if matches!(value.as_str(), Some("none" | "dots" | "lines")) {
                    out.insert(key.clone(), value.clone());
                    ok = true;
                }
            }
            k if BOOLEAN_DISPLAY_KEYS.contains(&k) => {
                if value.is_boolean() {
                    out.insert(key.clone(), value.clone());
                    ok = true;
                }
            }
            _ => {
                // Unknown future setting: preserved verbatim, also reported in `ignored`.
                out.insert(key.clone(), value.clone());
            }
        }
        if !ok {
            ignored.push(key.clone());
        }
    }
    (DisplaySettings { values: out }, ignored)
}

pub(crate) fn parse_localized_text(val: &Value, what: &str) -> Result<LocalizedText, ManifestError> {
    match val {
        Value::String(s) => Ok(LocalizedText::Plain(s.clone())),
        Value::Object(obj) => {
            let mut map = OrderedMap::with_capacity(obj.len());
            for (lang, text) in obj {
                let Some(s) = text.as_str() else {
                    return Err(ManifestError::schema(format!("{what}.{lang} is not text.")));
                };
                map.insert(lang.clone(), s.to_string());
            }
            Ok(LocalizedText::Map(map))
        }
        other => Err(ManifestError::schema(format!("{what} must be text or a localized map, not {other}."))),
    }
}

pub(crate) fn parse_meta(obj: &Map<String, Value>) -> Result<Meta, ManifestError> {
    let meta_obj = match obj.get("meta") {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(other) => return Err(ManifestError::schema(format!("The manifest's meta is not an object: {other}"))),
    };
    let get = |k: &str| meta_obj.and_then(|m| m.get(k)).or_else(|| obj.get(k));

    let description = match get("description") {
        None => None,
        Some(v) => Some(parse_localized_text(v, "The manifest's description")?),
    };
    let author = get("author").map(filter_author_links);
    let source = get("source").and_then(filter_source_links);
    let license = match get("license") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => return Err(ManifestError::schema(format!("The manifest's license is not text: {other}"))),
    };
    Ok(Meta { description, author, source, license })
}

fn filter_author_links(val: &Value) -> Value {
    match val {
        Value::Object(obj) => {
            let mut out = Map::new();
            for (k, v) in obj {
                if k == "url" {
                    if let Some(link) = v.as_str().and_then(web_link) {
                        out.insert(k.clone(), Value::String(link));
                    }
                } else {
                    out.insert(k.clone(), v.clone());
                }
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(filter_author_links).collect()),
        other => other.clone(),
    }
}

pub(crate) fn filter_source_links(val: &Value) -> Option<OrderedMap<Value>> {
    let obj = val.as_object()?;
    let mut out = OrderedMap::with_capacity(obj.len());
    for (k, v) in obj {
        if k == "url" {
            if let Some(link) = v.as_str().and_then(web_link) {
                out.insert(k.clone(), Value::String(link));
            }
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    Some(out)
}

pub(crate) fn parse_string_list<F>(val: Option<&Value>, what: &str, mut check: F) -> Result<Vec<String>, ManifestError>
where
    F: FnMut(&str) -> Result<String, ManifestError>,
{
    let Some(val) = val else { return Ok(Vec::new()) };
    let arr = val.as_array().ok_or_else(|| ManifestError::schema(format!("{what} is not a list.")))?;
    let mut out = Vec::with_capacity(arr.len());
    let mut seen = HashSet::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return Err(ManifestError::schema(format!("{what} holds something that is not a name: {item}")));
        };
        if s.is_empty() {
            return Err(ManifestError::schema(format!("{what} holds something that is not a name: \"\"")));
        }
        let clean = check(s)?;
        if !seen.insert(clean.clone()) {
            return Err(ManifestError::schema(format!("{what} names something twice: {clean:?}")));
        }
        out.push(clean);
    }
    Ok(out)
}

/// Default relative include base directory for a file entry when `base_dir` is omitted.
pub fn effective_base_dir(logical_path: &str, entry: &FileEntry) -> String {
    if let Some(base_dir) = &entry.base_dir {
        base_dir.clone()
    } else {
        dirname(logical_path)
    }
}
