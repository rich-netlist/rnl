//! Lossless Format 1 and Format 2 compatibility adapters into canonical Format 3 [`Manifest`].

use std::collections::{HashMap, HashSet};

use serde_json::{Map, Value};

use crate::error::ManifestError;
use crate::identity::{
    default_manifest_id, dirname, join_rel_path, normalize_sha256, resolve_url_relative, validate_https_url,
    validate_local_rel_path, validate_logical_path, validate_manifest_id, BaseAnchor, PhysicalSource, TrustOrigin,
};
use crate::ordered::OrderedMap;
use crate::schema::{
    CompatMode, Config, FileEntry, FileSourceSpec, Manifest, ManifestKind, PathEntry, PathUsage, RedirectTable,
    UnitBinding, UnitContext, FORMAT_1, FORMAT_2, FORMAT_3,
};
use crate::validate::{
    find_cycle, parse_display_settings, parse_localized_text, parse_meta, parse_string_list, ParseOptions,
};

/// Adapt a Format 1 JSON manifest (external `?manifest=`, manifest of links, or ZIP `rnl-project.json`)
/// into a canonical [`Manifest`] without losing any validation rule or legacy behavior.
pub fn parse_format1_value(obj: &Map<String, Value>, options: &ParseOptions) -> Result<Manifest, ManifestError> {
    let limit = options.format1_limits;
    let archive = options.archive || matches!(options.base, BaseAnchor::Archive);

    match obj.get("format").and_then(Value::as_u64) {
        Some(FORMAT_1) => {}
        Some(other) if other > FORMAT_1 => {
            return Err(ManifestError::unsupported_format(format!(
                "The manifest is of format {other}, newer than format 1."
            )));
        }
        _ => return Err(ManifestError::schema("The manifest is not format 1.")),
    }

    let entry_raw = obj
        .get("entry")
        .and_then(Value::as_str)
        .ok_or_else(|| ManifestError::path("The entry is not a relative path."))?;
    let entry_path = validate_logical_path(entry_raw, "The entry", true)?;

    let id = match obj.get("id") {
        None => default_manifest_id(Some(&entry_path)),
        Some(Value::String(s)) => validate_manifest_id(s)?,
        Some(other) => {
            return Err(ManifestError::schema(format!(
                "The manifest's id must be 1 to 64 letters, digits, '-', '_' or '.': {other}"
            )));
        }
    };

    let base_url = match obj.get("base") {
        None => None,
        Some(Value::String(b)) => {
            let checked = validate_https_url(b, options.allow_loopback_http, "The manifest's base")?;
            if !checked.ends_with('/') {
                return Err(ManifestError::url(format!(
                    "The manifest's base must be the https address of a directory, ending in '/': {b:?}"
                )));
            }
            Some(checked)
        }
        Some(other) => {
            return Err(ManifestError::url(format!(
                "The manifest's base must be the https address of a directory, ending in '/': {other}"
            )));
        }
    };

    let files_arr = obj
        .get("files")
        .and_then(Value::as_array)
        .ok_or_else(|| ManifestError::schema("The manifest lists no files."))?;
    if files_arr.is_empty() {
        return Err(ManifestError::schema("The manifest lists no files."));
    }
    let max_files = if archive { limit.project_files } else { limit.files };
    if files_arr.len() > max_files {
        return Err(ManifestError::limit(format!(
            "The manifest lists {} files, more than {max_files}.",
            files_arr.len()
        )));
    }

    let trust = if archive { TrustOrigin::OfflineArchive } else { options.trust };
    let mut files = OrderedMap::with_capacity(files_arr.len());
    let mut seen_members = HashSet::with_capacity(files_arr.len());
    let mut total_bytes: u64 = 0;

    for file_val in files_arr {
        let fobj = file_val.as_object().ok_or_else(|| ManifestError::schema("A file entry is not an object."))?;
        let raw_path = fobj
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| ManifestError::path("A file's path is not a relative path."))?;
        let path = validate_logical_path(raw_path, "A file's path", true)?;
        if files.contains_key(&path) {
            return Err(ManifestError::schema(format!("The manifest lists a file twice: {path:?}")).with_file(path));
        }

        let sha256 = match fobj.get("sha256").and_then(Value::as_str) {
            Some(s) => normalize_sha256(s, Some(&path))
                .map_err(|_| ManifestError::schema(format!("{path} has no SHA-256.")).with_file(path.clone()))?,
            None => return Err(ManifestError::schema(format!("{path} has no SHA-256.")).with_file(path)),
        };

        let size = match fobj.get("size").and_then(Value::as_u64) {
            Some(n) => n,
            None => return Err(ManifestError::schema(format!("{path} has no size.")).with_file(path)),
        };
        if !archive && size > limit.file_bytes {
            return Err(ManifestError::limit(format!("{path} has {size} bytes, more than {}.", limit.file_bytes))
                .with_file(path));
        }
        total_bytes = total_bytes.saturating_add(size);

        let url = match fobj.get("url") {
            None => None,
            Some(Value::String(u)) => {
                Some(validate_https_url(u, options.allow_loopback_http, &path).map_err(|e| e.with_file(path.clone()))?)
            }
            Some(other) => {
                return Err(ManifestError::url(format!("{path} has a url that is not an https address: {other}"))
                    .with_file(path));
            }
        };

        if !archive && url.is_none() && base_url.is_none() {
            return Err(ManifestError::schema(format!(
                "Entry {path} has no \"url\" field and the manifest has no \"base\" URL."
            ))
            .with_file(path));
        }

        let member = match fobj.get("member") {
            None => None,
            Some(Value::String(m)) => {
                Some(validate_logical_path(m, &format!("The name in the archive of {path}"), true)?)
            }
            Some(other) => {
                return Err(ManifestError::path(format!(
                    "The name in the archive of {path} is not a relative path: {other}"
                ))
                .with_file(path));
            }
        };

        let effective_member = member.as_deref().unwrap_or(&path);
        if !seen_members.insert(effective_member.to_string()) {
            return Err(ManifestError::schema("The manifest names a file of the archive twice.").with_file(path));
        }

        let (source, anchored_source) = if archive {
            let m = effective_member.to_string();
            (
                FileSourceSpec::Member { member: m.clone(), origin_url: url.clone() },
                Some(PhysicalSource::Archive { archive_id: options.archive_id, member: m, origin_url: url }),
            )
        } else {
            let resolved_url = match url {
                Some(u) => u,
                None => resolve_url_relative(
                    base_url.as_deref().expect("checked base_url"),
                    &path,
                    options.allow_loopback_http,
                )
                .map_err(|e| e.with_file(path.clone()))?,
            };
            (FileSourceSpec::Src { value: resolved_url.clone() }, Some(PhysicalSource::Remote { url: resolved_url }))
        };

        files.insert(
            path,
            FileEntry {
                source,
                anchored_source,
                trust,
                base_dir: None,
                sha256: Some(sha256),
                size: Some(size),
                format: None,
                definitions: None,
                symbol: None,
                label: None,
                paths: Vec::new(),
                redirects: RedirectTable::default(),
                origin_unit_id: None,
            },
        );
    }

    let max_total = if archive { limit.project_bytes } else { limit.bytes };
    if total_bytes > max_total {
        return Err(ManifestError::limit(format!(
            "The manifest's files hold {total_bytes} bytes, more than {max_total}."
        )));
    }

    if !files.contains_key(&entry_path) {
        return Err(ManifestError::reference(format!("The entry {entry_path} is not among the manifest's files."))
            .with_file(entry_path));
    }

    let pool = match obj.get("pool") {
        None => Vec::new(),
        Some(v) => {
            let list = parse_string_list(Some(v), "The manifest's pool", |s| {
                validate_logical_path(s, "A path of the pool", true)
            })?;
            for p in &list {
                if !files.contains_key(p) {
                    return Err(ManifestError::reference(format!("The pool's {p} is not among the manifest's files."))
                        .with_file(p.clone()));
                }
            }
            list
        }
    };

    if let Some(formats_val) = obj.get("formats") {
        let formats_obj = formats_val
            .as_object()
            .ok_or_else(|| ManifestError::schema("The manifest's formats are not an object."))?;
        for (raw_path, fmt_val) in formats_obj {
            let path = validate_logical_path(raw_path, "A path of the formats", true)?;
            let Some(entry) = files.get_mut(&path) else {
                return Err(ManifestError::reference(format!(
                    "The format of {path} is given, but it is not among the manifest's files."
                ))
                .with_file(path));
            };
            let Some(name) = fmt_val.as_str().filter(|s| !s.is_empty()) else {
                return Err(ManifestError::schema(format!("The format of {path} is not a format's name: {fmt_val}"))
                    .with_file(path));
            };
            entry.format = Some(name.to_string());
        }
    }

    let mut paths = Vec::new();
    if let Some(paths_val) = obj.get("paths") {
        let arr = paths_val.as_array().ok_or_else(|| ManifestError::schema("The manifest's paths are not a list."))?;
        for item in arr {
            let dobj = item.as_object().ok_or_else(|| ManifestError::path("A search path is not an object."))?;
            let raw = dobj
                .get("path")
                .and_then(Value::as_str)
                .ok_or_else(|| ManifestError::path("A search path is not a relative path."))?;
            let clean = validate_logical_path(raw, "A search path", true)?;
            let subfolders = dobj.get("subfolders") == Some(&Value::Bool(true));
            paths.push(PathEntry {
                path: clean.clone(),
                anchored: Some(clean),
                subfolders,
                for_usages: PathUsage::ALL.to_vec(),
                trust,
            });
        }
    }

    let auto_include = match obj.get("settings") {
        None => None,
        Some(Value::Object(sobj)) => match sobj.get("autoInclude") {
            None => None,
            Some(Value::Bool(b)) => Some(*b),
            Some(other) => {
                return Err(ManifestError::schema(format!("The manifest's autoInclude is not true or false: {other}")));
            }
        },
        Some(other) => {
            return Err(ManifestError::schema(format!("The manifest's settings are not an object: {other}")));
        }
    };

    let level = match obj.get("level") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => return Err(ManifestError::schema(format!("The manifest's level is not a name: {other}"))),
    };

    let file = match obj.get("file") {
        None => None,
        Some(Value::String(s)) => {
            let p = validate_logical_path(s, "The file shown", true)?;
            if !files.contains_key(&p) {
                return Err(ManifestError::reference(format!("The file shown {p} is not among the manifest's files."))
                    .with_file(p));
            }
            Some(p)
        }
        Some(other) => return Err(ManifestError::path(format!("The file shown is not a relative path: {other}"))),
    };

    let (display, display_ignored) = parse_display_settings(obj.get("display"));
    let name = match obj.get("title") {
        None => None,
        Some(v) => Some(parse_localized_text(v, "The manifest's title")?),
    };
    let meta = parse_meta(obj)?;

    Ok(Manifest {
        format: FORMAT_3,
        // External ?manifest= mounts as a read-only library (with cross-file compat exception);
        // ZIP project opens into the session workspace.
        kind: if archive { ManifestKind::Session } else { ManifestKind::Library },
        id: Some(id),
        name,
        meta,
        entries: vec![entry_path],
        leaves: Vec::new(),
        pool,
        paths,
        redirects: RedirectTable::default(),
        files,
        order: None,
        config: Config { file, level, auto_include, include_std: None, display, display_ignored },
        compat: CompatMode::Format1 {
            archive,
            external_cross_search: !archive,
            force_full_verify: true,
            apply_auto_include_setting: archive,
            raw_base: base_url,
        },
        trust,
    })
}

