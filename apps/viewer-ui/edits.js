// The text the user edits (decision 0011): per file of the document, what the file was when it was
// read, the last saved snapshot, what the editor holds now, and what the Document was built from. The editor
// (editor.js) changes the text; a change is not applied to the Document until the user says so, and
// not saved to the file until the user says that. Text is kept with its line ends as `\n`, as a text
// box gives it, and written with the line ends the file had: each line the edit leaves as it was with its own (found by
// a diff of the lines), a line written in the place of one with that one's, and a line added with the one the file has
// most of.

import { fileIdentity, sourcePath } from "./source-path.js";

/**
 * @type {Map<string, { name: string, original: string, base: string, text: string, applied: string, eol: string,
 *   ends: string[], diskLineEnds?: { eol: string, ends: string[] }, solved?: { original: string, eol: string, ends: string[] } }>}
 */
const buffers = new Map(); // by the file's path in the Document

/** A text with its line ends as `\n`. */
const lf = (text) => text.replace(/\r\n?/g, "\n");

/** The line end a text has most of: `\r\n` when it has more of them than bare `\n`, else `\n`. */
function eolOf(text) {
  const crlf = (text.match(/\r\n/g) || []).length;
  const bare = (text.match(/\n/g) || []).length - crlf;
  return crlf > bare ? "\r\n" : "\n";
}

/** The line ends of a text, in their order: `\r\n`, `\n` or `\r`, one for each line but the last. */
const endsOf = (text) => text.match(/\r\n|\r|\n/g) ?? [];

/** A buffer for a file of a Document, whose text is as it was read. */
function makeBuffer(file, physicalKey = null) {
  const text = lf(file.text);
  return {
    name: file.name,
    original: text,
    base: text,
    text,
    applied: text,
    eol: eolOf(file.text),
    ends: endsOf(file.text),
    ...(physicalKey ? { physicalKey } : {}),
  };
}

function add(file, physicalKey = null) {
  const b = makeBuffer(file, physicalKey);
  buffers.set(file.path, b);
  return b;
}

/** The most lines a diff of the lines changes (`common`); past it, the lines between the first and last change pair up in order. */
const MOST_CHANGES = 2000;

/**
 * The lines `a` and `b` have in common, in their order, as pairs of their indexes: a longest such run (Myers' diff),
 * or none when it takes more than MOST_CHANGES lines added or taken out.
 * @param {string[]} a
 * @param {string[]} b
 * @returns {[number, number][]}
 */
function common(a, b) {
  const n = a.length, m = b.length, max = n + m;
  if (!n || !m) return [];
  const v = new Int32Array(2 * max + 3); // by diagonal k = x - y, at k + max + 1: the furthest x reached on it
  const at = (k) => k + max + 1;
  const trace = []; // before each round d, v on the diagonals -d..d, at k + d
  for (let d = 0; d <= Math.min(max, MOST_CHANGES); d++) {
    trace.push(v.slice(at(-d), at(d) + 1));
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[at(k - 1)] < v[at(k + 1)]) ? v[at(k + 1)] : v[at(k - 1)] + 1;
      let y = x - k;
      while (x < n && y < m && a[x] === b[y]) { x++; y++; }
      v[at(k)] = x;
      if (x >= n && y >= m) return path(trace, n, m);
    }
  }
  return [];
}

/** The pairs of lines in common on the path a diff found, going back from its end. */
function path(trace, n, m) {
  const pairs = [];
  let x = n, y = m;
  for (let d = trace.length - 1; d >= 0; d--) {
    if (d === 0) {
      while (x > 0 && y > 0) pairs.push([--x, --y]);
      break;
    }
    const was = trace[d], get = (k) => was[k + d];
    const k = x - y;
    const down = k === -d || (k !== d && get(k - 1) < get(k + 1));
    const pk = down ? k + 1 : k - 1;
    const px = get(pk), py = px - pk;
    const sx = down ? px : px + 1, sy = sx - k;
    while (x > sx && y > sy) pairs.push([--x, --y]);
    x = px;
    y = py;
  }
  return pairs.reverse();
}

