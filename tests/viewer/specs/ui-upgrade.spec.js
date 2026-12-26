// End-to-end Playwright verification for the Viewer UI upgrade:
//   1. Default pointer cursor on the drawing canvas (idle, hover over object, drag pan)
//   2. Dual left/right sidebars, edge expand rails, ⇆ button & pointer tab drag relocation,
//      empty-side auto-collapse, keyboard shortcuts, persistence, and narrow-screen width budget
//   3. Full-mode vertical floating canvas toolbar with non-overlapping Minimal/Embed coexistence
//   4. Independent View > Theme (System/Light/Dark) decoupled from View > Background (Light/Dark)

import fs from "node:fs";
import path from "node:path";
import { expect, test } from "../viewer.js";

const SHOT_DIR = process.env.RNL_UI_UPGRADE_SHOTS || "";

test("drawing canvas keeps default cursor while idle, hovering objects, and dragging, preserving tool cursors", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const canvas = page.locator("#canvas");
  const cursorOf = () => canvas.evaluate((el) => getComputedStyle(el).cursor);

  const empty = await viewer.empty();
  await page.mouse.move(empty.x, empty.y);
  await expect(canvas).not.toHaveClass(/over-object/);
  expect(await cursorOf()).toBe("default");

  // Hovering an instance marks `.over-object` without switching to a pointer hand.
  const x1 = await viewer.where("X1");
  await page.mouse.move(x1.x, x1.y);
  await expect(canvas).toHaveClass(/over-object/);
  expect(await cursorOf()).toBe("default");

  // Drag-panning marks `.dragging` without switching to grab/grabbing hands.
  await page.mouse.move(empty.x, empty.y);
  await page.mouse.down();
  await page.mouse.move(empty.x + 24, empty.y + 12, { steps: 3 });
  await expect(canvas).toHaveClass(/dragging/);
  expect(await cursorOf()).toBe("default");
  await page.mouse.up();
  await expect(canvas).not.toHaveClass(/dragging/);

  // Functional cursors remain intact: splitters use col-resize, comment drawing uses crosshair.
  expect(await page.locator("#vsplit").evaluate((el) => getComputedStyle(el).cursor)).toBe("col-resize");
  expect(await page.locator("#vsplit-right").evaluate((el) => getComputedStyle(el).cursor)).toBe("col-resize");
  await page.evaluate(() => window.viewer.command("comment-rectangle"));
  await expect(canvas).toHaveClass(/comment-tool/);
  expect(await cursorOf()).toBe("crosshair");
  await page.evaluate(() => window.viewer.command("comment-rectangle"));
});

