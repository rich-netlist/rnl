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
  onCommand,
  onToggleGroups,
  isGridShown,
  isUsagesShown,
  isGroupsShown,
  isCurrentsShown,
  isMinimalOn,
}) {
  const toolbar = document.createElement("div");
  toolbar.id = "viewer-toolbar";
  toolbar.className = "canvas-toolbar viewer-toolbar";
  toolbar.setAttribute("role", "group");
  setAttr(toolbar, "aria-label", m("Canvas tools"));

  const items = [
    { id: "fit", label: m("Fit to window (F)"), d: "M6 2H2v4m8-4h4v4M2 10v4h4m8-4v4h-4", action: () => onCommand("fit") },
    { id: "zoom-in", label: m("Zoom in"), d: "M3 8h10M8 3v10", action: () => onCommand("zoom-in") },
    { id: "zoom-out", label: m("Zoom out"), d: "M3 8h10", action: () => onCommand("zoom-out") },
    { id: "grid", label: m("Show grid (G)"), d: "M2 2h12v12H2zM6 2v12M10 2v12M2 6h12M2 10h12", action: () => onCommand("toggle-grid") },
    {
      id: "background",
      label: m("Canvas background"),
      d: "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2z",
      solid: "M8 2a6 6 0 0 0 0 12z",
      action: () => setBackground(isDark() ? "light" : "dark", { persist: true }),
    },
    null,
    {
      id: "usages",
      label: m("Show usages (Ctrl+R)"),
      icon: () => {
        const svg = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
        svg.append(
          svgElement("rect", {
            x: 2, y: 3.5, width: 12, height: 10, rx: 2,
            fill: "none", stroke: "currentColor", "stroke-width": 1.4, "stroke-dasharray": "2.5 2",
          }),
          svgElement("rect", { x: 3.5, y: 1.5, width: 5.5, height: 3, rx: 1, fill: "currentColor" }),
        );
        return svg;
      },
      action: () => onCommand("toggle-usages"),
    },
    {
      id: "groups",
      label: m("Show group frames"),
      icon: () => {
        const svg = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
        svg.append(
          svgElement("rect", {
            x: 1.5, y: 2.5, width: 13, height: 11, rx: 2,
            fill: "none", stroke: "currentColor", "stroke-width": 1.4,
          }),
          svgElement("path", {
            d: "M4 5.5h3v5H4zM9 5.5h3v5H9z",
            fill: "none", stroke: "currentColor", "stroke-width": 1.3, "stroke-linejoin": "round",
          }),
        );
        return svg;
      },
      action: () => onToggleGroups?.(),
    },
    {
      id: "currents",
      label: m("Show current directions (Shift+R)"),
      d: "M1.5 8H14.5",
      solid: "M6 4.5 11.5 8 6 11.5z",
      action: () => onCommand("toggle-currents"),
    },
  ];

  for (const item of items) {
    if (!item) {
      const sep = document.createElement("div");
      sep.className = "toolbar-sep";
      sep.setAttribute("role", "separator");
      sep.setAttribute("aria-orientation", "horizontal");
      toolbar.append(sep);
      continue;
    }
    const button = document.createElement("button");
    button.type = "button";
    button.id = `viewer-${item.id}`;
    setAttr(button, "title", item.label);
    setAttr(button, "aria-label", item.label);
    if (item.icon) {
      button.append(item.icon());
    } else {
      const icon = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
      icon.append(svgElement("path", {
        d: item.d, fill: "none", stroke: "currentColor", "stroke-width": 1.5,
        "stroke-linecap": "round", "stroke-linejoin": "round",
      }));
      if (item.solid) icon.append(svgElement("path", { d: item.solid, fill: "currentColor" }));
      button.append(icon);
    }
    button.addEventListener("click", item.action);
    toolbar.append(button);
  }

  const gridBtn = toolbar.querySelector("#viewer-grid");
  const bgBtn = toolbar.querySelector("#viewer-background");
  const usagesBtn = toolbar.querySelector("#viewer-usages");
  const groupsBtn = toolbar.querySelector("#viewer-groups");
  const currentsBtn = toolbar.querySelector("#viewer-currents");

  const syncGrid = () => gridBtn?.setAttribute("aria-pressed", String(Boolean(isGridShown?.())));
  const syncBg = () => bgBtn?.setAttribute("aria-pressed", String(isDark()));
  const syncOverlays = () => {
    usagesBtn?.setAttribute("aria-pressed", String(Boolean(isUsagesShown?.())));
    groupsBtn?.setAttribute("aria-pressed", String(Boolean(isGroupsShown?.())));
    currentsBtn?.setAttribute("aria-pressed", String(Boolean(isCurrentsShown?.())));
  };
  const syncMinimal = () => {
    toolbar.hidden = Boolean(isMinimalOn?.());
  };

  window.addEventListener("grid-changed", syncGrid);
  window.addEventListener("background-colors", syncBg);
  window.addEventListener("overlays-changed", syncOverlays);
  window.addEventListener("viewer-minimal", syncMinimal);
  syncGrid();
  syncBg();
  syncOverlays();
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
