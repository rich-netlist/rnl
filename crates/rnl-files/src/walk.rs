//! The folders and files a viewer lists from the file system: those of a PATH folder, as package
//! and include lookup finds them ([`path_listing`]), and those of a folder the user includes in the
//! Library ([`folder_files`]). The desktop viewer and the local viewer list them with these, so that
//! both list the same files.
//!
//! Both walks leave out what is hidden (a name that starts with `.`), enter no folder through a
//! link, and leave out a file whose link leads out of the folder walked. A file is listed by its
//! suffix ([`rnl_view::is_listed`]). Each is walked as every viewer walks it: a folder included
//! ([`rnl_view::folder::walk_folder`]), which the web viewer walks the paths a browser gives with too,
//! and a PATH folder ([`rnl_view::path_folder::walk_path`]), whose paths the VS Code extension's host
//! gives the core in its page.

use std::path::{Path, PathBuf};

use rnl_view::folder::{walk_folder, Entries, Entry};
pub use rnl_view::folder::{Listing, Walk, INCLUDE_FOLDER};
pub use rnl_view::path_folder::PATH_SUBFOLDERS;

/// What a PATH folder lists, and how lookup searches it ([`rnl_view::path_folder::PathListing`]), by
/// the paths of the file system.
pub type PathListing = rnl_view::path_folder::PathListing<PathBuf>;

fn hidden(name: &std::ffi::OsStr) -> bool {
    rnl_view::folder::hidden(&name.to_string_lossy())
}

