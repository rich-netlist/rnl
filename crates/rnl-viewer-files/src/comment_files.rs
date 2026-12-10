//! Comment files on disk, for the desktop app and the local program (apps/viewer-ui/comment-files.js): the viewers' own
//! convention, not the language's, which the core knows nothing of. A comment file of the netlist `amp.scs` is
//! `amp.scs.comment.rnl` or `amp.scs.<label>.comment.rnl` beside it, a netlist that includes it and holds comment records.
//! The page says which names of a folder are candidates ([`names`] lists them); a candidate is the netlist's only when
//! the core, reading the candidate alone, resolves one of its includes beside it to that very file ([`confirms`]): a file
//! of the same name found through the Library or PATH is not, nor is a name that only looks right.

use std::collections::BTreeMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};

/// The ending of a comment file's name, compared without case.
const SUFFIX: &str = ".comment.rnl";

/// The most names of comment files a folder gives: more is no folder of a person's netlists.
pub const MOST_NAMES: usize = 1000;

/// Whether the file system compares names without case, as Windows and macOS do by default: the page compares the
/// source part of a comment file's name so.
pub const CASELESS: bool = cfg!(any(windows, target_os = "macos"));

/// The names of the files of `dir` that end in `.comment.rnl`, in any case, sorted, at most [`MOST_NAMES`]; hidden
/// files (a name that starts with `.`) are left out, as the viewers' listings of a folder leave them out. None for a
/// folder that cannot be read.
pub fn names(dir: &Path) -> Vec<String> {
    entries(dir).into_keys().collect()
}

/// The same sorted, bounded listing with the metadata the watcher uses to tell that an existing candidate changed.
pub(crate) fn entries(dir: &Path) -> BTreeMap<String, Metadata> {
    let Ok(entries) = std::fs::read_dir(dir) else { return BTreeMap::new() };
    let mut out = BTreeMap::new();
    for name in entries.flatten().filter_map(|e| e.file_name().into_string().ok()).filter(|name| {
        !name.starts_with('.') && name.len() > SUFFIX.len() && name.to_ascii_lowercase().ends_with(SUFFIX)
    }) {
        let Ok(meta) = std::fs::metadata(dir.join(&name)) else { continue };
        if meta.is_file() {
            out.insert(name, meta);
            if out.len() > MOST_NAMES {
                out.pop_last();
            }
        }
    }
    out
}

/// Whether the files at `a` and `b` are one file: the same device and inode on Unix, the same final path on Windows,
/// where the system gives the path of a file with its links followed and its names as the disk has them.
pub fn same_file(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => x == y,
            _ => false,
        }
    }
}

/// The files the comment file at `candidate` includes beside it, as the core reads it alone in `format` (one of the
/// core's, or None for the one it detects): its includes that resolve in its own folder, the folder of the file itself
/// when it is a link, each as a path there. A file the core cannot read, or that it reads as no netlist, includes none.
pub fn includes_beside(candidate: &Path, format: Option<&str>) -> Vec<PathBuf> {
    let Ok(real) = std::fs::canonicalize(candidate) else { return Vec::new() };
    let (Some(dir), Some(name)) = (real.parent(), real.file_name().and_then(|n| n.to_str())) else { return Vec::new() };
    let Ok(bytes) = rnl_files::read_bounded(&real) else { return Vec::new() };
    // the file alone, in a folder of its own: what it includes is what the core asks for and does not get
    let entry = format!("/w/{name}");
    let files = rnl_runtime::source::MemoryProvider::new().with(&entry, &rnl_files::codec::decode(&bytes));
    let mut options = rnl_view::BuildOptions::default();
    if let Some(format) = format {
        options.formats.insert(entry.clone(), format.to_string());
    }
    let Ok(outline) = rnl_view::outline(&entry, &files, &options) else { return Vec::new() };
    outline
        .missing
        .iter()
        .filter_map(|path| path.strip_prefix("/w/"))
        .filter(|rest| !rest.is_empty() && !rest.contains('/'))
        .map(|rest| dir.join(rest))
        .collect()
}

/// Whether the file at `candidate`, read in `format`, is a comment file of the netlist at `source`: one of its includes
/// resolves beside it to that very file ([`includes_beside`], [`same_file`]).
pub fn confirms(candidate: &Path, source: &Path, format: Option<&str>) -> bool {
    includes_beside(candidate, format).iter().any(|path| same_file(path, source))
}

