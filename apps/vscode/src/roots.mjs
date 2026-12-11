// The files of the machine that the page may read, and what it may not: the rules of the local program
// (crates/rnl-viewer-serve/src/files.rs), written again here with the same words and the same checks, as the host of the
// extension reads the files for the page. The host runs as the user, so what it could read is all the user can; the page
// may read only below the folders allowed: the workspace's folders, which the user opened, the folder of each file opened
// and the one above it, and the folders the user chooses. Nothing hidden (a name that starts with a dot) below an allowed
// folder is read, so that a `.ssh` or `.git` beside a netlist is not. A link that leaves an allowed folder does not
// count: a path is checked as the file system resolves it.

import { promises as fs } from "node:fs";
import { homedir } from "node:os";
import path from "node:path";

/** The largest file the page may read: a netlist, a Library file; not what fills the memory of a shared machine. */
export const MAX_FILE = 256 * 1024 * 1024;

/** The parts of a path: its root, then its names. */
function parts(p, platform) {
  const paths = platform === "win32" ? path.win32 : path.posix;
  const { root } = paths.parse(p);
  return [root, ...p.slice(root.length).split(paths.sep).filter(Boolean)];
}

/** Whether a path has a hidden part: a name that starts with a dot. */
export function hidden(p, platform = process.platform) {
  return parts(p, platform).slice(1).some((name) => name.startsWith("."));
}

/** Whether `p` is `dir` or below it, part by part, as the file system resolved both. */
export function below(p, dir, platform = process.platform) {
  const [a, b] = [parts(p, platform), parts(dir, platform)];
  return b.length <= a.length && b.every((name, i) => name === a[i]);
}

/** The folder above `p`, or null for the root of the file system. */
export function parent(p, platform = process.platform) {
  const paths = platform === "win32" ? path.win32 : path.posix;
  const up = paths.dirname(p);
  return up === p ? null : up;
}

/** A path as the file system resolves it now, or null when it cannot be resolved. */
export async function canonical(p) {
  try {
    return await fs.realpath(p);
  } catch {
    return null;
  }
}

async function kind(p) {
  try {
    const stat = await fs.stat(p);
    return stat.isFile() ? "file" : stat.isDirectory() ? "dir" : "other";
  } catch {
    return null;
  }
}

/** The user's home folder, as the file system resolves it. */
let home = null;
async function homeFolder() {
  home ??= canonical(homedir());
  return home;
}

/**
 * Whether a folder is too broad to give to the page for a file it chose: the root of the file system, the user's home
 * folder, or one that holds it. The user may give one by opening it as a folder of the workspace, which is theirs to say.
 */
export async function broad(dir, platform = process.platform) {
  const h = await homeFolder();
  return parent(dir, platform) === null || (h !== null && below(h, dir, platform));
}

/**
 * A file the page chose, as the file system resolves it: a regular file, with no hidden part in its path, and not too
 * large to read. Nothing is allowed by it.
 */
export async function chosenFile(file, roots) {
  const real = await canonical(file);
  if (real === null || (await kind(real)) !== "file") throw new Error(`${file} is not a file`);
  if (hidden(real) && !await roots?.check(real, true).catch(() => null)) {
    throw new Error("a hidden file, or one in a hidden folder, is not opened");
  }
  if ((await fs.stat(real)).size > MAX_FILE) throw new Error(`${real} is too large`);
  return real;
}

/** The folders the page may use, and the single files it may use where their folder is too broad to give. */
export class Roots {
  #dirs = [];
  #files = [];

  /** Give a new viewer the same grants without letting it add grants to this viewer. */
  copy() {
    const roots = new Roots();
    roots.#dirs = this.#dirs.slice();
    roots.#files = this.#files.slice();
    return roots;
  }

  /** Allow a folder, and everything below it that is not hidden. A folder already allowed, or below one, adds nothing. */
  async allow(dir) {
    const real = await canonical(dir);
    if (real === null || (await kind(real)) !== "dir") throw new Error(`${dir} is not a folder`);
    this.#allowDir(real);
  }