/// Adapt a Format 2 library manifest (`units`, `entries`, `uses`, `leaves`, `packageDirs`, `searchPaths`)
/// into a canonical Format 3 [`Manifest`] with lossless unit-wide binding contexts and safe virtual paths.
pub fn parse_format2_value(obj: &Map<String, Value>, options: &ParseOptions) -> Result<Manifest, ManifestError> {
    let limit = options.format2_limits;

    match obj.get("format").and_then(Value::as_u64) {
        Some(FORMAT_2) => {}
        Some(other) => {
            return Err(ManifestError::unsupported_format(format!(
                "A library is a manifest of format 2, not {other}."
            )));
        }
        None => return Err(ManifestError::schema("The manifest has no format.")),
    }

    let units_obj = obj
        .get("units")
        .and_then(Value::as_object)
        .ok_or_else(|| ManifestError::schema("The manifest has no units."))?;
    if units_obj.is_empty() {
        return Err(ManifestError::schema("The manifest has no units."));
    }
    if units_obj.len() > limit.units {
        return Err(ManifestError::limit(format!(
            "The manifest has {} units, more than {}.",
            units_obj.len(),
            limit.units
        )));
    }

    struct RawUnit {
        id: String,
        dir: String,
        entry: String,
        definitions: Vec<String>,
        symbol: Option<String>,
        label: Option<String>,
        raw_uses: Vec<(String, Value)>,
    }

    let mut raw_units: Vec<RawUnit> = Vec::with_capacity(units_obj.len());
    let mut by_id: HashMap<String, usize> = HashMap::with_capacity(units_obj.len());
    let mut total_bindings: usize = 0;

    for (id, uval) in units_obj {
        if id.is_empty() || id.len() > limit.id_length {
            return Err(ManifestError::schema(format!(
                "A unit's id must be 1 to {} characters: {id:?}",
                limit.id_length
            )));
        }
        let uobj =
            uval.as_object().ok_or_else(|| ManifestError::schema(format!("The unit {id:?} is not an object.")))?;
        let dir_raw = uobj
            .get("dir")
            .and_then(Value::as_str)
            .ok_or_else(|| ManifestError::path(format!("The folder of the unit {id:?} is not a relative path.")))?;
        let dir = validate_local_rel_path(dir_raw, &format!("The folder of the unit {id:?}"), true)?;

        let entry_raw = uobj
            .get("entry")
            .and_then(Value::as_str)
            .ok_or_else(|| ManifestError::path(format!("The entry of the unit {id:?} is not a relative path.")))?;
        let entry = validate_local_rel_path(entry_raw, &format!("The entry of the unit {id:?}"), false)?;

        let definitions =
            parse_string_list(uobj.get("definitions"), &format!("The definitions of the unit {id:?}"), |s| {
                Ok(s.to_string())
            })?;

        let symbol = match uobj.get("symbol") {
            None => None,
            Some(Value::String(s)) => {
                Some(validate_local_rel_path(s, &format!("The symbol of the unit {id:?}"), true)?)
            }
            Some(other) => {
                return Err(ManifestError::path(format!(
                    "The symbol of the unit {id:?} is not a relative path: {other}"
                )));
            }
        };

        let label = match uobj.get("label") {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(other) => {
                return Err(ManifestError::schema(format!("The label of the unit {id:?} is not text: {other}")));
            }
        };

        let raw_uses: Vec<(String, Value)> = match uobj.get("uses") {
            None => Vec::new(),
            Some(Value::Object(map)) => map.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            Some(_) => {
                return Err(ManifestError::schema(format!("The uses of the unit {id:?} are not an object.")));
            }
        };
        total_bindings = total_bindings.saturating_add(raw_uses.len());
        if total_bindings > limit.bindings {
            return Err(ManifestError::limit(format!(
                "The units' uses bind {total_bindings} names, more than {}.",
                limit.bindings
            )));
        }

        by_id.insert(id.clone(), raw_units.len());
        raw_units.push(RawUnit { id: id.clone(), dir, entry, definitions, symbol, label, raw_uses });
    }

    // Resolve and validate all `uses` bindings against declared unit IDs and definitions.
    let mut resolved_uses: Vec<Vec<(String, usize, String)>> = Vec::with_capacity(raw_units.len());
    for unit in &raw_units {
        let mut uses = Vec::with_capacity(unit.raw_uses.len());
        for (name, to) in &unit.raw_uses {
            if name.is_empty() {
                return Err(ManifestError::schema(format!("The unit {:?} binds an empty name.", unit.id)));
            }
            let where_msg = format!("The name {name:?} of the unit {:?}", unit.id);
            let (target_id, explicit_def) = match to {
                Value::String(s) => (s.as_str(), None),
                Value::Object(to_obj) => {
                    let Some(u) = to_obj.get("unit").and_then(Value::as_str) else {
                        return Err(ManifestError::schema(format!(
                            "{where_msg} is bound to neither a unit's id nor {{ unit, definition }}."
                        )));
                    };
                    let Some(d) = to_obj.get("definition").and_then(Value::as_str) else {
                        return Err(ManifestError::schema(format!(
                            "{where_msg} is bound to neither a unit's id nor {{ unit, definition }}."
                        )));
                    };
                    (u, Some(d))
                }
                _ => {
                    return Err(ManifestError::schema(format!(
                        "{where_msg} is bound to neither a unit's id nor {{ unit, definition }}."
                    )));
                }
            };
            let Some(&target_idx) = by_id.get(target_id) else {
                return Err(ManifestError::reference(format!(
                    "{where_msg} is bound to the unit {target_id:?}, which the manifest has not."
                )));
            };
            let target = &raw_units[target_idx];
            let definition = match explicit_def {
                None => {
                    if target.definitions.len() != 1 {
                        return Err(ManifestError::reference(format!(
                            "{where_msg} is bound to the unit {:?}, which has {} definitions: name one, {{ unit, definition }}.",
                            target.id,
                            target.definitions.len()
                        )));
                    }
                    target.definitions[0].clone()
                }
                Some(def) => {
                    if !target.definitions.iter().any(|d| d == def) {
                        return Err(ManifestError::reference(format!(
                            "{where_msg} is bound to {def:?} of the unit {:?}, which does not define it.",
                            target.id
                        )));
                    }
                    def.to_string()
                }
            };
            uses.push((name.clone(), target_idx, definition));
        }
        resolved_uses.push(uses);
    }

    // Iterative cycle check over unit IDs.
    let unit_ids: Vec<&str> = raw_units.iter().map(|u| u.id.as_str()).collect();
    if let Some(cycle) = find_cycle(&unit_ids, |id| {
        let idx = by_id[id];
        resolved_uses[idx].iter().map(|(_, target_idx, _)| raw_units[*target_idx].id.as_str()).collect()
    }) {
        let chain = cycle.iter().map(|id| format!("{id:?}")).collect::<Vec<_>>().join(" → ");
        return Err(ManifestError::cycle(format!("The units' uses come back to a unit: {chain}.")));
    }

    let entry_unit_ids = parse_string_list(obj.get("entries"), "The manifest's entries", |id| {
        if !by_id.contains_key(id) {
            return Err(ManifestError::reference(format!("The entry {id:?} is not one of the manifest's units.")));
        }
        Ok(id.to_string())
    })?;
    if entry_unit_ids.is_empty() {
        return Err(ManifestError::schema("The manifest lists no entries."));
    }

    let leaves = parse_string_list(obj.get("leaves"), "The manifest's leaves", |s| Ok(s.to_string()))?;
    let package_dirs = parse_string_list(obj.get("packageDirs"), "The manifest's packageDirs", |dir| {
        validate_local_rel_path(dir, "A folder of packages", true)
    })?;
    let search_paths = parse_string_list(obj.get("searchPaths"), "The manifest's searchPaths", |dir| {
        validate_local_rel_path(dir, "A search path", true)
    })?;

    let level = match obj.get("level") {
        None => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(other) => return Err(ManifestError::schema(format!("The manifest's level is not a name: {other}"))),
    };
    let (display, display_ignored) = parse_display_settings(obj.get("display"));
    let name = match obj.get("title") {
        None => None,
        Some(v) => Some(parse_localized_text(v, "The manifest's title")?),
    };
    let meta = parse_meta(obj)?;

    // Allocate safe, collision-free virtual logical paths for every unit and symbol file:
    // - Never puts `..` into a logical path (handles `dir: "../shared"`).
    // - Never splices raw unit IDs (like `"x/y"`) directly as path segments.
    // - Always preserves the original file extension (so dialect detection stays identical).
    // - Computes `base_dir` from the *actual* parent directory of `join(dir, entry)`, handling nested
    //   `entry: "core/top.sp"` properly (C03).
    // - Resolves `symbol` relative to the manifest directory, not the unit's directory (C03).
    let base_dir_root = match &options.base {
        BaseAnchor::LocalDir { dir } => Some(dir.as_str()),
        _ => None,
    };

    let mut used_logical: HashSet<String> = HashSet::with_capacity(raw_units.len() * 2);
    let mut unit_logical_paths: Vec<String> = Vec::with_capacity(raw_units.len());
    let mut symbol_logical_map: HashMap<String, String> = HashMap::new();
    let mut files = OrderedMap::with_capacity(raw_units.len());

    // Register symbol files first (keyed by manifest-relative `symbol` path) so units can reference them.
    for unit in &raw_units {
        if let Some(sym_rel) = &unit.symbol {
            if !symbol_logical_map.contains_key(sym_rel) {
                let sym_logical = allocate_safe_logical_path(sym_rel, None, "symbols", &mut used_logical);
                let anchored = base_dir_root.map(|root| PhysicalSource::Local { path: join_rel_path(root, sym_rel) });
                files.insert(
                    sym_logical.clone(),
                    FileEntry {
                        source: FileSourceSpec::Src { value: sym_rel.clone() },
                        anchored_source: anchored,
                        trust: options.trust,
                        base_dir: Some(match base_dir_root {
                            Some(root) => dirname(&join_rel_path(root, sym_rel)),
                            None => dirname(sym_rel),
                        }),
                        sha256: None,
                        size: None,
                        format: None,
                        definitions: None,
                        symbol: None,
                        label: None,
                        paths: Vec::new(),
                        redirects: RedirectTable::default(),
                        origin_unit_id: None,
                    },
                );
                symbol_logical_map.insert(sym_rel.clone(), sym_logical);
            }
        }
    }

    // Register each unit entry as a distinct logical file entry.
    for (idx, unit) in raw_units.iter().enumerate() {
        let physical_rel = join_rel_path(&unit.dir, &unit.entry);
        let logical = allocate_safe_logical_path(&physical_rel, Some((idx, &unit.id)), "units", &mut used_logical);
        let anchored_path = base_dir_root.map(|root| join_rel_path(root, &physical_rel));
        // True parent directory of the physical entry (handles nested `entry: "core/top.sp"`!).
        let true_base_dir = match &anchored_path {
            Some(p) => dirname(p),
            None => dirname(&physical_rel),
        };
        let sym_logical = unit.symbol.as_ref().map(|s| symbol_logical_map[s].clone());

        files.insert(
            logical.clone(),
            FileEntry {
                source: FileSourceSpec::Src { value: physical_rel },
                anchored_source: anchored_path.map(|path| PhysicalSource::Local { path }),
                trust: options.trust,
                base_dir: Some(true_base_dir),
                sha256: None,
                size: None,
                format: None,
                definitions: Some(unit.definitions.clone()),
                symbol: sym_logical,
                label: unit.label.clone(),
                paths: Vec::new(),
                redirects: RedirectTable::default(),
                origin_unit_id: Some(unit.id.clone()),
            },
        );
        unit_logical_paths.push(logical);
    }

    // Build lossless Format 2 unit contexts (document-wide `uses` scope, C02).
    let mut unit_contexts = OrderedMap::with_capacity(raw_units.len());
    for (idx, unit) in raw_units.iter().enumerate() {
        let uses: Vec<UnitBinding> = resolved_uses[idx]
            .iter()
            .map(|(name, target_idx, definition)| {
                let target_unit = &raw_units[*target_idx];
                UnitBinding {
                    name: name.clone(),
                    target_unit_id: target_unit.id.clone(),
                    target_logical_path: unit_logical_paths[*target_idx].clone(),
                    definition: definition.clone(),
                    symbol: target_unit.symbol.as_ref().map(|s| symbol_logical_map[s].clone()),
                }
            })
            .collect();
        unit_contexts.insert(
            unit.id.clone(),
            UnitContext {
                id: unit.id.clone(),
                logical_path: unit_logical_paths[idx].clone(),
                dir: unit.dir.clone(),
                entry: unit.entry.clone(),
                definitions: unit.definitions.clone(),
                symbol: unit.symbol.as_ref().map(|s| symbol_logical_map[s].clone()),
                label: unit.label.clone(),
                uses,
            },
        );
    }

    let entries: Vec<String> = entry_unit_ids.iter().map(|id| unit_logical_paths[by_id[id]].clone()).collect();

    // Preserve strict separation between `packageDirs` (Package only) and `searchPaths` (Include only).
    let mut paths = Vec::with_capacity(package_dirs.len() + search_paths.len());
    for dir in package_dirs {
        paths.push(PathEntry {
            anchored: Some(match base_dir_root {
                Some(root) => join_rel_path(root, &dir),
                None => dir.clone(),
            }),
            path: dir,
            subfolders: false,
            for_usages: vec![PathUsage::Package],
            trust: options.trust,
        });
    }
    for dir in search_paths {
        paths.push(PathEntry {
            anchored: Some(match base_dir_root {
                Some(root) => join_rel_path(root, &dir),
                None => dir.clone(),
            }),
            path: dir,
            subfolders: false,
            for_usages: vec![PathUsage::Include],
            trust: options.trust,
        });
    }

    Ok(Manifest {
        format: FORMAT_3,
        kind: ManifestKind::Library,
        id: None,
        name,
        meta,
        entries,
        leaves,
        pool: Vec::new(),
        paths,
        redirects: RedirectTable::default(),
        files,
        order: None,
        config: Config { file: None, level, auto_include: None, include_std: None, display, display_ignored },
        compat: CompatMode::Format2 { units: unit_contexts, entry_unit_ids },
        trust: options.trust,
    })
}

