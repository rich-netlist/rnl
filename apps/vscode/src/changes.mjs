// What changed on disk under the page, as the desktop app and the local program tell it (crates/rnl-viewer-files/src/
// watch.rs): the files the page read are looked at each time the page asks, once a second, which of them changed since
// the last time it asked, to read again the document shown or tell the user (apps/viewer-ui/disk-changes.js).
// Polling also works on mounted file systems. A comment directory uses VS Code's notifications and checks its file list
// again periodically, so a missed notification or a changing link target can still be seen.

import { promises as fs } from "node:fs";
import path from "node:path";
import { visibleCommentName } from "./comment-files.mjs";

/** How many changes are remembered for a page that asks late. */
const LOG = 500;
const COMMENT_POLL_MS = 4000;
const revision = (stat) => `${stat.ino}:${stat.ctimeMs}:${stat.mtimeMs}:${stat.size}`;

/** What a file is now, to tell a change by: its time of change and its length; null when it is not there. */
export async function modified(p) {
  try {
    return revision(await fs.stat(p));
  } catch {
    return null;
  }
}

/** The files watched, and the changes seen, each under a version. */
export class Watcher {
  // by path: { modified, writes }, what a file was when last looked at, and how many times the viewer wrote it
  #stamps = new Map();
  #version = 0;
  #log = [];
  #comment = null;
  #closed = false;

  constructor(watchDirectory) {
    this.watchDirectory = watchDirectory;
  }

  async watchCommentFolder(page, dir, scan) {
    if (this.#closed) return;
    if (dir && this.#comment?.page === page && this.#comment.dir === dir) return;
    this.#clearCommentFolder();
    if (!dir) return;
    const comment = { page, dir, scan, stamp: null, version: 0, next: Date.now() + COMMENT_POLL_MS };
    this.#comment = comment;
    try {
      comment.subscription = this.watchDirectory?.(dir, (file) => {
        if (visibleCommentName(path.basename(file)) || file === dir) comment.next = 0;
      });
    } catch {
      // An unavailable native watcher can still be polled.
    }
    try {
      comment.stamp = JSON.stringify(await scan());
      // Include changes that might have landed between the page's first listing and this snapshot.
      if (this.#comment === comment) comment.version = ++this.#version;
    } catch (error) {
      if (this.#comment === comment) this.#clearCommentFolder();
      throw error;
    }
  }

  dispose() {
    this.#closed = true;
    this.#clearCommentFolder();
  }

  #clearCommentFolder() {
    const subscription = this.#comment?.subscription;
    this.#comment = null;
    try {
      subscription?.dispose();
    } catch {
      // A failed native watcher still has to be cleared so that the page can register again.
    }
  }

  async #pollCommentFolder() {
    const comment = this.#comment;
    if (!comment || comment.stamp === null || comment.polling || Date.now() < comment.next) return;
    comment.polling = true;
    comment.next = Date.now() + COMMENT_POLL_MS;
    try {
      const stamp = JSON.stringify(await comment.scan());
      if (this.#comment === comment && stamp !== comment.stamp) {
        comment.stamp = stamp;
        comment.version = ++this.#version;
      }
    } catch {
      // The page can register again once the folder returns. Its file changes still go through.
      if (this.#comment === comment) this.#clearCommentFolder();
    } finally {
      comment.polling = false;
    }
  }

  /** Start from the snapshot read by the page, or from disk if no read took place. Keep existing baselines. */
  async watch(p, snapshot) {
    if (this.#stamps.has(p)) return;
    const now = snapshot ? revision(snapshot) : await modified(p);
    if (!this.#stamps.has(p)) this.#stamps.set(p, { modified: now, writes: 0 });
  }

  /** The file was written by the viewer: its new state is not a change. */
  async wrote(p) {
    const stamp = this.#stamps.get(p);
    if (stamp) this.#stamps.set(p, { modified: await modified(p), writes: stamp.writes + 1 });
  }

  /** Look at every file once: those that changed, or went, or came back, are logged under a new version, in path order. */
  async poll() {
    const files = [...this.#stamps.entries()].sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)).map(([p, s]) => [p, s.writes]);
    const found = await Promise.all(files.map(([p]) => modified(p)));
    files.forEach(([p, writes], i) => {
      const stamp = this.#stamps.get(p);
      // (a file the viewer wrote since it was asked for is left as the write left it)
      if (!stamp || stamp.writes !== writes || stamp.modified === found[i]) return;
      stamp.modified = found[i];
      this.#version += 1;
      this.#log.push([this.#version, p]);
      if (this.#log.length > LOG) this.#log.shift();
    });
    // The directory can be slow to list. Report changes to open files while the scan is in flight.
    void this.#pollCommentFolder();
  }

  /** The version now, and the files that changed after the version asked for, each once. */
  since(version, page) {
    const changed = [];
    for (const [v, p] of this.#log) if (v > version && !changed.includes(p)) changed.push(p);
    if (page === undefined) return { version: this.#version, changed };
    const watch = this.#comment?.page === page ? this.#comment : null;
    return { version: this.#version, changed, commentFilesChanged: Boolean(watch && watch.version > version), watchingCommentFolder: Boolean(watch) };
  }
}