  #allowDir(real) {
    if (!this.#dirs.some((d) => below(real, d))) {
      this.#dirs = this.#dirs.filter((d) => !below(d, real));
      this.#dirs.push(real);
    }
  }

  /** Grant a manifest's paths only after every path has been checked and its package lists succeeded. */
  async allowManifest(dirs, files) {
    for (const dir of dirs) {
      if (dir !== await canonical(dir) || (await kind(dir)) !== "dir") throw new Error(`${dir} changed while opening the library`);
    }
    for (const file of files) {
      if (file !== await chosenFile(file, this)) throw new Error(`${file} changed while opening the library`);
    }
    for (const dir of dirs) this.#allowDir(dir);
    for (const file of files) this.allowOne(file);
  }

  /**
   * Allow the folder of a file, and the one above it: a netlist includes what is beside it and in `../models`. Not the
   * folder above when that is the user's home folder, or holds it, or is the root of the file system.
   */
  async allowFile(file) {
    const real = await canonical(file);
    if (real === null) throw new Error(`${file} cannot be read`);
    const dir = parent(real);
    if (dir === null) throw new Error(`${real} has no folder`);
    await this.allow(dir);
    const up = parent(dir);
    if (up !== null && !(await broad(up))) await this.allow(up);
  }

  /**
   * A file the page chose to open, or VS Code opened in the viewer: a regular file, with no hidden part in its path. Its
   * folder is allowed as for any file opened, unless that folder is too broad, and then the file alone is.
   */
  async openFile(file) {
    const real = await chosenFile(file, this);
    // A workspace can itself live below a hidden prefix. Its explicitly opened root already covers
    // this file and its includes, without granting the workspace's siblings.
    if (hidden(real)) return real;
    const dir = parent(real);
    if (dir === null) throw new Error(`${real} has no folder`);
    if (await broad(dir)) this.allowOne(real);
    else await this.allowFile(real);
    return real;
  }

  /** Allow the file `real`, as the file system resolves it, alone. */
  allowOne(real) {
    if (!this.#files.includes(real)) this.#files.push(real);
  }

  /**
   * A folder the page chose to include: not the root, the user's home folder or one that holds it, and with no hidden part
   * in its path.
   */
  async allowChosen(dir) {
    const real = await canonical(dir);
    if (real === null || (await kind(real)) !== "dir") throw new Error(`${dir} is not a folder`);
    if (hidden(real) && !await this.check(real, true).catch(() => null)) throw new Error("a hidden folder is not given to the page");
    if (await broad(real)) throw new Error(`${real} is too much to give: choose the folder of a project, or open it in VS Code as a folder of the workspace`);
    await this.allow(real);
  }

  /** The folders allowed, as they are. */
  list() {
    return [...this.#dirs];
  }

  /** An external entry point must start inside an existing grant before resolving any links. */
  covers(file) {
    const key = (name) => process.platform === "win32" ? name.toLowerCase() : name;
    return this.#files.some((p) => key(p) === key(file))
      || this.#dirs.some((dir) => below(key(file), key(dir)) && !hidden(path.relative(dir, file)));
  }

  /**
   * The path as the file system resolves it, when the page may use it: below an allowed folder, with nothing hidden
   * between that folder and the file. `mustExist` false is for a file to be written, whose folder must exist.
   */
  async check(p, mustExist) {
    if (!path.isAbsolute(p)) throw new Error("the path is not absolute");
    let resolved;
    if (mustExist) {
      resolved = await canonical(p);
      if (resolved === null) throw new Error(`${p} cannot be read`);
    } else {
      const name = path.basename(p);
      if (!name) throw new Error("the path names no file");
      const dir = await canonical(path.dirname(p));
      if (dir === null) throw new Error("the folder does not exist");
      resolved = path.join(dir, name);
    }
    if (this.#files.includes(resolved)) return resolved;
    const root = this.#dirs.find((d) => below(resolved, d));
    if (root === undefined) {
      throw new Error(`${resolved} is not in a folder the viewer may read: open its folder in VS Code, or include it`);
    }
    if (hidden(path.relative(root, resolved))) throw new Error("a hidden file or folder is not read");
    return resolved;
  }
}
