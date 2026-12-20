//! A push is a closed snapshot. A pull or export has at most one destination, named on the command line.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;

use rnl_files::{atomic, codec, read_bounded};
use rnl_runtime::diag::Sink;
use rnl_runtime::host::package::is_package_text;
use rnl_runtime::numbering::{hex, sha256};
use rnl_runtime::source::Provider;
use rnl_viewer_files::comment_files;
use serde::Serialize;
use serde_json::Value;

use crate::files::{canonical, machine_path, page_path, Roots};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Source {
    path: String,
    text: String,
    encoding: &'static str,
    base_hash: String,
}

#[derive(Default)]
struct Snapshot {
    roots: Roots,
    files: RefCell<BTreeMap<String, Source>>,
}

impl Snapshot {
    fn load(&self, path: &str) -> Option<Vec<u8>> {
        let file = self.roots.check(&machine_path(path), true).ok()?;
        if !file.is_file() {
            return None;
        }
        read_bounded(file).ok()
    }

    fn remember(&self, path: &str, text: String, bytes: &[u8]) {
        let encoding = match std::str::from_utf8(bytes) {
            Err(_) => "latin-1",
            Ok(s) if s.starts_with('\u{feff}') => "utf-8-bom",
            Ok(_) => "utf-8",
        };
        let file = Source { path: path.into(), text, encoding, base_hash: hex(&sha256(bytes)) };
        self.files.borrow_mut().insert(path.into(), file);
    }
}

impl Provider for Snapshot {
    fn read(&self, path: &str) -> Option<String> {
        if let Some(file) = self.files.borrow().get(path) {
            return Some(file.text.clone());
        }
        let bytes = self.load(path)?;
        let text = codec::decode(&bytes);
        self.remember(path, text.clone(), &bytes);
        Some(text)
    }
}

pub(super) fn collect(file: &Path) -> Result<(String, String, Vec<Source>), String> {
    let file = canonical(file).filter(|f| f.is_file()).ok_or_else(|| format!("cannot read {}", file.display()))?;
    let dir = file.parent().ok_or("no entry directory")?;
    let snapshot = Snapshot::default();
    snapshot.roots.allow_file(&file)?;
    snapshot.roots.allow_one(&file)?;
    let entry = page_path(&file);
    // Let the ordinary host adapters resolve relative paths, nested includes, mixed dialects and cycles.
    rnl_view::read_host(&entry, None, &snapshot, &mut Sink::new())?;
    let comment = if entry.to_ascii_lowercase().ends_with(".comment.rnl") {
        entry.clone()
    } else {
        format!("{entry}.comment.rnl")
    };
    let name = file.file_name().and_then(|s| s.to_str()).ok_or("entry name is not UTF-8")?;
    for candidate in comment_files::names(dir) {
        let path = dir.join(&candidate);
        let page = page_path(&path);
        let matches = candidate.get(..name.len()).is_some_and(|n| {
            if comment_files::CASELESS {
                n.eq_ignore_ascii_case(name)
            } else {
                n == name
            }
        }) && candidate[name.len()..].starts_with('.');
        if !matches || snapshot.roots.check(&path, true).is_err() {
            continue;
        }
        if page == comment || comment_files::confirms(&path, &file, None) {
            rnl_view::read_host(&page, None, &snapshot, &mut Sink::new())?;
        }
    }
    // Include local packages even if a later edit first uses one. A .rnl netlist is not a package.
    for candidate in rnl_files::provider::directory_packages(dir) {
        let path = page_path(Path::new(&candidate));
        if snapshot.files.borrow().contains_key(&path) || path.to_ascii_lowercase().ends_with(".comment.rnl") {
            continue;
        }
        if let Some(bytes) = snapshot.load(&path) {
            let text = codec::decode(&bytes);
            if is_package_text(&text) {
                snapshot.remember(&path, text, &bytes);
            }
        }
    }
    let mut files = snapshot.files.into_inner();
    let first = files.remove(&entry).ok_or("entry was not read")?;
    Ok((entry, comment, std::iter::once(first).chain(files.into_values()).collect()))
}

