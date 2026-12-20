//! A Format 3 manifest grants only its explicitly declared paths and individual local files.
//! A library read in place (apps/web/README.md, "Libraries read in place"): a manifest of format 2, opened from the
//! command line, with File > Open or with File > Open Library Folder, and told by its content, whatever its name
//! (rnl_viewer_files::library). The page reads the manifest and opens its units; the program allows exactly the folders
//! the manifest names, each unit's `dir`, `packageDirs` and `searchPaths`, and each unit's `symbol` file alone: not the
//! manifest's own folder, nor any folder above one named. A path is taken as the file system resolves it, so a link
//! counts where it leads; a folder that is hidden there, or is the root of the file system, the user's home folder or
//! one that holds it, is refused, and then nothing of the manifest is allowed. A folder named that is not there is
//! passed over: it has nothing to read.

use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::files::{self, Roots};

/// A library the page opens: the manifest's text, and the files of its package folders, which the core in the page is
/// given rather than asks for (as the web viewer gives those of the folder chosen).
#[derive(Serialize, Debug)]
pub struct Opened {
    pub text: String,
    pub packages: Vec<String>,
}

/// What a manifest names: the folders to allow and the files to allow alone, as the file system resolves them, and the
/// package folders as the page names them ([`joined`]).
#[derive(Default, Debug)]
struct Named {
    dirs: Vec<PathBuf>,
    files: Vec<PathBuf>,
    packages: Vec<PathBuf>,
}

/// `rel`, a path of the manifest relative to its folder: parts that are names, after any `..` that lead it up, none of
/// them hidden; else what is wrong with it. (The page checks the manifest whole; this is what the program allows by.)
fn relative(rel: &str) -> Result<&Path, String> {
    let path = Path::new(rel);
    let parts: Vec<&str> = rel.split('/').collect();
    let ups = parts.iter().take_while(|part| **part == "..").count();
    if ups == parts.len() {
        return Err(format!("the manifest names {rel:?}, which names no folder below the one it goes up to"));
    }
    let named = |part: &&str| !part.is_empty() && !part.starts_with('.') && !part.contains('\\');
    if !parts[ups..].iter().all(named)
        || !path.components().all(|c| matches!(c, Component::ParentDir | Component::Normal(_)))
    {
        return Err(format!("the manifest names {rel:?}, which is not a relative path of names, none of them hidden"));
    }
    Ok(path)
}

/// The path `rel` of the manifest in the folder `root` as the page joins them (units.js `resolvePath`): each `..` takes
/// the part before it away, and a link is not followed; so the files listed in it are named as the page names them.
fn joined(root: &Path, rel: &str) -> PathBuf {
    let mut path = root.to_path_buf();
    for part in rel.split('/') {
        if part == ".." {
            path.pop();
        } else {
            path.push(part);
        }
    }
    path
}

/// The path `rel` of the manifest in the folder `root`, as the file system resolves it, when it is there and is a folder
/// (`folder`) or a file; None when it is not there. Refused when it is hidden, or is a folder too broad to give.
fn resolve(root: &Path, rel: &str, folder: bool) -> Result<Option<PathBuf>, String> {
    let Some(real) = files::canonical(&root.join(relative(rel)?)) else { return Ok(None) };
    if folder && !real.is_dir() || !folder && !real.is_file() {
        return Ok(None);
    }
    if files::hidden(&real) {
        return Err(format!(
            "the manifest names {rel:?}, which is {}: a hidden folder is not given to the page",
            real.display()
        ));
    }
    if folder && files::broad(&real) {
        return Err(format!(
            "the manifest names {rel:?}, which is {}: the root of the file system, the home folder or one that holds it is not given to the page",
            real.display()
        ));
    }
    Ok(Some(real))
}

/// What the manifest `json`, in the folder `root`, names ([`Named`]); a value that is not a path is passed over, as the
/// page tells what is wrong with it.
fn named(json: &serde_json::Value, root: &Path) -> Result<Named, String> {
    let mut named = Named::default();
    let texts = |key: &str| -> Vec<String> {
        json.get(key)
            .and_then(|v| v.as_array())
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(String::from))
            .collect()
    };
    for unit in json.get("units").and_then(|u| u.as_object()).into_iter().flat_map(|u| u.values()) {
        if let Some(dir) = unit.get("dir").and_then(|d| d.as_str()) {
            named.dirs.extend(resolve(root, dir, true)?);
        }
        if let Some(symbol) = unit.get("symbol").and_then(|s| s.as_str()) {
            named.files.extend(resolve(root, symbol, false)?);
        }
    }
    for dir in texts("packageDirs") {
        if let Some(real) = resolve(root, &dir, true)? {
            named.dirs.push(real);
            named.packages.push(joined(root, &dir));
        }
    }
    for dir in texts("searchPaths") {
        named.dirs.extend(resolve(root, &dir, true)?);
    }
    Ok(named)
}

