// The dual side panels and their parts: left and right docks, drag/button panel relocation,
// collapsed edge rails, width budgets, and persisted split sizes.

import { setCheck, setEnabled } from "./commands.js";
import {
  ALL_PANES, DEFAULT_DOCKS, DRAWING_MIN, NARROW_DUAL_WIDTH, RAIL_WIDTH, SIDEBAR_MIN, SPLITTER_WIDTH,
  dockWidths, normalizeDocks, relocatePane,
} from "./dock-layout.js";
import { showSelection } from "./drawing.js";
import { updateHierarchy } from "./hierarchy.js";
import { m, setAttr, tr } from "./i18n.js";
import { renderComments } from "./comments-panel.js";
import { selected } from "./state.js";
import { renderSymbol } from "./symbol.js";
import { paintSourceSelection, revealPending, refreshSource, updateSourceFilters } from "./text.js";
import { showUnplaced } from "./unplaced.js";
import { renderUsages } from "./usages.js";
import { $, clamp, load, save } from "./util.js";

const app = $("app");
const sidebar = $("sidebar");
const sidebarRight = $("sidebar-right");
const tabsLeft = $("tabs-left");
const tabsRight = $("tabs-right");
const railLeft = $("rail-left");
const railRight = $("rail-right");
const moveLeftBtn = $("move-left-pane");
const moveRightBtn = $("move-right-pane");
const dockGhost = $("dock-ghost");
const dockTarget = $("dock-target");
const netlistPane = $("pane-netlist");
const hierarchyPane = $("pane-hierarchy");

/**
 * Default left side panel width when none was saved: proportional in dual-dock wide layouts so the
 * drawing keeps nearly half the window, and capped at 45 % of narrower single-dock windows.
 */
export const defaultSidebarWidth = () => {
  const ratio = window.innerWidth > NARROW_DUAL_WIDTH ? 0.28 : 0.45;
  return Math.max(SIDEBAR_MIN, Math.min(420, Math.round(window.innerWidth * ratio)));
};
/** Default right side panel width when none was saved: 23 % of the window, capped at 320 px. */
export const defaultRightSidebarWidth = () => Math.max(SIDEBAR_MIN, Math.min(320, Math.round(window.innerWidth * 0.23)));

// a phone, narrow, or a touch screen's low, as style.css says (a low window of a mouse keeps its
// side panel): the drawing and the side panel are two pages of the screen, and the bar at the bottom
// switches them; the side panel shown is the panel's page
export const phone = matchMedia("(max-width: 599px), (pointer: coarse) and (max-height: 499px)");
// upright and narrow, and no phone (a tablet held upright, a narrow window): the side panel is under
// the drawing, its handle sets its height
const uprightScreen = matchMedia("(max-width: 1023px) and (max-aspect-ratio: 4/5)");
// an embedded viewer keeps its one canvas, whatever its size
const embedded = () => document.body.classList.contains("embed");
export const upright = { get matches() { return !embedded() && uprightScreen.matches && !phone.matches; } };
const onPhone = () => !embedded() && phone.matches;
const singleDockMode = () => onPhone() || upright.matches;
const narrowDual = () => window.innerWidth <= NARROW_DUAL_WIDTH;
// a phone lying down: its netlist pane is too low for the problems as well, which start folded to
// their heading there, a tap away; that fold is not kept as the user's choice
export const lowPhone = matchMedia("(pointer: coarse) and (max-height: 499px)");
const CANVAS_MIN = 80; // the drawing keeps a strip of this many pixels above the side panel
const HANDLE = 24; // the handle between them
const PROBLEMS_MIN = 60;
const PROBLEMS_LEAST = 24; // a pane too short for both keeps the netlist, and a row of the problems
const SOURCE_MIN = 120;
const INDEX_MIN = 120;
const TREE_MIN = 100;

let docks = { left: DEFAULT_DOCKS.left.slice(), right: DEFAULT_DOCKS.right.slice() };
let active = { left: "netlist", right: "symbol" };
let expanded = { left: true, right: window.innerWidth > NARROW_DUAL_WIDTH };
let lastExpandedSide = "left";
let wantedWidth = { left: defaultSidebarWidth(), right: defaultRightSidebarWidth() };
let problemsWanted = 180;
let justDraggedTab = false;
let panelsReady = false;