// A manifest snapshot carries logical names only. The panel never receives a disk reader.
struct ManifestFiles<'a> {
    manifest: &'a rnl_manifest::Manifest,
    manifest_root: &'a Path,
    snapshot: Snapshot,
    root: String,
    error: RefCell<Option<String>>,
    discovered: RefCell<Vec<String>>,
}

impl ManifestFiles<'_> {
    fn load(&self, key: &str) -> Result<Option<String>, String> {
        let Some(entry) = self.manifest.files.get(key) else { return Ok(None) };
        let wire = format!("{}/{key}", self.root);
        if let Some(file) = self.snapshot.files.borrow().get(&wire) {
            return Ok(Some(file.text.clone()));
        }
        let bytes = match &entry.anchored_source {
            Some(rnl_manifest::PhysicalSource::Local { path }) => {
                let real = self.snapshot.roots.check(Path::new(path), true)?;
                read_bounded(real).map_err(|e| e.to_string())?
            }
            _ => match &entry.source {
                rnl_manifest::FileSourceSpec::Text { text } => text.as_bytes().to_vec(),
                _ => return Ok(None),
            },
        };
        if entry.size.is_some_and(|n| n != bytes.len() as u64)
            || entry.sha256.as_ref().is_some_and(|hash| !hash.eq_ignore_ascii_case(&hex(&sha256(&bytes))))
        {
            return Err(format!("integrity mismatch for {key}"));
        }
        let text = codec::decode(&bytes);
        self.discovered.borrow_mut().push(key.to_owned());
        self.snapshot.remember(&wire, text.clone(), &bytes);
        Ok(Some(text))
    }
}

impl Provider for ManifestFiles<'_> {
    fn read(&self, path: &str) -> Option<String> {
        self.load(path.trim_start_matches('/')).unwrap_or_else(|e| {
            self.error.replace(Some(e));
            None
        })
    }

    fn base_dir(&self, from: &str) -> Option<String> {
        let key = from.trim_start_matches('/');
        let base = self.manifest.files.get(key)?.base_dir.as_ref()?;
        let dir = Path::new(base).strip_prefix(self.manifest_root).ok()?;
        Some(format!("/{}", dir.to_string_lossy().replace('\\', "/")))
    }

    fn redirect_include(
        &self,
        from: &str,
        target: &str,
        section: Option<&str>,
    ) -> Option<rnl_runtime::source::RedirectedInclude> {
        let rule = rnl_manifest::resolve_include_redirect(
            &rnl_manifest::MountId("panel".into()),
            self.manifest,
            &Default::default(),
            from.trim_start_matches('/'),
            target,
            section,
        )?;
        Some(rnl_runtime::source::RedirectedInclude { path: format!("/{}", rule.to), section: rule.section })
    }

    fn redirect_package(&self, from: &str, name: &str, version: Option<&str>) -> Option<String> {
        let rule = rnl_manifest::resolve_package_redirect(
            &rnl_manifest::MountId("panel".into()),
            self.manifest,
            &Default::default(),
            from.trim_start_matches('/'),
            name,
            version,
        )?;
        Some(format!("/{}", rule.to))
    }

    fn package_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let mut candidates = Vec::new();
        for dir in
            rnl_manifest::effective_paths(self.manifest, from.trim_start_matches('/'), rnl_manifest::PathUsage::Package)
        {
            let prefix = match dir.path.trim_matches('/') {
                "" | "." => String::new(),
                path => format!("{path}/"),
            };
            let start = candidates.len();
            for key in self.manifest.files.keys() {
                let Some(rest) = key.strip_prefix(&prefix) else { continue };
                let in_scope = dir.subfolders
                    || rest.split_once('/').is_none_or(|(version, file)| {
                        rnl_runtime::source::version_directory(version) && !file.contains('/')
                    });
                if in_scope && rest.to_ascii_lowercase().ends_with(".rnl") {
                    candidates.push(format!("/{key}"));
                }
            }
            let preferred = format!("/{prefix}{name}.rnl");
            candidates[start..].sort_by_key(|path| path != &preferred);
        }
        candidates
    }

    fn include_candidates_from(&self, from: &str, name: &str) -> Vec<String> {
        let mut candidates = Vec::new();
        for dir in
            rnl_manifest::effective_paths(self.manifest, from.trim_start_matches('/'), rnl_manifest::PathUsage::Include)
        {
            let prefix = match dir.path.trim_matches('/') {
                "" | "." => String::new(),
                path => format!("{path}/"),
            };
            candidates.push(format!("/{prefix}{name}"));
            if dir.subfolders {
                for key in self.manifest.files.keys() {
                    if key.starts_with(&prefix) && key.rsplit('/').next() == Some(name) {
                        let path = format!("/{key}");
                        if !candidates.contains(&path) {
                            candidates.push(path);
                        }
                    }
                }
            }
        }
        candidates
    }
}

