//! How every viewer lists a folder of PATH (16.2): the folders lookup searches for it, and the packages and netlists it
//! finds there. The desktop app and the local program walk a PATH folder on disk with it
//! (`rnl_files::walk::path_listing`); a viewer whose host walks the disk itself, as the VS Code extension's does, gives
//! the paths of what is below the folder, and the core in the page lists them ([`path_listing`], a `path_listing`
//! request).
//!
//! The folders are the folder, then, for a folder added with its sub-folders, those below it, depth first by name, up to
//! [`PATH_SUBFOLDERS`]: not the hidden ones (a name that starts with `.`), and not those named by a version number, which
//! lookup reads with their parent. The files are those of each folder, and those directly in its version folders, that a
//! viewer lists ([`crate::is_listed`]). A walk is kept apart from that of a folder included in the Library
//! ([`crate::folder`]), which brings in files to a depth and a limit of files.

use std::collections::BTreeMap;

use rnl_runtime::source::version_directory;
use serde::Serialize;

use crate::folder::{hidden, Entries, Entry, Walk};

/// The sub-folders a PATH folder added with them brings in: all of them, up to 500.
pub const PATH_SUBFOLDERS: Walk = Walk { depth: None, limit: 500 };

/// What a PATH folder lists, and how lookup searches it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct PathListing<P = String> {
    /// The folders lookup searches for it, in order: the folder, then with its sub-folders each of them
    /// ([`subfolders`]). Each is a package directory and a search path for bare includes.
    pub dirs: Vec<P>,
    /// The packages and netlists in them, as lookup finds them, sorted.
    pub files: Vec<P>,
    /// Whether there were more sub-folders than [`PATH_SUBFOLDERS`] brings in.
    pub truncated: bool,
}

/// The entries of a folder that are not hidden, by name.
fn shown<F, D>(dir: &D, entries: &dyn Fn(&D) -> Entries<F, D>) -> Entries<F, D> {
    let mut shown: Vec<_> = entries(dir).into_iter().filter(|(name, _)| !hidden(name)).collect();
    shown.sort_by(|a, b| a.0.cmp(&b.0));
    shown
}

/// The folders below `root`, depth first and by name, up to `walk`: not the hidden ones, and not those named by a
/// version number, which lookup reads with their parent; and whether there were more than its limit. `entries` gives
/// what a folder holds, each by its name: a folder there only when it is one, not a link to one.
pub fn subfolders<F, D: Clone>(root: &D, walk: Walk, entries: &dyn Fn(&D) -> Entries<F, D>) -> (Vec<D>, bool) {
    fn below<F, D: Clone>(
        dir: &D,
        level: usize,
        walk: Walk,
        entries: &dyn Fn(&D) -> Entries<F, D>,
        out: &mut Vec<D>,
    ) -> bool {
        if walk.depth.is_some_and(|d| level >= d) {
            return false;
        }
        for (name, entry) in shown(dir, entries) {
            let Entry::Folder(folder) = entry else { continue };
            if version_directory(&name) {
                continue;
            }
            if out.len() == walk.limit {
                return true;
            }
            out.push(folder.clone());
            if below(&folder, level + 1, walk, entries, out) {
                return true;
            }
        }
        false
    }
    let mut out = Vec::new();
    let more = below(root, 0, walk, entries, &mut out);
    (out, more)
}

/// What the PATH folder `root` lists, as lookup finds it, and with `with_subfolders` the folders below it
/// ([`subfolders`], [`PATH_SUBFOLDERS`]): the folders lookup searches, in order; the files of each, and those directly in
/// its version folders, that `listed` takes, in the order the walk meets them; and whether there were more sub-folders
/// than it brings in. `entries` gives what a folder holds, each by its name: a folder there only when it is one, not a
/// link to one.
pub fn walk_path<F, D: Clone>(
    root: &D,
    with_subfolders: bool,
    entries: &dyn Fn(&D) -> Entries<F, D>,
    listed: &dyn Fn(&F) -> bool,
) -> (Vec<D>, Vec<F>, bool) {
    let mut dirs = vec![root.clone()];
    let mut truncated = false;
    if with_subfolders {
        let (below, more) = subfolders(root, PATH_SUBFOLDERS, entries);
        dirs.extend(below);
        truncated = more;
    }
    let mut files = Vec::new();
    for dir in &dirs {
        for (name, entry) in shown(dir, entries) {
            match entry {
                Entry::Folder(folder) if version_directory(&name) => {
                    for (_, inner) in shown(&folder, entries) {
                        if let Entry::File(file) = inner {
                            if listed(&file) {
                                files.push(file);
                            }
                        }
                    }
                }
                Entry::Folder(_) => {}
                Entry::File(file) => {
                    if listed(&file) {
                        files.push(file);
                    }
                }
            }
        }
    }
    (dirs, files, truncated)
}

/// A folder of the paths [`path_listing`] is given: its path below the PATH folder, its files and its folders by name.
#[derive(Default)]
struct Node {
    path: String,
    files: BTreeMap<String, String>,
    folders: BTreeMap<String, Node>,
}

/// The parts of a path below a PATH folder, and whether it names a folder: `None` for one a viewer never lists, with a
/// leading `/`, an empty part, `.` or `..`, or a hidden part.
fn parts(path: &str) -> Option<(Vec<&str>, bool)> {
    let (path, folder) = match path.strip_suffix('/') {
        Some(folder) => (folder, true),
        None => (path, false),
    };
    let parts: Vec<&str> = path.split('/').collect();
    let bad = |p: &&str| p.is_empty() || *p == "." || *p == ".." || hidden(p);
    (!parts.iter().any(bad)).then_some((parts, folder))
}

