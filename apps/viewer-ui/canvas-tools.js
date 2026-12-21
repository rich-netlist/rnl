// The floating drawing controls used by the web embed and the full viewer's minimal mode.
import { isDark, setBackground } from "./background.js";
import { fit, zoomCenter } from "./drawing.js";
import { hideTip } from "./hover.js";
import { m, setAttr } from "./i18n.js";
import { current, doc, path } from "./state.js";
import { backTo } from "./subcircuits.js";
import { span, svgElement } from "./util.js";

export function stopCanvasGestures(...controls) {
  for (const control of controls) {
    for (const type of ["pointerdown", "dblclick", "wheel"]) {
      control.addEventListener(type, (event) => event.stopPropagation());
    }
    control.addEventListener("pointermove", (event) => {
      event.stopPropagation();
      hideTip();
    });
  }
}

export function canvasToolbar(prefix, { persistBackground, extra = [] }) {
  const toolbar = document.createElement("div");
  toolbar.className = `canvas-toolbar ${prefix}-toolbar`;
  toolbar.setAttribute("role", "group");
  setAttr(toolbar, "aria-label", m("Canvas tools"));
  const buttons = [
    ["fit", m("Fit to window"), "M6 2H2v4m8-4h4v4M2 10v4h4m8-4v4h-4", fit],
    ["zoom-in", m("Zoom in"), "M3 8h10M8 3v10", () => zoomCenter(1.25)],
    ["zoom-out", m("Zoom out"), "M3 8h10", () => zoomCenter(0.8)],
    ["background", m("Switch between white and black background"), "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2z",
      () => setBackground(isDark() ? "light" : "dark", { persist: persistBackground }), "M8 2a6 6 0 0 0 0 12z"],
    ...extra,
  ];
  for (const [id, label, drawing, action, solid] of buttons) {
    const button = document.createElement("button");
    button.type = "button";
    button.id = `${prefix}-${id}`;
    setAttr(button, "title", label);
    setAttr(button, "aria-label", label);
    const icon = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
    icon.append(svgElement("path", { d: drawing, fill: "none", stroke: "currentColor", "stroke-width": 1.5,
      "stroke-linecap": "round", "stroke-linejoin": "round" }));
    if (solid) icon.append(svgElement("path", { d: solid, fill: "currentColor" }));
    button.append(icon);
    button.addEventListener("click", action);
    toolbar.append(button);
  }
  const background = toolbar.querySelector(`#${prefix}-background`);
  const pressed = () => background.setAttribute("aria-pressed", String(isDark()));
  window.addEventListener("background-colors", pressed);
  pressed();
  stopCanvasGestures(toolbar);
  return toolbar;
}

/**
 * Mount the full-viewer top-right vertical quick-action toolbar inside `#canvas`.
 * Automatically hides itself while Minimal mode is active so only one `.canvas-toolbar` is visible.
 */
export function viewerToolbar({
  hasSolve = false,
  hasMinimal = true,
  onCommand,
  isGridShown,
  isMinimalOn,
  isSolveEnabled,
}) {
  const toolbar = document.createElement("div");
  toolbar.id = "viewer-toolbar";
  toolbar.className = "canvas-toolbar viewer-toolbar";
  toolbar.setAttribute("role", "group");
  setAttr(toolbar, "aria-label", m("Canvas tools"));

  const items = [
    ["fit", m("Fit to window (F)"), "M6 2H2v4m8-4h4v4M2 10v4h4m8-4v4h-4", () => onCommand("fit")],
    ["zoom-in", m("Zoom in"), "M3 8h10M8 3v10", () => onCommand("zoom-in")],
    ["zoom-out", m("Zoom out"), "M3 8h10", () => onCommand("zoom-out")],
    ["grid", m("Show grid (G)"), "M2 2h12v12H2zM6 2v12M10 2v12M2 6h12M2 10h12", () => onCommand("toggle-grid")],
    ["background", m("Canvas background"), "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2z",
      () => setBackground(isDark() ? "light" : "dark", { persist: true }), "M8 2a6 6 0 0 0 0 12z"],
    ...(hasSolve ? [["solve", m("Solve (F9)"), "M9 1 3 9h4l-1 6 7-9H9z", () => onCommand("solve")]] : []),
    ...(hasMinimal ? [["minimal", m("Minimal mode (M)"), "M2 3h12v10H2zM2 6h12", () => onCommand("toggle-minimal")]] : []),
  ];

  for (const [id, label, drawing, action, solid] of items) {
    const button = document.createElement("button");
    button.type = "button";
    button.id = `viewer-${id}`;
    setAttr(button, "title", label);
    setAttr(button, "aria-label", label);
    const icon = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
    icon.append(svgElement("path", {
      d: drawing, fill: "none", stroke: "currentColor", "stroke-width": 1.5,
      "stroke-linecap": "round", "stroke-linejoin": "round",
    }));
    if (solid) icon.append(svgElement("path", { d: solid, fill: "currentColor" }));
    button.append(icon);
    button.addEventListener("click", action);
    toolbar.append(button);
  }

  const gridBtn = toolbar.querySelector("#viewer-grid");
  const bgBtn = toolbar.querySelector("#viewer-background");
  const solveBtn = toolbar.querySelector("#viewer-solve");
  const minBtn = toolbar.querySelector("#viewer-minimal");

  const syncGrid = () => gridBtn?.setAttribute("aria-pressed", String(Boolean(isGridShown?.())));
  const syncBg = () => bgBtn?.setAttribute("aria-pressed", String(isDark()));
  const syncSolve = () => { if (solveBtn && isSolveEnabled) solveBtn.disabled = !isSolveEnabled(); };
  const syncMinimal = () => {
    const min = Boolean(isMinimalOn?.());
    toolbar.hidden = min;
    minBtn?.setAttribute("aria-pressed", String(min));
  };

  window.addEventListener("grid-changed", syncGrid);
  window.addEventListener("background-colors", syncBg);
  window.addEventListener("viewer-level", syncSolve);
  window.addEventListener("viewer-minimal", syncMinimal);
  syncGrid();
  syncBg();
  syncSolve();
  syncMinimal();
  stopCanvasGestures(toolbar);
  return toolbar;
}

export function canvasPath(prefix) {
  const crumbs = document.createElement("nav");
  crumbs.id = `${prefix}-path`;
  crumbs.className = "canvas-path";
  crumbs.hidden = true;
  setAttr(crumbs, "aria-label", m("Hierarchy path"));
  stopCanvasGestures(crumbs);
  return crumbs;
}

export function paintCanvasPath(crumbs, { showRoot = false } = {}) {
  crumbs.replaceChildren();
  // Uncalled subcircuits can be roots of their own. Keep their level name visible in an embed.
  crumbs.hidden = !doc || path.length === 0 || (!showRoot && current === 0 && path.length < 2);
  if (!doc) return;
  path.forEach(({ title }, index) => {
    if (index) crumbs.append(span(`${crumbs.id.replace(/-path$/, "")}-separator`, "›"));
    const item = document.createElement(index === path.length - 1 ? "span" : "button");
    item.textContent = title;
    if (item instanceof HTMLButtonElement) {
      item.type = "button";
      setAttr(item, "title", m`Back to ${title}`);
      item.addEventListener("click", (event) => backTo(index, { newWindow: event.shiftKey }));
    } else item.setAttribute("aria-current", "location");
    crumbs.append(item);
  });
}