/// The folder as the file system resolves it, or the error to show.
fn root(dir: &Path) -> Result<PathBuf, String> {
    match std::fs::canonicalize(dir) {
        Ok(real) if real.is_dir() => Ok(real),
        Ok(_) => Err(format!("{} is not a folder", dir.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Err("Directory not found.".to_owned()),
        Err(e) => Err(format!("{}: {e}", dir.display())),
    }
}

/// The entries of a folder that are not hidden, by name; none when it cannot be read.
fn entries(dir: &Path) -> Vec<std::fs::DirEntry> {
    let Ok(read) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<_> = read.filter_map(Result::ok).filter(|e| !hidden(&e.file_name())).collect();
    out.sort_by_key(|e| e.file_name());
    out
}

/// A folder that is one, not a link to one.
fn real_dir(entry: &std::fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|t| t.is_dir())
}

/// A listed file that is in `root` as the file system resolves it, with nothing hidden on the way.
fn listed_file(path: &Path, root: &Path) -> bool {
    rnl_view::is_listed(&path.to_string_lossy())
        && std::fs::canonicalize(path)
            .is_ok_and(|real| real.is_file() && real.strip_prefix(root).is_ok_and(|below| !below.iter().any(hidden)))
}

/// What a folder holds, each by its name: a folder each that is one, not a link to one; a file each
/// of the others.
fn held(dir: &Path) -> Entries<PathBuf, PathBuf> {
    let entry = |e: std::fs::DirEntry| {
        let name = e.file_name().to_string_lossy().into_owned();
        (name, if real_dir(&e) { Entry::Folder(e.path()) } else { Entry::File(e.path()) })
    };
    entries(dir).into_iter().map(entry).collect()
}

/// The folders below `dir`, depth first and by name, up to `walk`: not the hidden ones, not links,
/// and not the folders named by a version number, which lookup reads with their parent; and whether
/// there were more than its limit ([`rnl_view::path_folder::subfolders`]).
pub fn subfolders(dir: &Path, walk: Walk) -> (Vec<PathBuf>, bool) {
    rnl_view::path_folder::subfolders(&dir.to_path_buf(), walk, &|d: &PathBuf| held(d))
}

/// What the PATH folder `dir` lists, and the folders lookup searches for it: the folder, and with
/// `with_subfolders` those below it ([`subfolders`], [`PATH_SUBFOLDERS`]), as every viewer lists one
/// ([`rnl_view::path_folder::walk_path`]): the files of each, and of its version folders, that are in
/// `dir` as the file system resolves it. Each file is named below `dir` as given. An error when `dir`
/// is not a folder.
pub fn path_listing(dir: &Path, with_subfolders: bool) -> Result<PathListing, String> {
    let root = root(dir)?;
    let listed = |path: &PathBuf| listed_file(path, &root);
    let (dirs, mut files, truncated) =
        rnl_view::path_folder::walk_path(&dir.to_path_buf(), with_subfolders, &|d: &PathBuf| held(d), &listed);
    files.sort();
    files.dedup();
    Ok(PathListing { dirs, files, truncated })
}

/// The netlists and packages of the folder `dir` and of those below it, up to `walk`
/// ([`INCLUDE_FOLDER`]), sorted, as every viewer lists a folder included ([`Listing`]): with the
/// folder's name in `truncated` when it had more files than the walk's limit. Each file is named
/// below `dir` as given. An error when `dir` is not a folder.
pub fn folder_files(dir: &Path, walk: Walk) -> Result<Listing<PathBuf>, String> {
    let root = root(dir)?;
    let (mut out, more) =
        walk_folder(&dir.to_path_buf(), walk, &|d: &PathBuf| held(d), &|p: &PathBuf| listed_file(p, &root));
    out.sort();
    // (the folder by its name, as the web viewer names a folder a browser gives by the first part of its paths)
    let name = || dir.file_name().map_or_else(|| crate::path_str(dir), |n| n.to_string_lossy().into_owned());
    Ok(Listing { files: out, truncated: if more { vec![name()] } else { Vec::new() }, limit: walk.limit })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rnl-walk-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path, paths: &[PathBuf]) -> Vec<String> {
        paths.iter().map(|p| p.strip_prefix(dir).unwrap().to_string_lossy().replace('\\', "/")).collect()
    }

    fn write(dir: &Path, files: &[&str]) {
        for name in files {
            let path = dir.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "text").unwrap();
        }
    }

    #[test]
    fn a_path_folder_lists_its_files_and_those_of_its_version_folders() {
        let dir = temp("path");
        write(
            &dir,
            &[
                "direct.rnl",
                "0.3/versioned.RNL",
                "0.3/cell.spi",
                "other/ignored.rnl",
                "other/ignored.sp",
                "notes.txt",
                "cell.NETLIST",
                "cell.va",
                ".hidden.sp",
                ".git/x.sp",
            ],
        );
        let listing = path_listing(&dir, false).unwrap();
        assert_eq!(listing.dirs, vec![dir.clone()]);
        assert_eq!(
            names(&dir, &listing.files),
            ["0.3/cell.spi", "0.3/versioned.RNL", "cell.NETLIST", "cell.va", "direct.rnl"]
        );
        // with its sub-folders, `other` follows it, and its files are listed too
        let deep = path_listing(&dir, true).unwrap();
        assert_eq!(names(&dir, &deep.dirs[1..]), ["other"]);
        assert_eq!(deep.files.len(), 7);
        assert!(!deep.truncated);
        assert_eq!(path_listing(&dir.join("missing"), false).unwrap_err(), "Directory not found.");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sub_folders_are_depth_first_by_name_up_to_the_limit() {
        let dir = temp("subfolders");
        for sub in ["b/x", "a", ".git/objects", "c/0.3", "c/d"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        let (found, more) = subfolders(&dir, PATH_SUBFOLDERS);
        assert_eq!(names(&dir, &found), ["a", "b", "b/x", "c", "c/d"]);
        assert!(!more);
        let (found, more) = subfolders(&dir, Walk { depth: Some(1), limit: 2 });
        assert_eq!((names(&dir, &found), more), (vec!["a".to_string(), "b".to_string()], true));
        let (found, more) = subfolders(&dir, Walk { depth: Some(1), limit: 500 });
        assert_eq!((names(&dir, &found), more), (vec!["a".to_string(), "b".to_string(), "c".to_string()], false));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_path_folder_with_its_sub_folders_stops_at_the_limit_and_says_so() {
        let dir = temp("path-many");
        for i in 0..PATH_SUBFOLDERS.limit + 5 {
            write(&dir, &[&format!("d{i:04}/f.sp")]);
        }
        let flat = path_listing(&dir, false).unwrap();
        assert!(flat.files.is_empty() && !flat.truncated);
        let deep = path_listing(&dir, true).unwrap();
        assert!(deep.truncated);
        assert_eq!((deep.files.len(), deep.dirs.len()), (PATH_SUBFOLDERS.limit, PATH_SUBFOLDERS.limit + 1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every file and folder below `dir`, hidden ones too, as a host that walks the disk gives them to
    /// the core in its page: `/`-separated, relative to `dir`, a folder's ending in `/`.
    fn every_path(dir: &Path) -> Vec<String> {
        fn below(dir: &Path, root: &Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().map(Result::unwrap) {
                let name = names(root, &[entry.path()]).remove(0);
                if entry.file_type().unwrap().is_dir() {
                    out.push(format!("{name}/"));
                    below(&entry.path(), root, out);
                } else {
                    out.push(name);
                }
            }
        }
        let mut out = Vec::new();
        below(dir, dir, &mut out);
        out
    }

    #[test]
    fn a_path_folder_is_listed_from_its_paths_as_it_is_from_the_disk() {
        let dir = temp("path-parity");
        write(
            &dir,
            &[
                "top.sp",
                "notes.txt",
                "cell.va",
                ".hidden.sp",
                ".git/x.sp",
                "0.3/versioned.rnl",
                "0.3/nested/deep.sp",
                "0.3/.h.sp",
                "v1.2/other.rnl",
                "lib/a.inc",
                "lib/1.0/b.rnl",
                "lib/.cache/c.sp",
                "lib/sub/d.SP",
            ],
        );
        std::fs::create_dir_all(dir.join("empty")).unwrap();
        for i in 0..PATH_SUBFOLDERS.limit + 3 {
            write(&dir, &[&format!("many/d{i:04}/f.sp")]);
        }
        let paths = every_path(&dir);
        let root = crate::path_str(&dir).replace('\\', "/");
        let relative = |listed: &[String]| -> Vec<String> {
            listed.iter().map(|p| p.strip_prefix(&root).unwrap().trim_start_matches('/').to_string()).collect()
        };
        for deep in [false, true] {
            let disk = path_listing(&dir, deep).unwrap();
            let pure = rnl_view::path_folder::path_listing(&root, &paths, deep);
            assert_eq!(
                relative(&pure.dirs),
                names(&dir, &disk.dirs).iter().map(|n| n.trim_start_matches('/').to_string()).collect::<Vec<_>>()
            );
            assert_eq!(relative(&pure.files), names(&dir, &disk.files));
            assert_eq!(pure.truncated, disk.truncated);
        }
        assert!(path_listing(&dir, true).unwrap().truncated);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_included_folder_gives_its_files_to_a_depth_and_up_to_a_limit() {
        let dir = temp("include");
        write(
            &dir,
            &["top.sp", "sub/models.inc", "sub/parts.RNL", "sub/0.4/p.rnl", "notes.txt", ".h/x.sp", "a/b/c.sp"],
        );
        let listed = folder_files(&dir, INCLUDE_FOLDER).unwrap();
        assert_eq!(
            names(&dir, &listed.files),
            ["a/b/c.sp", "sub/0.4/p.rnl", "sub/models.inc", "sub/parts.RNL", "top.sp"]
        );
        assert!(listed.truncated.is_empty());
        assert_eq!(listed.limit, 2000);
        let listed = folder_files(&dir, Walk { depth: Some(1), limit: 2000 }).unwrap();
        assert_eq!(names(&dir, &listed.files), ["sub/models.inc", "sub/parts.RNL", "top.sp"]);
        assert!(listed.truncated.is_empty());
        // a folder with more files than the limit: named, as the page says it
        let listed = folder_files(&dir, Walk { depth: None, limit: 2 }).unwrap();
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!((listed.files.len(), listed.truncated, listed.limit), (2, vec![name], 2));
        assert!(folder_files(&dir.join("missing"), INCLUDE_FOLDER).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn no_walk_leaves_the_folder_through_a_link() {
        let dir = temp("links");
        let outside = temp("links-outside");
        write(&outside, &["far.sp", "deep/far.inc"]);
        write(&dir, &["in.sp"]);
        std::os::unix::fs::symlink(outside.join("far.sp"), dir.join("link.sp")).unwrap();
        std::os::unix::fs::symlink(outside.join("deep"), dir.join("deep")).unwrap();
        assert_eq!(names(&dir, &folder_files(&dir, INCLUDE_FOLDER).unwrap().files), ["in.sp"]);
        let listing = path_listing(&dir, true).unwrap();
        assert_eq!((names(&dir, &listing.files), listing.dirs.len()), (vec!["in.sp".to_string()], 1));
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::remove_dir_all(&outside).unwrap();
    }
}
