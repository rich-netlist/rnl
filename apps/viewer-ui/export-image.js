import { m } from "./i18n.js";
// File > Export Image > Export SVG / Export PNG: the whole of the level shown, as the core draws it
// with the overlays (rnl_view::overlays::svg), not the part in view. Usages, current directions and
// flylines are drawn as the page shows them, on or off, and so are the net names, each usage shown in its colour; the selection, the
// hover and the grid are not. The background is opaque, light or dark as the page's. The fonts the
// page draws the texts with go into the image, so that a PNG, which the page makes from the SVG,
// has the texts of the SVG and of the drawing on screen.
import { darkColour, isDark } from "./background.js";
import { commentMarksShown } from "./comment-marks.js";
import { COMMENT_LAYERS, layerVisible, threadStatus } from "./comments.js";
import { inform, modal } from "./dialog.js";
import { changes } from "./edits.js";
import { note } from "./editor.js";
import { currentSource, isLoading } from "./open.js";
import { previewExport } from "./solve.js";
import { shell } from "./shell.js";
import { FRAME_STEP, frameSteps, TITLE_ROW, titleRows } from "./frame-layout.js";
import { current, doc } from "./state.js";
import { overlayChoices } from "./usages.js";
import { flylinesShown } from "./flylines.js";
import { addNetLabels, netLabelsShown } from "./net-labels.js";

/** Advertises comment-overlay and context-crop export support to commands.js. */
export const supportsCommentExport = true;

/** A PNG is drawn at twice the SVG's size, and no side longer than this many pixels. */
export const PNG_SCALE = 2;
const PNG_MAX_SIDE = 16384;
const PNG_MAX_PIXELS = 256 * 1024 * 1024;
let busy = false;

/** The default name of the image: the file's name without its extension, and the level's. */
function imageName(kind) {
  const level = doc.levels[current];
  const stem = (doc.name || "drawing").split("/").pop().replace(/\.[^.]*$/, "");
  const name = level.kind === "file" ? stem : `${stem}-${level.title}`;
  return `${name.replace(/[\\/:*?"<>|\u0000-\u001f]+/g, "_")}.${kind}`;
}

/** The overlays to ask the core for: all usages, of which the page then keeps those it shows. */
function overlayOptions(choices) {
  return { usages: choices.frames ? "all" : "none", currents: choices.currents, roles: false };
}

/**
 * Set the frames of the usages shown out as the page does (frame-layout.js): the frames that hold others go out, a step
 * for each, and the titles that would lie on one another go down a row. The core draws every frame at its extent; the
 * image takes in the frames that have gone out, which the core's size did not (unless cropped to a comment context).
 */
function setOut(svg, choices, { expand = true } = {}) {
  const shown = doc.levels[current].usages.filter((u) => u.frame?.bounds && choices.each.get(u.object)?.visible);
  const steps = frameSteps(shown.filter((u) => !u.frame.local));
  const place = (el, x0, y0, x1, y1) => { if (el) Object.entries({ x: x0, y: y0, width: x1 - x0, height: y1 - y0 }).forEach(([k, v]) => el.setAttribute(k, String(v))); };
  const titles = [];
  const extent = [];
  for (const u of shown) {
    const pad = (steps.get(u.object) ?? 0) * FRAME_STEP;
    const [x0, y0, x1, y1] = u.frame.bounds;
    const frame = svg.querySelector(`g.usage-frame[data-usage="${u.object}"]`);
    if (!frame) continue;
    place(frame.querySelector(":scope > rect"), x0 - pad, y0 - pad, x1 + pad, y1 + pad);
    place(svg.querySelector(`rect.usage-fill[data-usage="${u.object}"]`), x0 - pad, y0 - pad, x1 + pad, y1 + pad);
    extent.push([x0 - pad, y0 - pad, x1 + pad, y1 + pad]);
    // (the core leaves the title out of a frame it does not fit)
    const title = frame.querySelector(":scope > .usage-title");
    if (title) titles.push({ key: title, x: u.frame.title[0] - pad, y: u.frame.title[1] - pad, width: u.frame.title_width, first: pad, pad });
  }
  const rows = titleRows(titles);
  for (const t of titles) {
    const row = rows.get(t.key);
    // the badge is drawn at the core's place for the title; it is moved from there
    const text = t.key.querySelector("text");
    const dx = t.x - Number(text.getAttribute("x"));
    const dy = t.y + row * TITLE_ROW - Number(text.getAttribute("y"));
    if (dx || dy) t.key.setAttribute("transform", `translate(${dx} ${dy})`);
    extent.push([t.x - 4, t.y + row * TITLE_ROW - 9, t.x + t.width + 4, t.y + row * TITLE_ROW + 9]);
  }
  if (!expand) return;
  // the image is as large as the frames that went out need
  const [vx, vy, vw, vh] = (svg.getAttribute("viewBox") || "").split(/\s+/).map(Number);
  if (![vx, vy, vw, vh].every(Number.isFinite) || !extent.length) return;
  const x0 = Math.min(vx, ...extent.map((e) => e[0])), y0 = Math.min(vy, ...extent.map((e) => e[1]));
  const x1 = Math.max(vx + vw, ...extent.map((e) => e[2])), y1 = Math.max(vy + vh, ...extent.map((e) => e[3]));
  if (x0 === vx && y0 === vy && x1 === vx + vw && y1 === vy + vh) return;
  svg.setAttribute("viewBox", `${x0} ${y0} ${x1 - x0} ${y1 - y0}`);
  svg.setAttribute("width", String(Math.round(x1 - x0)));
  svg.setAttribute("height", String(Math.round(y1 - y0)));
  place(svg.querySelector("rect.backdrop"), x0, y0, x1, y1);
}