test("dual sidebars support edge rails, button & drag relocation, empty-side collapse, persistence, and narrow-window protection", async ({ page, viewer }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await viewer.open("04-hierarchy", { platform: "desktop" });

  // Default wide layout: left has Library/Netlist/Hierarchy (Netlist active), right has Symbol..Comments (Symbol active).
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#pane-netlist")).toBeVisible();
  await expect(page.locator("#pane-symbol")).toBeVisible();
  await expect(page.locator("#rail-left")).toBeHidden();
  await expect(page.locator("#rail-right")).toBeHidden();

  // Collapse and reopen right sidebar via Ctrl+Shift+B and right edge rail.
  await page.keyboard.press("Control+Shift+B");
  await expect(page.locator("#sidebar-right")).toBeHidden();
  await expect(page.locator("#rail-right")).toBeVisible();
  expect(Math.round((await page.locator("#rail-right").boundingBox()).width)).toBe(18);
  await page.locator("#rail-right").click();
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#rail-right")).toBeHidden();

  // Move active left tab (`netlist`) to the right via ⇆ button.
  await page.locator("#move-left-pane").click();
  await expect(page.locator("#sidebar-right #tab-netlist")).toBeVisible();
  await expect(page.locator("#sidebar-right #pane-netlist")).toBeVisible();
  await expect(page.locator("#sidebar #tab-netlist")).toHaveCount(0);
  expect((await viewer.stored("panel-docks")).right).toContain("netlist");

  // Reload persists the relocated dock assignment.
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await expect(page.locator("#sidebar-right #tab-netlist")).toBeVisible();

  // Pointer drag `netlist` back to the left sidebar header.
  const tabBox = await page.locator("#tab-netlist").boundingBox();
  const leftHead = await page.locator("#sidebar .side-head").boundingBox();
  await page.mouse.move(tabBox.x + tabBox.width / 2, tabBox.y + tabBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(leftHead.x + leftHead.width / 2, leftHead.y + leftHead.height / 2, { steps: 8 });
  await expect(page.locator("#dock-target")).toHaveClass(/\bhot\b/);
  await page.mouse.up();
  await expect(page.locator("#sidebar #tab-netlist")).toBeVisible();
  await expect(page.locator("#sidebar #pane-netlist")).toBeVisible();

  // Empty left side by moving all 3 left panels (`files`, `netlist`, `hierarchy`) to the right.
  for (let i = 0; i < 3; i++) {
    await page.locator("#move-left-pane").click();
  }
  await expect(page.locator("#sidebar")).toBeHidden();
  await expect(page.locator("#rail-left")).toBeVisible();
  await expect(page.locator("#rail-left")).toHaveClass(/\bis-empty\b/);
  await expect(page.locator("#rail-left")).toHaveAttribute("aria-disabled", "true");

  // Drag `netlist` onto the collapsed empty left rail to reopen left dock.
  const rightNetlist = await page.locator("#sidebar-right #tab-netlist").boundingBox();
  const railLeftBox = await page.locator("#rail-left").boundingBox();
  await page.mouse.move(rightNetlist.x + rightNetlist.width / 2, rightNetlist.y + rightNetlist.height / 2);
  await page.mouse.down();
  await page.mouse.move(railLeftBox.x + railLeftBox.width / 2, railLeftBox.y + 120, { steps: 10 });
  await expect(page.locator("#rail-left")).toHaveClass(/\bdrop-hot\b/);
  await page.mouse.up();
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("#sidebar #tab-netlist")).toBeVisible();

  // Single-side drag above 45% stays wide across tab switches (never snaps back to 45%).
  await page.evaluate(() => window.viewer.movePane("hierarchy", "left"));
  await page.keyboard.press("Control+Shift+B");
  await expect(page.locator("#sidebar-right")).toBeHidden();
  const split = await page.locator("#vsplit").boundingBox();
  await page.mouse.move(split.x + split.width / 2, split.y + split.height / 2);
  await page.mouse.down();
  await page.mouse.move(760, split.y + split.height / 2, { steps: 6 });
  await page.mouse.up();
  const wideW = Math.round((await page.locator("#sidebar").boundingBox()).width);
  expect(wideW).toBeGreaterThanOrEqual(740);
  await page.locator("#tab-hierarchy").click();
  await page.locator("#tab-netlist").click();
  expect(Math.round((await page.locator("#sidebar").boundingBox()).width)).toBe(wideW);

  // Capture-phase pointerup cleanup clears drag ghost even if target calls stopPropagation().
  await page.evaluate(() => {
    const trap = document.createElement("button");
    trap.id = "drag-stop-prop-trap";
    trap.style.cssText = "position:fixed;left:620px;top:360px;width:60px;height:40px;z-index:20;";
    trap.addEventListener("pointerup", (e) => e.stopPropagation());
    document.body.append(trap);
  });
  const dragStart = await page.locator("#sidebar #tab-netlist").boundingBox();
  await page.mouse.move(dragStart.x + dragStart.width / 2, dragStart.y + dragStart.height / 2);
  await page.mouse.down();
  await page.mouse.move(650, 380, { steps: 6 });
  await expect(page.locator("#dock-ghost")).toBeVisible();
  await page.mouse.up();
  await expect(page.locator("#dock-ghost")).toBeHidden();
  await expect(page.locator("#dock-target")).toBeHidden();
  await page.evaluate(() => document.getElementById("drag-stop-prop-trap")?.remove());

  // Digit shortcuts open each panel on its owning side.
  await page.keyboard.press("4"); // Symbol lives on right
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#pane-symbol")).toBeVisible();

  // Narrow desktop (<= 1024px) preserves the last active side on resize, keeps both hidden if collapsed and reloaded, and enforces >= 280px canvas width.
  await page.setViewportSize({ width: 900, height: 700 });
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#sidebar")).toBeHidden();
  expect((await page.locator("#canvas").boundingBox()).width).toBeGreaterThanOrEqual(280);
  await page.locator("#hide-sidebar-right").click();
  await expect(page.locator("#sidebar-right")).toBeHidden();
  await expect(page.locator("#sidebar")).toBeHidden();
  expect(await viewer.stored("sidebar-shown")).toBe(false);
  expect(await viewer.stored("sidebar-right-shown")).toBe(false);
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await expect(page.locator("#sidebar-right")).toBeHidden();
  await expect(page.locator("#sidebar")).toBeHidden();
  await page.locator("#rail-left").click();
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("#sidebar-right")).toBeHidden();
  await page.locator("#rail-right").click();
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#sidebar")).toBeHidden();
  expect((await page.locator("#canvas").boundingBox()).width).toBeGreaterThanOrEqual(280);
  expect(await viewer.stored("sidebar-shown")).toBe(false);
  expect(await viewer.stored("sidebar-right-shown")).toBe(true);
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#sidebar")).toBeHidden();
});