/// Startup authorization alone does not open a document or grant the enclosing folder.
pub fn authorize(roots: &Roots, path: &Path) -> Result<(), String> {
    let real = files::chosen_file(path)?;
    let text = std::fs::read_to_string(&real).map_err(|e| format!("{}: {e}", path.display()))?;
    grant(roots, &real, &text, false)
}

// Only the page has the previous Session layers. Validate the physical declarations
// independently of references to earlier layers, then return the original patch for merge.
fn patch_resources(text: &str, options: &rnl_manifest::ParseOptions) -> Result<rnl_manifest::Manifest, String> {
    let mut layer: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let obj = layer.as_object_mut().ok_or("expected a manifest object")?;
    if obj.get("kind").is_some_and(|kind| kind != "session") {
        return Err("only a session manifest can patch a previous layer".into());
    }
    obj.retain(|key, _| matches!(key.as_str(), "format" | "kind" | "paths" | "files"));
    if let Some(files) = obj.get_mut("files").and_then(|value| value.as_object_mut()) {
        files.retain(|_, entry| !entry.is_null());
        for entry in files.values_mut() {
            let file = entry.as_object_mut().ok_or("expected a file declaration")?;
            let empty = file.is_empty();
            file.retain(|key, _| matches!(key.as_str(), "src" | "text" | "member" | "paths" | "baseDir"));
            if !empty && !["src", "text", "member"].iter().any(|key| file.contains_key(*key)) {
                // A metadata update does not authorize the logical name as a new disk path.
                file.insert("text".into(), "".into());
            }
        }
    }
    let base = rnl_manifest::Manifest::empty_session(options.trust);
    rnl_manifest::merge_patch_value(&base, &layer, options).map_err(|e| e.to_string())
}

pub(crate) fn grant(roots: &Roots, real: &Path, text: &str, patch: bool) -> Result<(), String> {
    let root = real.parent().ok_or("the manifest has no folder")?;
    let options = rnl_manifest::ParseOptions::local_user(root.to_str().ok_or("invalid manifest folder")?);
    let manifest = match rnl_manifest::parse_manifest_str(text, &options) {
        Ok(manifest) => manifest,
        Err(_) if patch => patch_resources(text, &options)?,
        Err(e) => return Err(e.to_string()),
    };
    if manifest.format != rnl_manifest::FORMAT_3 {
        return Err("expected a Format 3 manifest".into());
    }
    let mut named = Named::default();
    named.files.push(real.to_owned());
    for entry in manifest.files.values() {
        if let Some(rnl_manifest::PhysicalSource::Local { path }) = &entry.anchored_source {
            named.files.push(checked(path, false)?);
        }
        if let Some(base) = &entry.base_dir {
            named.dirs.push(checked(base, true)?);
        }
    }
    for dir in manifest.paths.iter().chain(manifest.files.values().flat_map(|e| &e.paths)) {
        named.dirs.push(checked(dir.anchored.as_deref().ok_or("missing local path")?, true)?);
    }
    roots.allow_manifest(named.dirs, named.files)
}

// The parser anchors paths at the real manifest folder, resolving explicit leading '..'.
// A link may not silently substitute a different target for a declared name.
fn checked(name: &str, folder: bool) -> Result<PathBuf, String> {
    let path = Path::new(name);
    let real = files::canonical(path).ok_or_else(|| format!("cannot resolve manifest resource {name}"))?;
    if !path.is_absolute()
        || real != path
        || files::hidden(&real)
        || if folder { !real.is_dir() || files::broad(&real) } else { !real.is_file() }
    {
        return Err(format!("manifest resource {name} is not allowed"));
    }
    Ok(real)
}

