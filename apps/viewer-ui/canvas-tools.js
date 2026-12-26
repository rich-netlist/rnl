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

function toolbarSeparator() {
  const sep = document.createElement("div");
  sep.className = "toolbar-sep";
  sep.setAttribute("role", "separator");
  sep.setAttribute("aria-orientation", "horizontal");
  return sep;
}

function toolbarButton(prefix, { id, label, d, solid, icon, action }) {
  const button = document.createElement("button");
  button.type = "button";
  button.id = `${prefix}-${id}`;
  setAttr(button, "title", label);
  setAttr(button, "aria-label", label);
  if (icon) {
    button.append(icon());
  } else {
    const svg = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
    svg.append(svgElement("path", {
      d, fill: "none", stroke: "currentColor", "stroke-width": 1.5,
      "stroke-linecap": "round", "stroke-linejoin": "round",
    }));
    if (solid) svg.append(svgElement("path", { d: solid, fill: "currentColor" }));
    button.append(svg);
  }
  button.addEventListener("click", action);
  return button;
}

/**
 * Shared 9-button + separator floating canvas toolbar used by full viewer, web embed, minimal mode,
 * and the ephemeral sidebar panel. Optional `extra` buttons are appended after a second separator.
 */
export function canvasToolbar(prefix, {
  id = null,
  persistBackground = false,
  onCommand = null,
  onToggleGrid = null,
  onToggleUsages = null,
  onToggleGroups = null,
  onToggleCurrents = null,
  onToggleComments = null,
  isGridShown = null,
  isUsagesShown = null,
  isGroupsShown = null,
  isCurrentsShown = null,
  isCommentsShown = null,
  extra = [],
} = {}) {
  const toolbar = document.createElement("div");
  if (id) toolbar.id = id;
  toolbar.className = `canvas-toolbar ${prefix}-toolbar`;
  toolbar.setAttribute("role", "group");
  setAttr(toolbar, "aria-label", m("Canvas tools"));

  const run = (cmd, fallback) => () => (onCommand ? onCommand(cmd) : fallback?.());
  const items = [
    { id: "fit", label: m("Fit to window (F)"), d: "M6 2H2v4m8-4h4v4M2 10v4h4m8-4v4h-4", action: run("fit", fit) },
    { id: "zoom-in", label: m("Zoom in"), d: "M3 8h10M8 3v10", action: run("zoom-in", () => zoomCenter(1.25)) },
    { id: "zoom-out", label: m("Zoom out"), d: "M3 8h10", action: run("zoom-out", () => zoomCenter(0.8)) },
    {
      id: "grid",
      label: m("Show grid (G)"),
      d: "M2 2h12v12H2zM6 2v12M10 2v12M2 6h12M2 10h12",
      action: () => (onToggleGrid ? onToggleGrid() : onCommand?.("toggle-grid")),
    },
    {
      id: "background",
      label: m("Canvas background"),
      d: "M8 2a6 6 0 1 1 0 12A6 6 0 0 1 8 2z",
      solid: "M8 2a6 6 0 0 0 0 12z",
      action: () => setBackground(isDark() ? "light" : "dark", { persist: persistBackground }),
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
      action: () => (onToggleUsages ? onToggleUsages() : onCommand?.("toggle-usages")),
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
      action: () => (onToggleCurrents ? onToggleCurrents() : onCommand?.("toggle-currents")),
    },
    {
      id: "comments",
      label: m("Show comments"),
      icon: () => {
        const svg = svgElement("svg", { viewBox: "0 0 16 16", "aria-hidden": "true" });
        svg.append(
          svgElement("path", {
            d: "M2.5 2.5h11a1.5 1.5 0 0 1 1.5 1.5v6.5a1.5 1.5 0 0 1-1.5 1.5H7.2L4 14.2V12H2.5A1.5 1.5 0 0 1 1 10.5V4a1.5 1.5 0 0 1 1.5-1.5z",
            fill: "none", stroke: "currentColor", "stroke-width": 1.4,
            "stroke-linecap": "round", "stroke-linejoin": "round",
          }),
          svgElement("path", {
            d: "M4.5 6h7M4.5 8.8h4.5",
            fill: "none", stroke: "currentColor", "stroke-width": 1.4,
            "stroke-linecap": "round",
          }),
        );
        return svg;
      },
      action: () => (onToggleComments ? onToggleComments() : onCommand?.("toggle-comment-marks")),
    },
  ];

  for (const item of items) {
    toolbar.append(item ? toolbarButton(prefix, item) : toolbarSeparator());
  }
  if (extra.length) {
    toolbar.append(toolbarSeparator());
    for (const [btnId, label, drawing, action, solid] of extra) {
      toolbar.append(toolbarButton(prefix, { id: btnId, label, d: drawing, solid, action }));
    }
  }

  const gridBtn = toolbar.querySelector(`#${prefix}-grid`);
  const bgBtn = toolbar.querySelector(`#${prefix}-background`);
  const usagesBtn = toolbar.querySelector(`#${prefix}-usages`);
  const groupsBtn = toolbar.querySelector(`#${prefix}-groups`);
  const currentsBtn = toolbar.querySelector(`#${prefix}-currents`);
  const commentsBtn = toolbar.querySelector(`#${prefix}-comments`);

  const syncGrid = () => gridBtn?.setAttribute("aria-pressed", String(Boolean(isGridShown?.())));
  const syncBg = () => bgBtn?.setAttribute("aria-pressed", String(isDark()));
  const syncOverlays = () => {
    usagesBtn?.setAttribute("aria-pressed", String(Boolean(isUsagesShown?.())));
    groupsBtn?.setAttribute("aria-pressed", String(Boolean(isGroupsShown?.())));
    currentsBtn?.setAttribute("aria-pressed", String(Boolean(isCurrentsShown?.())));
  };
  const syncComments = () => commentsBtn?.setAttribute("aria-pressed", String(Boolean(isCommentsShown?.())));

  window.addEventListener("grid-changed", syncGrid);
  window.addEventListener("background-colors", syncBg);
  window.addEventListener("overlays-changed", syncOverlays);
  window.addEventListener("comments-changed", syncComments);
  syncGrid();
  syncBg();
  syncOverlays();
  syncComments();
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
  onToggleComments,
  isGridShown,
  isUsagesShown,
  isGroupsShown,
  isCurrentsShown,
  isCommentsShown,
  isMinimalOn,
}) {
  const toolbar = canvasToolbar("viewer", {
    id: "viewer-toolbar",
    persistBackground: true,
    onCommand,
    onToggleGroups,
    onToggleComments,
    isGridShown,
    isUsagesShown,
    isGroupsShown,
    isCurrentsShown,
    isCommentsShown,
  });
  const syncMinimal = () => {
    toolbar.hidden = Boolean(isMinimalOn?.());
  };
  window.addEventListener("viewer-minimal", syncMinimal);
  syncMinimal();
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