/** For each line of `now`, the line of `was` it is when the edit left it as it was, else -1. */
export function sameLines(now, was, onLimit) {
  const same = new Array(now.length).fill(-1);
  let head = 0;
  while (head < now.length && head < was.length && now[head] === was[head]) {
    same[head] = head;
    head++;
  }
  let tail = 0;
  while (tail < now.length - head && tail < was.length - head && now[now.length - 1 - tail] === was[was.length - 1 - tail]) {
    same[now.length - 1 - tail] = was.length - 1 - tail;
    tail++;
  }
  const pairs = common(now.slice(head, now.length - tail), was.slice(head, was.length - tail));
  if (!pairs.length && now.length + was.length - 2 * (head + tail) > MOST_CHANGES) onLimit?.(head, tail);
  for (const [i, j] of pairs) same[head + i] = head + j;
  return same;
}

/**
 * The text of a buffer as a file has it: with the line ends the file had (`ends`, those of `original`). A line the
 * edit left as it was keeps its own, wherever it is; between two of them, the lines written have the ends of the lines
 * there before, the first the first's and so on, and those past them the end the file has most of (`eol`).
 */
function written(b, text) {
  // The solver preserves mixed endings and can insert lines with a different ending from the editor's default.
  if (b.solved && text !== b.original) return written(b.solved, text);
  if (b.ends.every((end) => end === b.eol)) return b.eol === "\n" ? text : text.replace(/\n/g, b.eol);
  const lines = text.split("\n");
  const was = b.original.split("\n");
  const same = sameLines(lines, was);
  // the line of `was` after the next line left as it was, for each line
  const until = new Array(lines.length + 1);
  until[lines.length] = was.length;
  for (let k = lines.length - 1; k >= 0; k--) until[k] = same[k] >= 0 ? same[k] : until[k + 1];
  let out = "";
  let next = 0; // the line of `was` the next line written in the place of one replaces
  for (let k = 0; k < lines.length; k++) {
    out += lines[k];
    let from = same[k];
    if (from >= 0) next = from + 1;
    else from = next < until[k] ? next++ : -1;
    if (k === lines.length - 1) break;
    out += b.ends[from] ?? b.eol;
  }
  return out;
}

/** A Document built from the files as they are on disk: nothing is edited. */
export function resetBuffers(doc, keyOf = null) {
  buffers.clear();
  if (!doc) return;
  const byKey = new Map();
  for (const file of doc.files) {
    const pk = typeof keyOf === "function" ? keyOf(file) : null;
    if (pk && byKey.has(pk)) {
      buffers.set(file.path, byKey.get(pk));
    } else {
      const b = add(file, pk);
      if (pk) byKey.set(pk, b);
    }
  }
}

/** Refresh a disk reading, retaining drafts and the snapshots they were edited from (shared across PhysicalKey aliases). */
export function refreshBuffers(doc, applied = {}, keyOf = null) {
  const existingByKey = new Map();
  for (const b of buffers.values()) {
    if (b.physicalKey && !existingByKey.has(b.physicalKey)) existingByKey.set(b.physicalKey, b);
  }
  const paths = new Set();
  const seenKeys = new Map();
  const updatedBuffers = new Set();
  for (const file of doc.files) {
    paths.add(file.path);
    const pk = typeof keyOf === "function" ? keyOf(file) : null;
    if (pk && seenKeys.has(pk)) {
      buffers.set(file.path, seenKeys.get(pk));
      continue;
    }
    const byPath = buffers.get(file.path);
    const pathCompatible = byPath && (!pk || !byPath.physicalKey || byPath.physicalKey === pk);
    const b = pathCompatible ? byPath : (pk ? existingByKey.get(pk) : null);
    if (b) {
      if (pk && !b.physicalKey) b.physicalKey = pk;
      buffers.set(file.path, b);
      if (pk) seenKeys.set(pk, b);
      if (updatedBuffers.has(b)) continue;
      updatedBuffers.add(b);
      // A preview reload read this buffer's applied text over disk. It is not a new save baseline.
      if (Object.hasOwn(applied, file.path)) continue;
      if (b.text === b.original) {
        const fresh = makeBuffer(file, pk);
        Object.assign(b, fresh);
        delete b.diskLineEnds;
        delete b.solved;
      } else {
        b.applied = b.base = lf(file.text);
        b.diskLineEnds = { eol: eolOf(file.text), ends: endsOf(file.text) };
      }
    } else {
      const created = add(file, pk);
      if (pk) seenKeys.set(pk, created);
      updatedBuffers.add(created);
    }
  }
  const activeRecords = new Set([...paths].map((p) => buffers.get(p)).filter(Boolean));
  for (const [path, b] of [...buffers.entries()]) {
    if (!paths.has(path) && (activeRecords.has(b) || (!isDirty(path) && !Object.hasOwn(applied, path)))) {
      buffers.delete(path);
    }
  }
}

