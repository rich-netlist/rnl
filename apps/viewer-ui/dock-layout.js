// Pure dual-sidebar dock state, tab relocation, and width-budget calculations (DOM-free for unit tests).

export const ALL_PANES = ["files", "netlist", "hierarchy", "symbol", "usages", "unplaced", "solve", "comments"];

export const DEFAULT_DOCKS = {
  left: ["files", "netlist", "hierarchy"],
  right: ["symbol", "usages", "unplaced", "solve", "comments"],
};

export const SIDEBAR_MIN = 220;
export const DRAWING_MIN = 280;
export const SPLITTER_WIDTH = 5;
export const RAIL_WIDTH = 18;
export const NARROW_DUAL_WIDTH = 1024;

const paneRank = new Map(ALL_PANES.map((name, index) => [name, index]));
const clamp = (value, lo, hi) => Math.max(lo, Math.min(hi, value));

function sortPanes(list) {
  return list.sort((a, b) => paneRank.get(a) - paneRank.get(b));
}

/**
 * Normalize a persisted dock assignment (`{ left, right }` or `[left, right]`) so every known
 * panel appears exactly once and invalid or missing entries fall back safely to their defaults.
 */
export function normalizeDocks(raw) {
  const seen = new Set();
  const left = [];
  const right = [];
  const rawLeft = Array.isArray(raw) ? raw[0] : raw?.left;
  const rawRight = Array.isArray(raw) ? raw[1] : raw?.right;

  if (Array.isArray(rawLeft)) {
    for (const name of rawLeft) {
      if (paneRank.has(name) && !seen.has(name)) {
        seen.add(name);
        left.push(name);
      }
    }
  }
  if (Array.isArray(rawRight)) {
    for (const name of rawRight) {
      if (paneRank.has(name) && !seen.has(name)) {
        seen.add(name);
        right.push(name);
      }
    }
  }
  for (const name of ALL_PANES) {
    if (!seen.has(name)) {
      if (DEFAULT_DOCKS.left.includes(name)) left.push(name);
      else right.push(name);
    }
  }
  return { left: sortPanes(left), right: sortPanes(right) };
}

/**
 * Move `pane` from its current side to `toSide` (default: opposite side), keeping each side
 * canonically ordered and choosing an adjacent fallback selection on the vacated side.
 */
export function relocatePane(docks, selected, pane, toSide = null) {
  if (!paneRank.has(pane)) return null;
  const fromSide = docks.left.includes(pane) ? "left" : docks.right.includes(pane) ? "right" : null;
  if (!fromSide) return null;
  const targetSide = toSide === "left" || toSide === "right" ? toSide : (fromSide === "left" ? "right" : "left");
  if (fromSide === targetSide) return null;

  const nextDocks = { left: docks.left.slice(), right: docks.right.slice() };
  const nextSelected = { left: selected.left ?? null, right: selected.right ?? null };
  const fromList = nextDocks[fromSide];
  const idx = fromList.indexOf(pane);
  fromList.splice(idx, 1);
  nextDocks[targetSide].push(pane);
  sortPanes(nextDocks[targetSide]);

  if (nextSelected[fromSide] === pane) {
    nextSelected[fromSide] = fromList[Math.min(idx, fromList.length - 1)] ?? null;
  }
  nextSelected[targetSide] = pane;
  return { docks: nextDocks, selected: nextSelected, fromSide, toSide: targetSide };
}

/**
 * Compute `[leftWidth, rightWidth]` within the viewport so the central drawing always retains at
 * least `DRAWING_MIN` pixels alongside any active splitters and collapsed edge rails.
 */
export function dockWidths(viewportWidth, leftWanted, rightWanted, {
  leftOpen = true,
  rightOpen = false,
  leftRail = false,
  rightRail = false,
} = {}) {
  const extra = (leftOpen ? SPLITTER_WIDTH : (leftRail ? RAIL_WIDTH : 0))
    + (rightOpen ? SPLITTER_WIDTH : (rightRail ? RAIL_WIDTH : 0));
  const available = Math.max(0, viewportWidth - DRAWING_MIN - extra);

  if (leftOpen && !rightOpen) {
    const cap = Math.max(SIDEBAR_MIN, Math.min(Math.floor(viewportWidth * 0.75), available));
    return [Math.round(clamp(leftWanted, SIDEBAR_MIN, cap)), 0];
  }
  if (!leftOpen && rightOpen) {
    const cap = Math.max(SIDEBAR_MIN, Math.min(Math.floor(viewportWidth * 0.75), available));
    return [0, Math.round(clamp(rightWanted, SIDEBAR_MIN, cap))];
  }
  if (!leftOpen && !rightOpen) return [0, 0];

  const capEach = Math.max(SIDEBAR_MIN, Math.floor(viewportWidth * 0.45));
  let left = Math.min(Math.max(SIDEBAR_MIN, leftWanted), capEach);
  let right = Math.min(Math.max(SIDEBAR_MIN, rightWanted), capEach);
  if (left + right <= available) return [Math.round(left), Math.round(right)];
  const half = Math.floor(available / 2);
  left = Math.min(left, Math.max(half, available - right));
  right = Math.max(0, available - left);
  return [Math.round(left), Math.round(right)];
}