test("cross-dock source jump, narrow solve preview close, and exiting Minimal mode restore docks cleanly", async ({ page, viewer }) => {
  // P1-1: Clicking an unplaced item on the right dock while left dock is collapsed expands Netlist and flashes its line.
  await viewer.open("unplaced", { platform: "desktop" });
  await page.keyboard.press("Control+B");
  await expect(page.locator("#sidebar")).toBeHidden();
  await page.keyboard.press("6");
  await expect(page.locator("#pane-unplaced")).toBeVisible();
  await page.locator("#unplaced-list .unplaced-row").filter({ has: page.locator(".name", { hasText: /^M1$/ }) }).click();
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("#pane-netlist")).toBeVisible();
  await expect(page.locator("#source .ln.flash")).toHaveCount(1);

  // P1-1 (solve preview): On 900x700 closing a visible Solve preview expands Netlist; closing while Solve is collapsed does not hijack Library.
  await page.setViewportSize({ width: 900, height: 700 });
  await viewer.open("T4-miller-conflicts", { platform: "desktop" });
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  await expect(page.locator("#sidebar-right")).toBeVisible();
  await expect(page.locator("#pane-solve")).toBeVisible();
  await expect(page.locator("#sidebar")).toBeHidden();
  await page.locator("#preview-close").click();
  await expect(page.locator("#sidebar")).toBeVisible();
  await expect(page.locator("#pane-netlist")).toBeVisible();

  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  await page.keyboard.press("1"); // Opens Library on left, collapsing right dock (Solve stays selected but hidden)
  await expect(page.locator("#pane-files")).toBeVisible();
  await expect(page.locator("#sidebar-right")).toBeHidden();
  await page.locator("#preview-close").click();
  await expect(page.locator("#pane-files")).toBeVisible();
  await expect(page.locator("#pane-netlist")).toBeHidden();
  await page.setViewportSize({ width: 1200, height: 800 });

  // P2-3: Exiting Minimal mode restores panel check marks and flushes pending source reveals.
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await page.keyboard.press("2");
  await expect(page.locator("#pane-netlist")).toBeVisible();
  await page.locator("#source").evaluate((el) => { el.scrollTop = 0; });
  await page.keyboard.press("m");
  await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
  expect(await page.evaluate(() => window.viewer.checked("panel-netlist"))).toBe(false);
  await viewer.click("X2");
  await page.keyboard.press("m");
  await expect(page.locator("#app")).not.toHaveClass(/\bminimal\b/);
  expect(await page.evaluate(() => window.viewer.checked("panel-netlist"))).toBe(true);
  await expect(page.locator("#source .hl-line")).toContainText("X2");
  expect(await viewer.within(viewer.line(54))).toBe(true);
});

