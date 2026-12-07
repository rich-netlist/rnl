//! A library read in place (apps/web/README.md, "Libraries read in place"; apps/viewer-ui/units.js): a manifest of
//! format 2 whose units are each opened as an entry of their own, where they are, with the names a unit instantiates
//! bound to definitions of other units. The page reads the manifest and decides what a unit's builds take; the app
//! reads with it ([`Unit`]), finds a manifest among the files the user opens by its content ([`library_manifest`]),
//! and lists the folder the user chooses for File > Open Library Folder ([`pick_library`]).

use std::io::Read;
use std::path::{Path, PathBuf};

use rnl_runtime::host::Binding;
use tauri::WebviewWindow;
use tauri_plugin_dialog::DialogExt;

/// The most bytes of a file looked at for a library's manifest, as the page looks at one (library-open.js).
const MANIFEST_BYTES: u64 = 256 * 1024 * 1024;

/// What a reading, a solve or an image of a unit takes besides its files, as the page gives it from the manifest
/// (units.js `request`): the names its netlist instantiates bound to definitions of other units, the names meant to
/// stay outside the library, and the library's package folders and search paths, which are searched before PATH.
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Unit {
    pub bindings: Vec<UnitBinding>,
    pub leaves: Vec<String>,
    pub package_dirs: Vec<String>,
    pub search_paths: Vec<String>,
}

/// A name bound to the subcircuit `definition` of the file `entry`, drawn with the package file `symbol` when it is
/// given ([`Binding`]).
#[derive(serde::Deserialize, serde::Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct UnitBinding {
    pub name: String,
    pub entry: String,
    pub definition: String,
    pub symbol: Option<String>,
}

impl Unit {
    /// The bindings, as the core takes them ([`rnl_runtime::Options::bindings`]).
    pub fn bindings(&self) -> Vec<Binding> {
        let bound = |b: &UnitBinding| Binding {
            name: b.name.clone(),
            entry: b.entry.clone(),
            definition: b.definition.clone(),
            symbol: b.symbol.clone(),
        };
        self.bindings.iter().map(bound).collect()
    }

    /// The files of a build of the unit `unit`, or of a netlist that is none: the library's package folders and search
    /// paths before the user's PATH directories `paths`, then the bundled public packages
    /// ([`crate::public_packages::provider_with`]).
    pub fn provider(unit: Option<&Unit>, paths: &[PathBuf]) -> rnl_files::FsProvider {
        let dirs = |of: fn(&Unit) -> &Vec<String>| -> Vec<PathBuf> {
            unit.map(|u| of(u).iter().map(PathBuf::from).collect()).unwrap_or_default()
        };
        crate::public_packages::provider_with(paths, &dirs(|u| &u.package_dirs), &dirs(|u| &u.search_paths))
    }
}

/// Whether the text `text` is a library's manifest: JSON of format 2 with units, as the page tells one
/// (library-open.js); the page checks the rest of it.
fn is_manifest(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|json| {
        json.get("format").and_then(serde_json::Value::as_u64) == Some(2)
            && json.get("units").is_some_and(serde_json::Value::is_object)
    })
}

/// The text of the file at `path` when it is a library's manifest; None for any other file. A file whose first
/// character other than a blank is not `{` is not read further, so that a netlist opened is not read twice.
fn manifest_text(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MANIFEST_BYTES {
        return None;
    }
    let mut head = [0u8; 512];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head = head[..n].strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&head[..n]);
    if head.iter().find(|b| !b.is_ascii_whitespace()) != Some(&b'{') {
        return None;
    }
    let text = std::fs::read_to_string(path).ok()?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    is_manifest(text).then(|| text.to_string())
}

/// The text of the file at `path` when it is a library's manifest, by its content, whatever its suffix; None for any
/// other file, which opens as itself: what the page asks of a file opened from the command line or with File > Open.
#[tauri::command]
pub async fn library_manifest(path: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || manifest_text(Path::new(&path))).await.map_err(|e| e.to_string())
}

/// A folder chosen for File > Open Library Folder: its path, and the JSON files in it, which may be its manifest.
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct LibraryFolder {
    root: String,
    manifests: Vec<Candidate>,
}

/// A JSON file of the folder: its path and its size in bytes.
#[derive(serde::Serialize, Debug, PartialEq)]
pub struct Candidate {
    path: String,
    size: u64,
}