/// What the PATH folder `dir` lists, as [`walk_path`] lists it, from the paths of what is below it as a host gives them:
/// `/`-separated, relative to `dir`, a folder's ending in `/` (`"sub/"`, `"sub/1.0/"`, `"sub/cell.rnl"`). A path a
/// viewer never lists (hidden, or not below `dir`) is left out. That a folder is entered through no link, and that a
/// file's link does not lead out of `dir`, is for the host to see to, which knows the links. The folders and the files
/// are named by joining `dir` and the relative path with `/`; give `dir` in the form the host wants back.
/// The files are sorted by their parts.
pub fn path_listing(dir: &str, paths: &[String], with_subfolders: bool) -> PathListing {
    let mut root = Node::default();
    for path in paths {
        let Some((parts, folder)) = parts(path) else { continue };
        let (names, file) = if folder { (&parts[..], None) } else { (&parts[..parts.len() - 1], parts.last()) };
        let mut node = &mut root;
        for name in names {
            let path = if node.path.is_empty() { name.to_string() } else { format!("{}/{name}", node.path) };
            node = node.folders.entry(name.to_string()).or_insert_with(|| Node { path, ..Node::default() });
        }
        if let Some(name) = file {
            let path = if node.path.is_empty() { name.to_string() } else { format!("{}/{name}", node.path) };
            node.files.insert(name.to_string(), path);
        }
    }
    /// A folder's files, each by its name with its path, and its folders.
    fn entries<'a>(node: &&'a Node) -> Entries<String, &'a Node> {
        let files = node.files.iter().map(|(name, path)| (name.clone(), Entry::File(path.clone())));
        files.chain(node.folders.iter().map(|(name, folder)| (name.clone(), Entry::Folder(folder)))).collect()
    }
    let listed = |path: &String| crate::is_listed(path);
    let (dirs, mut files, truncated) = walk_path(&&root, with_subfolders, &entries, &listed);
    files.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    files.dedup();
    let base = dir.trim_end_matches('/');
    let named = |path: &str| if path.is_empty() { dir.to_string() } else { format!("{base}/{path}") };
    PathListing {
        dirs: dirs.iter().map(|node| named(&node.path)).collect(),
        files: files.iter().map(|path| named(path)).collect(),
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listing(paths: &[&str], with_subfolders: bool) -> PathListing {
        let paths: Vec<String> = paths.iter().map(|p| p.to_string()).collect();
        path_listing("/lib", &paths, with_subfolders)
    }

    #[test]
    fn a_path_folder_lists_its_files_and_those_of_its_version_folders() {
        let paths = [
            "direct.rnl",
            "0.3/",
            "0.3/versioned.RNL",
            "0.3/cell.spi",
            "0.3/nested/",
            "0.3/nested/deep.sp",
            "other/",
            "other/ignored.rnl",
            "notes.txt",
            "cell.NETLIST",
            "cell.va",
            ".hidden.sp",
            ".git/x.sp",
        ];
        let flat = listing(&paths, false);
        assert_eq!(flat.dirs, ["/lib"]);
        assert_eq!(
            flat.files,
            ["/lib/0.3/cell.spi", "/lib/0.3/versioned.RNL", "/lib/cell.NETLIST", "/lib/cell.va", "/lib/direct.rnl"]
        );
        // with its sub-folders, `other` follows it; a version folder is never one of them, nor what is below it
        let deep = listing(&paths, true);
        assert_eq!(deep.dirs, ["/lib", "/lib/other"]);
        assert_eq!(deep.files.len(), 6);
        assert!(!deep.truncated);
    }

    #[test]
    fn sub_folders_are_depth_first_by_name_and_stop_at_the_limit() {
        let deep = listing(&["b/x/", "a/", ".git/objects/", "c/0.3/", "c/d/"], true);
        assert_eq!(deep.dirs, ["/lib", "/lib/a", "/lib/b", "/lib/b/x", "/lib/c", "/lib/c/d"]);
        let many: Vec<String> = (0..PATH_SUBFOLDERS.limit + 5).map(|i| format!("d{i:04}/f.sp")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        let flat = listing(&many, false);
        assert!(flat.files.is_empty() && !flat.truncated);
        let deep = listing(&many, true);
        assert!(deep.truncated);
        assert_eq!((deep.files.len(), deep.dirs.len()), (PATH_SUBFOLDERS.limit, PATH_SUBFOLDERS.limit + 1));
    }

    #[test]
    fn a_path_a_viewer_never_lists_is_left_out() {
        let got =
            listing(&["/abs.sp", "../up.sp", "a/../b.sp", "./here.sp", "a//b.sp", "a/.h/c.sp", "ok.sp", ""], true);
        assert_eq!(got.files, ["/lib/ok.sp"]);
        assert_eq!(got.dirs, ["/lib"]);
    }

    #[test]
    fn files_are_sorted_by_their_parts_and_named_below_the_folder() {
        // ("a-b.sp" sorts before "a/x.sp" as text, after it by parts, as paths sort)
        let got = listing(&["a-b.sp", "a/", "a/x.sp", "a/x.sp"], true);
        assert_eq!(got.files, ["/lib/a/x.sp", "/lib/a-b.sp"]);
        assert_eq!(path_listing("/lib/", &["x.sp".to_string()], false).files, ["/lib/x.sp"]);
        assert_eq!(
            path_listing("/", &["x.sp".to_string()], false),
            PathListing { dirs: vec!["/".to_string()], files: vec!["/x.sp".to_string()], truncated: false }
        );
    }
}
