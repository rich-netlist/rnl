// The comments of a level (2.10), as the core reads them (`Level.comments`): threads of a comment and the replies to it,
// and what the page shows of them. A comment record is not part of the drawing: the page draws its marks on a layer of
// its own (comment-marks.js) and lists the threads in the Comments panel (comments-panel.js). The core orders a level's
// comments by time, then by their text; a thread keeps that order.

import { currentSource } from "./open.js";
import { entrySource } from "./visit-source.js";
import { current, doc } from "./state.js";
import { load, save } from "./util.js";

// Guardrails: what the page shows of a level with very many comments, so that the panel and the layer stay quick. The
// rest are counted and named in a note, never dropped from the file.
export const MAX_THREADS = 2000; // threads listed in the panel
export const MAX_MARKS = 5000; // marks drawn on the layer
export const MAX_TEXT = 2000; // characters of a comment's text shown before "Show all"

const STATUSES = ["open", "resolved", "all"];
let status = "open"; // the threads listed and drawn: the open ones, the resolved ones, or all
let active = null; // the first comment's id of the thread picked, in the panel or on the drawing

let activeLevel = null;
window.addEventListener("viewer-level", () => {
  if (active !== null && activeLevel !== levelKey()) setActiveThread(null);
});

/** Which threads are listed and drawn: "open", "resolved" or "all". */
export const threadStatus = () => status;

export function startComments() {
  const saved = load("comments-status", "open");
  status = STATUSES.includes(saved) ? saved : "open";
}

export function setThreadStatus(value, { persist = true } = {}) {
  status = STATUSES.includes(value) ? value : "open";
  if (persist) save("comments-status", status);
  window.dispatchEvent(new Event("comments-changed"));
}

/** The thread picked, by its first comment's id; null for none. */
export const activeThread = () => active !== null && activeLevel === levelKey() ? active : null;

// Different drops and clipboard documents can have exactly the same name and thread IDs.
// A file view, on the other hand, shares its entry's workspace across rebuilds.
const workspaces = new WeakMap();
let nextWorkspace = 0;

export function levelKey() {
  if (!doc) return null;
  const source = currentSource();
  const entry = entrySource(source);
  const workspace = entry?.files ?? entry?.external ?? (entry?.text !== undefined ? entry : null);
  let identity = null;
  if (workspace && typeof workspace === "object") {
    if (!workspaces.has(workspace)) workspaces.set(workspace, ++nextWorkspace);
    identity = workspaces.get(workspace);
  }
  const level = doc.levels[current];
  // The Library can fill in source.path after the first viewer-level event.
  // Use the compiled paths, which are already stable when that event fires.
  return JSON.stringify([identity, entry?.url, doc.path, doc.files[0]?.path, doc.file, level?.kind, level?.title ?? current]);
}

/** Pick a thread, by its first comment's id, or none: its card opens and its marks stand out. */
export function setActiveThread(id) {
  if (id === active && activeLevel === levelKey()) return;
  activeLevel = levelKey();
  active = id ?? null;
  window.dispatchEvent(new Event("comment-thread-active"));
}

/**
 * The comments whose marks are drawn on a level, with their threads, in order, up to `MAX_MARKS` marks: a comment whose
 * marks would go past it is left out whole, and `skipped` counts the marks left out.
 */
export function drawnComments(level, pinned) {
  const drawn = [];
  let count = 0, skipped = 0;
  for (const thread of shownThreads(level, pinned)) {
    for (const comment of thread.comments) {
      if (!comment.origin || !comment.marks.length) continue;
      if (count + comment.marks.length > MAX_MARKS) {
        skipped += comment.marks.length;
        continue;
      }
      count += comment.marks.length;
      drawn.push({ thread, comment });
    }
  }
  return { drawn, skipped };
}

/**
 * The threads of a level: each comment that answers none of the level's comments starts one, and every comment that
 * answers it, or answers one of those, belongs to it. A reply whose comment is not found starts a thread of its own,
 * with `orphan` set. `resolved` is set when a comment of the thread is resolved. The threads and their comments keep
 * the core's order.
 */
export function threadsOf(level) {
  const comments = level?.comments ?? [];
  const byId = new Map();
  for (const c of comments) if (c.id !== null && !byId.has(c.id)) byId.set(c.id, c);
  // the first comment of its thread: followed up the replies, each once, so that a cycle ends
  const rootOf = new Map();
  const root = (c) => {
    if (rootOf.has(c)) return rootOf.get(c);
    const seen = new Set([c]);
    let at = c;
    while (at.reply !== null && byId.has(at.reply) && !seen.has(byId.get(at.reply))) {
      at = byId.get(at.reply);
      seen.add(at);
    }
    rootOf.set(c, at);
    return at;
  };
  // A named group can have a frame even when it has no single origin for relative marks.
  const groups = new Set(level?.usages?.filter((u) => u.kind === "group" && u.frame?.bounds).map((u) => u.id));
  const threads = new Map();
  for (const c of comments) {
    const first = root(c);
    if (!threads.has(first)) {
      const target = first.target ?? (groups.has(first.anchor) ? first.anchor : null);
      threads.set(first, { root: first, target, comments: [], resolved: false, orphan: first.reply !== null && !byId.has(first.reply) });
    }
    const thread = threads.get(first);
    thread.comments.push(c);
    if (c.resolved) thread.resolved = true;
  }
  // the root first, then its replies in order
  for (const t of threads.values()) t.comments.sort((a, b) => (a === t.root ? -1 : b === t.root ? 1 : 0));
  return [...threads.values()];
}

/** The threads shown, as the status filter says: the open ones, the resolved ones, or all. */
export function shownThreads(level, pinned) {
  const all = threadsOf(level);
  return status === "all" ? all : all.filter((t) => t.resolved === (status === "resolved") || pinned?.has(t.root.id));
}

/**
 * The object of the Document that a comment's `target` names on the level `host`, as an index into `doc.objects`, or
 * null: `#M1` (and a terminal `#M1:2`) an instance or bundle, `&vout` a net, `%dp1` a usage or group.
 */
export function targetObject(doc, host, target) {
  if (!doc || !target) return null;
  const sigil = target[0];
  const bare = sigil === "#" ? target.slice(1).replace(/:[^:]*$/, "") : sigil === "&" ? target.slice(1) : target;
  const kinds = sigil === "#" ? ["instance", "bundle", "pin"] : sigil === "&" ? ["net"] : ["usage", "group"];
  const k = doc.objects.findIndex((o) => o.level === host && kinds.includes(o.kind)
    && (o.name === bare || o.name === target || (sigil === "#" && o.name === `#${bare}`)));
  return k >= 0 ? k : null;
}