test("full-mode vertical floating toolbar works, stays non-overlapping in Minimal mode, and is absent in Embed", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const bar = page.locator("#viewer-toolbar");
  await expect(bar).toBeVisible();
  expect(await bar.evaluate((el) => getComputedStyle(el).flexDirection)).toBe("column");
  expect(await bar.locator("button").evaluateAll((bs) => bs.map((b) => b.id))).toEqual([
    "viewer-fit",
    "viewer-zoom-in",
    "viewer-zoom-out",
    "viewer-grid",
    "viewer-background",
    "viewer-usages",
    "viewer-groups",
    "viewer-currents",
    "viewer-comments",
  ]);
  await expect(bar.locator(".toolbar-sep")).toHaveCount(1);
  await expect(page.locator("#viewer-solve")).toHaveCount(0);
  await expect(page.locator("#viewer-minimal")).toHaveCount(0);

  // Zoom in, zoom out, fit
  const fitted = await viewer.viewBox();
  const widthOf = (vb) => Number(vb.split(" ")[2]);
  await page.locator("#viewer-zoom-in").click();
  await expect.poll(async () => widthOf(await viewer.viewBox())).toBeLessThan(widthOf(fitted));
  await page.locator("#viewer-fit").click();
  await expect.poll(() => viewer.viewBox()).toBe(fitted);

  // Grid toggle syncs aria-pressed and grid state
  const gridBtn = page.locator("#viewer-grid");
  await expect(gridBtn).toHaveAttribute("aria-pressed", "false");
  await gridBtn.click();
  await expect(gridBtn).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.viewer.grid.shown)).toBe(true);
  await gridBtn.click();
  await expect(gridBtn).toHaveAttribute("aria-pressed", "false");

  // Background toggle flips canvas background independently of UI theme
  const bgBtn = page.locator("#viewer-background");
  await expect(bgBtn).toHaveAttribute("aria-pressed", "false");
  await bgBtn.click();
  await expect(bgBtn).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("body")).toHaveAttribute("data-background", "dark");
  expect(await page.evaluate(() => window.viewer.theme)).toBe("system");

  // Overlay toggles (Usage, Group, Current directions) sync bidirectionally with shortcuts and panel controls.
  const usagesBtn = page.locator("#viewer-usages");
  const groupsBtn = page.locator("#viewer-groups");
  const currentsBtn = page.locator("#viewer-currents");
  await expect(usagesBtn).toHaveAttribute("aria-pressed", "false");
  await usagesBtn.click();
  await expect(usagesBtn).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(true);
  await page.locator("#canvas").click({ position: { x: 8, y: 8 } });
  await page.keyboard.press("Control+r");
  await expect(usagesBtn).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(false);

  await expect(groupsBtn).toHaveAttribute("aria-pressed", "false");
  await groupsBtn.click();
  await expect(groupsBtn).toHaveAttribute("aria-pressed", "true");
  await page.keyboard.press("7");
  await expect(page.locator("#solve-group-frames")).toBeChecked();
  await page.locator("#solve-group-frames").uncheck();
  await expect(groupsBtn).toHaveAttribute("aria-pressed", "false");

  await expect(currentsBtn).toHaveAttribute("aria-pressed", "false");
  await currentsBtn.click();
  await expect(currentsBtn).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.viewer.checked("toggle-currents"))).toBe(true);
  await page.locator("#canvas").click({ position: { x: 8, y: 8 } });
  await page.keyboard.press("Shift+R");
  await expect(currentsBtn).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.viewer.checked("toggle-currents"))).toBe(false);

  const commentsBtn = page.locator("#viewer-comments");
  await expect(commentsBtn).toHaveAttribute("title", "Show comments");
  await expect(commentsBtn).toHaveAttribute("aria-label", "Show comments");
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "true");
  await commentsBtn.click();
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(false);
  // Single-key C stays unbound and must not toggle comment visibility.
  await page.locator("#canvas").click({ position: { x: 8, y: 8 } });
  await page.keyboard.press("c");
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "false");
  await page.evaluate(() => window.viewer.command("toggle-comment-marks"));
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(true);

  // Minimal mode hides #viewer-toolbar and shows #minimal-toolbar with zero overlap
  await page.keyboard.press("m");
  await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
  await expect(page.locator("#viewer-toolbar")).toBeHidden();
  await expect(page.locator(".minimal-toolbar")).toBeVisible();
  await expect(page.locator(".canvas-toolbar:visible")).toHaveCount(1);

  await page.locator("#minimal-full").click();
  await expect(page.locator("#viewer-toolbar")).toBeVisible();
  await expect(page.locator(".minimal-toolbar")).toBeHidden();
  await expect(page.locator(".canvas-toolbar:visible")).toHaveCount(1);
  // Solve progress host sits clear of the top-right floating toolbar and never clips past the left edge even at 280px canvas width.
  expect(await page.locator("#solve-progress-host").evaluate((el) => getComputedStyle(el).right)).toBe("48px");
  await page.keyboard.press("Control+Shift+B");
  const split = await page.locator("#vsplit").boundingBox();
  await page.mouse.move(split.x + split.width / 2, split.y + split.height / 2);
  await page.mouse.down();
  await page.mouse.move(1199, split.y + split.height / 2, { steps: 6 });
  await page.mouse.up();
  const bounds = await page.evaluate(() => {
    const host = document.getElementById("solve-progress-host");
    const card = document.createElement("div");
    card.className = "solve-progress";
    card.textContent = "Solving…";
    host.append(card);
    const canvas = document.getElementById("canvas").getBoundingClientRect();
    const box = card.getBoundingClientRect();
    card.remove();
    return { canvasLeft: canvas.left, canvasRight: canvas.right, canvasWidth: canvas.width, cardLeft: box.left, cardRight: box.right };
  });
  expect(Math.round(bounds.canvasWidth)).toBe(280);
  expect(bounds.cardLeft).toBeGreaterThanOrEqual(bounds.canvasLeft + 7.5);
  expect(bounds.cardRight).toBeLessThanOrEqual(bounds.canvasRight - 47.5);
});