const sideEl = (side) => (side === "left" ? sidebar : sidebarRight);
const tabsEl = (side) => (side === "left" ? tabsLeft : tabsRight);
const railEl = (side) => (side === "left" ? railLeft : railRight);
const paneEl = (name) => $(`pane-${name}`);
const tabEl = (name) => $(`tab-${name}`);
const tabAvailable = (name) => ALL_PANES.includes(name) && (name !== "solve" || !$("tab-solve").hidden);

function availableTabs(side) {
  if (singleDockMode()) return side === "left" ? ALL_PANES.filter(tabAvailable) : [];
  return docks[side].filter(tabAvailable);
}

/** Which dock side ("left" or "right") currently owns `name`. */
export function ownerSide(name) {
  if (singleDockMode()) return "left";
  return docks.left.includes(name) ? "left" : "right";
}

/** Snapshot of current dual-dock state for tests and diagnostics. */
export function dockState() {
  return {
    docks: { left: docks.left.slice(), right: docks.right.slice() },
    selected: { ...active },
    expanded: { left: expanded.left, right: singleDockMode() ? false : expanded.right },
  };
}

/** Whether any side panel is currently expanded. */
export function anySidebarOpen() {
  return expanded.left || (!singleDockMode() && expanded.right);
}

/** Whether `name`'s pane is currently visible on screen. */
export function isPaneVisible(name) {
  if (embedded() || app.classList.contains("minimal") || !tabAvailable(name)) return false;
  const side = ownerSide(name);
  const open = side === "left" ? expanded.left : (!singleDockMode() && expanded.right);
  return open && active[side] === name && !paneEl(name).hidden;
}

function appendInOrder(parent, nodes) {
  let cursor = parent.firstElementChild;
  for (const node of nodes) {
    if (node.parentElement !== parent || node !== cursor) {
      parent.insertBefore(node, cursor);
    } else {
      cursor = cursor.nextElementSibling;
    }
  }
}

function syncRailLabels() {
  for (const side of ["left", "right"]) {
    const rail = railEl(side);
    const empty = availableTabs(side).length === 0;
    rail.classList.toggle("is-empty", empty);
    rail.setAttribute("aria-disabled", String(empty));
    const tipText = empty
      ? m("Drag tab here")
      : side === "left"
        ? m("Show left side panel (Ctrl+B)")
        : m("Show right side panel (Ctrl+Shift+B)");
    setAttr(rail, "title", tipText);
    setAttr(rail, "aria-label", tipText);
  }
  setAttr(moveLeftBtn, "title", m("Move active panel to the right"));
  setAttr(moveLeftBtn, "aria-label", m("Move active panel to the right"));
  setAttr(moveRightBtn, "title", m("Move active panel to the left"));
  setAttr(moveRightBtn, "aria-label", m("Move active panel to the left"));
  setAttr($("hide-sidebar-right"), "title", m("Hide the right side panel (Ctrl+Shift+B)"));
  setAttr($("hide-sidebar-right"), "aria-label", m("Hide the right side panel"));
}

// All entry points (tabs, shortcuts, restore and menu) publish the same visible-pane state.
function syncPanelCommands() {
  if (!panelsReady) return;
  for (const name of ALL_PANES) {
    setCheck(`panel-${name}`, isPaneVisible(name));
  }
  setCheck("toggle-netlist", expanded.left);
  setCheck("toggle-right-sidebar", !singleDockMode() && expanded.right);
  setEnabled("panel-hide", anySidebarOpen());
}

/** Mark the page a phone shows, "drawing" or "panel", on the app and in the bar that switches them. */
function showPage() {
  const page = !onPhone() ? null : !expanded.left ? "drawing" : "panel";
  if (page) app.dataset.page = page;
  else delete app.dataset.page;
  $("page-drawing").setAttribute("aria-selected", String(page === "drawing"));
  $("page-panel").setAttribute("aria-selected", String(page === "panel"));
}

function applyDockWidths() {
  if (singleDockMode() || embedded()) return [0, 0];
  const [leftW, rightW] = dockWidths(window.innerWidth, wantedWidth.left, wantedWidth.right, {
    leftOpen: expanded.left,
    rightOpen: expanded.right,
    leftRail: !expanded.left,
    rightRail: !expanded.right,
  });
  if (expanded.left && leftW > 0) document.documentElement.style.setProperty("--sidebar-w", `${leftW}px`);
  if (expanded.right && rightW > 0) document.documentElement.style.setProperty("--sidebar-right-w", `${rightW}px`);
  return [leftW, rightW];
}