/**
 * A Document built from the files with the edits applied: its texts are what is applied now. A file
 * that it has and the buffers have not, such as one an edit made the netlist include, is as it was read.
 */
export function adoptBuffers(doc, keyOf = null) {
  const existingByKey = new Map();
  for (const b of buffers.values()) {
    if (b.physicalKey && !existingByKey.has(b.physicalKey)) existingByKey.set(b.physicalKey, b);
  }
  const seenKeys = new Map();
  for (const file of doc.files) {
    const pk = typeof keyOf === "function" ? keyOf(file) : null;
    if (pk && seenKeys.has(pk)) {
      buffers.set(file.path, seenKeys.get(pk));
      continue;
    }
    const byPath = buffers.get(file.path);
    const pathCompatible = byPath && (!pk || !byPath.physicalKey || byPath.physicalKey === pk);
    const b = pathCompatible ? byPath : (pk ? existingByKey.get(pk) : null);
    if (b) {
      if (pk && !b.physicalKey) b.physicalKey = pk;
      b.applied = lf(file.text);
      buffers.set(file.path, b);
      if (pk) seenKeys.set(pk, b);
    } else {
      const created = add(file, pk);
      if (pk) seenKeys.set(pk, created);
    }
  }
}

/** A temporary source now reads applied in-memory text, without changing its saved snapshot. */
export function rebaseSource(path, text) {
  const b = buffers.get(path);
  if (b) b.base = lf(text);
}

/** Whether there is a buffer for the file. */
export const hasBuffer = (path) => buffers.has(path);

/** The text the editor holds for a file. */
export const textOf = (path) => (buffers.get(path) ? buffers.get(path).text : "");

/** Set the text of a file, which the editor changed; false when there is no such file. */
export function setText(path, text) {
  const b = buffers.get(path);
  if (b) b.text = lf(text);
  return b !== undefined;
}

/** Capture the applied inputs, even when solving again from an earlier preview. */
export function solveInputs() {
  return new Map([...buffers].map(([path, b]) => [path, {
    applied: b.applied, base: b.base, read: written(b, b.original),
  }]));
}

/** Validate the whole write set before changing any draft. Other pending edits stay pending. */
export function acceptSolution(inputs, output, rebuilt) {
  if (rebuilt.failed) return false;
  for (const path of output.keys()) if (!inputs.has(path)) return false;
  const files = new Map(rebuilt.files.map(file => [file.path, file.text]));
  for (const [path, input] of inputs) {
    const b = buffers.get(path);
    if (!b || b.applied !== input.applied || b.base !== input.base || written(b, b.original) !== input.read) return false;
    if (output.has(path) && (b.text !== b.applied || files.get(path) !== output.get(path))) return false;
    if (!output.has(path) && files.has(path) && lf(files.get(path)) !== b.applied) return false;
  }
  for (const [path, text] of output) {
    const b = buffers.get(path);
    b.text = b.applied = lf(text);
    b.solved = { original: b.text, ends: endsOf(text), eol: eolOf(text) };
  }
  return true;
}

/** Preserve the disk comparison and line endings of applied drafts sent to another window. */
export function windowBaselines(edits) {
  return Object.fromEntries(Object.keys(edits).map((path) => {
    const b = buffers.get(path);
    return [path, written(b, b.original)];
  }));
}

/** Actual source identities of transferred drafts, so another window never matches by bare filename. */
export function windowEditSources(document, edits) {
  if (!document?.path) return {};
  return Object.fromEntries(Object.keys(edits).map((path) => [path, fileIdentity(sourcePath(document, { path }))]));
}

