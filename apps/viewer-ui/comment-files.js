// Comment files and where comments are written (rnl#1109; spec 2.10, 17): the one way the page changes comment
// records, which the comments panel and its tools call (`writeComment`), and the file a new comment goes into
// (`commentTarget`). The core writes each change into the text of one file (rnl-edit's comment ops, through
// `shell.editComments`); the page writes that text where File › Save writes, so the change is on disk at once on the
// desktop and in the local program, where an agent reads it; a file with changes not saved, and every file on the web,
// which writes no file, takes it as a change not saved, which File › Save writes or downloads. Then the document is read
// again, keeping the level, the view and the selection.
//
// A comment file, `<source>.comment.rnl` or `<source>.<label>.comment.rnl`, is a netlist that includes the netlist it is
// about and holds comment records: the viewers' own convention, not the language's, which the core knows nothing of.
// Until the page makes them, a new comment goes into the file shown.
//
// The comment files of the netlist shown are found when it is shown (`commentFiles`): the names of its folder that may
// be about it (comment-names.js; the shell lists them, `shell.commentNames`: the desktop and the local program a folder
// on disk, the web among the files it was given, never asking a server), each a candidate until the core, reading it
// alone, finds that it includes beside it that very netlist (`shell.confirmCommentFile`). A comment file shown is about
// the netlist it includes beside it. A comment file is read in its netlist's format, unless the user chose another.
import { m } from "./i18n.js";
import { applyEdits, currentSource, isLoading, openSource } from "./open.js";
import { changes, hasBuffer, isDirty, setText, textOf, unappliedPaths } from "./edits.js";
import { chosenFormat, setDefaultFormats } from "./formats.js";
import { downloads, shell } from "./shell.js";
import { sourcePath } from "./source-path.js";
import { current, doc } from "./state.js";
import { entrySource } from "./visit-source.js";
import { candidates, isCommentFile, sourcesOf } from "./comment-names.js";

export { isCommentFile };

/** The name of a path, its last part. */
const baseName = (path) => path.split(/[\\/]/).pop();

/**
 * What can be done with a file of the document shown: `writable`, when a change is written into it (on disk, or into
 * the page's copy on the web); `sealed`, when it is checked by its content hash (a manifest's file, a library's), so that
 * a change no longer matches. A built-in file and a file read only are not writable.
 */
function fileState(file) {
  const opened = currentSource();
  const entry = opened ? entrySource(opened) : null;
  const sealed = !!(entry?.readonly && (entry.manifest || entry.external || entry.library));
  return { writable: !file.path.startsWith("<") && !entry?.readonly, sealed };
}

/**
 * Where a new comment goes: `{ kind, path, label, exists, writable, sealed }`, `kind` "netlist" or "comment-file", `path`
 * the file as the Document names it; null when no document is shown. For now the file shown, its entry.
 */
export function commentTarget() {
  const file = doc?.files[0];
  if (!file) return null;
  const { writable, sealed } = fileState(file);
  return { kind: isCommentFile(file.name) ? "comment-file" : "netlist", path: file.path, label: null, exists: true, writable, sealed };
}

// the target last told of, by its path, for `comment-target-changed`
let toldTarget;
window.addEventListener("document-shown", () => {
  const path = commentTarget()?.path ?? null;
  if (path === toldTarget) return;
  toldTarget = path;
  window.dispatchEvent(new Event("comment-target-changed"));
});

/** No document shown, or none whose comment files are looked for. */
const NONE = Object.freeze({ role: "none", netlist: null, files: [], more: false });
// what was found for the document shown, and the number of the last look, which an earlier one gives way to
let found = NONE;
let looks = 0;
// the format each comment file found is read in by default, its netlist's, by its path as the shells name it
const formatOf = new Map();
setDefaultFormats(() => Object.fromEntries(formatOf));

/**
 * The comment files of the document shown: `{ role, netlist, files, more }`. `role` is "netlist" for a netlist, with
 * `files` its comment files found beside it, `{ path, name, label }` each, the one without a label first, and `more`
 * when it had more candidates than were looked at (comment-names.js `MOST`); "comment-file" for a comment file, with
 * `netlist` the netlist it is about, `{ path, name }`, or null when it includes none beside it; "none" for no document,
 * or one of files that are not on a disk or among those the page was given. Paths are as the shell names the files
 * (source-path.js). The window event `comment-files-changed` follows each change.
 */
export const commentFiles = () => found;

/** The netlist that `d`, a comment file shown, includes beside it, the one its name names first: `{ path, name }`, or null. */
function netlistOf(d) {
  const entry = d.files[0];
  const beside = (entry.includes ?? []).map((i) => d.files[i.file]).filter((f) => f && !f.path.startsWith("<") && !/[\\/]/.test(f.path));
  const named = sourcesOf(baseName(entry.name)).map((s) => s.source.toLowerCase());
  beside.sort((a, b) => rank(named, a) - rank(named, b));
  const f = beside[0];
  return f ? { path: sourcePath(d, f), name: f.name } : null;
}

/** Where `f` comes among the netlists a comment file's name names, `named`: those it does not name last. */
function rank(named, f) {
  const k = named.indexOf(baseName(f.name).toLowerCase());
  return k < 0 ? named.length : k;
}

/** Look for the comment files of `d`, the document shown, and say what was found, unless another look began meanwhile. */
async function look(d) {
  const run = ++looks;
  const entry = d?.files[0];
  let next = NONE;
  try {
    if (entry && !entry.path.startsWith("<")) next = isCommentFile(baseName(entry.name)) ? shownComments(d) : await beside(d, run);
  } catch {
    // (the shell could not list the folder, or read a candidate: as if none were there)
    next = NONE;
  }
  if (!next || run !== looks || doc !== d) return;
  found = next;
  window.dispatchEvent(new Event("comment-files-changed"));
}

