import { append, m, setText } from "./i18n.js";
// The Comments view of the side panel: the comment threads of the level shown (2.10), as the core reads them
// (`Level.comments`, comments.js). Each thread is a comment and its replies, in the core's order, by time and then by
// text, with who wrote each, when, its words and where it is written; a resolved thread is listed only with "Show
// resolved". A thread whose anchor names nothing on the level is listed under "No target", with the reference as
// written; one whose anchor has no position yet says that its marks are not drawn. Pointing at a thread marks its marks
// on the drawing (comment-marks.js); picking it selects what it is about and shows its marks, and its place in the
// netlist is a click away.

import { commentActions, threadActions } from "./comment-actions.js";
import { commentMarksShown, focusCommentMarks } from "./comment-marks.js";
import { drawnComments, MAX_MARKS, MAX_TEXT, MAX_THREADS, resolvedThreadsShown, setResolvedShown, shownThreads, targetObject, threadsOf } from "./comments.js";
import { showBox, showSelection } from "./drawing.js";
import { setPane } from "./panels.js";
import { select } from "./selection.js";
import { current, doc } from "./state.js";
import { revealLine } from "./text.js";
import { $, span } from "./util.js";

const pane = $("pane-comments");
const list = $("comments-list");
const resolvedBox = $("comments-resolved");

/** A comment's time as written, `2026-12-07T10:02Z`, as "2026-12-07 10:02 UTC"; other text as it is. */
export function shownTime(time) {
  const t = /^(\d{4}-\d\d-\d\d)T(\d\d:\d\d)(?::\d\d(?:\.\d+)?)?Z$/.exec(time ?? "");
  return t ? `${t[1]} ${t[2]} UTC` : time ?? "";
}

/** The count on the tab: the open threads of the level shown. */
function showCount(level) {
  const open = threadsOf(level).filter((t) => !t.resolved).length;
  setText($("comments-tab-count"), open ? ` (${open})` : "");
}

/** Make the list again, when the pane is shown. */
export function renderComments() {
  const level = doc?.levels[current] ?? null;
  showCount(level);
  resolvedBox.checked = resolvedThreadsShown();
  if (pane.hidden) return;
  focusCommentMarks(null);
  list.replaceChildren();
  const all = threadsOf(level);
  const threads = shownThreads(level);
  const resolved = all.filter((t) => t.resolved).length;
  setText($("comments-count"), all.length ? m`${all.length - resolved} open, ${resolved} resolved` : "");
  if (!threads.length) {
    const empty = document.createElement("p");
    empty.className = "comments-empty";
    setText(empty, all.length ? m("Every thread of this level is resolved.") : m("This level has no comments."));
    list.append(empty);
    return;
  }
  const listed = threads.slice(0, MAX_THREADS);
  const found = listed.filter((t) => t.root.anchor === null || t.root.target !== null);
  const lost = listed.filter((t) => t.root.anchor !== null && t.root.target === null);
  for (const t of found) list.append(threadRow(t, level));
  if (lost.length) {
    const head = document.createElement("div");
    head.className = "comments-subhead";
    setText(head, m("No target"));
    head.title = m("Their anchors name nothing on this level: the object was deleted or renamed.");
    list.append(head);
    for (const t of lost) list.append(threadRow(t, level));
  }
  const notes = [];
  if (threads.length > listed.length) notes.push(m`${threads.length - listed.length} more threads are not listed: the panel lists ${MAX_THREADS}.`);
  const skipped = commentMarksShown() ? drawnComments(level).skipped : 0;
  if (skipped) notes.push(m`${skipped} marks are not drawn: the drawing shows at most ${MAX_MARKS} on a level.`);
  for (const text of notes) {
    const p = document.createElement("p");
    p.className = "comments-note";
    setText(p, text);
    list.append(p);
  }
}

/** What a thread is about: its anchor as written, or the level. */
function aboutText(c) {
  return c.anchor ?? m("This level");
}

