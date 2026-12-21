// The side panel and its parts: the splitters within their limits and kept for the next start, the
// side panel and the problems folded, the folded problems' header within reach, and the narrowest
// side panel beside its splitter, with its file tabs within reach and scrolled by the wheel.

import { expect, test } from "../viewer.js";

/** The size of an element in page pixels: "width" or "height". */
function size(page, selector, side) {
  return page.locator(selector).evaluate((e, side) => e.getBoundingClientRect()[side], side);
}

/** Drag a splitter by its middle to a page point; `x` or `y` may be left as it is. */
async function dragSplitter(page, viewer, selector, to) {
  const from = await viewer.middle(page.locator(selector));
  await viewer.drag(from, { x: to.x ?? from.x, y: to.y ?? from.y });
}

test("the side panel's splitter stays within its limits, and the width is kept", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  // Collapse the right dock so the left splitter exercises the full single-dock range alongside the 18 px right rail.
  await page.keyboard.press("Control+Shift+B");
  expect(await size(page, "#sidebar", "width")).toBe(336);
  // as narrow as 220 pixels
  await dragSplitter(page, viewer, "#vsplit", { x: 0 });
  expect(await size(page, "#sidebar", "width")).toBe(220);
  expect(await viewer.stored("sidebar-width")).toBe(220);
  // as wide as leaves the drawing 280 pixels alongside the 5 px splitter and 18 px right edge rail (1200 - 280 - 5 - 18 = 897)
  await dragSplitter(page, viewer, "#vsplit", { x: 1199 });
  expect(await size(page, "#sidebar", "width")).toBe(897);
  expect(await viewer.stored("sidebar-width")).toBe(897);
  await dragSplitter(page, viewer, "#vsplit", { x: 600 });
  const width = await size(page, "#sidebar", "width");
  expect(Math.abs(width - 600)).toBeLessThanOrEqual(3);
  expect(await viewer.stored("sidebar-width")).toBe(width);
  // the drawing has the rest, and its view follows
  await expect.poll(() => size(page, "#canvas", "width")).toBe(1200 - width - 5 - 18);

  await viewer.open("04-hierarchy");
  expect(await size(page, "#sidebar", "width")).toBe(width);
  // a narrower window leaves the drawing its 280 pixels (800 - 280 - 5 - 18 = 497)
  await page.setViewportSize({ width: 800, height: 800 });
  await expect.poll(() => size(page, "#sidebar", "width")).toBe(497);
  await expect.poll(() => size(page, "#canvas", "width")).toBe(280);
});

test("the problems' splitter stays within its limits, and the height is kept", async ({ page, viewer }) => {
  await viewer.open("12-diagnostics");
  expect(await size(page, "#problems-body", "height")).toBe(180);
  // the text keeps 120 pixels, less the splitter and the borders
  await dragSplitter(page, viewer, "#hsplit", { y: 0 });
  const tallest = await size(page, "#problems-body", "height");
  expect(tallest).toBeGreaterThan(180);
  expect(await size(page, "#source", "height")).toBeGreaterThanOrEqual(110);
  expect(await size(page, "#source", "height")).toBeLessThanOrEqual(120);
  expect(await viewer.stored("problems-height")).toBe(tallest);
  // the problems keep 60
  await dragSplitter(page, viewer, "#hsplit", { y: 799 });
  expect(await size(page, "#problems-body", "height")).toBe(60);
  expect(await viewer.stored("problems-height")).toBe(60);

  await viewer.open("12-diagnostics");
  expect(await size(page, "#problems-body", "height")).toBe(60);
});

test("the index's splitter stays within its limits, and the height and the view are kept", async ({ page, viewer }) => {
  await viewer.open("subcircuits");
  await page.locator("#tab-hierarchy").click();
  expect(await viewer.stored("side-pane")).toBe("hierarchy");
  expect(await size(page, "#index-section", "height")).toBe(260);
  // the tree keeps 100 pixels, less the splitter
  await dragSplitter(page, viewer, "#hsplit2", { y: 0 });
  const tallest = await size(page, "#index-section", "height");
  expect(tallest).toBeGreaterThan(260);
  expect(await size(page, "#tree", "height")).toBeGreaterThanOrEqual(94);
  expect(await size(page, "#tree", "height")).toBeLessThanOrEqual(100);
  expect(await viewer.stored("index-height")).toBe(tallest);
  // the index keeps 120
  await dragSplitter(page, viewer, "#hsplit2", { y: 799 });
  expect(await size(page, "#index-section", "height")).toBe(120);
  expect(await viewer.stored("index-height")).toBe(120);

  await viewer.open("subcircuits");
  await expect(page.locator("#pane-hierarchy")).toBeVisible();
  expect(await size(page, "#index-section", "height")).toBe(120);
});

