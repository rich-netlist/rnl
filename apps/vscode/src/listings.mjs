// File-system inputs for the core's folder and PATH listings, and for libraries read in place.

import { constants, promises as fs } from "node:fs";
import path from "node:path";
import { MAX_FILE, below, broad, canonical, hidden } from "./roots.mjs";
import { pagePath } from "./paths.mjs";
import { readRegular } from "./file-operations.mjs";

const MAX_ENTRIES = 50000;
const MAX_DEPTH = 64;
const MAX_NAMES = 16 * 1024 * 1024;
const versionFolder = /^[0-9]+(?:\.[0-9]+)*$/;

/** A directory selected or otherwise authorized by the host. */
export async function folder(dir, roots) {
  const real = await canonical(dir);
  if (!real || !(await fs.stat(real)).isDirectory()
    || (hidden(real) && !await roots?.check(real, true).catch(() => null)) || await broad(real)) {
    throw new Error(`${dir} is not a visible project folder`);
  }
  return real;
}

/** Relative names, excluding hidden entries and directory links. A file link must stay within the walk. */
async function pathsBelow(root, { depth = MAX_DEPTH, pathMode = false, subfolders = false } = {}) {
  const paths = [];
  let seen = 0;
  let length = 0;
  const add = (name) => {
    length += name.length;
    if (length > MAX_NAMES) throw new Error(`${root} has too many path names to list; select a smaller folder`);
    paths.push(name);
  };
  async function visit(dir, prefix, level, version) {
    let entries;
    try {
      entries = await fs.opendir(dir);
    } catch (error) {
      if (!prefix) throw error;
      return;
    }
    for await (const entry of entries) {
      if (++seen > MAX_ENTRIES) throw new Error(`${root} has more than ${MAX_ENTRIES} entries to scan; select a smaller folder`);
      if (entry.name.startsWith(".") || entry.name.includes("\\")) continue;
      const rel = prefix + entry.name;
      const at = path.join(dir, entry.name);
      if (entry.isDirectory()) {
        if (version) continue;
        const childVersion = pathMode && versionFolder.test(entry.name);
        if (pathMode && !subfolders && !childVersion) continue;
        add(rel + "/");
        if (level < depth) await visit(at, rel + "/", level + 1, childVersion);
        else if (depth === MAX_DEPTH) throw new Error(`${root} exceeds the folder depth limit of ${MAX_DEPTH}`);
      } else if (entry.isFile()) {
        add(rel);
      } else if (entry.isSymbolicLink()) {
        const real = await canonical(at);
        if (real && below(real, root) && !hidden(path.relative(root, real))
          && await fs.stat(real).then((stat) => stat.isFile(), () => false)) add(rel);
      }
    }
  }
  await visit(root, "", 0, false);
  return paths;
}

export async function includeFolder(core, dir) {
  const name = path.basename(dir);
  const paths = (await pathsBelow(dir, { depth: 8 })).filter((p) => !p.endsWith("/")).map((p) => name + "/" + p);
  const listing = (await core()).folders(paths);
  return { ...listing, files: listing.files.map((p) => pagePath(dir) + p.slice(name.length)) };
}

export async function pathListing(core, dir, subfolders) {
  return (await core()).pathListing(pagePath(dir), await pathsBelow(dir, { pathMode: true, subfolders }), subfolders);
}

const utf8 = new TextDecoder("utf-8", { fatal: true });
const object = (value) => value !== null && typeof value === "object" && !Array.isArray(value);

/** The text and JSON of a format 2 manifest, when the file is one. */
export async function readManifest(file) {
  const handle = await fs.open(file, constants.O_RDONLY | (constants.O_NOFOLLOW ?? 0) | (constants.O_NONBLOCK ?? 0));
  let head;
  try {
    if (!(await handle.stat()).isFile()) throw new Error(`${file} is not a regular file`);
    const leading = Buffer.alloc(512);
    const { bytesRead } = await handle.read(leading, 0, leading.length, 0);
    head = leading.subarray(0, bytesRead).toString("utf8").trimStart();
  } finally {
    await handle.close();
  }
  if (!head.startsWith("{")) return null;
  const { bytes } = await readRegular(file);
  try {
    const text = utf8.decode(bytes);
    const json = JSON.parse(text);
    return json?.format === 2 && object(json.units) ? { text, json } : null;
  } catch {
    return null;
  }
}

export async function manifestsIn(dir) {
  const manifests = [];
  const entries = await fs.opendir(dir);
  let seen = 0;
  for await (const entry of entries) {
    if (++seen > MAX_ENTRIES) throw new Error(`${dir} has too many entries to look for a manifest`);
    if (entry.name.startsWith(".") || path.extname(entry.name).toLowerCase() !== ".json") continue;
    const file = path.join(dir, entry.name);
    const real = await canonical(file);
    if (!real || !below(real, dir) || hidden(path.relative(dir, real))) continue;
    const stat = await fs.stat(real).catch(() => null);
    if (stat?.isFile() && stat.size <= MAX_FILE) manifests.push({ path: pagePath(file), size: stat.size });
  }
  manifests.sort((a, b) => a.path < b.path ? -1 : a.path > b.path ? 1 : 0);
  return manifests;
}

/** Resolve each named path before allowing any. Matches the relative-name rules of the local viewer. */
export async function openManifest(core, roots, file, manifest, { dropped = false } = {}) {
  const dirs = new Set();
  const files = new Set();
  const packages = new Set();
  const root = path.dirname(file);
  const named = async (value, isFolder) => {
    if (typeof value !== "string") return null;
    const names = value.split("/");
    let first = names.findIndex((name) => name !== "..");
    if (first < 0) first = names.length;
    if (first === names.length || names.slice(first).some((name) => !name || name.startsWith(".") || /[\\:\0]/.test(name))) {
      throw new Error(`the manifest path ${JSON.stringify(value)} must be relative and name a visible file or folder`);
    }
    // A webview drop supplies a URI, not a native file selection. It grants no additional access.
    const target = path.resolve(root, ...names);
    if (dropped && !roots.covers(target)) throw new Error("use File > Open File to allow the library's folders");
    const real = dropped ? await roots.check(target, true) : await canonical(target);
    if (!real) return null;
    const stat = await fs.stat(real);
    if (isFolder ? !stat.isDirectory() : !stat.isFile()) return null;
    if ((hidden(real) && !await roots.check(real, true).catch(() => null)) || (isFolder && await broad(real))) {
      throw new Error(`the manifest path ${JSON.stringify(value)} cannot be allowed`);
    }
    (isFolder ? dirs : files).add(real);
    return real;
  };
  const items = (value) => Array.isArray(value) ? value : [];
  for (const unit of Object.values(manifest.json.units)) {
    await named(unit?.dir, true);
    await named(unit?.symbol, false);
  }
  for (const value of items(manifest.json.searchPaths)) await named(value, true);
  for (const value of items(manifest.json.packageDirs)) {
    const dir = await named(value, true);
    if (dir) {
      const listing = (await core()).pathListing(pagePath(path.resolve(root, value)), await pathsBelow(dir, { pathMode: true }), false);
      for (const p of listing.files) packages.add(p);
    }
  }
  if (!dropped) await roots.allowManifest(dirs, files);
  return { text: manifest.text, packages: [...packages] };
}
