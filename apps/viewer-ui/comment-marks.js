// View > Show Comment Marks: the marks of the comments of the level shown (2.10), drawn on a layer of the page's own over
// the drawing. Each mark is a graphic at literal coordinates, offsets in scene units from its comment's `origin`, which the
// core gives (`Comment.origin`, y up); the page puts it in the drawing's pixels at (x·scale, −y·scale). The marks are in the
// comment colour, with no style rule of the drawing, and a resolved thread's are faint; a comment whose anchor is not found
// or has no position has no origin and draws none (the Comments panel says why). The layer is not part of the drawing:
// File > Export Image asks the core for the drawing, which never has comments, so an exported image has no marks.
// `paintCommentMarks` is called with the view by `paintUsages` (usages.js), which paints the page's other layers.
// Each thread with a place on the drawing has a badge there, at the top right of what it is about, of the same size at
// every zoom: a click on it or on a mark opens the thread (drawing.js tells of the click, comment-float.js opens it).

import { setCheck } from "./commands.js";
import { activeThread, drawnComments, MAX_THREADS, shownThreads, targetObject } from "./comments.js";
import { current, doc } from "./state.js";
import { load, save, svgElement } from "./util.js";

const ARROW = 0.6; // the length of an arrow head, in scene units, when `arrowsize` is not written (9.3)
const TEXT_SIZE = 1; // the size of a TEXT, in scene units, when `size` is not written

let shown = true;
let layer = null;
let drawn = null; // what the layer was made for: [svg, doc, level, revision]
let revision = 0; // changed when what is shown of the comments changes
let focused = null; // the comment ids of the thread the panel points at
let badges = []; // the badges of the layer, each [element, x, y] in the drawing's pixels
let draft = null; // a mark being drawn with a comment tool, or waiting for its words (comment-tools.js), in scene units
let draftLayer = null;
let draftSvg = null;

/** Whether the comments' marks are drawn. */
export const commentMarksShown = () => shown;

export function startCommentMarks() {
  shown = load("comment-marks-shown", true) !== false;
  setCheck("toggle-comment-marks", shown);
}

export function setCommentMarks(value, { persist = true } = {}) {
  shown = !!value;
  if (persist) save("comment-marks-shown", shown);
  setCheck("toggle-comment-marks", shown);
  window.dispatchEvent(new Event("comments-changed"));
}

export function toggleCommentMarks() {
  setCommentMarks(!shown);
}

/** Mark the thread of these comment ids as the one the panel points at; null for none. */
export function focusCommentMarks(ids) {
  focused = ids ? new Set(ids) : null;
  showFocus();
}

function showFocus() {
  if (!layer) return;
  const on = activeThread();
  for (const g of layer.querySelectorAll("g.comment")) {
    g.classList.toggle("focus", !!focused && focused.has(g.dataset.comment));
    g.classList.toggle("active", on !== null && g.dataset.thread === on);
  }
  for (const [b] of badges) {
    b.classList.toggle("focus", !!focused && focused.has(b.dataset.thread));
    b.classList.toggle("active", on !== null && b.dataset.thread === on);
  }
}

window.addEventListener("comments-changed", () => { revision++; });
window.addEventListener("comment-thread-active", showFocus);

const BUBBLE = "M3 -21h17a3 3 0 0 1 3 3v9a3 3 0 0 1-3 3h-11l-5 4v-4h-1a3 3 0 0 1-3-3v-9a3 3 0 0 1 3-3z";

/**
 * Where a thread's badge goes, in the drawing's pixels: the top right of what it is about, from the hits of the level;
 * else the first point of its first mark drawn; null when it has no place.
 */
function badgePlace(thread, level, marked) {
  const k = targetObject(doc, level.host, thread.root.target);
  if (k !== null && thread.root.origin !== null) {
    const pts = level.hits.filter((h) => h.kind !== "flyline" && h.objects.includes(k)).flatMap((h) => h.points);
    if (pts.length) return [Math.max(...pts.map((q) => q[0])), Math.min(...pts.map((q) => q[1]))];
  }
  const first = marked.get(thread.root);
  if (first) {
    const point = first.marks.find((mk) => mk.points.length)?.points[0];
    if (point) return [(first.origin[0] + point[0]) * level.scale, -(first.origin[1] + point[1]) * level.scale];
  }
  return null;
}