function notifyPaneShown(view) {
  if (view === "netlist") {
    setProblemsHeight(load("problems-height", 180));
    refreshSource();
    revealPending();
  } else if (view === "hierarchy") {
    setIndexHeight(load("index-height", 260));
    updateHierarchy();
  } else if (view === "unplaced") {
    showUnplaced();
  } else if (view === "files") {
    window.dispatchEvent(new Event("library-shown"));
  } else if (view === "symbol") {
    renderSymbol();
  } else if (view === "usages") {
    renderUsages();
  } else if (view === "solve") {
    window.dispatchEvent(new Event("solve-shown"));
  } else if (view === "comments") {
    renderComments();
  }
}

function renderDocks() {
  if (embedded()) return;
  if (singleDockMode()) {
    const avail = availableTabs("left");
    if (!avail.includes(active.left)) {
      active.left = avail.includes("netlist") ? "netlist" : (avail[0] ?? null);
    }
    appendInOrder(tabsLeft, ALL_PANES.map(tabEl));
    for (const name of ALL_PANES) {
      const p = paneEl(name);
      if (p.parentElement !== sidebar) sidebar.append(p);
      const isCurrent = name === active.left;
      p.hidden = !isCurrent;
      tabEl(name).setAttribute("aria-selected", String(isCurrent));
    }
    app.classList.toggle("sidebar-hidden", !expanded.left);
    app.classList.add("sidebar-right-hidden");
    app.classList.toggle("left-empty", avail.length === 0);
    app.classList.remove("right-empty");
    railLeft.hidden = true;
    railRight.hidden = true;
    syncPanelCommands();
    showPage();
    return;
  }

  for (const side of ["left", "right"]) {
    const avail = availableTabs(side);
    if (avail.length === 0) {
      expanded[side] = false;
      active[side] = null;
    } else if (!avail.includes(active[side])) {
      const fallback = side === "left" ? "netlist" : "symbol";
      active[side] = avail.includes(fallback) ? fallback : avail[0];
    }
    const list = docks[side];
    appendInOrder(tabsEl(side), list.map(tabEl));
    const host = sideEl(side);
    for (const name of list) {
      const p = paneEl(name);
      if (p.parentElement !== host) host.append(p);
      const isCurrent = name === active[side];
      p.hidden = !isCurrent;
      tabEl(name).setAttribute("aria-selected", String(isCurrent));
    }
    app.classList.toggle(side === "left" ? "sidebar-hidden" : "sidebar-right-hidden", !expanded[side]);
    app.classList.toggle(`${side}-empty`, avail.length === 0);
    railEl(side).hidden = expanded[side];
  }
  moveLeftBtn.disabled = availableTabs("left").length === 0;
  moveRightBtn.disabled = availableTabs("right").length === 0;
  syncRailLabels();
  applyDockWidths();
  syncPanelCommands();
  showPage();
}

function setSideExpanded(side, shown, { persist = true } = {}) {
  if (side === "right" && singleDockMode()) return;
  const want = Boolean(shown);
  if (want && availableTabs(side).length === 0) return;
  const wasOpen = expanded[side];
  expanded[side] = want;
  const other = side === "left" ? "right" : "left";
  let collapsedOther = false;
  if (want) {
    lastExpandedSide = side;
    if (!singleDockMode() && narrowDual() && expanded[other]) {
      expanded[other] = false;
      collapsedOther = true;
    }
  }
  if (persist && !onPhone()) {
    save(side === "left" ? "sidebar-shown" : "sidebar-right-shown", expanded[side]);
    if (want) save("sidebar-last-side", side);
    if (collapsedOther) save(other === "left" ? "sidebar-shown" : "sidebar-right-shown", false);
  }
  renderDocks();
  if (expanded[side] && active[side]) {
    if (!wasOpen || active[side] === "netlist") notifyPaneShown(active[side]);
  } else if (!expanded[side]) {
    const host = sideEl(side);
    if (host.contains(document.activeElement)) {
      if (onPhone()) $("page-panel").focus({ preventScroll: true });
      else if (side === "left") (!railLeft.hidden ? railLeft : $("show-sidebar")).focus({ preventScroll: true });
      else (!railRight.hidden ? railRight : $("canvas")).focus({ preventScroll: true });
    }
  }
}