/** A comment file shown: the netlist it is about; it is read in that netlist's format from now on, unless chosen. */
function shownComments(d) {
  const netlist = netlistOf(d);
  const format = netlist && d.files.find((f) => sourcePath(d, f) === netlist.path)?.format;
  if (format) formatOf.set(sourcePath(d, d.files[0]), format);
  return { role: "comment-file", netlist, files: [], more: false };
}

/** The comment files beside `d`'s netlist, those of its candidates that include it; null when a later look began. */
async function beside(d, run) {
  if (!shell.commentNames || !shell.confirmCommentFile) return NONE;
  const opened = currentSource();
  const source = opened ? entrySource(opened) : null;
  const entry = d.files[0];
  const path = sourcePath(d, entry);
  const cut = path.lastIndexOf("/");
  const name = path.slice(cut + 1);
  const { names, caseless } = await shell.commentNames(source, path);
  const { files, more } = candidates(name, names, caseless);
  const confirmed = [];
  for (const f of files) {
    const at = `${path.slice(0, cut)}/${f.name}`;
    if (await shell.confirmCommentFile(source, at, path, entry.format ?? null)) {
      confirmed.push({ path: at, name: f.name, label: f.label });
      if (entry.format && chosenFormat(at) === undefined) formatOf.set(at, entry.format);
    }
    if (run !== looks) return null;
  }
  return { role: "netlist", netlist: { path, name: entry.name }, files: confirmed, more };
}

window.addEventListener("document-shown", () => void look(doc));

/**
 * Where a new comment is written in `target`, for the level `k` of `d` shown: in the level itself when the file has it
 * (`level`, a subcircuit by its name, the file level by none); in the file level, with `scope`, for a subcircuit that
 * another file defines, as a comment file writes about one of its netlist's; another file's level, by its title, which
 * the core refuses.
 */
function placement(d, k, target) {
  const level = d.levels[k];
  if (!level) return {};
  const file = level.lines ? d.files[level.lines[0]] : null;
  if (level.kind === "subckt") return file === target ? { level: level.title } : { scope: level.title };
  return target === d.files[0] ? {} : { level: level.title };
}

/** A seed for the `id` of a new comment: a whole number below 2^53, which JSON carries as it is. */
function seed() {
  const [high, low] = crypto.getRandomValues(new Uint32Array(2));
  return (high & 0x1fffff) * 2 ** 32 + low;
}

/**
 * Make one change to the comment records, at the user's request: `op`, one of the core's comment ops without `level`,
 * `scope` or a stamp (`{ op: "add-comment", anchor, text, by }`, `reply`, `set-status`, `edit-text`, `delete-comment`);
 * `file`, for a change to a comment there is, the file it is in (`Comment.file`, or its path); `level`, for a new
 * comment, the index in `doc.levels` of the level it is about, the one shown when left out; `marks`, a new comment's
 * marks. A new comment goes into the target's file (`commentTarget`).
 *
 * Resolves to `{ id, path, replies }`: the `id` of the comment written or changed, the file as the Document names it,
 * and the replies deleted with it; null when nothing was written, as the document changed meanwhile. Rejects with the
 * core's refusal as it is, an Error with `code` and `diagnosticName`, or with an Error that says why nothing was written.
 */
export async function writeComment({ op, file, level, marks } = {}) {
  if (!doc || !shell.editComments) throw new Error("No document is shown, or its shell writes no comments.");
  if (isLoading()) throw new Error(m("The document is being read. Try again once it is shown."));
  const shown = doc;
  const add = op?.op === "add-comment";
  const target = add ? shown.files.find((f) => f.path === commentTarget()?.path)
    : shown.files.find((f) => f.name === file) ?? shown.files.find((f) => f.path === file);
  if (!target) throw new Error(`${file} is not a file of the document shown.`);
  if (!fileState(target).writable) throw new Error(m`${baseName(target.name)} is read only, so the comment was not written.`);
  if (unappliedPaths().length) throw new Error(m("Apply or discard the changes in the netlist first."));
  const change = { ...op };
  if (add) {
    Object.assign(change, placement(shown, level ?? current, target));
    if (marks?.length) change.marks = marks;
  }
  return write(shown, target.path, change, false);
}

/**
 * Write `change` into the file at `path` of `shown`, the document shown, and read it again. A file that another program
 * changed since it was read, as an agent writes its answers, is read again and the change made over it, once.
 */
async function write(shown, path, change, again) {
  const target = shown.files.find((f) => f.path === path);
  const opened = currentSource();
  const source = entrySource(opened);
  const stamp = { seconds: Math.floor(Date.now() / 1000), seed: seed() };
  const done = await shell.editComments({ source, doc: shown, file: path, op: change, stamp, edits: changes(true) });
  if (doc !== shown) return null;
  const result = { id: done.id, path, replies: done.replies };
  // the web writes no file, and a file with changes not saved keeps them so: the change joins them, not saved
  if (downloads() || source.text !== undefined || isDirty(path)) {
    setText(path, done.text);
    return (await applyEdits()) ? result : null;
  }
  const read = hasBuffer(path) ? textOf(path) : target.text.replace(/\r\n?/g, "\n");
  const saved = await shell.save(opened, [{ path, name: target.name, text: done.text, read }], false);
  if (saved?.changed?.length) {
    if (again) throw new Error(m`${baseName(target.name)} changed on disk while the comment was written, so it was not written.`);
    if (!(await openSource(opened, true, undefined, true, null, null, false, { oneLine: true })) || !doc?.files.some((f) => f.path === path)) return null;
    return write(doc, path, change, true);
  }
  await openSource(opened, true, undefined, true, null, null, false, { oneLine: true });
  return result;
}
