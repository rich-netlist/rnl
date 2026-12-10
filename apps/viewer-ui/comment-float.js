// The floating comment card (2.10): a small card over the drawing, next to what it is about, that leaves the page in
// use, with no dimming and nothing in the way of the drawing but itself. Comment on Selection opens it with a new
// comment's box while the Comments panel is closed; a click on a comment's badge or mark opens that thread in it, to
// read and to reply. Its head drags it; Escape or × closes it; a comment posted turns it into that thread's card. On a
// narrow screen it is a sheet at the foot of the drawing. While the Comments panel is open, both go to the panel instead
// (comments-panel.js), which shows the new comment's card, or the thread's, at its place in the list.

import { addComment } from "./comment-actions.js";
import { closeMenu, composerCard, dropNewDraft, threadCard } from "./comment-card.js";
import { clearDrawnMark } from "./comment-tools.js";
import { activeThread, setActiveThread, targetObject, threadsOf } from "./comments.js";
import { objectBox, onScreen } from "./drawing.js";
import { hideTip } from "./hover.js";
import { phone } from "./panels.js";
import { current, doc } from "./state.js";
import { $, clamp } from "./util.js";

const canvas = $("canvas");
const app = $("app");
const card = document.createElement("div");
card.id = "comment-float";
card.className = "comment-float";
card.setAttribute("role", "dialog");
card.setAttribute("aria-modal", "false");
card.hidden = true;
canvas.append(card);

let shown = null; // what the card shows: { kind: "new", about, object } or { kind: "thread", id }; null when closed
let level = null; // the level it was opened on
let moved = false; // the user dragged it: it stays where they put it
let keyboard = false; // the keyboard is in the card, or was until a box of it was disabled while a change was written

/** Whether the Comments panel is open, so that a card goes there and not over the drawing. */
export const panelOpen = () => !$("pane-comments").hidden
  && !app.classList.contains("sidebar-hidden") && !app.classList.contains("minimal");

/** Close the floating card. */
export function closeFloat() {
  if (!shown) return;
  if (shown.kind === "new") {
    dropNewDraft();
    clearDrawnMark();
  }
  if (shown.kind === "thread" && activeThread() === shown.id) setActiveThread(null);
  shown = null;
  moved = false;
  keyboard = false;
  closeMenu();
  card.hidden = true;
  card.replaceChildren();
  card.style.left = card.style.top = "";
}

/** The thread of the level shown whose first comment, or any comment, has this id. */
function threadOf(id) {
  const lv = doc?.levels[current];
  return threadsOf(lv).find((t) => t.root.id === id) ?? threadsOf(lv).find((t) => t.comments.some((c) => c.id === id)) ?? null;
}

/** Make the card's content anew, as after a change was written; `place` puts it next to what it is about. */
function render(place) {
  if (!shown) return;
  closeMenu();
  const hadFocus = keyboard || card.contains(document.activeElement); // made anew, the card keeps the keyboard
  let focus = null;
  if (shown.kind === "new") {
    const { about } = shown;
    const made = composerCard({
      about,
      close: closeFloat,
      post: async (text) => {
        const done = await addComment(made.card, about, text);
        if (!done) return false;
        dropNewDraft();
        shown = { kind: "thread", id: done.id };
        setActiveThread(done.id);
        render(false);
        return true;
      },
    });
    card.replaceChildren(made.card);
    focus = made.focus;
  } else {
    const thread = threadOf(shown.id);
    if (!thread) return closeFloat();
    card.replaceChildren(threadCard(thread, { open: true, close: closeFloat }));
    focus = () => card.querySelector(".comment-reply-box textarea")?.focus({ preventScroll: true });
  }
  card.hidden = false;
  const sheet = phone.matches || canvas.clientWidth < 600;
  card.classList.toggle("sheet", sheet);
  if (place && !sheet && !moved) placeNear(aboutBox());
  if (place || hadFocus) focus?.();
}

/** Where what the card is about is on the screen, in the canvas's pixels: its badge, or the object; null for none. */
function aboutBox() {
  if (shown.kind === "thread") {
    const badge = canvas.querySelector(`.comment-marks .comment-badge[data-thread="${CSS.escape(shown.id)}"]`)
      ?? canvas.querySelector(`.comment-marks g.comment[data-thread="${CSS.escape(shown.id)}"]`);
    if (badge) {
      const r = badge.getBoundingClientRect(), c = canvas.getBoundingClientRect();
      return { x0: r.left - c.left, y0: r.top - c.top, x1: r.right - c.left, y1: r.bottom - c.top };
    }
    const thread = threadOf(shown.id);
    const k = thread ? targetObject(doc, doc.levels[current].host, thread.root.target) : null;
    const box = objectBox(k);
    return box && onScreen(box);
  }
  // a mark drawn for it, else the object
  const draft = canvas.querySelector(".comment-draft");
  if (draft) {
    const r = draft.getBoundingClientRect(), c = canvas.getBoundingClientRect();
    return { x0: r.left - c.left, y0: r.top - c.top, x1: r.right - c.left, y1: r.bottom - c.top };
  }
  const box = objectBox(shown.object);
  return box && onScreen(box);
}

