import fs from "node:fs/promises";
import path from "node:path";
import { expect, showSource, test } from "../viewer.js";

const activeMatchText = (page) =>
  page.locator("#source .file:not([hidden]) mark.find-match.find-current").evaluateAll((els) =>
    els.map((el) => el.textContent).join(""),
  );

const activeMatchLine = (page) =>
  page.locator("#source .file:not([hidden]) .ln:has(mark.find-match.find-current)").first().getAttribute("data-line");

test("non-virtualized source find keeps focus while typing across debounces, navigating matches, clearing, and closing", async ({ page, viewer }, info) => {
  await viewer.open("04-hierarchy");
  expect(await page.evaluate(async () => (await import("./text.js")).fileViews[0].virtual)).toBe(false);

  await page.locator("#source").focus();
  await page.keyboard.press("Control+f");
  const query = page.locator("#netlist-query");
  const matches = page.locator("#netlist-matches");
  await expect(query).toBeFocused();

  // Type incrementally across multiple 100 ms debounce windows so live search fires repeatedly.
  await page.keyboard.type("pl");
  await expect(matches).toHaveText(/^1 \/ [2-9]\d*$/);
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("pl");
  expect(await page.evaluate(() => String(window.getSelection()))).toBe("");

  await page.keyboard.type("ac");
  await expect.poll(async () => (await activeMatchText(page)).toLowerCase()).toBe("plac");
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("plac");

  await page.keyboard.type("e");
  await expect.poll(async () => (await activeMatchText(page)).toLowerCase()).toBe("place");
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("place");
  expect(await page.evaluate(() => document.activeElement?.id)).toBe("netlist-query");

  // Enter / Shift+Enter step through matches without pulling focus out of #netlist-query.
  const firstCount = await matches.textContent();
  const total = Number(firstCount.split("/")[1].trim());
  expect(total).toBeGreaterThan(1);
  const firstLine = await activeMatchLine(page);

  await page.keyboard.press("Enter");
  await expect(matches).toHaveText(`2 / ${total}`);
  await expect(query).toBeFocused();
  const secondLine = await activeMatchLine(page);
  expect(secondLine).not.toBe(firstLine);

  await page.keyboard.press("Shift+Enter");
  await expect(matches).toHaveText(`1 / ${total}`);
  await expect(query).toBeFocused();
  expect(await activeMatchLine(page)).toBe(firstLine);

  // Clicking Next / Previous keeps focus and caret in #netlist-query so typing continues cleanly.
  await query.evaluate((el) => el.setSelectionRange(2, 2));
  await page.locator("#netlist-next").click();
  await expect(matches).toHaveText(`2 / ${total}`);
  await expect(query).toBeFocused();
  expect(await query.evaluate((el) => [el.selectionStart, el.selectionEnd])).toEqual([2, 2]);
  await page.locator("#netlist-previous").click();
  await expect(matches).toHaveText(`1 / ${total}`);
  await expect(query).toBeFocused();
  await page.keyboard.type("!");
  await expect(query).toHaveValue("pl!ace");
  await expect(query).toBeFocused();
  await page.keyboard.press("Backspace");
  await expect(query).toHaveValue("place");
  await expect(matches).toHaveText(`1 / ${total}`);

  // Shift+Enter during the pending 100 ms debounce immediately scans and lands on the last match.
  await query.evaluate((el) => {
    el.value = "place";
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", shiftKey: true, bubbles: true, cancelable: true }));
  });
  await expect(matches).toHaveText(`${total} / ${total}`);
  await expect(query).toBeFocused();
  await page.locator("#netlist-next").click();
  await expect(matches).toHaveText(`1 / ${total}`);

  // Escape during IME composition must not close the find bar.
  await query.evaluate((el) => {
    el.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", isComposing: true, bubbles: true, cancelable: true }));
  });
  await expect(page.locator("#netlist-find")).toBeVisible();
  await expect(query).toBeFocused();

  // Wide multi-token match scrolls its combined segment bounds cleanly inside the source viewport.
  await query.fill('@VERSION("0.4")');
  await expect.poll(() => activeMatchText(page)).toBe('@VERSION("0.4")');
  await expect(query).toBeFocused();
  const wideBounds = await page.evaluate(() => {
    const sourceRect = document.getElementById("source").getBoundingClientRect();
    const marks = [...document.querySelectorAll("#source .file:not([hidden]) mark.find-match.find-current")];
    const rects = marks.map((m) => m.getBoundingClientRect());
    return {
      count: rects.length,
      left: Math.min(...rects.map((r) => r.left)),
      right: Math.max(...rects.map((r) => r.right)),
      sourceLeft: sourceRect.left,
      sourceRight: sourceRect.right,
    };
  });
  expect(wideBounds.count).toBeGreaterThan(1);
  expect(wideBounds.left).toBeGreaterThanOrEqual(wideBounds.sourceLeft - 1);
  expect(wideBounds.right).toBeLessThanOrEqual(wideBounds.sourceRight + 1);

  // Restore "place" at 1 / total before optional screenshots and subsequent assertions.
  await query.fill("place");
  await expect(matches).toHaveText(`1 / ${total}`);
  await expect(query).toBeFocused();

  // Optional review screenshots in light and dark UI themes when requested.
  if (info.project.name === "chromium" && process.env.RNL_FIND_REVIEW_DIR) {
    await fs.mkdir(process.env.RNL_FIND_REVIEW_DIR, { recursive: true });
    await page.evaluate(() => window.viewer.command("theme-light"));
    await page.locator("#pane-netlist").screenshot({ path: path.join(process.env.RNL_FIND_REVIEW_DIR, "find-match-light.png") });
    await page.evaluate(() => window.viewer.command("theme-dark"));
    await page.locator("#pane-netlist").screenshot({ path: path.join(process.env.RNL_FIND_REVIEW_DIR, "find-match-dark.png") });
    await page.evaluate(() => window.viewer.command("theme-light"));
  }

  // Multi-token match preserves syntax spans, click-to-select, and seamless start/end mark classes.
  await query.fill("M1 out");
  await expect.poll(() => activeMatchText(page)).toBe("M1 out");
  await expect(matches).toHaveText(/^1 \/ \d+$/);
  await expect(query).toBeFocused();
  const segments = page.locator("#source .file:not([hidden]) mark.find-match.find-current");
  expect(await segments.count()).toBeGreaterThan(1);
  await expect(segments.first()).toHaveClass(/find-start/);
  await expect(segments.last()).toHaveClass(/find-end/);
  await expect(page.locator("#source .file:not([hidden]) span.s-inst.obj > mark.find-match.find-current")).toHaveText("M1");
  await page.locator("#source .file:not([hidden]) span.s-inst.obj > mark.find-match.find-current").click();
  await viewer.selected("instance M1 in amp");

  // Re-focus query and verify no-match and empty states clear highlights cleanly without losing focus.
  await query.focus();
  await query.fill("no-such-token-xyz");
  await expect(matches).toHaveText("No matches");
  await expect(query).toBeFocused();
  await expect(page.locator("#source mark.find-match")).toHaveCount(0);

  await query.fill("");
  await expect(matches).toHaveText("");
  await expect(query).toBeFocused();
  await expect(page.locator("#source mark.find-match")).toHaveCount(0);

  // Switching files, filtering, and closing clean up marks and restore focus to #source on Escape.
  await query.fill("place");
  await expect(matches).toHaveText(`1 / ${total}`);
  await expect(query).toBeFocused();
  await showSource(page, 1);
  await expect(page.locator("#source .file[hidden] mark.find-match")).toHaveCount(0);
  await showSource(page, 0);
  await expect(matches).toHaveText(`1 / ${total}`);

  await page.locator("#rnl-only").check();
  await expect(matches).toHaveText(/^1 \/ \d+$/);
  await page.locator("#rnl-only").uncheck();
  await expect(matches).toHaveText(`1 / ${total}`);

  // Tabbing onto a find-bar button and pressing Escape closes find without clearing canvas selection.
  await page.locator("#netlist-next").focus();
  await expect(page.locator("#netlist-next")).toBeFocused();
  await page.keyboard.press("Escape");
  await expect(page.locator("#netlist-find")).toBeHidden();
  await expect(page.locator("#source mark.find-match")).toHaveCount(0);
  await expect(page.locator("#source")).toBeFocused();
  await viewer.selected("instance M1 in amp");
});

