//! A library read in place (apps/web/README.md, "Libraries read in place"; apps/viewer-ui/units.js), as the viewers that
//! read the user's files find one: a manifest is told by its content, whatever its name ([`manifest_text`]),
//! and File > Open Library Folder looks for it among the JSON files of the folder chosen ([`folder_candidates`]). The page
//! checks the rest of the manifest and opens its entries; where the files it names are, and which of them a viewer reads,
//! is each viewer's own.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The most bytes of a file looked at for a library's manifest, as the page looks at one (library-open.js).
pub const MANIFEST_BYTES: u64 = 256 * 1024 * 1024;

/// Recognize a unit library or a Format 3 manifest by content. The caller validates
/// the rest, including Format 3 patches that need not list any files.
pub fn is_manifest(text: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(text).is_ok_and(|json| {
        match json.get("format").and_then(serde_json::Value::as_u64) {
            Some(2) => json.get("units").is_some_and(serde_json::Value::is_object),
            Some(3) => true,
            _ => false,
        }
    })
}

/// The text of the file at `path` when it is a library's manifest, by its content, whatever its suffix, without a byte
/// order mark; None for any other file. A file whose first character other than a blank is not `{` is not read further,
/// so that a netlist opened is not read twice.
pub fn manifest_text(path: &Path) -> Option<String> {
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

/// The JSON files of the folder `dir` itself, not of the folders in it nor hidden, by path, each with its size in bytes:
/// the files that may be the manifest of the library it holds.
pub fn folder_candidates(dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut found: Vec<(PathBuf, u64)> = std::fs::read_dir(dir)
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
            Some((e.path(), meta.len()))
        })
        .collect();
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-library-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn recognizes_unified_manifests_but_leaves_projects_to_the_project_reader() {
        assert!(!is_manifest(r#"{"format":1,"files":["a.sp"]}"#));
        assert!(is_manifest(r#"{"format":3,"files":{"a.sp":{}}}"#));
        assert!(is_manifest(r#"{"format":3,"config":{"autoInclude":true}}"#));
        assert!(!is_manifest(r#"{"format":4}"#));
    }

    #[test]
    fn a_manifest_is_told_by_its_content_whatever_its_suffix() {
        let dir = temp("manifest");
        let library = r#"{ "format": 2, "entries": ["tb"], "units": { "tb": { "dir": ".", "entry": "tb.sp" } } }"#;
        let unified = r#"{ "format": 3, "entries": ["tb.sp"], "files": { "tb.sp": {} } }"#;
        for (name, text, told) in [
            ("unified.json", unified, true),
            ("patch.json", r#"{ "format": 3 }"#, true),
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
        assert_eq!(manifest_text(&dir.join("unified.json")).as_deref(), Some(unified));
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
        let names: Vec<_> = listed.iter().map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned()).collect();
        assert_eq!(names, ["a.JSON", "b.json"]);
        assert!(listed.iter().all(|(_, size)| *size == 2));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