/** Extract pending transferred drafts with their baselines and actual source identities. */
export function pendingWindowDrafts(session) {
  const edits = session?.edits;
  if (!edits || typeof edits !== "object") return [];
  const baselines = session.baselines && typeof session.baselines === "object" ? session.baselines : {};
  const sources = session.editSources && typeof session.editSources === "object" ? session.editSources : null;
  return Object.entries(edits)
    .filter(([, text]) => typeof text === "string")
    .map(([path, text]) => ({
      path,
      text,
      baseline: typeof baselines[path] === "string" ? baselines[path] : undefined,
      sourceId: typeof sources?.[path] === "string" && sources[path] ? fileIdentity(sources[path]) : null,
    }));
}

/**
 * Restore any pending window drafts whose actual source files now have buffers in `document`.
 * Removes restored entries from `pending`. Refuses all drafts when `entryId` disagrees with `document.path`.
 */
export function restoreReadyDrafts(document, pending, entryId = null) {
  if (!document || !pending.length) return { restored: [], blocked: false };
  if (entryId && fileIdentity(document.path) !== fileIdentity(entryId)) {
    return { restored: [], blocked: true };
  }
  const byIdentity = new Map();
  const byPath = new Set();
  for (const file of document.files || []) {
    if (!buffers.has(file.path)) continue;
    byPath.add(file.path);
    if (document.path) {
      const id = fileIdentity(sourcePath(document, file));
      if (id) {
        const list = byIdentity.get(id);
        if (list) list.push(file.path);
        else byIdentity.set(id, [file.path]);
      }
    }
  }
  const restored = [];
  const remaining = [];
  for (const draft of pending) {
    let target = null;
    if (draft.sourceId) {
      const matches = byIdentity.get(draft.sourceId);
      if (matches) target = matches.includes(draft.path) ? draft.path : matches[0];
    } else if (byPath.has(draft.path)) {
      target = draft.path;
    }
    if (target !== null) {
      restoreDraft(target, draft.text, draft.baseline);
      restored.push(target);
    } else {
      remaining.push(draft);
    }
  }
  pending.splice(0, pending.length, ...remaining);
  return { restored, blocked: false };
}

export function restoreDraft(path, text, baseline) {
  const b = buffers.get(path);
  if (!b) return;
  if (typeof baseline === "string" && lf(baseline) !== b.original && lf(text) !== b.original) {
    b.original = lf(baseline);
    b.eol = eolOf(baseline);
    b.ends = endsOf(baseline);
  }
  b.text = lf(text);
}

/** Put a file's text back as the Document has it. */
export function discard(path) {
  const b = buffers.get(path);
  if (!b) return;
  b.text = b.applied;
  if (b.diskLineEnds && b.applied === b.base) {
    b.original = b.base;
    Object.assign(b, b.diskLineEnds);
    delete b.diskLineEnds;
  }
}

/**
 * The files whose text differs from what was read, and so is not saved: `{ path, name, text, read }`,
 * the text as the file has it, and the text as it was read, with `\n` line ends, which a shell
 * that writes the file can look for on disk.
 */
export function dirty() {
  const out = [];
  const seen = new Set();
  for (const [path, b] of buffers) {
    if (b.text !== b.original && !seen.has(b)) {
      seen.add(b);
      out.push({ path, name: b.name, text: written(b, b.text), read: b.original });
    }
  }
  return out;
}

/** The `PhysicalKey` associated with the buffer at `path`, or null. */
export const physicalKeyOfBuffer = (path) => buffers.get(path)?.physicalKey ?? null;

/** Dirty or unapplied buffers keyed by `physicalKey`, for pre-commit manifest checks. */
export function dirtyByPhysicalKey() {
  const out = new Map();
  const seen = new Set();
  for (const [path, b] of buffers) {
    if ((b.text !== b.original || b.text !== b.applied) && !seen.has(b)) {
      seen.add(b);
      if (b.physicalKey) out.set(b.physicalKey, { path, name: b.name, physicalKey: b.physicalKey });
    }
  }
  return out;
}

