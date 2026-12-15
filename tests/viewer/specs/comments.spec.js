// The comments of a level (2.10): their marks on a layer of the page's own (apps/viewer-ui/comment-marks.js), and the
// Comments view of the side panel (comments-panel.js), a card to a thread (comment-card.js), from `Level.comments` as
// the core reads them. The fixture, inputs/comments-04.sp, has a resolved thread of three on #R1, open comments on #R2,
// on the level and on the net b, one whose anchor #R9 is not found and one whose anchor #R4 has no position.

import { expect, test } from "../viewer.js";

const marks = (page) => page.locator("#canvas g.comment-marks > g.comment");
// The sketch editor can precede the thread cards when a stroke is selected.
const cards = (page) => page.locator("#comments-list .comment-card[data-thread]");

/** Choose an item of the Filter menu of the Comments view. */
async function filter(page, label) {
  await page.locator("#comments-filter").click();
  await page.locator(".comment-menu button", { hasText: new RegExp(`^${label}$`) }).click();
}

for (const platform of ["web", "desktop"]) {
  test.describe(`on the ${platform}`, () => {
    test("the marks of the open comments are drawn at their anchors, in the drawing's pixels", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      // c4 (#R2), c5 (the level) and c6 (&b); the thread of #R1 is resolved, #R9 is not found and #R4 has no position
      await expect(marks(page)).toHaveCount(3);
      expect(await marks(page).evaluateAll((gs) => gs.map((g) => g.dataset.comment))).toEqual(["c4", "c5", "c6"]);
      // the net's rectangle is at absolute coordinates: (7, -1) to (17, 1), 14 pixels a unit, y down
      const rect = page.locator('#canvas g.comment[data-comment="c6"] rect:not(.hit)');
      expect(await rect.evaluate((r) => ["x", "y", "width", "height"].map((a) => Number(r.getAttribute(a))))).toEqual([98, -14, 140, 28]);
      // The crosshair is two units above R2, at its original location even at a non-unit zoom.
      const dot = page.locator('#canvas g.comment[data-comment="c4"] .comment-point circle');
      const centre = await viewer.middle(dot);
      const at = await viewer.point(112, -28);
      expect(centre.x).toBeCloseTo(at.x, 2);
      expect(centre.y).toBeCloseTo(at.y, 2);
      await expect(page.locator('#canvas g.comment[data-comment="c4"] text')).toHaveText("tap");
      // the level's comment: an arrow with its head, an ellipse, an arc and a curve
      const kinds = await page.locator('#canvas g.comment[data-comment="c5"] > :not(.hit)').evaluateAll((els) => els.map((e) => e.localName + (e.classList.contains("head") ? ".head" : "")));
      expect(kinds).toEqual(["path", "path.head", "ellipse", "path", "path"]);
      // the layer takes the pointer only on its marks' lines and its badges (comment-float.js opens them)
      expect(await page.locator("#canvas g.comment-marks").evaluate((g) => getComputedStyle(g).pointerEvents)).toBe("none");
      expect(await page.locator('#canvas g.comment[data-comment="c6"] .hit').evaluate((r) => getComputedStyle(r).pointerEvents)).toBe("stroke");
    });

    test("Filter lists and draws the open, the resolved or all threads, a resolved one faint, and the choice is kept", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(cards(page)).toHaveCount(5);
      await filter(page, "Resolved");
      await expect(cards(page)).toHaveCount(1);
      await expect(marks(page)).toHaveCount(1);
      await filter(page, "All");
      await expect(cards(page)).toHaveCount(6);
      await expect(marks(page)).toHaveCount(4);
      await expect(page.locator('#canvas g.comment.resolved[data-comment="c1"]')).toHaveCount(1);
      await expect(page.locator("#comments-filter")).toHaveClass(/\bon\b/);
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(cards(page)).toHaveCount(6);
    });

    test("View > Show Comment Marks starts on, hides the layer, and the choice is kept", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(true);
      if (platform === "web") {
        await viewer.menuTitle("View").click();
        const item = page.locator('.menu-item[data-id="toggle-comment-marks"]');
        await expect(item.locator(".label")).toHaveText("Show Comment Marks");
        await item.click();
      } else {
        await page.evaluate(() => window.fakeShell.menu("toggle-comment-marks"));
      }
      await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);
      await viewer.open("comments-04", { platform });
      expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(false);
      await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);
      expect(await viewer.calls("setCheck")).toEqual(expect.arrayContaining([["toggle-comment-marks", false]]));
      await page.evaluate(() => window.viewer.command("toggle-comment-marks"));
      await expect(marks(page)).toHaveCount(3);
    });

    test("the Comments view lists a card to a thread, the anchors not found under No target, and why marks are not drawn", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await expect(page.locator("#comments-tab-count")).toHaveText(" (5)");
      await page.keyboard.press("8");
      await expect(page.locator("#pane-comments")).toBeVisible();
      // the open threads, as the tab counts them, and all of them
      await expect(page.locator("#comments-count")).toHaveText("5 open · 6 comments");
      // in the core's order, by time; the threads whose anchors are found first, then those under No target
      expect(await cards(page).locator(".comment-anchor").allTextContents()).toEqual(["#R2", "This level", "&b", "#R4", "#R9"]);
      await expect(page.locator("#comments-list .comments-subhead")).toHaveText("No target");
      const lost = cards(page).last();
      await expect(lost.locator(".comment-about .comment-state")).toHaveText("no target");
      await expect(lost.locator(".comment-text")).toHaveText("Where did R9 go?");
      const unplaced = cards(page).nth(3);
      await expect(unplaced.locator(".comment-about .comment-state")).toHaveText("not placed");
      await expect(unplaced.locator(".comment-hint")).toHaveText("#R4 has no position yet, so the marks of this thread are not drawn.");
      const first = cards(page).first();
      await expect(first.locator(".comment-by")).toHaveText("reviewer");
      await expect(first.locator(".comment-avatar")).toHaveText("R");
      // the time short, in the user's zone; in full, as written, on pointing at it
      await expect(first.locator(".comment-time")).toHaveAttribute("title", "2026-12-07 10:05 UTC");
      await expect(first.locator(".comment-time")).not.toHaveText("");
      // a comment with no name says so
      await expect(cards(page).nth(2).locator(".comment-by")).toHaveText("No name");
      // the hints are in Problems, as the core gives them
      const codes = await page.evaluate(() => window.viewer.doc.diagnostics.map((d) => d.code));
      expect(codes).toEqual(expect.arrayContaining(["RNL2500", "RNL2501"]));
    });

    test("a card lists its replies in order, set in, with their line breaks", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await filter(page, "All");
      const card = cards(page).filter({ hasText: "Why 1k here?" });
      await expect(card.locator(".comment-entry")).toHaveCount(3);
      await expect(card.locator(".comment-entry.reply")).toHaveCount(2);
      expect(await card.locator(".comment-text").allTextContents()).toEqual(["Why 1k here?", "It sets the bias.\nChanged nothing.", "Fine."]);
      await expect(card.locator(".comment-about .comment-state")).toHaveText("resolved");
    });

    test("pointing at a card marks its marks; picking it opens it, selects its anchor and marks its marks", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      const card = cards(page).first();
      await card.hover();
      await expect(page.locator("#canvas g.comment.focus")).toHaveAttribute("data-comment", "c4");
      await expect(card.locator(".comment-reply-box")).toHaveCount(0);
      await card.click({ position: { x: 120, y: 12 } });
      await expect(page.locator("#selection b")).toHaveText("R2");
      await expect(cards(page).first()).toHaveClass(/\bopen\b/);
      await expect(cards(page).first().locator(".comment-reply-box")).toHaveCount(1);
      await expect(page.locator("#canvas g.comment.active")).toHaveAttribute("data-comment", "c4");
      // Only one list entry expands, while both floating cards stay open.
      await cards(page).nth(1).click({ position: { x: 120, y: 12 } });
      await expect(page.locator("#comments-list .comment-card.open")).toHaveCount(1);
      await expect(page.locator("#canvas .comment-float")).toHaveCount(2);
      await expect(page.locator("#canvas g.comment.active")).toHaveAttribute("data-comment", "c5");
      // the record in the netlist, from a comment's "…" menu
      await cards(page).first().locator(".comment-more-button").click();
      await page.locator(".comment-menu button", { hasText: "Show in the netlist (comments-04.sp:17)" }).click();
      await expect(page.locator("#pane-netlist")).toBeVisible();
    });

    test("Search finds threads by their words, names and anchors; Sort by position orders them top to bottom", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await page.locator("#comments-search-button").click();
      await page.locator("#comments-search").fill("tap");
      await expect(cards(page)).toHaveCount(1);
      await expect(page.locator("#comments-count")).toHaveText("5 open · 6 comments · 1 shown");
      await page.locator("#comments-search").fill("&B");
      expect(await cards(page).locator(".comment-anchor").allTextContents()).toEqual(["&b"]);
      await page.locator("#comments-search").press("Escape");
      await expect(page.locator("#comments-search-row")).toBeHidden();
      await expect(cards(page)).toHaveCount(5);
      await page.locator("#comments-sort").click();
      await page.locator(".comment-menu button", { hasText: "By position on the drawing" }).click();
      // R2's box is above the net b's and the level's arrow; the threads with no place come last
      const order = await cards(page).locator(".comment-anchor").allTextContents();
      expect(order.slice(-2)).toEqual(["#R4", "#R9"]);
      expect(order.indexOf("#R2")).toBeLessThan(order.indexOf("&b"));
    });

    test("Filter by who wrote them", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await filter(page, "All");
      await filter(page, "agent");
      expect(await cards(page).locator(".comment-text").first().textContent()).toBe("Why 1k here?");
      await expect(cards(page)).toHaveCount(1);
      await filter(page, "Everyone");
      await expect(cards(page)).toHaveCount(6);
    });
  });
}