/// The JSON files of the folder `dir` itself, not of the folders in it nor hidden, by name: the files that may be the
/// manifest of the library it holds.
fn folder_candidates(dir: &Path) -> LibraryFolder {
    let mut manifests: Vec<Candidate> = std::fs::read_dir(dir)
        .map(|read| read.filter_map(Result::ok).collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            !rnl_view::folder::hidden(&name)
                && Path::new(&name).extension().is_some_and(|x| x.eq_ignore_ascii_case("json"))
        })
        .filter_map(|e| {
            let meta = std::fs::metadata(e.path()).ok().filter(|m| m.is_file())?;
            Some(Candidate { path: rnl_files::path_str(&e.path()), size: meta.len() })
        })
        .collect();
    manifests.sort_by(|a, b| a.path.cmp(&b.path));
    LibraryFolder { root: rnl_files::path_str(dir), manifests }
}

/// The folder the user chooses for File > Open Library Folder, and its JSON files; None when none is chosen.
#[tauri::command]
pub async fn pick_library(window: WebviewWindow) -> Result<Option<LibraryFolder>, String> {
    let dialog = window.dialog().file().set_parent(&window);
    tauri::async_runtime::spawn_blocking(move || {
        let Some(chosen) = dialog.blocking_pick_folder() else { return Ok(None) };
        let dir = chosen.into_path().map_err(|e| e.to_string())?;
        Ok(Some(folder_candidates(&dir)))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rnl-units-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_manifest_is_told_by_its_content_whatever_its_suffix() {
        let dir = temp("manifest");
        let library = r#"{ "format": 2, "entries": ["tb"], "units": { "tb": { "dir": ".", "entry": "tb.sp" } } }"#;
        for (name, text, told) in [
            ("library.json", library, true),
            ("library.txt", library, true),
            ("bom.json", &format!("\u{feff}  {library}") as &str, true),
            ("format1.json", r#"{ "format": 1, "files": {} }"#, false),
            ("no-units.json", r#"{ "format": 2, "units": [] }"#, false),
            ("broken.json", r#"{ "format": 2, "units": {"#, false),
            ("tb.sp", "* tb\nR1 a 0 1k\n.end\n", false),
        ] {
            std::fs::write(dir.join(name), text).unwrap();
            assert_eq!(manifest_text(&dir.join(name)).is_some(), told, "{name}");
        }
        assert_eq!(manifest_text(&dir.join("library.json")).as_deref(), Some(library));
        assert_eq!(manifest_text(&dir.join("bom.json")).map(|t| t.trim().to_string()).as_deref(), Some(library));
        assert_eq!(manifest_text(&dir.join("missing.json")), None);
        assert_eq!(manifest_text(&dir), None);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_library_folder_lists_its_own_json_files() {
        let dir = temp("folder");
        std::fs::create_dir_all(dir.join("units")).unwrap();
        for name in ["b.json", "a.JSON", ".hidden.json", "notes.txt", "units/inner.json"] {
            std::fs::write(dir.join(name), "{}").unwrap();
        }
        std::fs::create_dir_all(dir.join("folder.json")).unwrap();
        let listed = folder_candidates(&dir);
        assert_eq!(listed.root, rnl_files::path_str(&dir));
        let names: Vec<_> = listed.manifests.iter().map(|c| c.path.rsplit('/').next().unwrap().to_string()).collect();
        assert_eq!(names, ["a.JSON", "b.json"]);
        assert!(listed.manifests.iter().all(|c| c.size == 2));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_unit_takes_its_bindings_and_searches_its_folders_before_path() {
        let unit: Unit = serde_json::from_str(
            r#"{ "bindings": [{ "name": "dut", "entry": "/w/a/cmp.sp", "definition": "comp", "symbol": "/w/s.rnl" }],
                 "leaves": ["nch"], "packageDirs": ["/w/pkg"], "searchPaths": ["/w/models"] }"#,
        )
        .unwrap();
        assert_eq!(
            unit.bindings(),
            [Binding {
                name: "dut".into(),
                entry: "/w/a/cmp.sp".into(),
                definition: "comp".into(),
                symbol: Some("/w/s.rnl".into())
            }]
        );
        assert_eq!(unit.leaves, ["nch"]);
        // a source of no unit, from the page, has none of it
        assert_eq!(serde_json::from_str::<Unit>("{}").unwrap(), Unit::default());
    }
}