/// The text of the file at `path` when it is a library's manifest; None for any other file. The file is one the page
/// may choose ([`files::chosen_file`]); nothing is allowed.
pub fn manifest(path: &Path) -> Result<Option<String>, String> {
    Ok(rnl_viewer_files::library::manifest_text(&files::chosen_file(path)?))
}

/// Open the library whose manifest is the file at `path`: allow what it names ([`Named`]), all of it or, when any of it
/// is refused, none, and give the page the manifest and its packages. None, with nothing allowed, for a file that is
/// no library's manifest.
pub fn open(roots: &Roots, path: &Path) -> Result<Option<Opened>, String> {
    let real = files::chosen_file(path)?;
    let Some(text) = rnl_viewer_files::library::manifest_text(&real) else { return Ok(None) };
    let json: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let root = real.parent().ok_or_else(|| format!("{} has no folder", real.display()))?;
    if json["format"] == 3 {
        grant(roots, &real, &text, true)?;
        return Ok(Some(Opened { text, packages: Vec::new() }));
    }
    let named = named(&json, root)?;
    for dir in &named.dirs {
        roots.allow(dir)?;
    }
    for file in &named.files {
        roots.allow_one(file)?;
    }
    // (as a PATH folder of the Library is listed: the files that lookup reads in it, rnl_files::walk)
    let mut packages = Vec::new();
    for dir in &named.packages {
        let listing = rnl_files::walk::path_listing(dir, false)?;
        packages.extend(listing.files.iter().map(|p| files::page_path(p)));
    }
    Ok(Some(Opened { text, packages }))
}