/** The row of a thread: what it is about, then each comment. */
function threadRow(thread, level) {
  const row = document.createElement("div");
  row.className = "comment-thread" + (thread.resolved ? " resolved" : "");
  row.tabIndex = 0;
  row.setAttribute("role", "listitem");
  const ids = thread.comments.map((c) => c.id ?? "");
  const root = thread.root;
  const head = document.createElement("div");
  head.className = "comment-about";
  append(head, span(root.anchor === null ? "comment-anchor level" : "comment-anchor", aboutText(root)));
  if (thread.resolved) append(head, span("comment-state", m("resolved")));
  if (root.anchor !== null && root.target === null) append(head, span("comment-state lost", m("no target")));
  else if (root.target !== null && root.origin === null && thread.comments.some((c) => c.marks.length)) {
    append(head, span("comment-state", m("not placed")));
  }
  row.append(head);
  if (root.anchor !== null && root.target !== null && root.origin === null && thread.comments.some((c) => c.marks.length)) {
    const note = document.createElement("div");
    note.className = "comment-hint";
    setText(note, m`${root.anchor} has no position yet, so the marks of this thread are not drawn.`);
    row.append(note);
  }
  if (thread.orphan) {
    const note = document.createElement("div");
    note.className = "comment-hint";
    setText(note, m`It answers ${root.reply}, which is not on this level.`);
    row.append(note);
  }
  for (const c of thread.comments) row.append(commentBlock(c, c !== root, thread, row));
  row.append(threadActions(thread, row));
  row.addEventListener("pointerenter", () => focusCommentMarks(ids));
  row.addEventListener("pointerleave", () => focusCommentMarks(null));
  row.addEventListener("focus", () => focusCommentMarks(ids));
  row.addEventListener("blur", () => focusCommentMarks(null));
  row.addEventListener("click", (e) => {
    if (e.target.closest("button, a, textarea, .comment-box")) return;
    pick(thread, level);
  });
  row.addEventListener("keydown", (e) => {
    if (e.target !== row) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      pick(thread, level);
    }
  });
  return row;
}

/** One comment: who and when, its words, where it is written, and its own buttons. */
function commentBlock(c, reply, thread, row) {
  const block = document.createElement("div");
  block.className = "comment" + (reply ? " reply" : "");
  const meta = document.createElement("div");
  meta.className = "comment-meta";
  if (c.by) append(meta, span("comment-by", c.by));
  if (c.time) append(meta, span("comment-time", shownTime(c.time)));
  if (c.resolved && reply) append(meta, span("comment-state", m("resolved")));
  const where = document.createElement("a");
  where.className = "comment-where";
  where.href = "#";
  setText(where, `${c.file.split(/[\\/]/).pop()}:${c.line}`);
  where.title = m`Show the record in the netlist: ${c.file}, line ${c.line}`;
  where.addEventListener("click", (e) => {
    e.preventDefault();
    setPane("netlist");
    revealLine(c.file_index, c.line, true);
  });
  meta.append(where);
  block.append(meta);
  const text = document.createElement("div");
  text.className = "comment-text";
  if (c.text.length > MAX_TEXT) {
    text.textContent = c.text.slice(0, MAX_TEXT) + "…";
    const more = document.createElement("button");
    more.type = "button";
    more.className = "comment-more";
    setText(more, m("Show all"));
    more.addEventListener("click", () => {
      text.textContent = c.text;
    });
    block.append(text, more);
  } else {
    text.textContent = c.text;
    block.append(text);
  }
  where.before(commentActions(c, thread, row, text));
  return block;
}

/** Pick a thread: select what it is about, and bring its marks into view, or else the object. */
function pick(thread, level) {
  const target = targetObject(doc, level.host, thread.root.target);
  if (target !== null) select(target, "list");
  const box = marksBox(thread);
  if (box) showBox(box);
  else if (target !== null) showSelection();
}

/** The box, in the drawing's pixels, of the marks of a thread drawn now; null when none is. */
function marksBox(thread) {
  const ids = new Set(thread.comments.map((c) => c.id ?? ""));
  let box = null;
  for (const g of document.querySelectorAll("#canvas g.comment-marks > g.comment")) {
    if (!ids.has(g.dataset.comment)) continue;
    const { x, y, width, height } = g.getBBox();
    box = box
      ? { x0: Math.min(box.x0, x), y0: Math.min(box.y0, y), x1: Math.max(box.x1, x + width), y1: Math.max(box.y1, y + height) }
      : { x0: x, y0: y, x1: x + width, y1: y + height };
  }
  return box;
}

resolvedBox.addEventListener("change", () => setResolvedShown(resolvedBox.checked));
window.addEventListener("viewer-level", renderComments);
window.addEventListener("comments-changed", renderComments);
window.addEventListener("language-changed", renderComments);
