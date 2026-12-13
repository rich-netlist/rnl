// Paths received from outside a viewer, which may use its existing read grants.
import path from "node:path";
import { fileURLToPath } from "node:url";
import { chosenFile } from "./roots.mjs";

export const MAX_SESSION = 32 * 1024 * 1024;

/** VS Code filters take extensions, not literal names. The editor selectors still match
 * the two bare names, and All files lets the user choose either or a custom manifest. */
export function openFileFilters(formats, translate) {
  const listed = formats.list.flatMap((format) => format.listed);
  return {
    [translate("Netlists, packages and library manifests")]: [...listed, "rnl.lib.json"],
    [translate("All files")]: ["*"],
  };
}

/** VS Code has decoded the query. The single file value occupies everything after `file=`. */
export function uriFile(uri, scheme, authority, translate = (message) => message) {
  if (uri.scheme !== scheme || uri.authority !== authority || uri.path !== "/open" || uri.fragment || !uri.query.startsWith("file=")) {
    throw new Error(translate("Use the RNL Viewer open link with one absolute file path."));
  }
  return absoluteFile(uri.query.slice("file=".length), translate);
}

export function absoluteFile(file, translate = (message) => message) {
  const root = path.parse(file).root;
  if (!path.isAbsolute(file) || file.includes("\0") || (process.platform === "win32"
    && (root.length < 3 || /^[\\/]{2}[.?][\\/]/.test(file) || file.slice(root.length).includes(":")))) {
    throw new Error(translate("RNL Viewer needs an absolute file-system path."));
  }
  return path.normalize(file);
}

export function droppedFile(list) {
  if (typeof list !== "string" || list.length > 64 * 1024) throw new Error("The dropped file address is too long.");
  const first = list.split(/\r?\n/).map((line) => line.trim()).find((line) => line && !line.startsWith("#"));
  if (!first) return null;
  const url = new URL(first);
  if (url.protocol !== "file:") throw new Error("RNL Viewer needs a file on disk.");
  return absoluteFile(fileURLToPath(url));
}

/** Resolve links within the existing grants before checking the file kind and size. */
export async function allowedFile(file, roots) {
  const asked = absoluteFile(file);
  if (!roots.covers(asked)) throw new Error("The file must be in a folder the RNL Viewer can already read.");
  const real = await roots.check(asked, true);
  if (await chosenFile(real, roots) !== real) throw new Error("The file changed while opening it.");
  return real;
}

export function externalPage(text) {
  if (typeof text !== "string" || text.length > 8192) throw new Error("Invalid external link.");
  const url = new URL(text);
  if (!["https:", "http:"].includes(url.protocol) || url.username || url.password) throw new Error("Only HTTP and HTTPS links can be opened.");
  return url.href;
}