/// Allocate a safe, collision-free logical path (no `..`, no raw arbitrary unit IDs, original filename kept).
fn allocate_safe_logical_path(
    rel: &str,
    unit_hint: Option<(usize, &str)>,
    bucket: &str,
    used: &mut HashSet<String>,
) -> String {
    // Prefer the natural path directly when it is already a clean manifest-internal path and unused.
    if !rel.starts_with("..") && validate_logical_path(rel, "unit", false).is_ok() && !used.contains(rel) {
        used.insert(rel.to_string());
        return rel.to_string();
    }

    let filename = rel.rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or("file.sp");
    let safe_slug = match unit_hint {
        Some((idx, id)) => {
            let slug = sanitize_slug(id);
            if slug.is_empty() {
                format!("u{idx}")
            } else {
                format!("{slug}-{idx}")
            }
        }
        None => {
            let stripped = rel.trim_start_matches("../").replace("..", "_");
            sanitize_slug(&stripped)
        }
    };

    let base_candidate = format!("_virtual/{bucket}/{safe_slug}/{filename}");
    if !used.contains(&base_candidate) {
        used.insert(base_candidate.clone());
        return base_candidate;
    }

    let mut suffix = 1usize;
    loop {
        let candidate = format!("_virtual/{bucket}/{safe_slug}_{suffix}/{filename}");
        if !used.contains(&candidate) {
            used.insert(candidate.clone());
            return candidate;
        }
        suffix += 1;
    }
}

fn sanitize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 40 {
            break;
        }
    }
    out.trim_matches('-').to_string()
}
