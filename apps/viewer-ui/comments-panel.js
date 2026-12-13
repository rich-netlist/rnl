import { m, setText } from "./i18n.js";
// The Comments view of the side panel: the comment threads of the level shown (2.10), as the core reads them
// (`Level.comments`, comments.js), a card to a thread (comment-card.js). Its bar counts them and holds New comment,
// Search, Sort (by time, or by place on the drawing) and Filter (open, resolved or all; by who wrote them). A thread whose
// anchor names nothing on the level is listed under "No target", with the reference as written. Pointing at a card marks
// its thread's marks on the drawing (comment-marks.js); picking it opens it, with a box to reply at its foot, selects
// what it is about and shows its marks; a click on a badge or a mark on the drawing picks its card here.

import { addComment, commentName, setCommentName } from "./comment-actions.js";
import { command, isChecked } from "./commands.js";
import { clearDrawnMark } from "./comment-tools.js";
import { composerCard, dropNewDraft, popMenu, threadCard } from "./comment-card.js";
import { commentCardOpen, commentMarksShown, focusCommentMarks } from "./comment-marks.js";
import { activeThread, drawnComments, levelKey, MAX_MARKS, MAX_THREADS, setActiveThread, setThreadStatus, shownThreads, targetObject, threadStatus, threadsOf } from "./comments.js";
import { objectBox, showBox, showSelection } from "./drawing.js";
import { select } from "./selection.js";
import { current, doc } from "./state.js";
import { $ } from "./util.js";


const pane = $("pane-comments");
const list = $("comments-list");
const searchRow = $("comments-search-row");
const searchBox = $("comments-search");
const nameBox = $("comments-name");

let query = ""; // the words searched for, in lower case
let order = "time"; // "time", the core's order, or "position", top to bottom on the drawing
let authors = null; // the names whose threads are listed; null for everyone
let composing = null; // a new comment's card in the list: { about, level }, or null

/** The count on the tab: the open threads of the level shown. */
function showCount(level) {
  const open = threadsOf(level).filter((t) => !t.resolved).length;
  setText($("comments-tab-count"), open ? ` (${open})` : "");
}

/** Whether a thread has the words searched for, in its words, its names or its anchor. */
function found(thread) {
  if (!query) return true;
  return thread.comments.some((c) => `${c.text}\n${c.by ?? ""}\n${c.anchor ?? ""}`.toLowerCase().includes(query));
}

/** Where a thread is on the drawing, for Sort by position: top to bottom, then left to right; nowhere last. */
function placeKey(thread, level) {
  const box = objectBox(targetObject(doc, level.host, thread.target));
  if (box) return [box.y0, box.x0];
  const c = thread.comments.find((x) => x.origin && x.marks.length);
  if (c) return [-c.origin[1] * level.scale, c.origin[0] * level.scale];
  return [Infinity, Infinity];
}

/** Make the list again, when the pane is shown. */
export function renderComments() {
  const level = doc?.levels[current] ?? null;
  showCount(level);
  if (pane.hidden) return;
  focusCommentMarks(null);
  if (document.activeElement !== nameBox) nameBox.value = commentName();
  const keep = list.scrollTop;
  list.replaceChildren();
  if (composing) list.append(composer(composing.about));
  const all = threadsOf(level);
  let threads = shownThreads(level).filter(found).filter((t) => !authors || t.comments.some((c) => authors.has(c.by ?? "")));
  if (order === "position") {
    const keys = new Map(threads.map((t) => [t, placeKey(t, level)]));
    threads = [...threads].sort((a, b) => keys.get(a)[0] - keys.get(b)[0] || keys.get(a)[1] - keys.get(b)[1]);
  }
  // the open threads, as the tab counts them, and all of them; and how many a search or a name filter leaves
  const open = all.filter((t) => !t.resolved).length;
  const counts = m`${open} open · ${all.length} comments`;
  setText($("comments-count"), query || authors ? m`${counts} · ${threads.length} shown` : counts);
  $("comments-filter").classList.toggle("on", threadStatus() !== "open" || !!authors);
  if (!threads.length && !composing) {
    const empty = document.createElement("p");
    empty.className = "comments-empty";
    setText(empty, !all.length ? m("This level has no comments. Select an object and press C to comment on it.")
      : query || authors ? m("No comment matches.") : threadStatus() === "open" ? m("Every thread of this level is resolved.") : m("No comment matches."));
    list.append(empty);
    return;
  }
  const listed = threads.slice(0, MAX_THREADS);
  const placed = listed.filter((t) => t.root.anchor === null || t.target !== null);
  const lost = listed.filter((t) => t.root.anchor !== null && t.target === null);
  for (const t of placed) list.append(card(t, level));
  if (lost.length) {
    const head = document.createElement("div");
    head.className = "comments-subhead";
    setText(head, m("No target"));
    head.title = m("Their anchors name nothing on this level: the object was deleted or renamed.");
    list.append(head);
    for (const t of lost) list.append(card(t, level));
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
  list.scrollTop = keep;
}

/** A new comment's card, at the top of the list. */
function composer(about) {
  const made = composerCard({
    about,
    close: () => {
      composing = null;
      dropNewDraft();
      clearDrawnMark();
      renderComments();
    },
    post: async (text) => {
      const done = await addComment(made.card, about, text);
      if (!done) return false;
      composing = null;
      dropNewDraft();
      setActiveThread(done.id);
      renderComments();
      return true;
    },
  });
  queueMicrotask(made.focus);
  return made.card;
}

/** The card of a thread in the list; the one picked is open, with a box to reply. */
function card(thread, level) {
  const open = thread.root.id !== null && thread.root.id === activeThread();
  const el = threadCard(thread, { open });
  el.tabIndex = 0;
  el.setAttribute("role", "listitem");
  const ids = thread.comments.map((c) => c.id ?? "");
  el.addEventListener("pointerenter", () => focusCommentMarks(ids));
  el.addEventListener("pointerleave", () => focusCommentMarks(null));
  el.addEventListener("click", (e) => {
    if (e.target.closest("button, a, textarea, input, .comment-box")) return;
    pick(thread, level);
  });
  el.addEventListener("keydown", (e) => {
    if (e.target !== el) return;
    if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      pick(thread, level);
    }
  });
  return el;
}