test("View > Theme and View > Background are strictly decoupled across all 4 combinations and agent settings", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "web" });

  const readColors = () => page.evaluate(() => {
    const root = getComputedStyle(document.documentElement);
    const body = getComputedStyle(document.body);
    const source = getComputedStyle(document.getElementById("source"));
    const rnlLine = document.querySelector("#source .rnl-line:not(.semantic-rnl):not(.inactive-line)");
    return {
      dataTheme: document.documentElement.dataset.theme,
      dataBg: document.body.dataset.background,
      uiBg: root.getPropertyValue("--bg").trim(),
      uiPanel: root.getPropertyValue("--panel").trim(),
      sourceBg: source.backgroundColor,
      sourceColor: source.color,
      rnlBg: rnlLine ? getComputedStyle(rnlLine).backgroundColor : "",
      canvasBg: body.getPropertyValue("--drawing-background").trim(),
      drawingInk: body.getPropertyValue("--drawing-ink").trim(),
      drawingAccent: body.getPropertyValue("--drawing-accent").trim(),
    };
  });

  // Helper to select a radio item inside View > Theme or View > Background
  const pickTheme = async (id) => {
    await page.getByRole("menuitem", { name: "View", exact: true }).click();
    await page.locator("#menubar .menu-item.opens", { hasText: "Theme" }).hover();
    await page.locator(`#menubar [data-id="${id}"]`).click();
  };
  const pickBackground = async (id) => {
    await page.getByRole("menuitem", { name: "View", exact: true }).click();
    await page.locator("#menubar .menu-item.opens", { hasText: "Background" }).hover();
    await page.locator(`#menubar [data-id="${id}"]`).click();
  };

  // Default is system
  expect(await page.evaluate(() => window.viewer.checked("theme-system"))).toBe(true);
  expect(await page.evaluate(() => window.rnlViewer.state().settings.theme)).toBe("system");

  // 1. Light UI + Light Canvas
  await pickTheme("theme-light");
  await pickBackground("background-light");
  let c = await readColors();
  expect(c).toMatchObject({
    dataTheme: "light", dataBg: "light", uiBg: "#f4f4f2",
    sourceBg: "rgb(255, 255, 255)", sourceColor: "rgb(0, 0, 0)", rnlBg: "rgb(225, 254, 233)",
    canvasBg: "#ffffff", drawingInk: "#1d1d1f",
  });

  // 2. Dark UI + Light Canvas (netlist follows dark UI, while --drawing-ink and --drawing-accent stay dark!)
  await pickTheme("theme-dark");
  c = await readColors();
  expect(c).toMatchObject({
    dataTheme: "dark", dataBg: "light", uiBg: "#1f1f22",
    sourceBg: "rgb(27, 28, 32)", sourceColor: "rgb(228, 230, 235)", rnlBg: "rgb(26, 46, 34)",
    canvasBg: "#ffffff", drawingInk: "#1d1d1f", drawingAccent: "#14345c",
  });

  // 3. Light UI + Dark Canvas (netlist stays light while schematic switches to dark canvas)
  await pickTheme("theme-light");
  await pickBackground("background-dark");
  c = await readColors();
  expect(c.dataTheme).toBe("light");
  expect(c.dataBg).toBe("dark");
  expect(c.uiBg).toBe("#f4f4f2");
  expect(c.sourceBg).toBe("rgb(255, 255, 255)");
  expect(c.sourceColor).toBe("rgb(0, 0, 0)");
  expect(c.rnlBg).toBe("rgb(225, 254, 233)");
  expect(c.canvasBg).toBe("#18181c");
  expect(c.drawingInk).not.toBe("#1d1d1f");
  expect(c.drawingAccent).toBe("#8fb4e6");

  // 4. Dark UI + Dark Canvas
  await pickTheme("theme-dark");
  c = await readColors();
  expect(c.dataTheme).toBe("dark");
  expect(c.dataBg).toBe("dark");
  expect(c.uiBg).toBe("#1f1f22");
  expect(c.sourceBg).toBe("rgb(27, 28, 32)");
  expect(c.sourceColor).toBe("rgb(228, 230, 235)");
  expect(c.rnlBg).toBe("rgb(26, 46, 34)");
  expect(c.canvasBg).toBe("#18181c");
  expect(c.drawingInk).not.toBe("#1d1d1f");

  // Persistence across reload preserves both independently
  await pickBackground("background-light");
  await viewer.open("04-hierarchy", { platform: "web" });
  c = await readColors();
  expect(c).toMatchObject({ dataTheme: "dark", dataBg: "light", drawingInk: "#1d1d1f" });
  expect(await page.evaluate(() => window.viewer.checked("theme-dark"))).toBe(true);

  // Agent API set-setting updates UI theme
  const res = await page.evaluate(() => window.rnlViewer.run("set-setting", { key: "theme", value: "light" }));
  expect(res).toMatchObject({ ok: true, result: { theme: "light" } });
  expect(await page.evaluate(() => window.rnlViewer.state().settings.theme)).toBe("light");

  // Explicit light ignores OS dark mode, while system follows live OS colorScheme switches immediately.
  await page.emulateMedia({ colorScheme: "dark" });
  expect(await readColors()).toMatchObject({ uiBg: "#f4f4f2", sourceBg: "rgb(255, 255, 255)" });
  await pickTheme("theme-system");
  expect(await readColors()).toMatchObject({ uiBg: "#1f1f22", sourceBg: "rgb(27, 28, 32)" });
  await page.emulateMedia({ colorScheme: "light" });
  expect(await readColors()).toMatchObject({ uiBg: "#f4f4f2", sourceBg: "rgb(255, 255, 255)" });

  // In-canvas links (.empty .solve-link and .canvas .old-version-link) follow drawing background and stay transparent on hover.
  await viewer.open("va-top", { platform: "desktop" });
  await page.evaluate(() => window.viewer.menuBar(true));
  const checkEmptyLinks = async (wantColor) => {
    const solveLink = page.locator("#empty .solve-link").first();
    await expect(solveLink).toBeVisible();
    await solveLink.hover();
    const got = await page.evaluate(() => {
      const empty = document.getElementById("empty");
      const s = empty.querySelector(".solve-link");
      const o = document.createElement("a");
      o.className = "old-version-link";
      o.textContent = "Old";
      empty.append(o);
      const res = {
        solveLink: getComputedStyle(s).color,
        solveHoverBg: getComputedStyle(s).backgroundColor,
        oldLink: getComputedStyle(o).color,
      };
      o.remove();
      return res;
    });
    expect(got).toEqual({ solveLink: wantColor, solveHoverBg: "rgba(0, 0, 0, 0)", oldLink: wantColor });
  };
  await pickTheme("theme-dark");
  await pickBackground("background-light");
  await checkEmptyLinks("rgb(20, 52, 92)");
  await pickTheme("theme-light");
  await pickBackground("background-dark");
  await checkEmptyLinks("rgb(143, 180, 230)");
});