test("virtualized source find keeps focus across debounced typing, existing selection, and row recycling", async ({ page, viewer }) => {
  await viewer.open("virtual");
  expect(await page.evaluate(async () => (await import("./text.js")).fileViews[0].virtual)).toBe(true);

  // Hold a VirtualSelection in #source before Ctrl+F so refresh() during reveal cannot steal focus back.
  await page.locator("#source").focus();
  await page.keyboard.press("Control+a");

  await page.keyboard.press("Control+f");
  const query = page.locator("#netlist-query");
  const matches = page.locator("#netlist-matches");
  await expect(query).toBeFocused();

  await page.keyboard.type("suf");
  await expect(matches).toHaveText(/^1 \/ \d+$/);
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("suf");

  await page.keyboard.type("fix 12");
  await expect.poll(() => activeMatchText(page)).toBe("suffix 12");
  await expect(matches).toHaveText(/^1 \/ \d+$/);
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("suffix 12");

  await page.keyboard.type("99");
  await expect(matches).toHaveText("1 / 1");
  await expect(query).toBeFocused();
  await expect(query).toHaveValue("suffix 1299");
  expect(await activeMatchText(page)).toBe("suffix 1299");

  const targetLine = Number(await activeMatchLine(page));
  expect(targetLine).toBeGreaterThan(1000);
  await expect.poll(() => viewer.within(viewer.line(targetLine))).toBe(true);

  // Recycle the matched row out of the DOM, then navigate with Enter to verify highlight restoration and focus retention.
  await page.locator("#source").evaluate((s) => { s.scrollTop = 0; });
  await expect(viewer.line(targetLine)).toHaveCount(0);
  await expect(query).toBeFocused();
  await page.keyboard.press("Enter");
  await expect.poll(() => viewer.within(viewer.line(targetLine))).toBe(true);
  await expect(query).toBeFocused();
  expect(await activeMatchText(page)).toBe("suffix 1299");

  // Entering edit mode hides find and cleans up highlight marks.
  await page.keyboard.press("Control+q");
  await expect(page.locator("#netlist-find")).toBeHidden();
  await expect(page.locator("#source mark.find-match")).toHaveCount(0);
  await page.keyboard.press("Control+q");

  // Reopen find and close via Escape.
  await page.keyboard.press("Control+f");
  await expect(query).toBeFocused();
  await expect(matches).toHaveText("1 / 1");
  await page.keyboard.press("Escape");
  await expect(page.locator("#netlist-find")).toBeHidden();
  await expect(page.locator("#source mark.find-match")).toHaveCount(0);
  await expect(page.locator("#source")).toBeFocused();
});