/** Pick a thread: open its card, select what it is about, and bring its marks into view, or else the object. */
function pick(thread, level) {
  const id = thread.root.id;
  const show = () => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: id, fromPanel: true } }));
  if (commentCardOpen(id)) return show();
  const target = targetObject(doc, level.host, thread.target);
  if (target !== null) select(target, "list");
  const box = marksBox(thread);
  if (box) showBox(box);
  else if (target !== null) {
    const bounds = level.usages?.find((u) => u.object === target)?.frame?.bounds;
    if (bounds) showBox({ x0: bounds[0], y0: bounds[1], x1: bounds[2], y1: bounds[3] });
    else showSelection();
  }
  if (id !== null) show();
}

/** The box, in the drawing's pixels, of the marks and the badge of a thread drawn now; null when none is. */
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

// the bar
$("comments-new").addEventListener("click", () => command("comment-selection"));
// the comment tools, as Edit has them (comment-tools.js)
$("comments-draw").addEventListener("click", (e) => {
  const item = (id, label, key) => ({ label: m`${label} (${key})`, checked: isChecked(id), run: () => command(id) });
  popMenu(e.currentTarget, [
    item("comment-rectangle", m("Rectangle"), "R"),
    item("comment-arrow", m("Arrow"), "A"),
    item("comment-point", m("Point"), "P"),
  ]);
});
$("comments-search-button").addEventListener("click", () => {
  searchRow.hidden = !searchRow.hidden;
  $("comments-search-button").setAttribute("aria-pressed", String(!searchRow.hidden));
  if (!searchRow.hidden) searchBox.focus();
  else if (query) {
    query = searchBox.value = "";
    renderComments();
  }
});
searchBox.addEventListener("input", () => {
  query = searchBox.value.trim().toLowerCase();
  renderComments();
});
searchBox.addEventListener("keydown", (e) => {
  e.stopPropagation();
  if (e.key === "Escape") $("comments-search-button").click();
});
$("comments-sort").addEventListener("click", (e) => popMenu(e.currentTarget, [
  { label: m("By time"), checked: order === "time", run: () => { order = "time"; renderComments(); } },
  { label: m("By position on the drawing"), checked: order === "position", run: () => { order = "position"; renderComments(); } },
]));
$("comments-filter").addEventListener("click", (e) => {
  const level = doc?.levels[current] ?? null;
  const names = [...new Set(threadsOf(level).flatMap((t) => t.comments.map((c) => c.by ?? "")))].sort();
  const status = threadStatus();
  popMenu(e.currentTarget, [
    { label: m("Open"), checked: status === "open", run: () => setThreadStatus("open") },
    { label: m("Resolved"), checked: status === "resolved", run: () => setThreadStatus("resolved") },
    { label: m("All"), checked: status === "all", run: () => setThreadStatus("all") },
    "-",
    { label: m("Everyone"), checked: !authors, run: () => { authors = null; renderComments(); } },
    ...names.map((name) => ({
      label: name || m("No name"), checked: !!authors?.has(name),
      run: () => {
        authors = new Set(authors ?? []);
        if (authors.has(name)) authors.delete(name);
        else authors.add(name);
        if (!authors.size) authors = null;
        renderComments();
      },
    })),
  ]);
});

nameBox.addEventListener("change", () => setCommentName(nameBox.value));
nameBox.addEventListener("keydown", (e) => {
  e.stopPropagation();
  if (e.key === "Enter") nameBox.blur();
});
window.addEventListener("comment-name-changed", () => {
  if (document.activeElement !== nameBox) nameBox.value = commentName();
});
window.addEventListener("comment-compose-panel", (e) => {
  composing = { about: e.detail.about, level: levelKey() };
  list.scrollTop = 0;
  renderComments();
});
window.addEventListener("comment-thread-active", () => {
  renderComments();
  const id = activeThread();
  if (id !== null) list.querySelector(`.comment-card[data-thread="${CSS.escape(id)}"]`)?.scrollIntoView({ block: "nearest" });
});
// another level drops a new comment's card; the same level read again, as after a change, keeps it
window.addEventListener("viewer-level", () => {
  if (composing && composing.level !== levelKey()) composing = null;
  renderComments();
});
window.addEventListener("comments-changed", renderComments);
window.addEventListener("language-changed", renderComments);