/** A thread's badge: a bubble with the number of its comments. */
function badge(thread, x, y) {
  const g = svgElement("g", { class: thread.resolved ? "comment-badge resolved" : "comment-badge" });
  g.dataset.thread = thread.root.id ?? "";
  g.append(svgElement("path", { d: BUBBLE }));
  const count = svgElement("text", { x: 11.5, y: -11.5, "text-anchor": "middle", "dominant-baseline": "central" });
  count.textContent = String(thread.comments.length);
  g.append(count);
  const title = svgElement("title", {});
  title.textContent = `${thread.root.anchor ?? ""} ${thread.root.text.slice(0, 80)}`.trim();
  g.append(title);
  badges.push([g, x, y]);
  return g;
}

/** Make the marks of the level shown when something changed: `svg` null takes them away. */
export function paintCommentMarks(svg, view = null) {
  draftSvg = svg;
  paintDraft();
  const level = doc?.levels[current];
  if (!svg || !shown || !level?.comments?.length) {
    layer?.remove();
    layer = null;
    drawn = null;
    badges = [];
    return;
  }
  if (!drawn || drawn[0] !== svg || drawn[1] !== doc || drawn[2] !== current || drawn[3] !== revision) {
    layer?.remove();
    layer = svgElement("g", { class: "comment-marks" });
    badges = [];
    const font = svg.getAttribute("font-family");
    if (font) layer.setAttribute("font-family", font);
    const marked = new Map(); // a thread's first comment -> its first comment drawn (threadsOf makes new threads each call)
    for (const { thread, comment: c } of drawnComments(level).drawn) {
      const g = svgElement("g", { class: thread.resolved ? "comment resolved" : "comment" });
      g.dataset.comment = c.id ?? "";
      g.dataset.thread = thread.root.id ?? "";
      for (const mark of c.marks) {
        for (const el of markElements(mark, c.origin, level.scale)) {
          g.append(el);
          // a wide line that takes the pointer, along each line of the mark
          if (el.tagName !== "text" && !el.classList.contains("head")) {
            const hit = el.cloneNode(false);
            hit.setAttribute("class", "hit");
            g.append(hit);
          }
        }
      }
      layer.append(g);
      if (!marked.has(thread.root)) marked.set(thread.root, c);
    }
    const marks = layer.childElementCount;
    for (const thread of shownThreads(level).slice(0, MAX_THREADS)) {
      if (thread.root.id === null) continue;
      const place = badgePlace(thread, level, marked);
      if (place) layer.append(badge(thread, ...place));
    }
    if (!marks && !badges.length) layer = null;
    drawn = [svg, doc, current, revision];
    showFocus();
  }
  if (!layer) return;
  // the badges keep their size on the screen at every zoom
  const k = view?.k ?? 1;
  for (const [b, x, y] of badges) b.setAttribute("transform", `translate(${x + 2 / k} ${y - 2 / k}) scale(${1 / k})`);
  if (layer.parentNode !== svg) svg.insertBefore(layer, svg.querySelector(":scope > .current-overlays"));
}

/**
 * Draw `mark`, a comment tool's mark in scene units with y up (`{ kind, points, params }`), over the drawing as a
 * draft, dashed, whether the comment marks are shown or not; null takes it away.
 */
export function setCommentDraft(mark) {
  draft = mark;
  paintDraft();
}

function paintDraft() {
  const level = doc?.levels[current];
  if (draftLayer && draftLayer.parentNode === draftSvg && draftLayer.dataset.mark === JSON.stringify(draft)) return;
  draftLayer?.remove();
  draftLayer = null;
  if (!draft || !draftSvg || !level) return;
  draftLayer = svgElement("g", { class: "comment-marks comment-draft" });
  draftLayer.dataset.mark = JSON.stringify(draft);
  for (const el of markElements(draft, [0, 0], level.scale)) draftLayer.append(el);
  draftSvg.append(draftLayer);
}