fn rule_targets(table: &rnl_manifest::RedirectTable, queue: &mut Vec<String>) {
    use rnl_manifest::{IncludeRule, PackageRule};
    for rule in table.include.values() {
        match rule {
            IncludeRule::Direct(target) => queue.push(target.to.clone()),
            IncludeRule::Sections { sections } => queue.extend(sections.values().map(|t| t.to.clone())),
        }
    }
    for rule in table.package.values() {
        match rule {
            PackageRule::Direct { to } => queue.push(to.clone()),
            PackageRule::Versions { versions } => queue.extend(versions.values().cloned()),
        }
    }
    for rule in table.subckt.values() {
        let target = rule.primary();
        queue.push(target.to.clone());
        queue.extend(target.symbol.clone());
    }
}

pub(super) fn collect_manifest(
    path: &Path,
    selected: Option<&str>,
) -> Result<(String, String, Vec<Source>, Value), String> {
    let path = crate::files::chosen_file(path)?;
    let dir = path.parent().ok_or("missing manifest folder")?;
    let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
    let options = rnl_manifest::ParseOptions::local_user(dir.to_str().ok_or("invalid manifest folder")?);
    let manifest = rnl_manifest::parse_manifest_str(&text, &options).map_err(|e| e.to_string())?;
    if manifest.format != 3 {
        return Err("expected a Format 3 manifest".into());
    }
    let entry = selected
        .or_else(|| manifest.entries.first().map(String::as_str))
        .or_else(|| manifest.files.keys().next())
        .ok_or("no entry")?;
    if !manifest.files.contains_key(entry) {
        return Err(format!("unknown entry {entry}"));
    }
    let root = format!("/panel/{}", hex(&sha256(page_path(&path).as_bytes())));
    let inputs = ManifestFiles {
        manifest: &manifest,
        manifest_root: dir,
        snapshot: Snapshot::default(),
        root: root.clone(),
        error: RefCell::default(),
        discovered: RefCell::default(),
    };
    crate::library::grant(&inputs.snapshot.roots, &path, &text, false)?;
    let mut queue = vec![entry.to_string()];
    queue.extend(manifest.pool.iter().cloned());
    rule_targets(&manifest.redirects, &mut queue);
    let comment = format!("{entry}.comment.rnl");
    if manifest.files.contains_key(&comment) {
        queue.push(comment.clone());
    }
    if selected.is_none() && manifest.files.len() <= 128 {
        queue.extend(manifest.files.keys().map(String::from));
    }
    let mut visited = std::collections::HashSet::new();
    while let Some(key) = queue.pop() {
        if !visited.insert(key.clone()) {
            continue;
        }
        let Some(file) = manifest.files.get(&key) else { continue };
        if inputs.load(&key)?.is_none() {
            continue;
        }
        queue.extend(file.symbol.clone());
        rule_targets(&file.redirects, &mut queue);
        if file.format.is_some() || !key.ends_with(".rnl") || key.ends_with(".comment.rnl") {
            rnl_view::interpret(&format!("/{key}"), file.format.as_deref(), &inputs, &Default::default())?;
            if let Some(e) = inputs.error.take() {
                return Err(e);
            }
        }
        queue.extend(inputs.discovered.take().into_iter().filter(|lp| !visited.contains(lp)));
    }
    let mut files = inputs.snapshot.files.into_inner();
    let first = files.remove(&format!("{root}/{entry}")).ok_or("entry unavailable offline")?;
    let partial = files.len() + 1 < manifest.files.len();
    let mut index: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    for meta in index["files"].as_object_mut().ok_or("missing files")?.values_mut() {
        let obj = meta.as_object_mut().ok_or("invalid file")?;
        for key in ["text", "src", "sha256", "size"] {
            obj.remove(key);
        }
    }
    let info = serde_json::json!({"root":root,"entry":entry,"index":index,"partial":partial});
    Ok((
        first.path.clone(),
        format!("{root}/{comment}"),
        std::iter::once(first).chain(files.into_values()).collect(),
        info,
    ))
}