test("a level with more marks than the layer draws leaves whole comments out, and counts their marks", async ({ page, viewer }) => {
  await viewer.open("comments-04", { platform: "web" });
  const result = await page.evaluate(async () => {
    const { drawnComments, MAX_MARKS } = await import("./comments.js");
    const mark = { kind: "LINE", points: [[0, 0], [1, 1]], text: null, params: {} };
    const comment = (k, n) => ({ id: `x${k}`, reply: null, by: null, time: null, resolved: false, text: "t", anchor: null, target: null, origin: [0, 0], marks: Array(n).fill(mark), file: "f", file_index: 0, line: k });
    const comments = [comment(0, MAX_MARKS - 1), comment(1, 2), comment(2, 1)];
    const { drawn, skipped } = drawnComments({ comments });
    return { drawn: drawn.map((d) => d.comment.id), skipped };
  });
  expect(result).toEqual({ drawn: ["x0", "x2"], skipped: 2 });
});

test("a comment's short time: the hour today, the day this year, the date before", async ({ page, viewer }) => {
  await viewer.open("comments-04", { platform: "web" });
  const shown = await page.evaluate(async () => {
    const { shortTime } = await import("./comment-card.js");
    const now = new Date("2026-12-09T12:00:00Z");
    return [shortTime("2026-12-09T11:30Z", now), shortTime("2026-03-01T08:00Z", now), shortTime("2025-03-01T08:00Z", now), shortTime("soon", now)];
  });
  expect(shown[0]).toMatch(/\d\d:\d\d/);
  expect(shown[1]).toMatch(/Mar/);
  expect(shown[2]).toMatch(/2025/);
  expect(shown[3]).toBe("soon");
});
