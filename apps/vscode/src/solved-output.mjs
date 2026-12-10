// A solved copy uses the texts of the preview, so subsequent edits on disk cannot change its contents.
import path from "node:path";
import { encodeSnapshot, statTarget, writeChecked } from "./file-operations.mjs";
import { pagePath } from "./paths.mjs";
import { MAX_FILE } from "./roots.mjs";

const copyPath = (name) => name.replaceAll("\\", "/").replace(/^\/<pool>(?=\/)/, "");
const pathKey = (name) => process.platform === "win32" ? name.toLowerCase() : name;
const identity = (stamp) => stamp?.ino ? `${stamp.dev}:${stamp.ino}` : null;

/** Check all destinations and encode all outputs before writing the first file. */
export async function planSolvedOutput({ copy, encoding, to, folder, source }) {
  if (typeof copy?.entry !== "string" || copy.entry.length > 4096 || !Array.isArray(copy.files) || copy.files.length > 5000
    || !copy.files.every((file) => typeof file?.path === "string" && file.path.length <= 4096 && typeof file.written === "boolean")) {
    throw new Error("the solved copy needs an entry and a list of files");
  }
  const written = copy.files.filter((file) => file.written).length;
  if (!written) throw new Error("the solve wrote no file: there is nothing to save");
  if (!folder && (written !== 1 || copy.files.length !== 1)) throw new Error("choose a folder for this solved copy");

  const base = path.posix.dirname(copyPath(copy.entry));
  const sourcePaths = new Set();
  const sourceIds = new Set();
  const files = new Map();
  let bytes = 0;
  let copied = 0;
  for (const file of copy.files) {
    const name = copyPath(file.path);
    const original = source(name);
    if (original) {
      sourcePaths.add(pathKey(original.file));
      sourcePaths.add(pathKey(original.asked));
      sourceIds.add(identity(original.stamp));
    }
    const relative = folder ? path.posix.relative(base, name) : name;
    if (folder && (!relative || relative === ".." || relative.startsWith("../") || path.posix.isAbsolute(relative))) {
      if (file.written) throw new Error(`${file.path} has no name under the solved entry's folder`);
      continue;
    }
    if (files.has(relative)) throw new Error(`${file.path} conflicts with another file of the solved copy`);
    if (typeof file.text !== "string" || file.text.length > MAX_FILE - bytes) {
      throw new Error(`${file.path}: the solved copy's text is unavailable or exceeds the output limit`);
    }
    const output = encodeSnapshot(file.text, file.written ? encoding : "preserve", original?.encoding);
    bytes += output.length;
    if (bytes > MAX_FILE) throw new Error("the solved copy holds more than 256 MiB of files");
    files.set(relative, output);
    if (!file.written) copied++;
  }

  const guard = (file, stamp) => {
    const id = identity(stamp);
    if (sourcePaths.has(pathKey(file)) || (id && sourceIds.has(id))) {
      throw new Error("a copy is never saved over a file that was read: choose another file or folder");
    }
  };
  if (folder) {
    const { existing } = await folder.plan([...files.keys()], guard);
    return { to, written, copied, folder, files, existing: new Set(existing), conflicts: existing.map((name) => pagePath(path.join(to, name))) };
  }
  const stamp = await statTarget(to);
  guard(to, stamp);
  return { to, written, copied, stamp, output: files.values().next().value, conflicts: stamp ? [pagePath(to)] : [] };
}

export async function writeSolvedOutput(plan, wrote) {
  if (plan.folder) {
    await plan.folder.checkTargets();
    for (const [name, bytes] of plan.files) {
      const { file } = await plan.folder.write(name, bytes, plan.existing.has(name));
      await wrote(file);
    }
  } else {
    await writeChecked(plan.to, plan.output, plan.stamp);
    await wrote(plan.to);
  }
  return { to: pagePath(plan.to), written: plan.written, copied: plan.copied };
}
