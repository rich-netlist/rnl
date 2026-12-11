// The native host side of the viewer's comment-file convention.
import { promises as fs } from "node:fs";
import path from "node:path";
import { isCommentFile } from "../../viewer-ui/comment-names.js";
import { allowedFile } from "./entry-points.mjs";
import { decode, readRegular } from "./file-operations.mjs";
import { MAX_FILE } from "./roots.mjs";

const MOST_NAMES = 1000;

export const caseless = process.platform === "win32" || process.platform === "darwin";
export const visibleCommentName = (name) => !name.startsWith(".") && isCommentFile(name);

/** A folder that was already given to this viewer, as it is on disk now. */
export async function commentFolder(asked, roots) {
  if (!roots.covers(asked)) throw new Error("The comment folder must be one the viewer can already read.");
  const dir = await roots.check(asked, true);
  if (!(await fs.lstat(dir)).isDirectory()) throw new Error("The comment folder is not a directory.");
  return dir;
}

/** Names of accessible regular comment files and their stamps for the directory watcher. */
export async function commentEntries(asked, roots) {
  const dir = await commentFolder(asked, roots);
  const found = [];
  for await (const entry of await fs.opendir(dir)) {
    const { name } = entry;
    if (!visibleCommentName(name) || !(entry.isFile() || entry.isSymbolicLink())) continue;
    // Keep only the first names in order, even when a directory has many more entries.
    if (found.length === MOST_NAMES && name > found.at(-1)[0]) continue;
    const file = await roots.check(path.join(dir, name), true).catch(() => null);
    const stat = file && await fs.lstat(file).catch(() => null);
    if (!stat?.isFile() || stat.size > MAX_FILE) continue;
    const index = found.findIndex(([other]) => name < other);
    found.splice(index < 0 ? found.length : index, 0, [name, `${stat.dev}:${stat.ino}:${stat.mtimeMs}:${stat.ctimeMs}:${stat.size}`]);
    if (found.length > MOST_NAMES) found.pop();
  }
  return found;
}

/** Ask the core what the candidate includes when read alone, with no search paths. */
export async function confirmsComment(asked, source, format, roots, core) {
  if (!visibleCommentName(path.basename(asked))) return false;
  const netlist = await allowedFile(source, roots);
  const candidate = await allowedFile(asked, roots).catch(() => null);
  if (!candidate) return false;
  const original = await fs.lstat(netlist);
  const input = await readRegular(candidate).catch(() => null);
  if (!input) return false;
  const entry = `/w/${path.basename(candidate)}`;
  const runtime = await core();
  let outline;
  try {
    outline = await runtime.outline({ entry, files: { [entry]: decode(input.bytes) }, ...(format ? { formats: { [entry]: format } } : {}) });
  } catch {
    return false;
  }
  for (const missing of outline.missing ?? []) {
    if (!missing.startsWith("/w/")) continue;
    const name = missing.slice(3);
    if (!name || name.includes("/")) continue;
    const included = await allowedFile(path.join(path.dirname(candidate), name), roots).catch(() => null);
    if (included === netlist) return true;
    if (included && process.platform !== "win32") {
      const stat = await fs.lstat(included).catch(() => null);
      if (stat?.isFile() && stat.dev === original.dev && stat.ino === original.ino) return true;
    }
  }
  return false;
}