test("other viewer search and filter inputs keep focus while typing", async ({ page, viewer }) => {
  await viewer.open("symbol-inspector");

  // Hierarchy #search
  await page.locator("#tab-hierarchy").click();
  const hierSearch = page.locator("#search");
  await hierSearch.click();
  await page.keyboard.type("le");
  await expect(hierSearch).toBeFocused();
  await page.keyboard.type("af");
  await expect(hierSearch).toBeFocused();
  await expect(hierSearch).toHaveValue("leaf");

  // Unplaced #unplaced-search
  await page.locator("#tab-unplaced").click();
  const unplacedSearch = page.locator("#unplaced-search");
  await unplacedSearch.click();
  await page.keyboard.type("Xun");
  await expect(unplacedSearch).toBeFocused();
  await page.keyboard.type("placed");
  await expect(unplacedSearch).toBeFocused();
  await expect(unplacedSearch).toHaveValue("Xunplaced");

  // Comments #comments-search
  await page.locator("#tab-comments").click();
  await page.locator("#comments-search-button").click();
  const commentsSearch = page.locator("#comments-search");
  await expect(commentsSearch).toBeFocused();
  await page.keyboard.type("check");
  await expect(commentsSearch).toBeFocused();
  await expect(commentsSearch).toHaveValue("check");
  await page.keyboard.press("Escape");

  // Solve constraints #constraints-filter
  await viewer.open("T4-miller-conflicts");
  await page.locator("#tab-solve").click();
  const constraintsFilter = page.locator("#constraints-filter");
  await expect(constraintsFilter).toBeVisible();
  await constraintsFilter.click();
  await page.keyboard.type("al");
  await expect(constraintsFilter).toBeFocused();
  await page.keyboard.type("ign");
  await expect(constraintsFilter).toBeFocused();
  await expect(constraintsFilter).toHaveValue("align");
});
