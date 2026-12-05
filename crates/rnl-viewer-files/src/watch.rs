//! What changed on disk under the page: the files of the document shown are looked at once a second, and the page asks
//! which of them changed since the last time it asked, to tell the user that File › Reload (F5) would show something
//! else (apps/viewer-ui/disk-changes.js). Polling, not the system's notifications: it also works on the network file
//! systems that servers mount, where those say nothing of what another machine wrote. The viewer's own writes are not
//! changes. The desktop app and the local program both watch so.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// How many changes are remembered for a page that asks late.
const LOG: usize = 500;

/// What a file was found to be, the file, and how many times the viewer had written it when it was asked for.
type Look = (Option<u64>, PathBuf, u64);

/// What a file is now, to tell a change by: its time of change and its length, or None when it is not there.
pub fn modified(path: &Path) -> Option<u64> {
    let meta = std::fs::metadata(path).ok()?;
    let t = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some(t.as_millis() as u64 ^ meta.len().rotate_left(40))
}

/// A file watched: what it was when last looked at, and how many times the viewer wrote it.
struct Stamp {
    modified: Option<u64>,
    writes: u64,
}

#[derive(Default)]
struct Inner {
    /// By path, in order, so that the files that changed at one look are logged in the same order each time.
    stamps: BTreeMap<PathBuf, Stamp>,
    version: u64,
    log: Vec<(u64, PathBuf)>,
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

    /// The version now, and the files that changed after the version asked for, each once, as they were given to
    /// [`Watcher::watch`].
    pub fn since(&self, version: u64) -> (u64, Vec<PathBuf>) {
        let Ok(inner) = self.inner.lock() else { return (0, Vec::new()) };
        let mut changed: Vec<PathBuf> = Vec::new();
        for (v, path) in &inner.log {
            if *v > version && !changed.contains(path) {
                changed.push(path.clone());
            }
        }
        (inner.version, changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_change_is_seen_once_and_a_write_of_the_viewer_is_not_one() {
        let dir = std::env::temp_dir().join(format!("rnl-viewer-files-watch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.sp");
        std::fs::write(&file, "one").unwrap();
        let watcher = Watcher::default();
        watcher.watch(&file);
        watcher.poll();
        assert_eq!(watcher.since(0), (0, Vec::new()));
        // another program writes it (a different length, so that a coarse clock cannot hide it)
        std::fs::write(&file, "another text").unwrap();
        watcher.poll();
        let (version, changed) = watcher.since(0);
        assert_eq!(version, 1);
        assert_eq!(changed, vec![file.clone()]);
        assert!(watcher.since(1).1.is_empty(), "asked again after that version: nothing");
        // the viewer's own write
        std::fs::write(&file, "the viewer's text").unwrap();
        watcher.wrote(&file);
        watcher.poll();
        assert_eq!(watcher.since(1), (1, Vec::new()));
        // gone, then back
        std::fs::remove_file(&file).unwrap();
        watcher.poll();
        assert_eq!(watcher.since(1).0, 2);
        std::fs::write(&file, "back").unwrap();
        watcher.poll();
        assert_eq!(watcher.since(1).0, 3);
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
        assert_eq!(watcher.since(0), (0, Vec::new()));
        // nor at the next look
        watcher.poll();
        assert_eq!(watcher.since(0), (0, Vec::new()));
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
        assert_eq!(watcher.since(0), (5, sorted));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