export function setSidebar(shown, options) {
  setSideExpanded("left", shown, options);
}

export function setRightSidebar(shown, options) {
  setSideExpanded("right", shown, options);
}

export function toggleRightSidebar() {
  if (singleDockMode() || availableTabs("right").length === 0) return;
  setRightSidebar(!expanded.right);
}

/** Hide every currently expanded side panel (used by View > Side Panels > Hide). */
export function hideAllSidebars() {
  const focusInSide = sidebar.contains(document.activeElement) || sidebarRight.contains(document.activeElement);
  expanded.left = false;
  expanded.right = false;
  if (!onPhone()) {
    save("sidebar-shown", false);
    if (!singleDockMode()) save("sidebar-right-shown", false);
  }
  renderDocks();
  if (focusInSide) {
    if (onPhone()) $("page-panel").focus({ preventScroll: true });
    else (!railLeft.hidden ? railLeft : $("show-sidebar")).focus({ preventScroll: true });
  }
}

/** Select a side-panel view on its owning dock; Solve is available in shells with a solver. */
export function setPane(name, { persist = true } = {}) {
  const view = tabAvailable(name) ? name : "netlist";
  const side = ownerSide(view);
  active[side] = view;
  if (persist && view !== "solve") {
    save(side === "left" ? "side-pane" : "side-pane-right", view);
  }
  renderDocks();
  if (expanded[side]) notifyPaneShown(view);
}

/** A menu, link, or shortcut opens the requested pane on its owning dock, expanding it if collapsed. */
export function showPane(name, { focus = true } = {}) {
  const tab = tabEl(name);
  if (!tab || tab.hidden) return;
  const side = ownerSide(name);
  active[side] = name;
  if (name !== "solve") save(side === "left" ? "side-pane" : "side-pane-right", name);
  if (!expanded[side]) setSideExpanded(side, true);
  else {
    renderDocks();
    notifyPaneShown(name);
  }
  if (focus) tab.focus({ preventScroll: true });
}

/** Move `name` to `toSide` (default: opposite side), expanding the destination and saving `panel-docks`. */
export function movePane(name, toSide = null) {
  if (singleDockMode() || embedded() || !tabAvailable(name)) return false;
  const moved = relocatePane(docks, active, name, toSide);
  if (!moved) return false;
  docks = moved.docks;
  active = moved.selected;
  save("panel-docks", { left: docks.left.slice(), right: docks.right.slice() });
  if (availableTabs(moved.fromSide).length === 0) {
    expanded[moved.fromSide] = false;
    save(moved.fromSide === "left" ? "sidebar-shown" : "sidebar-right-shown", false);
  }
  expanded[moved.toSide] = true;
  lastExpandedSide = moved.toSide;
  if (narrowDual()) {
    expanded[moved.fromSide] = false;
    save(moved.fromSide === "left" ? "sidebar-shown" : "sidebar-right-shown", false);
  }
  save(moved.toSide === "left" ? "sidebar-shown" : "sidebar-right-shown", true);
  save("sidebar-last-side", moved.toSide);
  if (name !== "solve") save(moved.toSide === "left" ? "side-pane" : "side-pane-right", name);
  if (active[moved.fromSide] && active[moved.fromSide] !== "solve") {
    save(moved.fromSide === "left" ? "side-pane" : "side-pane-right", active[moved.fromSide]);
  }
  renderDocks();
  notifyPaneShown(name);
  if (expanded[moved.fromSide] && active[moved.fromSide]) notifyPaneShown(active[moved.fromSide]);
  tabEl(name).focus({ preventScroll: true });
  return true;
}

/** Refresh dock layout after `#tab-solve.hidden` changes (auto-collapses an emptied dock). */
export function syncSolveTab() {
  renderDocks();
}

