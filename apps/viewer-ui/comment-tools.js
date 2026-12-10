// The comment tools (2.10): Edit › Comment with a Rectangle (R), with an Arrow (A) and with a Point (P). A tool takes
// the next press on the drawing: a drag draws the rectangle, or the arrow from where it starts to its head, and a
// click puts the point. The mark is drawn as a draft (comment-marks.js) and the card of a new comment opens, over the
// drawing or in the Comments panel (comment-float.js), about what the mark is on: the object under the rectangle's
// centre, the arrow's head or the point, else the object selected, else the level. Post writes it with the mark, in the
// coordinates of the level (`marks_at: "scene"`), which the core makes offsets from where the anchor is drawn.
//
// While a tool is on, the left button and a finger draw; the wheel still zooms and the middle button still pans. Escape,
// a right click, the same command again or another level puts it away. A tool draws once, then it is off.

import { anchorOf } from "./comment-actions.js";
import { setCommentDraft } from "./comment-marks.js";
import { setCheck } from "./commands.js";
import { view } from "./drawing.js";
import { hitsAt, objectsOf } from "./hits.js";
import { hideTip } from "./hover.js";
import { m, setText } from "./i18n.js";
import { levelKey } from "./comments.js";
import { current, doc, selected } from "./state.js";
import { $ } from "./util.js";

export const TOOLS = ["rectangle", "arrow", "point"];
const COMMAND = { rectangle: "comment-rectangle", arrow: "comment-arrow", point: "comment-point" };
const HINT = {
  rectangle: () => m("Drag a rectangle around what the comment is about. Esc cancels."),
  arrow: () => m("Drag from where the arrow starts to what it points at. Esc cancels."),
  point: () => m("Click the point the comment is about. Esc cancels."),
};
const POINT_RADIUS = 0.5; // the point's circle, in scene units
const LEAST = 6; // a rectangle or an arrow shorter than this, in the canvas's pixels, draws nothing

const canvas = $("canvas");
const canvasControls = "#comment-float, .comment-tool-hint, .canvas-toolbar, .canvas-path";
const hint = document.createElement("div");
hint.className = "comment-tool-hint";
hint.setAttribute("role", "status");
hint.hidden = true;
canvas.append(hint);

let tool = null; // the tool on, or null
let press = null; // the press being drawn: { id, start, end } in the canvas's pixels
let drawn = null; // the mark drawn and waiting for its words: { statement, mark, level }, or null

/** The tool on: "rectangle", "arrow", "point", or null. */
export const commentTool = () => tool;

/** The mark drawn for the new comment being written, `{ statement, mark }`, or null. */
export const drawnMark = () => drawn;

/** Take the mark drawn away, as its card closes or the comment is written. */
export function clearDrawnMark() {
  if (!drawn) return;
  drawn = null;
  setCommentDraft(null);
}

/** Put a tool on, or off when it is on already: the command of the same name. */
export function toggleCommentTool(kind) {
  if (!doc || !view) return;
  if (tool === kind) return stopTool();
  stopTool();
  clearDrawnMark();
  tool = kind;
  canvas.classList.add("comment-tool");
  setText(hint, HINT[kind]());
  hint.hidden = false;
  setCheck(COMMAND[kind], true);
}

/** Put the tool away, and the press being drawn with it. */
export function stopTool() {
  if (press) {
    if (canvas.hasPointerCapture(press.id)) canvas.releasePointerCapture(press.id);
    press = null;
    if (!drawn) setCommentDraft(null);
  }
  if (!tool) return;
  setCheck(COMMAND[tool], false);
  tool = null;
  canvas.classList.remove("comment-tool");
  hint.hidden = true;
}

/** A point of the canvas, in the drawing's pixels, then in the scene's units, y up. */
function sceneAt({ x, y }) {
  const scale = doc.levels[current].scale;
  return [(view.x + x / view.k) / scale, -(view.y + y / view.k) / scale];
}

const local = (e) => {
  const r = canvas.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
};

/** A number as a statement writes it: at most two places, no "-0". */
const n = (v) => String(Math.round(v * 100) / 100 + 0);
const pt = ([x, y]) => `(${n(x)}, ${n(y)})`;
const rounded = ([x, y]) => [Number(n(x)), Number(n(y))];