/** A number of a mark's parameters, or `fallback`. */
function num(params, name, fallback) {
  const v = Number(params[name]);
  return Number.isFinite(v) ? v : fallback;
}

/** Whether a mark is filled: `fill=` other than "none" (9.2). */
const filled = (params) => params.fill !== undefined && params.fill !== "none";

/**
 * The SVG elements of one mark: its points are offsets from `origin`, in scene units with y up; `scale` is the level's
 * pixels per unit. A mark that does not have the points its kind needs draws nothing.
 */
export function markElements(mark, origin, scale) {
  const at = ([x, y]) => [(origin[0] + x) * scale, -(origin[1] + y) * scale];
  const pts = mark.points.map(at);
  const p = mark.params ?? {};
  const fill = filled(p) ? "fill" : "";
  const shape = (name, attrs) => {
    const el = svgElement(name, attrs);
    el.setAttribute("vector-effect", "non-scaling-stroke");
    if (fill) el.setAttribute("class", fill);
    return el;
  };
  const out = [];
  switch (mark.kind) {
    case "LINE":
      if (pts.length >= 2) {
        out.push(shape("path", { d: `M${pts.map((q) => q.join(" ")).join(" L")}` }));
        out.push(...arrows(p, pts, pts[1], pts[pts.length - 2], scale));
      }
      break;
    case "RECTANGLE":
      if (p.width !== undefined && p.height !== undefined) {
        const [w, h] = [num(p, "width", 0) * scale, num(p, "height", 0) * scale];
        for (const [x, y] of pts) out.push(shape("rect", { x: x - w / 2, y: y - h / 2, width: w, height: h }));
      } else if (pts.length >= 2) {
        const [[x0, y0], [x1, y1]] = pts;
        out.push(shape("rect", { x: Math.min(x0, x1), y: Math.min(y0, y1), width: Math.abs(x1 - x0), height: Math.abs(y1 - y0) }));
      }
      break;
    case "CIRCLE":
      if (p.radius !== undefined) {
        const r = num(p, "radius", 0) * scale;
        for (const [x, y] of pts) out.push(shape("circle", { cx: x, cy: y, r }));
      } else if (pts.length >= 2) {
        const [[x0, y0], [x1, y1]] = pts;
        out.push(shape("circle", { cx: x0, cy: y0, r: Math.hypot(x1 - x0, y1 - y0) }));
      }
      break;
    case "ELLIPSE":
      if (p.width !== undefined && p.height !== undefined) {
        const [rx, ry] = [num(p, "width", 0) * scale / 2, num(p, "height", 0) * scale / 2];
        for (const [x, y] of pts) out.push(shape("ellipse", { cx: x, cy: y, rx, ry }));
      } else if (pts.length >= 2) {
        const [[x0, y0], [x1, y1]] = pts;
        out.push(shape("ellipse", { cx: (x0 + x1) / 2, cy: (y0 + y1) / 2, rx: Math.abs(x1 - x0) / 2, ry: Math.abs(y1 - y0) / 2 }));
      }
      break;
    case "ARC":
      if (pts.length >= 3) {
        const arc = arcPath(pts[0], pts[1], pts[2]);
        out.push(shape("path", { d: arc.d }));
        out.push(...arrows(p, pts, arc.startFrom, arc.endFrom, scale));
      }
      break;
    case "BEZIER":
      if (pts.length >= 4) {
        let d = `M${pts[0].join(" ")}`;
        for (let i = 1; i + 2 < pts.length; i += 3) d += ` C${pts[i].join(" ")} ${pts[i + 1].join(" ")} ${pts[i + 2].join(" ")}`;
        out.push(shape("path", { d }));
        const differs = (q, tip) => q[0] !== tip[0] || q[1] !== tip[1];
        const start = pts.slice(1).find((q) => differs(q, pts[0])) ?? pts[1];
        const end = pts.slice(0, -1).reverse().find((q) => differs(q, pts[pts.length - 1])) ?? pts[pts.length - 2];
        out.push(...arrows(p, pts, start, end, scale));
      }
      break;
    case "TEXT":
      for (const [x, y] of pts) out.push(textElement(mark.text ?? "", x, y, p, scale));
      break;
  }
  return out;
}