/** Restore persisted dock arrangement, widths, expansion states, and active panes at startup. */
export function restorePanels() {
  panelsReady = true;
  docks = normalizeDocks(load("panel-docks", null));
  wantedWidth.left = load("sidebar-width", defaultSidebarWidth());
  wantedWidth.right = load("sidebar-right-width", defaultRightSidebarWidth());

  const savedLeftPane = load("side-pane", "netlist");
  const savedRightPane = load("side-pane-right", "symbol");
  active.left = docks.left.includes(savedLeftPane) && tabAvailable(savedLeftPane)
    ? savedLeftPane
    : (docks.left.includes("netlist") ? "netlist" : (availableTabs("left")[0] ?? null));
  active.right = docks.right.includes(savedRightPane) && tabAvailable(savedRightPane)
    ? savedRightPane
    : (docks.right.includes("symbol") ? "symbol" : (availableTabs("right")[0] ?? null));

  lastExpandedSide = load("sidebar-last-side", "left") === "right" ? "right" : "left";
  expanded.left = onPhone() ? false : load("sidebar-shown", true);
  const defaultRightOpen = !singleDockMode() && !narrowDual();
  const savedRightShown = load("sidebar-right-shown", null);
  expanded.right = singleDockMode()
    ? false
    : (savedRightShown === null ? defaultRightOpen : Boolean(savedRightShown));
  if (!singleDockMode() && narrowDual() && expanded.left && expanded.right) {
    if (lastExpandedSide === "right") expanded.left = false;
    else expanded.right = false;
  }

  setProblemsHeight(load("problems-height", 180));
  setProblems(lowPhone.matches ? false : load("problems-shown", true), !lowPhone.matches);
  setIndexHeight(load("index-height", 260));
  renderDocks();
  if (expanded.left && active.left) notifyPaneShown(active.left);
  if (!singleDockMode() && expanded.right && active.right) notifyPaneShown(active.right);
}

export function setShowFailed(shown) {
  $("show-failed").checked = shown;
  save("show-failed", shown);
  updateSourceFilters();
}

$("show-failed").addEventListener("change", () => setShowFailed($("show-failed").checked));

export function setProblems(shown, keep = true) {
  $("problems-head").setAttribute("aria-expanded", String(shown));
  netlistPane.classList.toggle("problems-folded", !shown);
  if (keep) save("problems-shown", shown);
  setCheck("toggle-problems", shown);
}

// the side panel under the drawing: at least its tabs, and at most what leaves the drawing its strip
function panelHeightLimits() {
  // no layout yet: the height is taken as it is, and limited once there is one
  if (app.clientHeight === 0) return [0, Infinity];
  const tabs = sidebar.querySelector(".side-head").offsetHeight || 44;
  const drawing = document.querySelector(".drawing"), canvas = $("canvas");
  const around = drawing && canvas ? drawing.clientHeight - canvas.clientHeight : 0;
  return [tabs, Math.max(tabs, app.clientHeight - HANDLE - around - CANVAS_MIN)];
}

// a hidden pane has no height yet: its size is taken as it is, and limited once it is shown; a short
// one, as under the drawing on a phone, gives the netlist its least before the problems theirs
function problemsHeightLimits() {
  if (netlistPane.clientHeight === 0) return [PROBLEMS_MIN, Infinity];
  const fixed = $("problems-head").getBoundingClientRect().height
    + netlistPane.querySelector(".netlist-head").getBoundingClientRect().height
    + $("hsplit").getBoundingClientRect().height;
  const room = Math.ceil(netlistPane.getBoundingClientRect().height - fixed - SOURCE_MIN);
  const lo = clamp(room, PROBLEMS_LEAST, PROBLEMS_MIN);
  return [lo, Math.max(lo, room)];
}

/** Fit the problems to the netlist's pane again, at the height they were last given. */
function fitProblems() {
  if (!netlistPane.hidden && !netlistPane.classList.contains("problems-folded")) setSize("--problems-h", problemsWanted, problemsHeightLimits);
}

function indexHeightLimits() {
  if (hierarchyPane.clientHeight === 0) return [INDEX_MIN, Infinity];
  const fixed = hierarchyPane.querySelector(".sub-head").offsetHeight;
  return [INDEX_MIN, Math.max(INDEX_MIN, hierarchyPane.clientHeight - fixed - TREE_MIN)];
}

function setSize(name, px, limits) {
  const [lo, hi] = limits();
  const v = Math.round(clamp(px, lo, hi));
  document.documentElement.style.setProperty(name, `${v}px`);
  return v;
}

export function setSidebarWidth(px) {
  wantedWidth.left = px;
  if (singleDockMode() || embedded()) return px;
  const extra = (expanded.left ? SPLITTER_WIDTH : RAIL_WIDTH) + (expanded.right ? SPLITTER_WIDTH : RAIL_WIDTH);
  const other = expanded.right ? sidebarRight.getBoundingClientRect().width : 0;
  const ratio = expanded.right ? 0.45 : 0.75;
  const maxW = Math.max(
    SIDEBAR_MIN,
    Math.min(
      Math.floor(window.innerWidth * ratio),
      Math.floor(window.innerWidth - DRAWING_MIN - extra - other),
    ),
  );
  const clamped = Math.round(clamp(px, SIDEBAR_MIN, maxW));
  wantedWidth.left = clamped;
  document.documentElement.style.setProperty("--sidebar-w", `${clamped}px`);
  return clamped;
}

