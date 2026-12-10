//! What changed on disk under the page: the files of the document shown are looked at once a second, and the page asks
//! which of them changed since the last time it asked, to tell the user that File › Reload (F5) would show something
//! else (apps/viewer-ui/disk-changes.js). Polling, not the system's notifications: it also works on the network file
//! systems that servers mount, where those say nothing of what another machine wrote. The viewer's own writes are not
//! changes. The desktop app and the local program both watch so.
//! The current netlist's folder is also looked at for new, removed or changed comment files.

use std::collections::BTreeMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How many changes are remembered for a page that asks late.
const LOG: usize = 500;
const COMMENT_PAGES: usize = 32;
const COMMENT_IDLE: Duration = Duration::from_secs(180);

/// What a file was found to be, the file, and how many times the viewer had written it when it was asked for.
type Look = (Option<u64>, PathBuf, u64);

/// What a file is now, to tell a change by: its time of change and its length, or None when it is not there.
pub fn modified(path: &Path) -> Option<u64> {
    stamp(&std::fs::metadata(path).ok()?)
}

fn stamp(meta: &Metadata) -> Option<u64> {
    let t = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(t.as_millis() as u64 ^ meta.len().rotate_left(40))
}

/// A file watched: what it was when last looked at, and how many times the viewer wrote it.
struct Stamp {
    modified: Option<u64>,
    writes: u64,
}

type CommentFiles = Vec<(String, Option<u64>)>;

struct CommentFolder {
    path: PathBuf,
    generation: u64,
    files: Option<CommentFiles>,
    change: u64,
    seen: Instant,
}

fn comment_files(dir: &Path) -> CommentFiles {
    crate::comment_files::entries(dir).into_iter().map(|(name, meta)| (name, stamp(&meta))).collect()
}

#[derive(Default)]
struct Inner {
    /// By path, in order, so that the files that changed at one look are logged in the same order each time.
    stamps: BTreeMap<PathBuf, Stamp>,
    version: u64,
    log: Vec<(u64, PathBuf)>,
    comment_folders: BTreeMap<String, CommentFolder>,
    folder_generation: u64,
}

/// The files watched, and the changes seen, each under a version.
#[derive(Default)]
pub struct Watcher {
    inner: Mutex<Inner>,
}

impl Watcher {
    /// Start looking at a file the page read, from what it is now; a file watched already is left as it is.
    pub fn watch(&self, path: &Path) {
        if let Ok(mut inner) = self.inner.lock() {
            inner.stamps.entry(path.to_path_buf()).or_insert_with(|| Stamp { modified: modified(path), writes: 0 });
        }
    }

