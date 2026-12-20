//! Six-step deterministic manifest merge pipeline (presence-preserving, base-anchored, atomic).

use std::collections::HashSet;

use serde_json::{Map, Value};

use crate::error::ManifestError;
use crate::identity::{normalize_include_key, normalize_sha256, validate_logical_path, validate_manifest_id};
use crate::ordered::OrderedMap;
use crate::schema::{CompatMode, IncludeRule, Manifest, ManifestKind, PackageRule, PathEntry, RedirectTable, FORMAT_3};
use crate::validate::{
    anchor_base_dir, parse_display_settings, parse_file_entry, parse_file_source_spec, parse_include_rule,
    parse_include_target, parse_localized_text, parse_meta, parse_package_rule, parse_path_entries, parse_string_list,
    parse_subckt_rule, validate_manifest, ParseOptions,
};

/// Merge a raw Format 3 JSON patch into `base` using the six-step deterministic pipeline:
///
/// 1. Parse preserving explicit field presence (`omitted` vs `null` vs `[]`).
/// 2. Anchor every patch `src` and `paths` entry against `patch_options` (preserving patch `TrustOrigin`).
/// 3. Patch existing files per-field (changing physical source atomically clears old `sha256`/`size`/`definitions`).
/// 4. Fill defaults for newly introduced files against `patch_options`.
/// 5. Validate the complete resulting reference graph, cycle freedom and limits.
/// 6. Commit atomically (on any error, `base` is untouched).
pub fn merge_patch_str(
    base: &Manifest,
    patch_json: &str,
    patch_options: &ParseOptions,
) -> Result<Manifest, ManifestError> {
    let text = patch_json.strip_prefix('\u{feff}').unwrap_or(patch_json);
    let value: Value = serde_json::from_str(text)
        .map_err(|e| ManifestError::invalid_json(format!("The patch manifest is not JSON: {e}")))?;
    merge_patch_value(base, &value, patch_options)
}