test("the buttons and Ctrl+B hide and show the side panel, which stays so", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  await expect(page.locator("#show-sidebar")).toBeHidden();
  await page.locator("#hide-sidebar").click();
  await expect(page.locator("#sidebar")).toBeHidden();
  await expect(page.locator("#vsplit")).toBeHidden();
  // With left collapsed (18 px rail) and right open (276 px + 5 px splitter), the canvas takes the remainder.
  await expect.poll(() => size(page, "#canvas", "width")).toBe(1200 - 18 - 5 - 276);
  await page.keyboard.press("Control+Shift+B");
  await expect.poll(() => size(page, "#canvas", "width")).toBe(1200 - 18 - 18);
  expect(await viewer.stored("sidebar-shown")).toBe(false);

  await viewer.open("04-hierarchy");
  await expect(page.locator("#sidebar")).toBeHidden();
  await page.locator("#show-sidebar").click();
  await expect(page.locator("#sidebar")).toBeVisible();
  expect(await size(page, "#sidebar", "width")).toBe(336);
  expect(await viewer.stored("sidebar-shown")).toBe(true);
  await page.keyboard.press("Control+B");
  await expect(page.locator("#sidebar")).toBeHidden();
  await page.keyboard.press("Control+B");
  await expect(page.locator("#sidebar")).toBeVisible();
});

test("the folded problems keep their header within reach, above the status bar", async ({ page, viewer }) => {
  await viewer.open("12-diagnostics");
  const head = page.locator("#problems-head");
  /** Whether the header is on screen above the status bar, and is what a click there hits. */
  const reachable = () =>
    head.evaluate((h) => {
      const [b, bar] = [h.getBoundingClientRect(), document.querySelector(".statusbar").getBoundingClientRect()];
      const hit = document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2);
      return b.height > 0 && b.bottom <= bar.top + 0.5 && !!hit && h.contains(hit);
    });
  expect(await reachable()).toBe(true);
  await page.keyboard.press("Control+Shift+M");
  await expect(head).toHaveAttribute("aria-expanded", "false");
  await expect(page.locator("#problems-body")).toBeHidden();
  await expect(page.locator("#hsplit")).toBeHidden();
  expect(await reachable()).toBe(true);
  expect(await viewer.stored("problems-shown")).toBe(false);
  // the text takes the room
  const [source, headBox] = [await page.locator("#source").boundingBox(), await head.boundingBox()];
  expect(Math.abs(source.y + source.height - headBox.y)).toBeLessThanOrEqual(1);

  // in a low window too
  await page.setViewportSize({ width: 1200, height: 360 });
  await expect.poll(reachable).toBe(true);
  // (its title: the counts in the middle of it are switches of their own)
  await head.locator(".pane-title").click();
  await expect(head).toHaveAttribute("aria-expanded", "true");
  await expect(page.locator("#problems-body")).toBeVisible();
  expect(await viewer.stored("problems-shown")).toBe(true);
  // the stored folding is kept for the next start
  await head.locator(".pane-title").click();
  await viewer.open("12-diagnostics");
  await expect(head).toHaveAttribute("aria-expanded", "false");
  await expect.poll(reachable).toBe(true);
});

test("at its narrowest the side panel stays beside its splitter", async ({ page, viewer }) => {
  /**
   * Whether the parts of the side panel's view keep within its width, and a press on the splitter
   * reaches it all along its height.
   */
  const apart = () =>
    page.evaluate(() => {
      const box = (el) => el.getBoundingClientRect();
      const sideEl = document.getElementById("sidebar");
      const [side, split, drawing] = [box(sideEl), box(document.getElementById("vsplit")), box(document.querySelector(".drawing"))];
      const parts = [".side-head", ".pane:not([hidden])", ".pane:not([hidden]) > *", "#problems-head", "#hide-sidebar"];
      const wide = [...sideEl.querySelectorAll(parts.join(", "))].filter((e) => box(e).width > 0 && box(e).right > side.right + 0.5);
      const covered = [];
      for (let y = split.top + 10; y < split.bottom; y += 20) {
        if (document.elementFromPoint(split.left + split.width / 2, y) !== document.getElementById("vsplit")) covered.push(Math.round(y));
      }
      return {
        width: side.width,
        wide: wide.map((e) => e.id || e.className),
        covered,
        drawing: drawing.left >= split.right - 0.5,
      };
    });
  const want = { width: 220, wide: [], covered: [], drawing: true };
  // a long file name and the failed statements' box make the file bar wide
  await viewer.open("12-diagnostics");
  await dragSplitter(page, viewer, "#vsplit", { x: 0 });
  expect(await apart()).toEqual(want);
  await page.locator("#tab-hierarchy").click();
  expect(await apart()).toEqual(want);
  await page.locator("#tab-netlist").click();
  await viewer.open("04-hierarchy");
  expect(await apart()).toEqual(want);
  // and the splitter still drags
  await dragSplitter(page, viewer, "#vsplit", { x: 500 });
  expect(Math.abs((await size(page, "#sidebar", "width")) - 500)).toBeLessThanOrEqual(3);
});