export function setRightSidebarWidth(px) {
  wantedWidth.right = px;
  if (singleDockMode() || embedded()) return px;
  const extra = (expanded.left ? SPLITTER_WIDTH : RAIL_WIDTH) + (expanded.right ? SPLITTER_WIDTH : RAIL_WIDTH);
  const other = expanded.left ? sidebar.getBoundingClientRect().width : 0;
  const ratio = expanded.left ? 0.45 : 0.75;
  const maxW = Math.max(
    SIDEBAR_MIN,
    Math.min(
      Math.floor(window.innerWidth * ratio),
      Math.floor(window.innerWidth - DRAWING_MIN - extra - other),
    ),
  );
  const clamped = Math.round(clamp(px, SIDEBAR_MIN, maxW));
  wantedWidth.right = clamped;
  document.documentElement.style.setProperty("--sidebar-right-w", `${clamped}px`);
  return clamped;
}

export const setProblemsHeight = (px) => {
  problemsWanted = px;
  return setSize("--problems-h", px, problemsHeightLimits);
};
export const setIndexHeight = (px) => setSize("--index-h", px, indexHeightLimits);
export const setPanelHeight = (px) => {
  const v = setSize("--panel-h", px, panelHeightLimits);
  fitProblems();
  return v;
};

/**
 * The side panel's first height under the drawing: a little less than half the room the two share,
 * so that the drawing has the larger part, and at most two fifths of the screen, as on a tablet.
 */
function firstPanelHeight() {
  const drawing = document.querySelector(".drawing"), canvas = $("canvas");
  const around = drawing && canvas ? drawing.clientHeight - canvas.clientHeight : 0;
  if (!app.clientHeight) return Math.round(window.innerHeight / 3);
  return Math.floor(Math.min((app.clientHeight - HANDLE - around) * 0.48, window.innerHeight * 0.4));
}

/** Lay the side panel out for the screen: under the drawing when upright, its handle then horizontal. */
function layOut() {
  $("vsplit").setAttribute("aria-orientation", upright.matches ? "horizontal" : "vertical");
  renderDocks();
  if (upright.matches) setPanelHeight(load("panel-height", firstPanelHeight()));
  else fitProblems();
}
uprightScreen.addEventListener("change", layOut);
// a phone shows the drawing when it becomes one, and the side panel as it was kept when it is one no more
phone.addEventListener("change", () => {
  expanded.left = onPhone() ? false : load("sidebar-shown", true);
  if (!singleDockMode()) {
    const savedRight = load("sidebar-right-shown", null);
    expanded.right = savedRight === null ? !narrowDual() : Boolean(savedRight);
    if (narrowDual() && expanded.left && expanded.right) expanded.right = false;
  }
  layOut();
});
lowPhone.addEventListener("change", () => {
  if (!embedded()) setProblems(lowPhone.matches ? false : load("problems-shown", true), false);
});
window.addEventListener("language-changed", syncRailLabels);
window.addEventListener("viewer-minimal", () => {
  syncPanelCommands();
  if (!app.classList.contains("minimal")) {
    applyDockWidths();
    fitProblems();
    if (isPaneVisible("netlist")) {
      refreshSource();
      revealPending();
    }
  }
});
layOut();
requestAnimationFrame(layOut);
// until the handle is dragged, the first height follows the page as it settles and as it is resized
new ResizeObserver(() => {
  if (upright.matches && load("panel-height", null) === null) layOut();
}).observe(app);

/**
 * Drag a splitter: `axis` "x" or "y"; `get` the size when the drag starts; `set` the new size; or a
 * function `axis` that gives all of them, as `[axis, sign, get, set, key]`, when the drag starts.
 */
function splitter(el, axis, sign, get, set, key) {
  el.addEventListener("pointerdown", (e) => {
    if (e.button !== 0) return;
    if (typeof axis === "function") return splitWith(el, e, ...axis());
    splitWith(el, e, axis, sign, get, set, key);
  });
}