function drawingPaper(dark) {
  const raw = getComputedStyle(document.body).getPropertyValue("--drawing-background").trim();
  if (/^#(?:[0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(raw)) return raw;
  return dark ? "#18181c" : "#ffffff";
}

/** Keep the usages the page shows, each in its colour; colour the drawing as on a dark background. */
function asShown(svg, choices, { crop = false } = {}) {
  for (const el of svg.querySelectorAll("[data-usage]")) {
    const choice = choices.each.get(Number(el.getAttribute("data-usage")));
    if (!choice?.visible) { el.remove(); continue; }
    if (el.classList.contains("usage-fill")) el.setAttribute("fill", choice.color);
    for (const rect of el.querySelectorAll(":scope > rect[stroke]")) rect.setAttribute("stroke", choice.color);
    for (const text of el.querySelectorAll("text")) text.setAttribute("fill", choice.color);
  }
  setOut(svg, choices, { expand: !crop });
  if (!flylinesShown()) for (const el of svg.querySelectorAll("g.flyline")) el.remove();
  const dark = isDark();
  if (dark) {
    for (const el of svg.querySelectorAll("[stroke], [fill]")) {
      if (el.closest(".usage-overlays, .usage-underlays, .current-overlays, .comment-marks")) continue;
      for (const attr of ["stroke", "fill"]) {
        const colour = el.getAttribute(attr);
        if (colour) el.setAttribute(attr, darkColour(colour === "white" ? "#ffffff" : colour === "black" ? "#000000" : colour));
      }
    }
  }
  // the net names the page shows, over the drawing and under comments/currents, in the image's pixels
  if (netLabelsShown()) addNetLabels(svg, doc, doc.levels[current], dark);
  // the paper: the page's drawing background, opaque
  const paper = drawingPaper(dark);
  const backdrop = svg.querySelector("rect.backdrop");
  if (backdrop) backdrop.setAttribute("fill", paper);
  else {
    const rect = document.createElementNS("http://www.w3.org/2000/svg", "rect");
    const [x, y, w, h] = (svg.getAttribute("viewBox") || "0 0 0 0").split(/\s+/);
    Object.entries({ class: "backdrop", x, y, width: w, height: h, fill: paper }).forEach(([k, v]) => rect.setAttribute(k, v));
    svg.insertBefore(rect, svg.firstChild);
  }
}

/** Whether a CSS unicode-range takes any of the characters `codes`. */
function inRange(codes, range) {
  const spans = range.split(",").map((part) => {
    const [from, to] = part.trim().replace(/^U\+/i, "").split("-");
    if (from.includes("?")) return [parseInt(from.replace(/\?/g, "0"), 16), parseInt(from.replace(/\?/g, "F"), 16)];
    return [parseInt(from, 16), parseInt(to ?? from, 16)];
  });
  return [...codes].some((c) => spans.some(([a, b]) => c >= a && c <= b));
}

function base64(bytes) {
  let text = "";
  for (let k = 0; k < bytes.length; k += 0x8000) text += String.fromCharCode(...bytes.subarray(k, k + 0x8000));
  return btoa(text);
}

/**
 * The page's @font-face rules for the families the drawing names, those whose ranges its texts use,
 * with their fonts as data, so that the image draws its texts as the page does wherever it is shown.
 * None when the page has no fonts of its own: then the image, like the page, uses the system's.
 */
async function embeddedFonts(svg) {
  const families = new Set();
  // the core names the drawing's fonts on the <svg> itself, the overlays' on their texts
  for (const el of [svg, ...svg.querySelectorAll("[font-family]")]) {
    if (!el.hasAttribute("font-family")) continue;
    for (const f of el.getAttribute("font-family").split(",")) families.add(f.trim().replace(/^["']|["']$/g, ""));
  }
  const codes = new Set();
  for (const text of svg.querySelectorAll("text, tspan")) for (const c of text.textContent) codes.add(c.codePointAt(0));
  const rules = [];
  for (const sheet of document.styleSheets) {
    let list;
    try { list = sheet.cssRules; } catch { continue; }
    for (const rule of list) if (rule instanceof CSSFontFaceRule) rules.push({ rule, base: sheet.href || location.href });
  }
  let css = "";
  for (const { rule, base } of rules) {
    const family = rule.style.getPropertyValue("font-family").replace(/["']/g, "").trim();
    if (!families.has(family)) continue;
    const range = rule.style.getPropertyValue("unicode-range");
    if (range && !inRange(codes, range)) continue;
    const src = /url\(\s*["']?([^"')]+)["']?\s*\)/.exec(rule.style.getPropertyValue("src"))?.[1];
    if (!src) continue;
    const response = await fetch(new URL(src, base));
    if (!response.ok) continue;
    const type = response.headers.get("content-type")?.split(";")[0] || "font/woff2";
    const data = `data:${type};base64,${base64(new Uint8Array(await response.arrayBuffer()))}`;
    css += `@font-face{font-family:"${family}";src:url(${data});font-weight:${rule.style.getPropertyValue("font-weight") || "normal"};`
      + `font-style:${rule.style.getPropertyValue("font-style") || "normal"};${range ? `unicode-range:${range};` : ""}}\n`;
  }
  if (!css) return;
  const style = document.createElementNS("http://www.w3.org/2000/svg", "style");
  style.textContent = css;
  svg.insertBefore(style, svg.firstChild);
}

/** Core comment overlay options aligned with the viewer's theme, status filter and hidden layers. */
function commentExportOptions(opts) {
  const dark = isDark();
  const request = {
    dark,
    paper: drawingPaper(dark),
    recolor_base: false,
    ...(opts.crop !== undefined ? { crop: opts.crop } : {}),
  };
  if (opts.thread !== undefined) {
    request.id = opts.thread;
    request.status = "all";
    if (opts.layer !== undefined) request.layer = opts.layer;
  } else if (opts.layer !== undefined) {
    request.layer = opts.layer;
  } else {
    request.status = threadStatus();
    const hidden = COMMENT_LAYERS.filter((l) => !layerVisible(l));
    if (hidden.length) request.hidden_layers = hidden;
  }
  return request;
}

/** The SVG of the level shown, as the page shows it, with unified core comment overlays when enabled. */
async function levelSvg(comments, { crop = false } = {}) {
  const choices = overlayChoices();
  const level = doc.levels[current];
  const preview = previewExport();
  const text = await shell.exportSvg({
    doc, level: current, title: level.title, overlays: overlayOptions(choices),
    ...(comments ? { comments } : {}),
    // the texts applied to the Document shown, and whether it is a solve's preview, which is not what the texts draw
    source: currentSource(), edits: changes(true),
    preview: preview !== null,
    ...(preview ? { previewFile: preview.file } : {}),
    ...(preview?.written ? { previewFiles: preview.written } : {}),
  });
  const parsed = new DOMParser().parseFromString(text, "image/svg+xml");
  const svg = parsed.documentElement;
  if (svg.nodeName !== "svg") throw new Error(m("No drawing is available for this level."));
  asShown(svg, choices, { crop });
  await embeddedFonts(svg);
  return svg;
}

/** The PNG of `svg`, drawn by the browser at PNG_SCALE times its size. */
async function rasterize(svg) {
  const width = Number.parseFloat(svg.getAttribute("width")) || Number.parseFloat(svg.getAttribute("viewBox")?.split(/\s+/)[2]);
  const height = Number.parseFloat(svg.getAttribute("height")) || Number.parseFloat(svg.getAttribute("viewBox")?.split(/\s+/)[3]);
  if (!(width > 0 && height > 0)) throw new Error(m("The drawing has no size."));
  const scale = Math.min(PNG_SCALE, PNG_MAX_SIDE / width, PNG_MAX_SIDE / height, Math.sqrt(PNG_MAX_PIXELS / (width * height)));
  svg.setAttribute("width", String(width));
  svg.setAttribute("height", String(height));
  const url = URL.createObjectURL(new Blob([new XMLSerializer().serializeToString(svg)], { type: "image/svg+xml" }));
  try {
    const image = new Image();
    image.src = url;
    await image.decode();
    const canvas = document.createElement("canvas");
    canvas.width = Math.max(1, Math.round(width * scale));
    canvas.height = Math.max(1, Math.round(height * scale));
    canvas.getContext("2d").drawImage(image, 0, 0, canvas.width, canvas.height);
    const blob = await new Promise((resolve) => canvas.toBlob(resolve, "image/png"));
    if (!blob) throw new Error(m("The browser could not make the PNG."));
    return blob;
  } finally {
    URL.revokeObjectURL(url);
  }
}

/** Wait for an active open or background constraints rebuild to settle before exporting. */
async function waitUntilLoaded() {
  while (isLoading()) {
    await new Promise((resolve) => {
      const done = () => {
        if (isLoading()) return;
        window.removeEventListener("open-finished", done);
        observer.disconnect();
        resolve();
      };
      const observer = new MutationObserver(done);
      observer.observe(document.body, { attributes: true, attributeFilter: ["class"] });
      window.addEventListener("open-finished", done);
      done();
    });
  }
}

/** File > Export Image > Export SVG (`kind` "svg") or Export PNG ("png"). */
export async function exportImage(kind, options = {}) {
  const opts = options && typeof options === "object" ? options : {};
  const programmatic = opts.programmatic === true;
  const explicitOn = Boolean(opts.comments === true || opts.thread !== undefined || opts.layer !== undefined || opts.crop !== undefined);
  if (opts.thread === "" || opts.layer === ""
      || (opts.crop !== undefined && (opts.crop !== "context" || !opts.thread))
      || (opts.comments === false && (opts.thread !== undefined || opts.layer !== undefined || opts.crop !== undefined))) {
    throw new Error("Use a comment thread for a context crop and enable comment overlays.");
  }
  if (!shell.exportSvg || !shell.saveImage || busy || modal()) return;
  const title = kind === "png" ? m("Export PNG") : m("Export SVG");
  busy = true;
  try {
    if (isLoading()) await waitUntilLoaded();
    if (modal()) return;
    if (!doc || !doc.levels[current]?.svg) {
      if (programmatic) throw new Error(m("Open a netlist first."));
      await inform({ title, paragraphs: [m("Open a netlist first.")] });
      return;
    }
    const level = doc.levels[current];
    const includeComments = opts.comments === false
      ? false
      : explicitOn || (commentMarksShown() && (level.comments?.length ?? 0) > 0);
    const comments = includeComments ? commentExportOptions(opts) : null;
    note(m("Drawing the image…"), 0);
    const name = imageName(kind);
    const svg = await levelSvg(comments, { crop: opts.crop === "context" });
    const blob = kind === "png" ? await rasterize(svg)
      : new Blob([`<?xml version="1.0" encoding="UTF-8"?>\n${new XMLSerializer().serializeToString(svg)}\n`], { type: "image/svg+xml" });
    const saved = await shell.saveImage(name, blob, kind);
    note(saved ? m`Exported ${saved}.` : "");
  } catch (error) {
    note("");
    if (programmatic) throw error;
    await inform({ title, paragraphs: [m`Could not export the image: ${error.message || error}`] });
  } finally {
    busy = false;
  }
}