test("one top filename and both toggles remain reachable in a narrow panel", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  await dragSplitter(page, viewer, "#vsplit", { x: 0 });
  await expect(page.locator("#netlist-file")).toHaveText(/04-hierarchy\.sp$/);
  await expect(page.locator("#file-tabs")).toHaveCount(0);
  await expect(page.locator('#choose-source')).toHaveCount(0);
  for (const id of ['netlist-file', 'auto-include', 'show-failed', 'semantics-only', 'tab-symbol', 'tab-unplaced']) {
    expect(await page.locator(`#${id}`).evaluate(el => {
      const r = el.getBoundingClientRect();
      return el.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2));
    })).toBe(true);
  }
  const colors = await page.locator('#file-bar input').evaluateAll(es => es.map(e => getComputedStyle(e).accentColor));
  expect(colors[0]).toBe(colors[1]);
  expect(await page.locator('.failed-toggle').evaluate(label => {
    const check = label.querySelector('input').getBoundingClientRect();
    const caption = label.querySelector('.caption').getBoundingClientRect();
    return Math.abs((check.top + check.bottom) / 2 - (caption.top + caption.bottom) / 2) < 2;
  })).toBe(true);
});

test("the plain filename follows the circuit and the controls stay below its path", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  await dragSplitter(page, viewer, "#vsplit", { x: 0 });
  await page.locator("#tab-hierarchy").click();
  await page.locator("#index .index-row", { hasText: "rdiv" }).click();
  await page.locator("#tab-netlist").click();
  await expect(page.locator("#source-file")).toBeHidden();
  await expect(page.locator("#source-file")).toHaveText("04-hierarchy-lib.inc");
  await expect(page.locator("#netlist-file")).toHaveText(/04-hierarchy-lib\.inc$/);
  await expect(page.locator("#choose-source")).toHaveCount(0);
  expect(await page.locator('#netlist-file').evaluate(el => el.tagName)).toBe('SPAN');
  expect(await page.locator('.netlist-options').evaluate(el => el.getBoundingClientRect().top >= document.getElementById('netlist-file').getBoundingClientRect().bottom)).toBe(true);
  await expect(page.locator("#source-file")).toBeHidden();
  await expect(viewer.line(3)).toHaveText(/subckt rdiv/);
  await page.locator("#tab-hierarchy").click();
  await page.locator('#tree .tree-row[data-path="0"]').click();
  await page.locator("#tab-netlist").click();
  await expect(page.locator("#netlist-file")).toHaveText(/04-hierarchy\.sp$/);
  await expect(viewer.line(53)).toHaveText(/X1 a b vdd 0 amp/);
});

test("the problems' severity column is as wide as the widest name, so that a language's longer names do not run into the messages", async ({ page, viewer }) => {
  await viewer.open("12-diagnostics");
  await page.locator("#tab-netlist").click();
  const rows = page.locator("#diags .diag:not(.package-hint)");
  expect(await rows.count()).toBeGreaterThan(2);
  const measure = () => page.evaluate(() => [...document.querySelectorAll("#diags .diag:not(.package-hint)")].map((row) => {
    // the first column after the severity's: the tag's, which a row without a tag leaves empty, or the number's
    const msg = row.querySelector(".code").getBoundingClientRect();
    // the name's own text, not its cell: a name wider than the column overflows the cell, and its
    // lines are not the cell's height, which a longer message stretches
    const text = document.createRange();
    text.selectNodeContents(row.querySelector(".sev"));
    return { sevRight: text.getBoundingClientRect().right, msgLeft: msg.left, wrapped: text.getClientRects().length > 1 };
  }));
  // as it is: every message starts at the same place, after its severity
  const before = await measure();
  expect(new Set(before.map((r) => Math.round(r.msgLeft))).size).toBe(1);
  expect(before.every((r) => r.sevRight <= r.msgLeft)).toBe(true);
  // a name wider than the column was (Spanish "advertencia", French "avertissement"), in one row
  await page.evaluate(() => { document.querySelector("#diags .diag:not(.package-hint) .sev").textContent = "avertissement"; });
  const after = await measure();
  expect(after.every((r) => r.sevRight <= r.msgLeft), "no name runs into its message").toBe(true);
  expect(new Set(after.map((r) => Math.round(r.msgLeft))).size, "the messages stay in one column").toBe(1);
  expect(after[0].msgLeft).toBeGreaterThan(before[0].msgLeft);
  expect(after.some((r) => r.wrapped)).toBe(false);
});