/** Capture a restorable snapshot of all edit buffers (preserving shared `PhysicalKey` aliasing). */
export function snapshotBuffers() {
  const cloned = new Map();
  const entries = [];
  for (const [path, b] of buffers) {
    let copy = cloned.get(b);
    if (!copy) {
      copy = {
        ...b,
        ends: b.ends.slice(),
        ...(b.diskLineEnds ? { diskLineEnds: { eol: b.diskLineEnds.eol, ends: b.diskLineEnds.ends.slice() } } : {}),
        ...(b.solved ? { solved: { original: b.solved.original, eol: b.solved.eol, ends: b.solved.ends.slice() } } : {}),
      };
      cloned.set(b, copy);
    }
    entries.push([path, copy]);
  }
  return entries;
}

/** Restore edit buffers from a snapshot captured by `snapshotBuffers()`. */
export function restoreBuffers(snapshot) {
  if (!Array.isArray(snapshot)) return;
  buffers.clear();
  const cloned = new Map();
  for (const [path, b] of snapshot) {
    let copy = cloned.get(b);
    if (!copy) {
      copy = {
        ...b,
        ends: b.ends.slice(),
        ...(b.diskLineEnds ? { diskLineEnds: { eol: b.diskLineEnds.eol, ends: b.diskLineEnds.ends.slice() } } : {}),
        ...(b.solved ? { solved: { original: b.solved.original, eol: b.solved.eol, ends: b.solved.ends.slice() } } : {}),
      };
      cloned.set(b, copy);
    }
    buffers.set(path, copy);
  }
}

/** Physical keys of all buffers that currently hold unsaved or unapplied edits. */
export function dirtyPhysicalKeys() {
  const out = new Set();
  for (const b of buffers.values()) {
    if (b.physicalKey && (b.text !== b.original || b.text !== b.applied)) out.add(b.physicalKey);
  }
  return out;
}

/** Applied-but-unsaved texts keyed by `physicalKey`, for migrating edits across logical path remaps. */
export function appliedByPhysicalKey() {
  const out = new Map();
  for (const b of buffers.values()) {
    if (b.physicalKey && b.applied !== b.base && !out.has(b.physicalKey)) {
      out.set(b.physicalKey, written(b, b.applied));
    }
  }
  return out;
}

/** The paths of the files whose text differs from what was read. */
export function dirtyPaths() {
  return [...buffers].filter(([, b]) => b.text !== b.original).map(([path]) => path);
}

/** The paths of the files whose text is not applied to the Document yet. */
export function unappliedPaths() {
  return [...buffers].filter(([, b]) => b.text !== b.applied).map(([path]) => path);
}

/**
 * The texts that differ from the underlying source, by path, for a shell to build or solve over it:
 * those the editor holds now (`applied` false), or those applied to the Document shown.
 */
export function changes(applied) {
  const out = {};
  for (const [path, b] of buffers) {
    const text = applied ? b.applied : b.text;
    if (text !== b.base) out[path] = written(b, text);
  }
  return out;
}

/** Whether a file's text differs from what was read. */
export function isDirty(path) {
  const b = buffers.get(path);
  return b !== undefined && b.text !== b.original;
}

/**
 * Record the snapshot actually saved, not later typing during an asynchronous save. A browser
 * download clears the unsaved mark but does not replace the File/URL the next build will read.
 */
export function markSaved(files, writtenToSource) {
  let applied = false;
  for (const file of files) {
    const b = buffers.get(file.path);
    if (b) {
      // (the text as the file has it now: its line ends are those of the file)
      const saved = lf(file.text);
      if (file.before !== undefined) {
        const before = lf(file.before);
        if (b.text === before) b.text = saved;
        if (b.applied === before) {
          b.applied = saved;
          applied = true;
        }
      }
      b.original = saved;
      b.ends = endsOf(file.text);
      delete b.solved;
      if (writtenToSource) {
        b.base = b.original;
        delete b.diskLineEnds;
      }
    }
  }
  return applied;
}

/** The text of a file as a file has it, for a download. */
export function fileText(path) {
  const b = buffers.get(path);
  return b ? written(b, b.text) : "";
}
