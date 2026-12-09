// The comments of a level (2.10), as the core reads them (`Level.comments`): threads of a comment and the replies to it,
// and what the page shows of them. A comment record is not part of the drawing: the page draws its marks on a layer of
// its own (comment-marks.js) and lists the threads in the Comments panel (comments-panel.js). The core orders a level's
// comments by time, then by their text; a thread keeps that order.

import { load, save } from "./util.js";

// Guardrails: what the page shows of a level with very many comments, so that the panel and the layer stay quick. The
// rest are counted and named in a note, never dropped from the file.
export const MAX_THREADS = 2000; // threads listed in the panel
export const MAX_MARKS = 5000; // marks drawn on the layer
export const MAX_TEXT = 2000; // characters of a comment's text shown before "Show all"

let resolvedShown = false;

/** Whether resolved threads are listed and drawn. */
export const resolvedThreadsShown = () => resolvedShown;

export function startComments() {
  resolvedShown = load("comments-resolved-shown", false) === true;
}

export function setResolvedShown(on, { persist = true } = {}) {
  resolvedShown = !!on;
  if (persist) save("comments-resolved-shown", resolvedShown);
  window.dispatchEvent(new Event("comments-changed"));
}

/**
 * The comments whose marks are drawn on a level, with their threads, in order, up to `MAX_MARKS` marks: a comment whose
 * marks would go past it is left out whole, and `skipped` counts the marks left out.
 */
export function drawnComments(level) {
  const drawn = [];
  let count = 0, skipped = 0;
  for (const thread of shownThreads(level)) {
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
  const threads = new Map();
  for (const c of comments) {
    const first = root(c);
    if (!threads.has(first)) {
      threads.set(first, { root: first, comments: [], resolved: false, orphan: first.reply !== null && !byId.has(first.reply) });
    }
    const thread = threads.get(first);
    thread.comments.push(c);
    if (c.resolved) thread.resolved = true;
  }
  // the root first, then its replies in order
  for (const t of threads.values()) t.comments.sort((a, b) => (a === t.root ? -1 : b === t.root ? 1 : 0));
  return [...threads.values()];
}

/** The threads shown: all, or the open ones while resolved threads are hidden. */
export function shownThreads(level) {
  const all = threadsOf(level);
  return resolvedShown ? all : all.filter((t) => !t.resolved);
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