pub(super) const CONFLICT: &str = "file changed on disk";

#[cfg(test)]
thread_local! {
    pub(super) static BEFORE_PUBLISH: std::cell::Cell<Option<Box<dyn FnOnce()>>> = const { std::cell::Cell::new(None) };
}

fn write(path: &Path, bytes: &[u8], create_only: bool) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(_) if create_only => return Err(CONFLICT.into()),
        Ok(m) if !m.is_file() => return Err("the output must be a regular file".into()),
        Ok(_) => return atomic::write_own(path, bytes).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.to_string()),
    }
    atomic::create(path, bytes).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            CONFLICT.into()
        } else {
            e.to_string()
        }
    })
}

pub(super) fn save_comment(path: &Path, file: &Value, force: bool) -> Result<(usize, String), String> {
    let text = file["text"].as_str().ok_or("missing comment text")?;
    let created = file["created"].as_bool() == Some(true);
    let old = if !force && !created {
        atomic::Staged::read_original(path).map_err(|e| e.to_string())?
    } else {
        match std::fs::symlink_metadata(path) {
            Ok(m) if m.is_file() => Some(read_bounded(path).map_err(|e| e.to_string())?),
            Ok(_) => return Err("the output must be a regular file".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(e.to_string()),
        }
    };
    if !force {
        match &old {
            None if created => {}
            Some(raw) if !created && file["baseHash"] == hex(&sha256(raw)) => {}
            _ => return Err(CONFLICT.into()),
        }
    }
    // Preserve the source encoding even if --force writes a different destination.
    let original = match file["encoding"].as_str() {
        Some("latin-1") => Some(&[0xff][..]),
        Some("utf-8-bom") => Some(&[0xef, 0xbb, 0xbf][..]),
        Some("utf-8") => None,
        None => old.as_deref(),
        _ => return Err("unknown comment encoding".into()),
    };
    let bytes = codec::encode(original, text, codec::OutputEncoding::Preserve)?;
    drop(old);
    if force || created {
        write(path, &bytes, !force)?;
    } else {
        let staged = atomic::Staged::prepare(path, &bytes).map_err(|e| e.to_string())?.ok_or(CONFLICT)?;
        #[cfg(test)]
        if let Some(run) = BEFORE_PUBLISH.take() {
            run();
        }
        if !staged.publish_if(file["baseHash"].as_str().ok_or(CONFLICT)?).map_err(|e| e.to_string())? {
            return Err(CONFLICT.into());
        }
    }
    Ok((bytes.len(), hex(&sha256(&bytes))))
}

pub(super) fn export(path: &Path, result: &Value) -> Result<usize, String> {
    let data = result["base64"].as_str().ok_or("missing base64 output")?;
    let bytes = decode(data).ok_or("invalid base64 output")?;
    write(path, &bytes, false)?;
    Ok(bytes.len())
}

/// Standard padded base64, including the zero bits at the end of the final group.
fn decode(data: &str) -> Option<Vec<u8>> {
    fn digit(c: u8) -> Option<u8> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let (groups, tail) = data.as_bytes().as_chunks::<4>();
    if !tail.is_empty() {
        return None;
    }
    let mut bytes = Vec::with_capacity(groups.len() * 3);
    for (i, &[a, b, c, d]) in groups.iter().enumerate() {
        let (a, b) = (digit(a)?, digit(b)?);
        bytes.push(a << 2 | b >> 4);
        if c == b'=' {
            return (i + 1 == groups.len() && d == b'=' && b & 15 == 0).then_some(bytes);
        }
        let c = digit(c)?;
        bytes.push(b << 4 | c >> 2);
        if d == b'=' {
            return (i + 1 == groups.len() && c & 3 == 0).then_some(bytes);
        }
        bytes.push(c << 6 | digit(d)?);
    }
    Some(bytes)
}