function splitWith(el, e, axis, sign, get, set, key) {
  e.preventDefault();
  el.setPointerCapture(e.pointerId);
  el.classList.add("active");
  document.body.classList.add(axis === "x" ? "resizing-x" : "resizing-y");
  const start = axis === "x" ? e.clientX : e.clientY;
  const base = get();
  let last = base;
  const move = (ev) => {
    last = set(base + sign * ((axis === "x" ? ev.clientX : ev.clientY) - start));
  };
  const up = () => {
    el.releasePointerCapture(e.pointerId);
    el.classList.remove("active");
    document.body.classList.remove("resizing-x", "resizing-y");
    el.removeEventListener("pointermove", move);
    el.removeEventListener("pointerup", up);
    el.removeEventListener("pointercancel", up);
    save(key, last);
  };
  el.addEventListener("pointermove", move);
  el.addEventListener("pointerup", up);
  el.addEventListener("pointercancel", up);
}

// beside the drawing the handles set each panel's width; under it (upright), its height
splitter($("vsplit"), () => (upright.matches
  ? ["y", -1, () => sidebar.getBoundingClientRect().height, setPanelHeight, "panel-height"]
  : ["x", 1, () => sidebar.getBoundingClientRect().width, setSidebarWidth, "sidebar-width"]));
splitter($("vsplit-right"), "x", -1, () => sidebarRight.getBoundingClientRect().width, setRightSidebarWidth, "sidebar-right-width");
splitter($("hsplit"), "y", -1, () => $("problems-body").getBoundingClientRect().height, setProblemsHeight, "problems-height");
splitter($("hsplit2"), "y", -1, () => $("index-section").getBoundingClientRect().height, setIndexHeight, "index-height");
splitter($("usage-split"), "y", 1, () => $("usage-list").getBoundingClientRect().height,
  (px) => setSize("--usage-list-h", px, () => [80, Math.max(80, $("pane-usages").clientHeight - 125)]), "usage-list-height");

$("vsplit").addEventListener("dblclick", () => {
  if (upright.matches) return;
  const w = setSidebarWidth(defaultSidebarWidth());
  save("sidebar-width", w);
});
$("vsplit-right").addEventListener("dblclick", () => {
  const w = setRightSidebarWidth(defaultRightSidebarWidth());
  save("sidebar-right-width", w);
});

window.addEventListener("resize", () => {
  if (upright.matches && expanded.left) {
    setPanelHeight(sidebar.getBoundingClientRect().height);
  } else if (!singleDockMode() && !embedded()) {
    if (narrowDual() && expanded.left && expanded.right) {
      expanded.right = false;
      renderDocks();
    } else {
      applyDockWidths();
    }
  }
  fitProblems();
  if (!hierarchyPane.hidden) setIndexHeight($("index-section").getBoundingClientRect().height);
});

// Tab pointer drag across left/right docks and collapsed edge rails
let tabDrag = null;
function cancelTabDrag() {
  tabDrag = null;
  dockGhost.hidden = true;
  dockTarget.hidden = true;
  dockTarget.classList.remove("hot");
  railLeft.classList.remove("drop-hot");
  railRight.classList.remove("drop-hot");
}

document.addEventListener("pointerdown", (e) => {
  if (e.button !== 0 || singleDockMode() || embedded() || app.classList.contains("minimal")) return;
  const tab = e.target.closest("#sidebar [role='tab'], #sidebar-right [role='tab']");
  if (!tab || !tab.id.startsWith("tab-")) return;
  const pane = tab.id.slice(4);
  if (!ALL_PANES.includes(pane)) return;
  const fromSide = ownerSide(pane);
  tabDrag = {
    x: e.clientX,
    y: e.clientY,
    pane,
    fromSide,
    toSide: fromSide === "left" ? "right" : "left",
    id: e.pointerId,
    label: tab.textContent.trim(),
    started: false,
    hot: false,
  };
});