/** Put the card beside `box`: to its right, else to its left, else under or over it; in the canvas in any case. */
function placeNear(box) {
  const w = card.offsetWidth, h = card.offsetHeight, W = canvas.clientWidth, H = canvas.clientHeight;
  const gap = 12, edge = 8;
  let x, y;
  if (!box) {
    x = W - w - 16;
    y = 16;
  } else if (box.x1 + gap + w <= W - edge) {
    x = box.x1 + gap;
    y = box.y0;
  } else if (box.x0 - gap - w >= edge) {
    x = box.x0 - gap - w;
    y = box.y0;
  } else {
    x = (box.x0 + box.x1) / 2 - w / 2;
    y = box.y1 + gap + h <= H - edge ? box.y1 + gap : box.y0 - gap - h;
  }
  card.style.left = `${clamp(x, edge, Math.max(edge, W - w - edge))}px`;
  card.style.top = `${clamp(y, edge, Math.max(edge, H - h - edge))}px`;
}

/** Open the card with a new comment's box, about `about` (null for the level); `object` is the object selected. */
export function openNew(about, object) {
  closeFloat();
  shown = { kind: "new", about, object };
  level = current;
  render(true);
}

/** Open a thread in the card, by its first comment's id. */
export function openThread(id) {
  if (shown?.kind === "thread" && shown.id === id) return;
  closeFloat();
  shown = { kind: "thread", id };
  level = current;
  setActiveThread(id);
  render(true);
}

// the card is the page's own: the drawing under it neither pans, zooms nor selects through it, and keys typed in it
// stay in it
for (const type of ["pointerdown", "dblclick", "wheel", "contextmenu"]) card.addEventListener(type, (e) => e.stopPropagation());
// nor names what is under it on hover
card.addEventListener("pointermove", (e) => {
  e.stopPropagation();
  hideTip();
});
card.addEventListener("focusin", () => (keyboard = true));
// a box disabled while a change is written loses the focus to nothing; the focus taken elsewhere leaves the card
card.addEventListener("focusout", (e) => {
  if (e.relatedTarget && !card.contains(e.relatedTarget)) keyboard = false;
});
// Escape while a change is written, its box disabled and the focus nowhere, closes the card still
window.addEventListener("keydown", (e) => {
  if (e.key !== "Escape" || !shown || !keyboard) return;
  const at = document.activeElement;
  if (at && at !== document.body && at !== canvas) return;
  e.preventDefault();
  e.stopPropagation();
  closeFloat();
  canvas.focus({ preventScroll: true });
}, true);
card.addEventListener("keydown", (e) => {
  e.stopPropagation();
  if (e.key === "Escape") {
    e.preventDefault();
    closeFloat();
    canvas.focus({ preventScroll: true });
  }
});

// its head drags it
card.addEventListener("pointerdown", (e) => {
  if (card.classList.contains("sheet") || e.button !== 0) return;
  const head = e.target.closest(".comment-card-top, .composer-head");
  if (!head || e.target.closest("button, input, textarea, a")) return;
  e.preventDefault();
  const x0 = e.clientX - card.offsetLeft, y0 = e.clientY - card.offsetTop;
  head.setPointerCapture(e.pointerId);
  const move = (ev) => {
    moved = true;
    card.style.left = `${clamp(ev.clientX - x0, 0, canvas.clientWidth - card.offsetWidth)}px`;
    card.style.top = `${clamp(ev.clientY - y0, 0, canvas.clientHeight - card.offsetHeight)}px`;
  };
  const up = () => {
    head.removeEventListener("pointermove", move);
    head.removeEventListener("pointerup", up);
    head.removeEventListener("pointercancel", up);
  };
  head.addEventListener("pointermove", move);
  head.addEventListener("pointerup", up);
  head.addEventListener("pointercancel", up);
});

window.addEventListener("comment-compose", (e) => {
  if (panelOpen()) {
    closeFloat();
    window.dispatchEvent(new CustomEvent("comment-compose-panel", { detail: e.detail }));
  } else openNew(e.detail.about, e.detail.object);
});
window.addEventListener("comment-mark-clicked", (e) => {
  if (panelOpen()) {
    closeFloat();
    setActiveThread(e.detail.thread);
  } else openThread(e.detail.thread);
});
// another level closes it; the same level read again, as after a change, makes it anew where it is
window.addEventListener("viewer-level", () => {
  if (shown && current !== level) closeFloat();
  else render(false);
});
window.addEventListener("comments-changed", () => render(false));
// opening the panel takes the thread there
window.addEventListener("comments-pane-shown", () => {
  if (shown?.kind === "thread") {
    const id = shown.id;
    closeFloat();
    setActiveThread(id);
  }
});