/** A TEXT mark at (x, y) in pixels: its size in scene units, `halign`, `valign` and `rotate` as 9.2 has them. */
function textElement(text, x, y, p, scale) {
  const anchor = { start: "start", middle: "middle", end: "end" }[p.halign] ?? "start";
  const baseline = { baseline: "auto", top: "hanging", middle: "central", bottom: "text-after-edge" }[p.valign] ?? "auto";
  const el = svgElement("text", { x, y, "font-size": num(p, "size", TEXT_SIZE) * scale, "text-anchor": anchor, "dominant-baseline": baseline });
  const turn = num(p, "rotate", 0);
  // (y up in the scene: a turn counter-clockwise is a negative angle in SVG)
  if (turn) el.setAttribute("transform", `rotate(${-turn} ${x} ${y})`);
  el.textContent = text;
  return el;
}

/** The heads `arrow=` asks for, at the first and the last point, pointing from `startFrom` and `endFrom` (9.2). */
function arrows(p, pts, startFrom, endFrom, scale) {
  const ends = { start: ["start"], end: ["end"], both: ["start", "end"] }[p.arrow] ?? [];
  const size = (num(p, "arrowsize", 0) > 0 ? num(p, "arrowsize", 0) : ARROW) * scale;
  return ends.map((end) => {
    const [tip, from] = end === "end" ? [pts[pts.length - 1], endFrom] : [pts[0], startFrom];
    const l = Math.hypot(tip[0] - from[0], tip[1] - from[1]) || 1e-12;
    const [ux, uy] = [(tip[0] - from[0]) / l, (tip[1] - from[1]) / l];
    const [bx, by] = [tip[0] - ux * size, tip[1] - uy * size];
    const w = size * 0.35;
    const head = svgElement("path", { d: `M${tip.join(" ")} L${bx - uy * w} ${by + ux * w} L${bx + uy * w} ${by - ux * w} Z`, class: "head" });
    head.setAttribute("vector-effect", "non-scaling-stroke");
    return head;
  });
}

/**
 * The arc from `a` through `b` to `c`, in pixels: its path, and for its heads a point behind each end along the arc's
 * tangent there. Three points on one line give the straight line from `a` to `c`.
 */
export function arcPath(a, b, c) {
  const d = 2 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
  if (Math.abs(d) < 1e-9) return { d: `M${a.join(" ")} L${c.join(" ")}`, startFrom: c, endFrom: a };
  const sq = (q) => q[0] * q[0] + q[1] * q[1];
  const cx = (sq(a) * (b[1] - c[1]) + sq(b) * (c[1] - a[1]) + sq(c) * (a[1] - b[1])) / d;
  const cy = (sq(a) * (c[0] - b[0]) + sq(b) * (a[0] - c[0]) + sq(c) * (b[0] - a[0])) / d;
  const r = Math.hypot(a[0] - cx, a[1] - cy);
  const turn = (q) => Math.atan2(q[1] - cy, q[0] - cx);
  const along = (from, to) => ((to - from) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI);
  const [t0, t1, t2] = [turn(a), turn(b), turn(c)];
  // the way from a to c that passes b: the way of growing angles (SVG's sweep 1) when b comes before c on it
  const sweep = along(t0, t1) < along(t0, t2) ? 1 : 0;
  const span = sweep ? along(t0, t2) : 2 * Math.PI - along(t0, t2);
  const large = span > Math.PI ? 1 : 0;
  // a point along the tangent at an end: ahead of the start, where the arc goes, and behind the end, where it comes from
  const behind = (q, t, sign) => [q[0] + sign * Math.sin(t) * r, q[1] - sign * Math.cos(t) * r];
  const s = sweep ? 1 : -1;
  return {
    d: `M${a.join(" ")} A${r} ${r} 0 ${large} ${sweep} ${c.join(" ")}`,
    startFrom: behind(a, t0, -s),
    endFrom: behind(c, t2, s),
  };
}
