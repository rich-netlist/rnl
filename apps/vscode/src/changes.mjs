// What changed on disk under the page, as the desktop app and the local program tell it (crates/rnl-viewer-files/src/
// watch.rs): the files the page read are looked at each time the page asks, once a second, which of them changed since
// the last time it asked, to read again the document shown or tell the user (apps/viewer-ui/disk-changes.js). A look,
// not the system's notifications: it also works on the network file systems that servers mount, where those say nothing
// of what another machine wrote. The viewer's own writes are not changes.

import { promises as fs } from "node:fs";

/** How many changes are remembered for a page that asks late. */
const LOG = 500;

/** What a file is now, to tell a change by: its time of change and its length; null when it is not there. */
export async function modified(p) {
  try {
    const stat = await fs.stat(p);
    return `${stat.mtimeMs}:${stat.size}`;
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

  /** Start looking at a file the page read, from what it is now; a file watched already is left as it is. */
  async watch(p) {
    if (this.#stamps.has(p)) return;
    const now = await modified(p);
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
  }

  /** The version now, and the files that changed after the version asked for, each once. */
  since(version) {
    const changed = [];
    for (const [v, p] of this.#log) if (v > version && !changed.includes(p)) changed.push(p);
    return { version: this.#version, changed };
  }
}