/// Merge a parsed Format 3 JSON [`Value`] patch into `base` atomically.
pub fn merge_patch_value(
    base: &Manifest,
    patch: &Value,
    patch_options: &ParseOptions,
) -> Result<Manifest, ManifestError> {
    let obj = patch.as_object().ok_or_else(|| ManifestError::schema("The patch manifest is not a JSON object."))?;
    match obj.get("format").and_then(Value::as_u64) {
        Some(FORMAT_3) => {}
        Some(other) => {
            return Err(ManifestError::unsupported_format(format!(
                "Only format 3 manifests can be merged as patches, got format {other}."
            )));
        }
        None => return Err(ManifestError::schema("The patch manifest has no format.")),
    }

    let mut next = base.clone();

    if let Some(kind_val) = obj.get("kind") {
        next.kind = match kind_val.as_str() {
            Some("library") => ManifestKind::Library,
            Some("session") => ManifestKind::Session,
            _ => {
                return Err(ManifestError::schema(format!(
                    "The patch manifest's kind must be \"library\" or \"session\", not {kind_val}."
                )));
            }
        };
    }

    if let Some(id_val) = obj.get("id") {
        next.id = match id_val {
            Value::Null => None,
            Value::String(s) => Some(validate_manifest_id(s)?),
            other => return Err(ManifestError::schema(format!("The patch manifest's id is not a string: {other}"))),
        };
    }

    if let Some(name_val) = obj.get("name").or_else(|| obj.get("title")) {
        next.name = match name_val {
            Value::Null => None,
            other => Some(parse_localized_text(other, "The patch manifest's name")?),
        };
    }

    // Merge metadata fields individually when present.
    if obj.contains_key("meta")
        || obj.contains_key("description")
        || obj.contains_key("author")
        || obj.contains_key("source")
        || obj.contains_key("license")
    {
        let patch_meta = parse_meta(obj)?;
        if patch_meta.description.is_some() {
            next.meta.description = patch_meta.description;
        }
        if patch_meta.author.is_some() {
            next.meta.author = patch_meta.author;
        }
        if patch_meta.source.is_some() {
            next.meta.source = patch_meta.source;
        }
        if patch_meta.license.is_some() {
            next.meta.license = patch_meta.license;
        }
    }

    if let Some(entries_val) = obj.get("entries") {
        next.entries = parse_string_list(Some(entries_val), "The patch manifest's entries", |s| {
            validate_logical_path(s, "An entry path", true)
        })?;
    }

    if let Some(leaves_val) = obj.get("leaves") {
        let added = parse_string_list(Some(leaves_val), "The patch manifest's leaves", |s| Ok(s.to_string()))?;
        let mut seen: HashSet<String> = next.leaves.iter().cloned().collect();
        for leaf in added {
            if seen.insert(leaf.clone()) {
                next.leaves.push(leaf);
            }
        }
    }

    if let Some(pool_val) = obj.get("pool") {
        let patch_pool = parse_string_list(Some(pool_val), "The patch manifest's pool", |s| {
            validate_logical_path(s, "A path of the pool", true)
        })?;
        next.pool = merge_ordered_strings(&next.pool, patch_pool);
    }

    if let Some(paths_val) = obj.get("paths") {
        let patch_paths = parse_path_entries(Some(paths_val), "The patch manifest's paths", patch_options)?;
        next.paths = merge_path_entries(&next.paths, patch_paths);
    }

    if let Some(redir_val) = obj.get("redirects") {
        merge_redirect_table(&mut next.redirects, redir_val, "The patch manifest's redirects")?;
    }

    if let Some(files_val) = obj.get("files") {
        let files_map = files_val
            .as_object()
            .ok_or_else(|| ManifestError::schema("The patch manifest's files must be an object."))?;
        for (raw_path, fval) in files_map {
            let logical = validate_logical_path(raw_path, "A file's path", true)?;
            if fval.is_null() {
                next.files.remove(&logical);
                continue;
            }
            if next.files.contains_key(&logical) {
                let fobj = fval.as_object().ok_or_else(|| {
                    ManifestError::schema(format!("Patch for file {logical:?} is not a JSON object."))
                        .with_file(logical.clone())
                })?;
                let existing = next.files.get_mut(&logical).expect("checked contains_key");
                patch_existing_file(&logical, existing, fobj, patch_options)?;
            } else {
                let created = parse_file_entry(&logical, fval, patch_options)?;
                next.files.insert(logical, created);
            }
        }
    }

    if let Some(order_val) = obj.get("order") {
        next.order = match order_val {
            Value::Null => None,
            other => Some(parse_string_list(Some(other), "The patch manifest's order", |s| {
                validate_logical_path(s, "An order path", true)
            })?),
        };
    }

    if let Some(cfg_val) = obj.get("config") {
        merge_config(&mut next.config, cfg_val)?;
    }

    // A patched project follows native merge rules. Format 2 keeps its unit
    // table, including uses and symbols checked by validate_manifest below.
    if matches!(next.compat, CompatMode::Format1 { .. }) {
        next.compat = CompatMode::NativeFormat3;
    }

    // The merged file entry owns the symbol. Refresh the legacy mirrors
    // before validation so a replaced symbol file can be removed atomically.
    if let CompatMode::Format2 { units, .. } = &mut next.compat {
        let symbol = |path: &str| next.files.get(path).and_then(|file| file.symbol.clone());
        for unit in units.values_mut() {
            unit.symbol = symbol(&unit.logical_path);
            for binding in &mut unit.uses {
                binding.symbol = symbol(&binding.target_logical_path);
            }
        }
    }
    validate_manifest(&next, patch_options.format3_limits)?;
    Ok(next)
}

fn patch_existing_file(
    logical_path: &str,
    target: &mut crate::schema::FileEntry,
    fobj: &Map<String, Value>,
    options: &ParseOptions,
) -> Result<(), ManifestError> {
    let replaces_physical = fobj.contains_key("src") || fobj.contains_key("text") || fobj.contains_key("member");
    if replaces_physical {
        let new_spec = parse_file_source_spec(logical_path, fobj, options)?;
        let new_anchored = options.anchor(logical_path, &new_spec)?;
        target.source = new_spec;
        target.anchored_source = Some(new_anchored);
        target.trust = options.trust;
        // Security & integrity invariant: changing physical source MUST wipe stale sha256, size,
        // base_dir and definitions unless the patch explicitly provides fresh ones.
        target.sha256 = None;
        target.size = None;
        target.definitions = None;
        target.base_dir = None;
    }

    if let Some(v) = fobj.get("sha256") {
        target.sha256 = match v {
            Value::Null => None,
            Value::String(s) => Some(normalize_sha256(s, Some(logical_path))?),
            other => {
                return Err(ManifestError::schema(format!("{logical_path:?} has a non-string sha256: {other}"))
                    .with_file(logical_path));
            }
        };
    }

    if let Some(v) = fobj.get("size") {
        target.size = match v {
            Value::Null => None,
            other => match other.as_u64() {
                Some(n) => Some(n),
                None => {
                    return Err(ManifestError::schema(format!("{logical_path:?} has an invalid size: {other}"))
                        .with_file(logical_path));
                }
            },
        };
    }

    if let Some(v) = fobj.get("format") {
        target.format = match v {
            Value::Null => None,
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            other => {
                return Err(ManifestError::schema(format!(
                    "The format of {logical_path:?} is not a format's name: {other}"
                ))
                .with_file(logical_path));
            }
        };
    }

    if let Some(v) = fobj.get("definitions") {
        target.definitions = match v {
            Value::Null => None,
            other => Some(parse_string_list(Some(other), &format!("The definitions of {logical_path:?}"), |s| {
                Ok(s.to_string())
            })?),
        };
    }

    if let Some(v) = fobj.get("symbol") {
        target.symbol = match v {
            Value::Null => None,
            Value::String(s) => Some(validate_logical_path(s, &format!("The symbol of {logical_path:?}"), true)?),
            other => {
                return Err(ManifestError::schema(format!("The symbol of {logical_path:?} is not a path: {other}"))
                    .with_file(logical_path));
            }
        };
    }

    if let Some(v) = fobj.get("label") {
        target.label = match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => {
                return Err(ManifestError::schema(format!("The label of {logical_path:?} is not text: {other}"))
                    .with_file(logical_path));
            }
        };
    }

    if let Some(v) = fobj.get("baseDir") {
        target.base_dir = match v {
            Value::Null => None,
            Value::String(s) => Some(anchor_base_dir(s, logical_path, options)?),
            other => {
                return Err(ManifestError::schema(format!("The baseDir of {logical_path:?} is not text: {other}"))
                    .with_file(logical_path));
            }
        };
    }

    if let Some(paths_val) = fobj.get("paths") {
        let patch_paths = parse_path_entries(Some(paths_val), &format!("The paths of {logical_path:?}"), options)?;
        target.paths = merge_path_entries(&target.paths, patch_paths);
    }

    if let Some(redir_val) = fobj.get("redirects") {
        merge_redirect_table(&mut target.redirects, redir_val, &format!("The redirects of {logical_path:?}"))?;
    }

    Ok(())
}