/// A folder chosen for File > Open Library Folder: its path, and the JSON files of the folder itself, which may be its
/// manifest, by their paths and sizes. Nothing is allowed: the page reads each with [`manifest`], and opens the one
/// chosen with [`open`].
pub fn folder(dir: &Path) -> Result<serde_json::Value, String> {
    let real =
        files::canonical(dir).filter(|d| d.is_dir()).ok_or_else(|| format!("{} is not a folder", dir.display()))?;
    if files::hidden(&real) {
        return Err("a hidden folder is not given to the page".into());
    }
    let manifests: Vec<_> = rnl_viewer_files::library::folder_candidates(&real)
        .into_iter()
        .map(|(path, size)| serde_json::json!({ "path": files::page_path(&path), "size": size }))
        .collect();
    Ok(serde_json::json!({ "root": files::page_path(&real), "manifests": manifests }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rnl-local-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        files::canonical(&dir).unwrap()
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// A link at `at` to the folder `to`: a junction on Windows, which needs no privilege (as rnl-viewer-files' tests make
    /// one); a symbolic link elsewhere. False when none could be made, and the test that needs it says so and ends.
    fn link(to: &Path, at: &Path) -> bool {
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        #[cfg(windows)]
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            // (mklink takes no '/' in a path)
            .arg(at.to_string_lossy().replace('/', "\\"))
            .arg(to.to_string_lossy().replace('/', "\\"))
            .output()
            .is_ok_and(|o| o.status.success());
        #[cfg(not(windows))]
        let made = std::os::unix::fs::symlink(to, at).is_ok();
        if !made {
            eprintln!("no link could be made here: the test is skipped");
        }
        made
    }

    /// Take the link at `at` away, not what it leads to.
    fn unlink(at: &Path) {
        if std::fs::remove_file(at).is_err() {
            std::fs::remove_dir(at).unwrap();
        }
    }

    /// A library in `dir/lib`: a test bench using a comparator, a package folder, a search path, and a folder beside
    /// them that it does not name.
    fn library(dir: &Path, more: &str) -> PathBuf {
        let lib = dir.join("lib");
        write(&lib.join("benches/tb/tb.sp"), "* tb\nX1 a b dut\n.end\n");
        write(&lib.join("units/cmp/cmp.sp"), ".subckt comp a b\nR1 a b 1k\n.ends\n");
        write(&lib.join("interfaces/cmp/symbol.rnl"), "* symbol\n");
        write(&lib.join("interfaces/cmp/other.rnl"), "* not named\n");
        write(&lib.join("shared/packages/0.1/pkg.rnl"), "* package\n");
        write(&lib.join("shared/models/m.inc"), "* model\n");
        write(&lib.join("notes/secret.txt"), "not named\n");
        write(&dir.join("beside/x.sp"), "* beside the library\n");
        let manifest = format!(
            r#"{{ "format": 2, "entries": ["tb"], "packageDirs": ["shared/packages"], "searchPaths": ["shared/models", "absent"],
                "units": {{ "tb": {{ "dir": "benches/tb", "entry": "tb.sp", "uses": {{ "dut": "cmp" }} }},
                            "cmp": {{ "dir": "units/cmp", "entry": "cmp.sp", "definitions": ["comp"], "symbol": "interfaces/cmp/symbol.rnl" }}{more} }} }}"#
        );
        write(&lib.join("library.json"), &manifest);
        lib.join("library.json")
    }

    #[test]
    fn session_patches_check_all_new_paths_before_granting_any() {
        let dir = temp("patch");
        let roots = Roots::default();
        let path = dir.join("patch.json");
        write(&dir.join("new.sp"), "* new");
        write(&dir.join("old.sp"), "* old");
        let mut patch = serde_json::json!({"format":3,"files":{"old.sp":null,"new.sp":{},"missing.sp":{}}});
        write(&path, &patch.to_string());
        assert!(open(&roots, &path).is_err());
        assert!(roots.check(&dir.join("new.sp"), true).is_err());
        patch["files"].as_object_mut().unwrap().remove("missing.sp");
        write(&path, &patch.to_string());
        assert_eq!(open(&roots, &path).unwrap().unwrap().text, patch.to_string());
        roots.check(&dir.join("new.sp"), true).unwrap();
        assert!(roots.check(&dir.join("old.sp"), true).is_err());
    }

    #[test]
    fn opening_format3_by_content_grants_only_the_validated_snapshot() {
        let tmp = tempfile::Builder::new().prefix("library-").tempdir().unwrap();
        let dir = files::canonical(tmp.path()).unwrap();
        let roots = Roots::default();
        let path = dir.join("design.data");
        let entry = dir.join("main.sp");
        let sibling = dir.join("other.sp");
        write(&entry, "* top");
        write(&sibling, "* not declared");
        write(&path, r#"{"format":3,"files":{"main.sp":{},"missing.sp":{}}}"#);
        assert!(open(&roots, &path).is_err());
        assert!(roots.check(&entry, true).is_err());
        assert!(roots.check(&path, true).is_err());

        let text = r#"{"format":3,"entries":["main.sp"],"files":{"main.sp":{}}}"#;
        write(&path, text);
        assert_eq!(manifest(&path).unwrap().as_deref(), Some(text));
        assert!(roots.check(&entry, true).is_err());
        let opened = open(&roots, &path).unwrap().unwrap();
        assert_eq!(opened.text, text);
        assert!(opened.packages.is_empty());
        roots.check(&entry, true).unwrap();
        assert!(roots.check(&sibling, true).is_err());
        assert!(roots.list().is_empty());
    }

    #[test]
    fn format3_checks_every_resource_before_granting_any() {
        let tmp = tempfile::Builder::new().prefix("library-").tempdir().unwrap();
        let dir = files::canonical(tmp.path()).unwrap();
        let manifest = dir.join("board.json");
        let roots = Roots::default();
        let top = dir.join("src/top.sp");
        write(&top, "* top");
        write(&dir.join("src/sibling.sp"), "* private");
        write(&dir.join("models/m.inc"), "* model");
        write(&dir.join("cells/c.inc"), "* cell");
        write(&dir.join(".hidden/x"), "hidden");
        for invalid in [".hidden/x", "missing", "src/top.sp"] {
            write(
                &manifest,
                &format!(
                    r#"{{"format":3,"files":{{"board.sp":{{"src":"src/top.sp"}}}},"paths":["models","{invalid}"]}}"#
                ),
            );
            assert!(authorize(&roots, &manifest).is_err());
            assert!(roots.list().is_empty());
            assert!(roots.check(&top, true).is_err());
            assert!(roots.check(&manifest, true).is_err());
        }
        write(
            &manifest,
            r#"{"format":3,"files":{"board.sp":{"src":"src/top.sp","paths":["cells"]},"remote.sp":{"src":"https://example.org/remote.sp"}},"paths":["models"]}"#,
        );
        authorize(&roots, &manifest).unwrap();
        for file in ["board.json", "src/top.sp", "models/m.inc", "cells/c.inc"] {
            roots.check(&dir.join(file), true).unwrap();
        }
        assert!(roots.check(&dir.join("src/sibling.sp"), true).is_err());
        assert!(checked(dir.ancestors().last().unwrap().to_str().unwrap(), true).is_err());
        if let Some(home) = files::home() {
            assert!(checked(home.to_str().unwrap(), true).is_err());
        }
    }

    #[test]
    fn remote_manifest_names_stay_remote_even_in_a_session() {
        let options = rnl_manifest::ParseOptions::remote("https://example.org/library.json");
        let parsed =
            rnl_manifest::parse_manifest_str(r#"{"format":3,"kind":"session","files":{"board.sp":{}}}"#, &options)
                .unwrap();
        assert!(!rnl_manifest::allows_global_env_fallback(&parsed, "board.sp"));
        assert!(matches!(&parsed.files.get("board.sp").unwrap().anchored_source,
            Some(rnl_manifest::PhysicalSource::Remote {url}) if url == "https://example.org/board.sp"));
        assert!(rnl_manifest::parse_manifest_str(
            r#"{"format":3,"files":{"board.sp":{"src":"file:///private.sp"}}}"#,
            &options
        )
        .is_err());
    }

    #[test]
    fn format3_refuses_a_link_in_a_declared_path() {
        let tmp = tempfile::Builder::new().prefix("library-").tempdir().unwrap();
        let dir = files::canonical(tmp.path()).unwrap();
        write(&dir.join("outside/secret.sp"), "* private");
        let alias = dir.join("project/alias");
        if !link(&dir.join("outside"), &alias) {
            return;
        }
        let manifest = dir.join("project/board.json");
        write(&manifest, r#"{"format":3,"files":{"alias/secret.sp":{}}}"#);
        let roots = Roots::default();
        assert!(authorize(&roots, &manifest).is_err());
        assert!(roots.check(&dir.join("outside/secret.sp"), true).is_err());
        unlink(&alias);
    }

    #[test]
    fn a_manifest_opened_allows_exactly_the_folders_it_names_and_its_symbols() {
        let dir = temp("exact");
        let manifest = library(&dir, "");
        let lib = dir.join("lib");
        let roots = Roots::default();
        let opened = open(&roots, &manifest).unwrap().unwrap();
        assert_eq!(opened.text, std::fs::read_to_string(&manifest).unwrap());
        // the files of the package folder, as lookup reads them
        assert_eq!(opened.packages.len(), 1);
        assert!(opened.packages[0].ends_with("shared/packages/0.1/pkg.rnl"), "{:?}", opened.packages);
        for named in [
            "benches/tb/tb.sp",
            "units/cmp/cmp.sp",
            "interfaces/cmp/symbol.rnl",
            "shared/models/m.inc",
            "shared/packages/0.1/pkg.rnl",
        ] {
            assert!(roots.check(&lib.join(named), true).is_ok(), "{named}");
        }
        // not the manifest's own folder, a file beside a symbol, a folder it does not name, nor anything above the library
        for not in ["library.json", "interfaces/cmp/other.rnl", "notes/secret.txt", "../beside/x.sp"] {
            assert!(roots.check(&lib.join(not), true).is_err(), "{not}");
        }
        // (a folder named that is not there is passed over)
        assert!(!roots.list().iter().any(|d| d.ends_with("absent")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_file_that_is_no_manifest_allows_nothing() {
        let dir = temp("none");
        write(&dir.join("a/top.sp"), "* top\nR1 a 0 1k\n.end\n");
        write(&dir.join("a/format1.json"), r#"{ "format": 1, "files": {} }"#);
        let roots = Roots::default();
        assert!(open(&roots, &dir.join("a/top.sp")).unwrap().is_none());
        assert!(open(&roots, &dir.join("a/format1.json")).unwrap().is_none());
        assert_eq!(manifest(&dir.join("a/top.sp")).unwrap(), None);
        assert!(roots.list().is_empty());
        // a hidden file is not read
        write(&dir.join(".lib/library.json"), r#"{ "format": 2, "units": {} }"#);
        assert!(open(&roots, &dir.join(".lib/library.json")).is_err());
        assert!(manifest(&dir.join(".lib/library.json")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_path_of_the_manifest_that_is_not_relative_or_is_hidden_is_refused_and_nothing_is_allowed() {
        for bad in [r#""/etc""#, r#""a/./b""#, r#""a/../b""#, r#""..""#, r#""shared/.git""#, r#""a\\b""#] {
            let dir = temp("bad");
            let manifest = library(&dir, &format!(r#", "x": {{ "dir": {bad}, "entry": "x.sp" }}"#));
            let roots = Roots::default();
            assert!(open(&roots, &manifest).is_err(), "{bad}");
            assert!(roots.list().is_empty(), "{bad}");
            std::fs::remove_dir_all(dir).unwrap();
        }
        // a folder outside the manifest's, up from it, is named as the README lets it be
        let dir = temp("up");
        let manifest = library(&dir, r#", "x": { "dir": "../beside", "entry": "x.sp" }"#);
        let roots = Roots::default();
        open(&roots, &manifest).unwrap().unwrap();
        assert!(roots.check(&dir.join("beside/x.sp"), true).is_ok());
        // (and a package folder's files are named as the page joins the path, with no `..` left in them)
        assert_eq!(joined(&dir.join("lib"), "../beside/pkgs"), dir.join("beside").join("pkgs"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_link_counts_where_it_leads_and_one_to_a_hidden_folder_is_refused() {
        let dir = temp("link");
        write(&dir.join("elsewhere/far.sp"), "* far\n");
        write(&dir.join("home-like/.ssh/id"), "secret\n");
        // a unit's folder that is a link to a folder elsewhere: that folder is allowed, as it is, and not the link's own
        let manifest = library(&dir, r#", "far": { "dir": "units/far", "entry": "far.sp" }"#);
        if !link(&dir.join("elsewhere"), &dir.join("lib/units/far")) {
            return;
        }
        let roots = Roots::default();
        open(&roots, &manifest).unwrap().unwrap();
        assert!(roots.check(&dir.join("lib/units/far/far.sp"), true).is_ok());
        assert!(roots.list().contains(&files::canonical(&dir.join("elsewhere")).unwrap()));
        assert!(roots.check(&dir.join("lib/notes/secret.txt"), true).is_err());
        // a link to a hidden folder: refused, and nothing of the manifest is allowed
        let manifest = library(&dir, r#", "key": { "dir": "units/key", "entry": "id" }"#);
        assert!(link(&dir.join("home-like/.ssh"), &dir.join("lib/units/key")));
        let roots = Roots::default();
        let refused = open(&roots, &manifest).unwrap_err();
        assert!(refused.contains("hidden"), "{refused}");
        assert!(roots.list().is_empty());
        assert!(roots.check(&dir.join("lib/benches/tb/tb.sp"), true).is_err());
        unlink(&dir.join("lib/units/far"));
        unlink(&dir.join("lib/units/key"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// (Only where a link is a symbolic link, which nothing walks into when the test's folder is taken away.)
    #[cfg(unix)]
    #[test]
    fn a_link_to_the_root_of_the_file_system_or_the_home_folder_is_refused() {
        let dir = temp("broad");
        let top = dir.ancestors().last().unwrap().to_path_buf();
        let manifest = library(&dir, r#", "all": { "dir": "units/all", "entry": "x" }"#);
        assert!(link(&top, &dir.join("lib/units/all")));
        let roots = Roots::default();
        let refused = open(&roots, &manifest).unwrap_err();
        assert!(refused.contains("root of the file system"), "{refused}");
        assert!(roots.list().is_empty());
        unlink(&dir.join("lib/units/all"));
        if let Some(home) = files::home() {
            let manifest = library(&dir, r#", "home": { "dir": "units/home", "entry": "x" }"#);
            assert!(link(&home, &dir.join("lib/units/home")));
            let roots = Roots::default();
            assert!(open(&roots, &manifest).is_err());
            assert!(roots.list().is_empty());
            unlink(&dir.join("lib/units/home"));
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_library_folder_gives_its_own_json_files_and_allows_nothing() {
        let dir = temp("folder");
        let manifest = library(&dir, "");
        write(&dir.join("lib/units/inner.json"), "{}");
        let listed = folder(&dir.join("lib")).unwrap();
        let paths: Vec<_> =
            listed["manifests"].as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap().to_string()).collect();
        assert_eq!(paths, [files::page_path(&manifest)]);
        assert_eq!(listed["root"].as_str(), Some(files::page_path(&dir.join("lib")).as_str()));
        assert!(folder(&dir.join("lib/.hidden")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