/// Make the comment file at `path` with `text`, as UTF-8: a new file whose name ends in `.comment.rnl`, in a folder that
/// is there, never over a file of that name (another program's, or one made meanwhile).
pub fn create(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if !(name.len() > SUFFIX.len() && name.to_ascii_lowercase().ends_with(SUFFIX)) {
        return Err(format!("{} is not the name of a comment file", path.display()));
    }
    let mut file = std::fs::OpenOptions::new().write(true).create_new(true).open(path).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            format!("{name} is there already")
        } else {
            format!("{}: {e}", path.display())
        }
    })?;
    file.write_all(text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_file_is_made_new_and_never_over_a_file() {
        let dir = folder("create");
        let path = dir.join("amp.sp.comment.rnl");
        create(&path, "* comments for amp.sp\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "* comments for amp.sp\n");
        assert!(create(&path, "other").unwrap_err().contains("there already"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "* comments for amp.sp\n");
        assert!(create(&dir.join("amp.sp"), "x").unwrap_err().contains("not the name of a comment file"));
        assert!(create(&dir.join("missing").join("a.sp.comment.rnl"), "x").is_err());
    }

    /// A folder of its own for a test, empty.
    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-comments-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const AMP_SP: &str = "* amp\nR1 a b 1k\n.end\n";
    const AMP_SCS: &str = "// amp\nsimulator lang=spectre\nR1 (a b) resistor r=1k\n";

    #[test]
    fn the_names_of_a_folder_that_end_in_comment_rnl_in_any_case() {
        let dir = folder("names");
        for name in [
            "amp.sp",
            "amp.sp.comment.rnl",
            "AMP.SP.COMMENT.RNL",
            "amp.sp.agent.comment.rnl",
            ".hidden.comment.rnl",
            ".comment.rnl",
        ] {
            std::fs::write(dir.join(name), "* x\n").unwrap();
        }
        std::fs::create_dir_all(dir.join("folder.comment.rnl")).unwrap();
        let mut found = names(&dir);
        found.sort_by_key(|n| n.to_ascii_lowercase());
        // (a system that ignores case holds one of the two names that differ only in case)
        let expected: Vec<&str> = if CASELESS {
            vec!["amp.sp.agent.comment.rnl", "amp.sp.comment.rnl"]
        } else {
            vec!["amp.sp.agent.comment.rnl", "AMP.SP.COMMENT.RNL", "amp.sp.comment.rnl"]
        };
        assert_eq!(
            found.iter().map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>(),
            expected.iter().map(|n| n.to_ascii_lowercase()).collect::<Vec<_>>()
        );
        assert!(names(&dir.join("not-there")).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comment_file_is_confirmed_by_what_it_includes_beside_it() {
        let dir = folder("confirm");
        let amp = dir.join("amp.sp");
        std::fs::write(&amp, AMP_SP).unwrap();
        std::fs::write(dir.join("other.sp"), AMP_SP).unwrap();
        let file = |name: &str, text: &str| {
            let path = dir.join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        // as the core writes one
        assert!(confirms(
            &file("amp.sp.comment.rnl", "* comments for amp.sp\n.include \"amp.sp\"\n"),
            &amp,
            Some("spice")
        ));
        // ./ is beside it too
        assert!(confirms(&file("amp.sp.dot.comment.rnl", "* c\n.include \"./amp.sp\"\n"), &amp, Some("spice")));
        // another file, a file not there, a file in a folder below, and no include
        assert!(!confirms(&file("amp.sp.other.comment.rnl", "* c\n.include \"other.sp\"\n"), &amp, Some("spice")));
        assert!(!confirms(&file("amp.sp.gone.comment.rnl", "* c\n.include \"gone.sp\"\n"), &amp, Some("spice")));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("sub").join("amp.sp"), AMP_SP).unwrap();
        assert!(!confirms(&file("amp.sp.sub.comment.rnl", "* c\n.include \"sub/amp.sp\"\n"), &amp, Some("spice")));
        assert!(!confirms(&file("amp.sp.none.comment.rnl", "* c\nR9 x 0 1k\n"), &amp, Some("spice")));
        // a candidate that is not there
        assert!(!confirms(&dir.join("missing.comment.rnl"), &amp, Some("spice")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_of_the_same_name_elsewhere_is_not_the_netlist() {
        // the Library or PATH would find `amp.sp` in another folder; the candidate's own folder has none
        let dir = folder("elsewhere");
        let lib = dir.join("lib");
        let review = dir.join("review");
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&review).unwrap();
        let amp = lib.join("amp.sp");
        std::fs::write(&amp, AMP_SP).unwrap();
        let candidate = review.join("amp.sp.comment.rnl");
        std::fs::write(&candidate, "* comments for amp.sp\n.include \"amp.sp\"\n").unwrap();
        assert!(!confirms(&candidate, &amp, Some("spice")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_spectre_comment_file_is_read_in_the_format_of_its_netlist() {
        let dir = folder("spectre");
        let amp = dir.join("amp.scs");
        std::fs::write(&amp, AMP_SCS).unwrap();
        // as the core writes one: a title, the language, the include
        let written = dir.join("amp.scs.comment.rnl");
        std::fs::write(&written, "* comments for amp.scs\nsimulator lang=spectre\ninclude \"amp.scs\"\n").unwrap();
        assert!(confirms(&written, &amp, Some("spectre")));
        assert!(confirms(&written, &amp, None), "the core tells Spectre by its lines");
        // without the line of the language, only the format of the netlist reads its include
        let bare = dir.join("amp.scs.bare.comment.rnl");
        std::fs::write(&bare, "// comments for amp.scs\ninclude \"amp.scs\"\n").unwrap();
        assert!(confirms(&bare, &amp, Some("spectre")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn case_is_the_file_systems() {
        let dir = folder("case");
        let amp = dir.join("amp.sp");
        std::fs::write(&amp, AMP_SP).unwrap();
        let upper = dir.join("AMP.SP.comment.rnl");
        std::fs::write(&upper, "* c\n.include \"amp.sp\"\n").unwrap();
        // what it includes is the netlist, whatever the case of its own name
        assert!(confirms(&upper, &amp, Some("spice")));
        // an include written in another case is the netlist where the system ignores case, and no file elsewhere
        let other = dir.join("amp.sp.case.comment.rnl");
        std::fs::write(&other, "* c\n.include \"AMP.sp\"\n").unwrap();
        assert_eq!(confirms(&other, &amp, Some("spice")), CASELESS);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_comment_file_is_never_a_package() {
        // its records are in comments, so the core reads it as a netlist, also with a .rnl suffix
        let spice = "* comments for amp.sp\n.include \"amp.sp\"\n* @RNL(type=\"header\") { @VERSION(\"0.4\")}\n";
        let spectre = "* comments for amp.scs\nsimulator lang=spectre\ninclude \"amp.scs\"\n// @RNL(type=\"header\") { @VERSION(\"0.4\")}\n";
        assert_eq!(rnl_view::detect_format("/w/amp.sp.comment.rnl", spice), "spice");
        assert_eq!(rnl_view::detect_format("/w/amp.scs.comment.rnl", spectre), "spectre");
        // in a package folder, among the packages a build looks through by name, it is none of them, and says nothing
        let top = "* top\nR1 a 0 1k\n* @RNL(type=\"header\") { @VERSION(\"0.4\"); @USE-PACKAGE(name=\"acme\", version=\"1.0\")}\n.end\n";
        let package = "@RNL(type=\"header\") { @VERSION(\"0.4\"); @PACKAGE(name=\"acme\", version=\"1.0\")}\n\
                       @RNL { $ACME_MARK = @DEFINE(roles=[\"p\"]) {} }\n";
        let mut files = rnl_runtime::source::MemoryProvider::new()
            .with("/w/top.sp", top)
            .with("/w/packages/acme.rnl", package)
            .with("/w/packages/amp.sp.comment.rnl", spice)
            .with("/w/packages/acme.comment.rnl", spice);
        files.package_dirs.push("/w/packages".into());
        let d = rnl_view::build("/w/top.sp", &files, &rnl_view::BuildOptions::default()).unwrap();
        assert!(
            d.diagnostics.iter().all(|x| x.severity != "error" && !x.message.contains("comment.rnl")),
            "{:?}",
            d.diagnostics
        );
        assert!(d.missing.is_empty(), "{:?}", d.missing);
    }

    #[test]
    fn links() {
        let dir = folder("links");
        let real = dir.join("real");
        let other = dir.join("other");
        std::fs::create_dir_all(&real).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(real.join("amp.sp"), AMP_SP).unwrap();
        std::fs::write(other.join("amp.sp"), AMP_SP).unwrap();
        let comment = "* comments for amp.sp\n.include \"amp.sp\"\n";
        std::fs::write(other.join("amp.sp.comment.rnl"), comment).unwrap();
        // a comment file that is a link to one in another folder: its include resolves there, to another netlist
        let linked_comment = real.join("amp.sp.comment.rnl");
        // a netlist that is a link, with a comment file beside the link: it includes the same file
        let linked_amp = other.join("link.sp");
        std::fs::write(other.join("link.sp.comment.rnl"), "* c\n.include \"link.sp\"\n").unwrap();
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(other.join("amp.sp.comment.rnl"), &linked_comment)
            .and_then(|_| std::os::unix::fs::symlink(real.join("amp.sp"), &linked_amp));
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(other.join("amp.sp.comment.rnl"), &linked_comment)
            .and_then(|_| std::os::windows::fs::symlink_file(real.join("amp.sp"), &linked_amp));
        if made.is_err() {
            // (a system that does not let this user make links: nothing to test)
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        assert!(!confirms(&linked_comment, &real.join("amp.sp"), Some("spice")));
        assert!(confirms(&other.join("link.sp.comment.rnl"), &linked_amp, Some("spice")));
        assert!(confirms(&other.join("link.sp.comment.rnl"), &real.join("amp.sp"), Some("spice")));
        // a comment file beside the link's target is listed only from the target's own folder, not beside the link
        std::fs::write(real.join("amp.sp.target.comment.rnl"), comment).unwrap();
        assert!(names(&real).contains(&"amp.sp.target.comment.rnl".to_string()));
        assert!(!names(&other).contains(&"amp.sp.target.comment.rnl".to_string()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