    /// Replace one page's watched folder. The initial listing is ready before that page looks for candidates.
    pub fn watch_comment_folder(&self, page: &str, folder: Option<PathBuf>) {
        let generation = {
            let Ok(mut inner) = self.inner.lock() else { return };
            let Some(path) = folder.as_ref() else {
                inner.comment_folders.remove(page);
                return;
            };
            if let Some(current) = inner.comment_folders.get_mut(page) {
                if &current.path == path && current.files.is_some() {
                    current.seen = Instant::now();
                    return;
                }
            } else if inner.comment_folders.len() >= COMMENT_PAGES {
                if let Some(oldest) =
                    inner.comment_folders.iter().min_by_key(|(_, watch)| watch.seen).map(|(key, _)| key.clone())
                {
                    inner.comment_folders.remove(&oldest);
                }
            }
            inner.folder_generation += 1;
            let generation = inner.folder_generation;
            inner.comment_folders.insert(
                page.to_owned(),
                CommentFolder { path: path.clone(), generation, files: None, change: 0, seen: Instant::now() },
            );
            generation
        };
        let files = folder.as_deref().map(comment_files);
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(watch) = inner.comment_folders.get_mut(page).filter(|w| w.generation == generation) {
                watch.files = files;
            }
        }
    }

    /// The file was written by the viewer: its new state is not a change.
    pub fn wrote(&self, path: &Path) {
        if let Ok(mut inner) = self.inner.lock() {
            if let Some(stamp) = inner.stamps.get_mut(path) {
                *stamp = Stamp { modified: modified(path), writes: stamp.writes + 1 };
            }
        }
    }

    /// Look at every file once: those that changed, or went, or came back, are logged under a new version.
    pub fn poll(&self) {
        // (the file system is asked without the lock: a slow network mount does not hold up the page)
        let now: Vec<Look> = self.files().into_iter().map(|(path, writes)| (modified(&path), path, writes)).collect();
        self.seen(now);
        let looking: Vec<_> = {
            let Ok(mut inner) = self.inner.lock() else { return };
            // A local program can outlive its pages. The desktop's own watch uses the empty key.
            inner.comment_folders.retain(|page, watch| page.is_empty() || watch.seen.elapsed() < COMMENT_IDLE);
            inner
                .comment_folders
                .iter()
                .filter(|(_, watch)| watch.files.is_some())
                .map(|(page, watch)| (page.clone(), watch.path.clone(), watch.generation))
                .collect()
        };
        for (page, path, generation) in looking {
            let files = comment_files(&path);
            let Ok(mut inner) = self.inner.lock() else { return };
            let next = inner.version + 1;
            if let Some(watch) = inner.comment_folders.get_mut(&page).filter(|w| w.generation == generation) {
                if watch.files.as_ref().is_some_and(|before| *before != files) {
                    watch.files = Some(files);
                    watch.change = next;
                    inner.version = next;
                }
            }
        }
    }

    /// The files watched, each with how many times the viewer wrote it so far.
    fn files(&self) -> Vec<(PathBuf, u64)> {
        match self.inner.lock() {
            Ok(inner) => inner.stamps.iter().map(|(path, stamp)| (path.clone(), stamp.writes)).collect(),
            Err(_) => Vec::new(),
        }
    }

    /// What each file was found to be: a file the viewer wrote since it was asked for is left as the write left it.
    fn seen(&self, now: Vec<Look>) {
        let Ok(mut inner) = self.inner.lock() else { return };
        for (found, path, writes) in now {
            let Some(stamp) = inner.stamps.get_mut(&path) else { continue };
            if stamp.writes == writes && stamp.modified != found {
                stamp.modified = found;
                inner.version += 1;
                let version = inner.version;
                inner.log.push((version, path));
                if inner.log.len() > LOG {
                    inner.log.remove(0);
                }
            }
        }
    }

    /// The version now, the files that changed, and whether the page's watched folder changed. None means no folder.
    pub fn since(&self, version: u64, page: &str) -> (u64, Vec<PathBuf>, Option<bool>) {
        let Ok(mut inner) = self.inner.lock() else { return (0, Vec::new(), None) };
        let mut changed: Vec<PathBuf> = Vec::new();
        for (v, path) in &inner.log {
            if *v > version && !changed.contains(path) {
                changed.push(path.clone());
            }
        }
        let folder = inner.comment_folders.get_mut(page).map(|watch| {
            watch.seen = Instant::now();
            watch.change > version
        });
        (inner.version, changed, folder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_folders_comment_files_change_independently_of_files_read() {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-comment-watch-{}", std::process::id()));
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let watcher = Watcher::default();
        watcher.watch_comment_folder("", Some(dir.clone()));
        std::fs::write(dir.join("notes.txt"), "unrelated").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(0, ""), (0, Vec::new(), Some(false)));

        let comment = dir.join("amp.sp.COMMENT.RNL");
        std::fs::write(&comment, "").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(0, ""), (1, Vec::new(), Some(true)));
        assert_eq!(watcher.since(1, ""), (1, Vec::new(), Some(false)));
        // Re-registering the same folder leaves its baseline intact. A file may have been posted in two writes.
        std::fs::write(&comment, "* comments\n.include amp.sp\n").unwrap();
        watcher.watch_comment_folder("", Some(dir.clone()));
        watcher.poll();
        assert_eq!(watcher.since(1, ""), (2, Vec::new(), Some(true)));
        std::fs::remove_file(&comment).unwrap();
        watcher.poll();
        assert_eq!(watcher.since(2, ""), (3, Vec::new(), Some(true)));

        watcher.watch_comment_folder("", Some(other.clone()));
        std::fs::write(comment, "* outside the folder now watched\n").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(0, ""), (3, Vec::new(), Some(false)));
        std::fs::write(other.join("top.sp.comment.rnl"), "* a new comment file\n").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(3, ""), (4, Vec::new(), Some(true)));
        watcher.watch_comment_folder("", None);
        assert_eq!(watcher.since(3, ""), (4, Vec::new(), None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_change_is_seen_once_and_a_write_of_the_viewer_is_not_one() {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sp");
        std::fs::write(&file, "one").unwrap();
        let watcher = Watcher::default();
        watcher.watch(&file);
        watcher.poll();
        assert_eq!(watcher.since(0, ""), (0, Vec::new(), None));
        // another program writes it (a different length, so that a coarse clock cannot hide it)
        std::fs::write(&file, "another text").unwrap();
        watcher.poll();
        let (version, changed, _) = watcher.since(0, "");
        assert_eq!(version, 1);
        assert_eq!(changed, vec![file.clone()]);
        assert!(watcher.since(1, "").1.is_empty(), "asked again after that version: nothing");
        // the viewer's own write
        std::fs::write(&file, "the viewer's text").unwrap();
        watcher.wrote(&file);
        watcher.poll();
        assert_eq!(watcher.since(1, ""), (1, Vec::new(), None));
        // gone, then back
        std::fs::remove_file(&file).unwrap();
        watcher.poll();
        assert_eq!(watcher.since(1, "").0, 2);
        std::fs::write(&file, "back").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(1, "").0, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_write_of_the_viewer_while_the_files_are_looked_at_is_not_a_change() {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-wrote-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sp");
        std::fs::write(&file, "one").unwrap();
        let watcher = Watcher::default();
        watcher.watch(&file);
        // the files are asked for and looked at; the viewer writes one before what was found is taken
        let asked = watcher.files();
        let found: Vec<Look> = asked.into_iter().map(|(p, w)| (modified(&p), p, w)).collect();
        std::fs::write(&file, "the viewer's text").unwrap();
        watcher.wrote(&file);
        watcher.seen(found);
        assert_eq!(watcher.since(0, ""), (0, Vec::new(), None));
        // nor at the next look
        watcher.poll();
        assert_eq!(watcher.since(0, ""), (0, Vec::new(), None));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_files_that_changed_at_one_look_are_given_in_order() {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-order-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let names = ["d.sp", "b.sp", "e.sp", "a.sp", "c.sp"];
        let files: Vec<PathBuf> = names.iter().map(|n| dir.join(n)).collect();
        let watcher = Watcher::default();
        for f in &files {
            std::fs::write(f, "one").unwrap();
            watcher.watch(f);
        }
        for f in &files {
            std::fs::write(f, "another text").unwrap();
        }
        watcher.poll();
        let mut sorted = files.clone();
        sorted.sort();
        assert_eq!(watcher.since(0, ""), (5, sorted, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
