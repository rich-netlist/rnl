// Unit tests for dual-sidebar dock layout logic, width budgets, and UI theme command table.

import assert from "node:assert/strict";
import fs from "node:fs";
import test from "node:test";

import {
  ALL_PANES, DEFAULT_DOCKS, DRAWING_MIN, RAIL_WIDTH, SIDEBAR_MIN, SPLITTER_WIDTH,
  dockWidths, normalizeDocks, relocatePane,
} from "../../apps/viewer-ui/dock-layout.js";

test("normalizeDocks preserves valid assignments, recovers from corrupt input, and completes all 8 panes", () => {
  assert.deepEqual(normalizeDocks(null), DEFAULT_DOCKS);
  assert.deepEqual(normalizeDocks("corrupt"), DEFAULT_DOCKS);

  // Deduplicates panes, drops unknown names, backfills missing panes to default sides, and sorts canonically.
  const recovered = normalizeDocks({
    left: ["comments", "netlist", "unknown", "netlist"],
    right: ["files", "comments"],
  });
  assert.deepEqual(recovered.left, ["netlist", "hierarchy", "comments"]);
  assert.deepEqual(recovered.right, ["files", "symbol", "usages", "unplaced", "solve"]);
  assert.deepEqual([...recovered.left, ...recovered.right].sort(), [...ALL_PANES].sort());

  // Supports an empty side (all 8 panels on one side).
  const allRight = normalizeDocks({ left: [], right: ALL_PANES });
  assert.deepEqual(allRight, { left: [], right: ALL_PANES });
});

test("relocatePane moves tabs cleanly across sides, updates selection, and handles emptying a side", () => {
  const startDocks = { left: ["files", "netlist"], right: ["hierarchy", "symbol", "usages", "unplaced", "solve", "comments"] };
  const startSel = { left: "netlist", right: "symbol" };

  const r1 = relocatePane(startDocks, startSel, "netlist");
  assert.equal(r1.fromSide, "left");
  assert.equal(r1.toSide, "right");
  assert.deepEqual(r1.docks.left, ["files"]);
  assert.equal(r1.docks.right[0], "netlist");
  assert.equal(r1.selected.left, "files");
  assert.equal(r1.selected.right, "netlist");

  // Moving the last panel out of left leaves left empty with null selection.
  const r2 = relocatePane(r1.docks, r1.selected, "files", "right");
  assert.deepEqual(r2.docks.left, []);
  assert.equal(r2.selected.left, null);
  assert.equal(r2.selected.right, "files");

  // Same-side move is a no-op.
  assert.equal(relocatePane(r2.docks, r2.selected, "files", "right"), null);
});

test("dockWidths always guarantees DRAWING_MIN canvas width across wide, tight, and single-side layouts", () => {
  // Wide viewport (1200px) with both open fits default 420 + 320 comfortably.
  const [l1, r1] = dockWidths(1200, 420, 320, { leftOpen: true, rightOpen: true });
  assert.deepEqual([l1, r1], [420, 320]);
  assert.ok(1200 - l1 - r1 - 2 * SPLITTER_WIDTH >= DRAWING_MIN);

  // Tight dual viewport (1050px) with oversized requests preserves at least DRAWING_MIN.
  const [l2, r2] = dockWidths(1050, 500, 500, { leftOpen: true, rightOpen: true });
  assert.ok(l2 >= SIDEBAR_MIN && r2 >= SIDEBAR_MIN);
  assert.ok(1050 - l2 - r2 - 2 * SPLITTER_WIDTH >= DRAWING_MIN);

  // Single left or right open allows dragging up to 75% (without snapping back to 45%) while keeping DRAWING_MIN.
  const [l3, r3] = dockWidths(1200, 750, 320, { leftOpen: true, rightOpen: false, rightRail: true });
  assert.deepEqual([l3, r3], [750, 0]);
  const [l4, r4] = dockWidths(1200, 1100, 320, { leftOpen: true, rightOpen: false, rightRail: true });
  assert.equal(r4, 0);
  assert.ok(l4 <= 1200 * 0.75);
  assert.ok(1200 - l4 - SPLITTER_WIDTH - RAIL_WIDTH >= DRAWING_MIN);
  const [l5, r5] = dockWidths(1200, 420, 750, { leftOpen: false, rightOpen: true, leftRail: true });
  assert.deepEqual([l5, r5], [0, 750]);

  // Dual open caps each side consistently at 45%.
  const [l6, r6] = dockWidths(1200, 750, 260, { leftOpen: true, rightOpen: true });
  assert.equal(l6, Math.floor(1200 * 0.45));
  assert.equal(r6, 260);

  // Both collapsed returns [0, 0].
  assert.deepEqual(dockWidths(1200, 420, 320, { leftOpen: false, rightOpen: false, leftRail: true, rightRail: true }), [0, 0]);
});

test("commands.json exposes decoupled View > Theme radio items and Ctrl+Shift+B right-sidebar shortcut", () => {
  const table = JSON.parse(fs.readFileSync(new URL("../../apps/viewer-ui/commands.json", import.meta.url), "utf8"));
  const view = table.menus.find((m) => m.label === "&View");
  assert.ok(view, "View menu present");
  const bg = view.items.find((item) => item && typeof item === "object" && item.label === "&Background");
  const theme = view.items.find((item) => item && typeof item === "object" && item.label === "&Theme");
  assert.ok(bg && theme, "Both Background and Theme submenus exist under View");
  assert.deepEqual(
    theme.items.map((item) => ({ id: item.id, radio: item.radio, check: item.check })),
    [
      { id: "theme-system", radio: true, check: true },
      { id: "theme-light", radio: true, check: true },
      { id: "theme-dark", radio: true, check: true },
    ],
  );
  const rightShortcut = table.shortcuts.find((s) => s.id === "toggle-right-sidebar");
  assert.ok(rightShortcut);
  assert.deepEqual(rightShortcut.keys, ["Ctrl+Shift+B"]);
});