/// Merge `paths` lists: empty `patch` clears; non-empty `patch` prepends with dedup by `(anchored, subfolders, for)`.
pub(crate) fn merge_path_entries(base: &[PathEntry], patch: Vec<PathEntry>) -> Vec<PathEntry> {
    if patch.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(patch.len() + base.len());
    let mut seen = HashSet::new();
    for entry in patch.into_iter().chain(base.iter().cloned()) {
        let key =
            (entry.anchored.clone().unwrap_or_else(|| entry.path.clone()), entry.subfolders, entry.for_usages.clone());
        if seen.insert(key) {
            out.push(entry);
        }
    }
    out
}

/// Merge ordered string lists (`pool`): empty `patch` clears; non-empty `patch` prepends with dedup.
fn merge_ordered_strings(base: &[String], patch: Vec<String>) -> Vec<String> {
    if patch.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(patch.len() + base.len());
    let mut seen = HashSet::new();
    for item in patch.into_iter().chain(base.iter().cloned()) {
        if seen.insert(item.clone()) {
            out.push(item);
        }
    }
    out
}

fn merge_redirect_table(target: &mut RedirectTable, val: &Value, what: &str) -> Result<(), ManifestError> {
    if val.is_null() {
        *target = RedirectTable::default();
        return Ok(());
    }
    let obj = val.as_object().ok_or_else(|| ManifestError::schema(format!("{what} is not an object.")))?;

    if let Some(inc_val) = obj.get("include") {
        if inc_val.is_null() {
            target.include.clear();
        } else {
            let map = inc_val
                .as_object()
                .ok_or_else(|| ManifestError::schema(format!("{what}.include is not an object.")))?;
            for (raw_k, v) in map {
                let key = normalize_include_key(raw_k);
                if key.is_empty() {
                    return Err(ManifestError::schema(format!("{what}.include has an empty match key.")));
                }
                if v.is_null() {
                    target.include.remove(&key);
                    continue;
                }
                if let Some(sec_obj) = v.as_object().and_then(|o| o.get("sections")).and_then(Value::as_object) {
                    if v.as_object().is_some_and(|o| o.contains_key("to")) {
                        return Err(ManifestError::schema(format!(
                            "{what}.include[{raw_k:?}] cannot combine \"to\" and \"sections\"."
                        )));
                    }
                    if let Some(IncludeRule::Sections { sections }) = target.include.get_mut(&key) {
                        for (sec_key, sval) in sec_obj {
                            if sec_key.is_empty() {
                                return Err(ManifestError::schema(format!(
                                    "{what}.include[{raw_k:?}].sections has an empty section name."
                                )));
                            }
                            if sval.is_null() {
                                sections.remove(sec_key);
                            } else {
                                let parsed = parse_include_target(
                                    sval,
                                    &format!("{what}.include[{raw_k:?}].sections[{sec_key:?}]"),
                                )?;
                                sections.insert(sec_key.clone(), parsed);
                            }
                        }
                        if sections.is_empty() {
                            target.include.remove(&key);
                        }
                        continue;
                    }
                }
                let parsed = parse_include_rule(v, &format!("{what}.include[{raw_k:?}]"))?;
                target.include.insert(key, parsed);
            }
        }
    }

    if let Some(pkg_val) = obj.get("package") {
        if pkg_val.is_null() {
            target.package.clear();
        } else {
            let map = pkg_val
                .as_object()
                .ok_or_else(|| ManifestError::schema(format!("{what}.package is not an object.")))?;
            for (name, v) in map {
                if name.is_empty() {
                    return Err(ManifestError::schema(format!("{what}.package has an empty package name.")));
                }
                if v.is_null() {
                    target.package.remove(name);
                    continue;
                }
                if let Some(ver_obj) = v.as_object().and_then(|o| o.get("versions")).and_then(Value::as_object) {
                    if v.as_object().is_some_and(|o| o.contains_key("to")) {
                        return Err(ManifestError::schema(format!(
                            "{what}.package[{name:?}] cannot combine \"to\" and \"versions\"."
                        )));
                    }
                    if let Some(PackageRule::Versions { versions }) = target.package.get_mut(name) {
                        for (ver, vval) in ver_obj {
                            if ver.is_empty() {
                                return Err(ManifestError::schema(format!(
                                    "{what}.package[{name:?}].versions has an empty version key."
                                )));
                            }
                            if vval.is_null() {
                                versions.remove(ver);
                            } else {
                                let to = vval.as_str().ok_or_else(|| {
                                    ManifestError::schema(format!(
                                        "{what}.package[{name:?}].versions[{ver:?}] must be a path string."
                                    ))
                                })?;
                                let clean = validate_logical_path(
                                    to,
                                    &format!("{what}.package[{name:?}].versions[{ver:?}]"),
                                    true,
                                )?;
                                versions.insert(ver.clone(), clean);
                            }
                        }
                        if versions.is_empty() {
                            target.package.remove(name);
                        }
                        continue;
                    }
                }
                let parsed = parse_package_rule(v, &format!("{what}.package[{name:?}]"))?;
                target.package.insert(name.clone(), parsed);
            }
        }
    }

    if let Some(sub_val) = obj.get("subckt") {
        if sub_val.is_null() {
            target.subckt.clear();
        } else {
            let map =
                sub_val.as_object().ok_or_else(|| ManifestError::schema(format!("{what}.subckt is not an object.")))?;
            for (master, v) in map {
                if master.is_empty() {
                    return Err(ManifestError::schema(format!("{what}.subckt has an empty master name.")));
                }
                if v.is_null() {
                    target.subckt.remove(master);
                    continue;
                }
                let parsed = parse_subckt_rule(v, &format!("{what}.subckt[{master:?}]"))?;
                target.subckt.insert(master.clone(), parsed);
            }
        }
    }

    Ok(())
}