window.addEventListener("pointermove", (e) => {
  const d = tabDrag;
  if (!d || d.id !== e.pointerId) return;
  if (!d.started && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 5) return;
  d.started = true;
  const appRect = app.getBoundingClientRect();
  const destHead = sideEl(d.toSide).querySelector(".side-head");
  const headRect = expanded[d.toSide] ? destHead.getBoundingClientRect() : null;
  const rail = railEl(d.toSide);
  const railRect = !rail.hidden ? rail.getBoundingClientRect() : null;
  const targetWidth = headRect?.width || Math.min(300, Math.round(window.innerWidth * 0.4));
  const targetLeft = d.toSide === "right" ? window.innerWidth - targetWidth : 0;
  const targetTop = Math.round(appRect.top + 4);
  const targetHeight = Math.max(40, Math.round(headRect?.height || 40));

  dockTarget.hidden = false;
  dockGhost.hidden = false;
  dockTarget.textContent = d.toSide === "right" ? tr("Move to right") : tr("Move to left");
  dockTarget.style.left = `${targetLeft}px`;
  dockTarget.style.top = `${targetTop}px`;
  dockTarget.style.width = `${targetWidth}px`;
  dockTarget.style.height = `${targetHeight}px`;
  dockGhost.textContent = d.label;
  dockGhost.style.left = `${Math.min(window.innerWidth - 110, e.clientX + 10)}px`;
  dockGhost.style.top = `${Math.min(window.innerHeight - 36, e.clientY + 10)}px`;

  const inHeader = e.clientX >= targetLeft && e.clientX <= targetLeft + targetWidth
    && e.clientY >= targetTop - 8 && e.clientY <= targetTop + targetHeight + 16;
  const inRail = Boolean(
    railRect && e.clientY >= railRect.top && e.clientY <= railRect.bottom
    && (d.toSide === "right" ? e.clientX >= railRect.left - 36 : e.clientX <= railRect.right + 36),
  );
  d.hot = inHeader || inRail;
  dockTarget.classList.toggle("hot", d.hot);
  rail.classList.toggle("drop-hot", Boolean(d.hot && !rail.hidden));
}, { capture: true });

window.addEventListener("pointerup", (e) => {
  const d = tabDrag;
  if (!d || d.id !== e.pointerId) return;
  const { started, hot, pane, toSide } = d;
  cancelTabDrag();
  if (started) {
    justDraggedTab = true;
    setTimeout(() => { justDraggedTab = false; }, 0);
    if (hot) movePane(pane, toSide);
  }
}, { capture: true });
window.addEventListener("blur", cancelTabDrag);
window.addEventListener("pointercancel", cancelTabDrag, { capture: true });
window.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && tabDrag) {
    cancelTabDrag();
    e.preventDefault();
  }
}, { capture: true });

// Dock controls & tab handlers
$("hide-sidebar").addEventListener("click", () => setSidebar(false));
$("hide-sidebar-right").addEventListener("click", () => setRightSidebar(false));
$("show-sidebar").addEventListener("click", () => setSidebar(true));
railLeft.addEventListener("click", () => { if (availableTabs("left").length) setSidebar(true); });
railRight.addEventListener("click", () => { if (availableTabs("right").length) setRightSidebar(true); });
moveLeftBtn.addEventListener("click", () => { if (active.left) movePane(active.left, "right"); });
moveRightBtn.addEventListener("click", () => { if (active.right) movePane(active.right, "left"); });

// a phone's pages: the bar switches them, each as it was left; a link in the status bar shows the
// selection on the other; opening a file, or a level from the hierarchy, shows the drawing
$("page-drawing").addEventListener("click", () => setSidebar(false));
$("page-panel").addEventListener("click", () => setSidebar(true));
$("show-in-netlist").addEventListener("click", () => {
  showPane("netlist");
  paintSourceSelection(true);
});
$("show-in-drawing").addEventListener("click", () => {
  setSidebar(false);
  showSelection();
});
window.addEventListener("viewer-selection", () => {
  $("show-in-netlist").disabled = $("show-in-drawing").disabled = selected === null;
});
window.addEventListener("viewer-navigate", () => {
  if (onPhone()) setSidebar(false);
});
$("problems-head").addEventListener("click", () => setProblems(netlistPane.classList.contains("problems-folded")));
// a tab of the side panel folded to its tabs (upright mode) unfolds it
tabsLeft.addEventListener("click", () => {
  if (!expanded.left) setSidebar(true);
}, true);
for (const name of ALL_PANES) {
  tabEl(name).addEventListener("click", () => {
    if (justDraggedTab) return;
    setPane(name);
  });
}

// a phone's netlist keeps its options behind a button, to leave the netlist its lines
$("netlist-options-button").addEventListener("click", () => {
  const open = $("file-bar").classList.toggle("options-open");
  $("netlist-options-button").setAttribute("aria-expanded", String(open));
});