/** The mark of a press, as the layer draws it and as a record writes it; null for one too small. */
function markOf(kind, start, end) {
  const a = rounded(sceneAt(start)), b = rounded(sceneAt(end));
  if (kind === "point") {
    return { mark: { kind: "CIRCLE", points: [b], text: null, params: { radius: POINT_RADIUS } }, statement: `${pt(b)} @CIRCLE(radius=${POINT_RADIUS})` };
  }
  if (Math.hypot(end.x - start.x, end.y - start.y) < LEAST) return null;
  if (kind === "arrow") {
    return { mark: { kind: "LINE", points: [a, b], text: null, params: { arrow: "end" } }, statement: `@LINE(arrow="end") {${pt(a)} ${pt(b)}}` };
  }
  const lo = [Math.min(a[0], b[0]), Math.min(a[1], b[1])], hi = [Math.max(a[0], b[0]), Math.max(a[1], b[1])];
  if (Math.abs(end.x - start.x) < LEAST || Math.abs(end.y - start.y) < LEAST) return null;
  return { mark: { kind: "RECTANGLE", points: [lo, hi], text: null, params: {} }, statement: `@RECTANGLE {${pt(lo)} ${pt(hi)}}` };
}

/** What a mark is about: the object under its point, else the object selected, else the level (null). */
function anchorAt(p) {
  const { hits } = hitsAt(doc.levels[current], view, p, { flylines: false });
  const under = hits.length ? objectsOf(hits).map(anchorOf).find((a) => a !== null) : undefined;
  if (under !== undefined) return { about: under, object: objectsOf(hits).find((k) => anchorOf(k) === under) };
  const chosen = anchorOf(selected);
  return { about: chosen, object: chosen === null ? null : selected };
}

// the tool takes the press before the drawing pans or selects: on the canvas, before its own handlers
canvas.addEventListener("pointerdown", (e) => {
  if (!tool || e.target.closest?.(canvasControls)) return;
  if (e.button === 2) {
    e.preventDefault();
    e.stopImmediatePropagation();
    stopTool();
    return;
  }
  if (e.button !== 0 || !doc || !view) return; // the middle button still pans
  e.preventDefault();
  e.stopImmediatePropagation();
  if (press) return; // a second finger draws nothing
  hideTip();
  canvas.focus({ preventScroll: true });
  canvas.setPointerCapture(e.pointerId);
  const p = local(e);
  press = { id: e.pointerId, start: p, end: p };
  if (tool === "point") setCommentDraft(markOf("point", p, p).mark);
}, { capture: true });

// a move goes on to the drawing, which says where the pointer is; the press is the tool's, so it pans nothing
canvas.addEventListener("pointermove", (e) => {
  if (!press || e.pointerId !== press.id) return;
  press.end = local(e);
  const made = markOf(tool, tool === "point" ? press.end : press.start, press.end);
  setCommentDraft(made?.mark ?? null);
}, { capture: true });
// no names on hover while a tool is on: on the document, after the drawing's own handler, which shows them
document.addEventListener("pointermove", (e) => {
  if ((tool || press) && canvas.contains(e.target)) hideTip();
});

canvas.addEventListener("pointerup", (e) => {
  if (!press || e.pointerId !== press.id) return;
  e.stopImmediatePropagation();
  const kind = tool;
  const { start, end } = press;
  if (canvas.hasPointerCapture(press.id)) canvas.releasePointerCapture(press.id);
  press = null;
  const made = markOf(kind, kind === "point" ? end : start, end);
  if (!made) {
    setCommentDraft(null); // too small: the tool stays on for another try
    return;
  }
  stopTool();
  drawn = { ...made, level: levelKey() };
  setCommentDraft(made.mark);
  const at = kind === "rectangle" ? { x: (start.x + end.x) / 2, y: (start.y + end.y) / 2 } : end;
  window.dispatchEvent(new CustomEvent("comment-compose", { detail: { ...anchorAt(at), drawn: true } }));
}, { capture: true });

for (const type of ["pointercancel", "lostpointercapture"]) {
  canvas.addEventListener(type, (e) => {
    if (!press || e.pointerId !== press.id) return;
    e.stopImmediatePropagation();
    press = null;
    if (!drawn) setCommentDraft(null);
  }, { capture: true });
}

// a click the tool took selects nothing; a double click does not fit the drawing
for (const type of ["click", "dblclick"]) {
  canvas.addEventListener(type, (e) => {
    if ((tool || press) && !e.target.closest?.(canvasControls)) e.stopImmediatePropagation();
  }, { capture: true });
}

window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && tool) {
    e.preventDefault();
    e.stopImmediatePropagation();
    stopTool();
  }
}, { capture: true });

// another level puts the tool and the mark away; the same level read again, as after a change, keeps the mark
window.addEventListener("viewer-level", () => {
  stopTool();
  if (drawn && drawn.level !== levelKey()) clearDrawnMark();
});