fn merge_config(target: &mut crate::schema::Config, val: &Value) -> Result<(), ManifestError> {
    if val.is_null() {
        *target = crate::schema::Config::default();
        return Ok(());
    }
    let obj = val.as_object().ok_or_else(|| ManifestError::schema("The patch manifest's config is not an object."))?;
    if let Some(v) = obj.get("file") {
        target.file = match v {
            Value::Null => None,
            Value::String(s) => Some(validate_logical_path(s, "The file shown", true)?),
            other => return Err(ManifestError::schema(format!("config.file is not a path: {other}"))),
        };
    }
    if let Some(v) = obj.get("level") {
        target.level = match v {
            Value::Null => None,
            Value::String(s) => Some(s.clone()),
            other => return Err(ManifestError::schema(format!("config.level is not a name: {other}"))),
        };
    }
    if let Some(v) = obj.get("autoInclude") {
        target.auto_include = match v {
            Value::Null => None,
            Value::Bool(b) => Some(*b),
            other => return Err(ManifestError::schema(format!("config.autoInclude is not true or false: {other}"))),
        };
    }
    if let Some(v) = obj.get("includeStd") {
        target.include_std = match v {
            Value::Null => None,
            Value::Bool(b) => Some(*b),
            other => return Err(ManifestError::schema(format!("config.includeStd is not true or false: {other}"))),
        };
    }
    if let Some(dval) = obj.get("display") {
        if dval.is_null() {
            target.display.values.clear();
            target.display_ignored.clear();
        } else {
            let (parsed, ignored) = parse_display_settings(Some(dval));
            let mut merged: OrderedMap<Value> = target.display.values.clone();
            for (k, v) in parsed.values {
                merged.insert(k, v);
            }
            target.display.values = merged;
            for key in ignored {
                if !target.display_ignored.contains(&key) {
                    target.display_ignored.push(key);
                }
            }
        }
    }
    Ok(())
}