test("capture 4 visual verification screenshots when RNL_UI_UPGRADE_SHOTS is set", async ({ page, viewer }) => {
  test.skip(!SHOT_DIR, "RNL_UI_UPGRADE_SHOTS not set");
  fs.mkdirSync(SHOT_DIR, { recursive: true });
  await page.setViewportSize({ width: 1440, height: 900 });
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await page.evaluate(() => window.viewer.menuBar(true));
  await viewer.click("X1");

  // 1. Light UI + Light Canvas + Dual Sidebars + Floating Vertical Toolbar
  await page.evaluate(() => {
    window.viewer.command("theme-light");
    window.viewer.command("background-light");
  });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(SHOT_DIR, "dual-sidebar-light-ui-light-canvas.png") });

  // 2. Dark UI + Light Canvas (proves decoupled UI theme vs bright readable schematic)
  await page.evaluate(() => {
    window.viewer.command("theme-dark");
    window.viewer.command("background-light");
  });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(SHOT_DIR, "dual-sidebar-dark-ui-light-canvas.png") });

  // 3. Light UI + Dark Canvas
  await page.evaluate(() => {
    window.viewer.command("theme-light");
    window.viewer.command("background-dark");
  });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(SHOT_DIR, "dual-sidebar-light-ui-dark-canvas.png") });

  // 4. Relocated panel + collapsed right sidebar showing edge expand rail
  await page.evaluate(() => {
    window.viewer.command("background-light");
    window.viewer.movePane("symbol", "left");
    window.viewer.command("toggle-right-sidebar");
  });
  await page.waitForTimeout(150);
  await page.screenshot({ path: path.join(SHOT_DIR, "panel-moved-and-rail.png") });
});
