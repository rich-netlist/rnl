// The comments of a level (2.10): their marks on a layer of the page's own (apps/viewer-ui/comment-marks.js), and the
// Comments view of the side panel (comments-panel.js), from `Level.comments` as the core reads them. The fixture,
// inputs/comments-04.sp, has a resolved thread of three on #R1, open comments on #R2, on the level and on the net b, one
// whose anchor #R9 is not found and one whose anchor #R4 has no position.

import { expect, test } from "../viewer.js";

const marks = (page) => page.locator("#canvas g.comment-marks > g.comment");
const threads = (page) => page.locator("#comments-list .comment-thread");

for (const platform of ["web", "desktop"]) {
  test.describe(`on the ${platform}`, () => {
    test("the marks of the open comments are drawn at their anchors, in the drawing's pixels", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      // c4 (#R2), c5 (the level) and c6 (&b); the thread of #R1 is resolved, #R9 is not found and #R4 has no position
      await expect(marks(page)).toHaveCount(3);
      expect(await marks(page).evaluateAll((gs) => gs.map((g) => g.dataset.comment))).toEqual(["c4", "c5", "c6"]);
      // the net's rectangle is at absolute coordinates: (7, -1) to (17, 1), 14 pixels a unit, y down
      const rect = page.locator('#canvas g.comment[data-comment="c6"] rect');
      expect(await rect.evaluate((r) => ["x", "y", "width", "height"].map((a) => Number(r.getAttribute(a))))).toEqual([98, -14, 140, 28]);
      // the point on #R2, at (8, 0): its circle at (0, 2) from it, and its text
      const circle = page.locator('#canvas g.comment[data-comment="c4"] circle');
      expect(await circle.evaluate((c) => ["cx", "cy", "r"].map((a) => Number(c.getAttribute(a))))).toEqual([112, -28, 7]);
      await expect(page.locator('#canvas g.comment[data-comment="c4"] text')).toHaveText("tap");
      // the level's comment: an arrow with its head, an ellipse, an arc and a curve
      const kinds = await page.locator('#canvas g.comment[data-comment="c5"] > *').evaluateAll((els) => els.map((e) => e.localName + (e.classList.contains("head") ? ".head" : "")));
      expect(kinds).toEqual(["path", "path.head", "ellipse", "path", "path"]);
      // the layer takes no pointer events and is not part of the core's drawing
      expect(await page.locator("#canvas g.comment-marks").getAttribute("pointer-events")).toBe("none");
    });

    test("Show resolved lists and draws a resolved thread, faint, and the choice is kept", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(threads(page)).toHaveCount(5);
      await page.locator("#comments-resolved").check();
      await expect(threads(page)).toHaveCount(6);
      await expect(marks(page)).toHaveCount(4);
      await expect(page.locator('#canvas g.comment.resolved[data-comment="c1"]')).toHaveCount(1);
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(page.locator("#comments-resolved")).toBeChecked();
      await expect(threads(page)).toHaveCount(6);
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

    test("the Comments view lists the threads, the anchors not found under No target, and why marks are not drawn", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await expect(page.locator("#comments-tab-count")).toHaveText(" (5)");
      await page.keyboard.press("8");
      await expect(page.locator("#pane-comments")).toBeVisible();
      await expect(page.locator("#comments-count")).toHaveText("5 open, 1 resolved");
      // in the core's order, by time; the threads whose anchors are found first, then those under No target
      expect(await threads(page).locator(".comment-anchor").allTextContents()).toEqual(["#R2", "This level", "&b", "#R4", "#R9"]);
      await expect(page.locator("#comments-list .comments-subhead")).toHaveText("No target");
      const lost = threads(page).last();
      await expect(lost.locator(".comment-state")).toHaveText("no target");
      await expect(lost.locator(".comment-text")).toHaveText("Where did R9 go?");
      const unplaced = threads(page).nth(3);
      await expect(unplaced.locator(".comment-state")).toHaveText("not placed");
      await expect(unplaced.locator(".comment-hint")).toHaveText("#R4 has no position yet, so the marks of this thread are not drawn.");
      const first = threads(page).first();
      await expect(first.locator(".comment-by")).toHaveText("reviewer");
      await expect(first.locator(".comment-time")).toHaveText("2026-12-07 10:05 UTC");
      await expect(first.locator(".comment-where")).toHaveText("comments-04.sp:17");
      // the hints are in Problems, as the core gives them
      const codes = await page.evaluate(() => window.viewer.doc.diagnostics.map((d) => d.code));
      expect(codes).toEqual(expect.arrayContaining(["RNL2500", "RNL2501"]));
    });

    test("a thread lists its replies in order, with their line breaks", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await page.locator("#comments-resolved").check();
      const thread = threads(page).filter({ hasText: "Why 1k here?" });
      await expect(thread.locator(".comment")).toHaveCount(3);
      await expect(thread.locator(".comment.reply")).toHaveCount(2);
      expect(await thread.locator(".comment-text").allTextContents()).toEqual(["Why 1k here?", "It sets the bias.\nChanged nothing.", "Fine."]);
      await expect(thread.locator(".comment-anchor + .comment-state")).toHaveText("resolved");
    });

    test("pointing at a thread marks its marks; picking it selects its anchor and shows its marks", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      const thread = threads(page).first();
      await thread.hover();
      await expect(page.locator('#canvas g.comment.focus')).toHaveAttribute("data-comment", "c4");
      await thread.click();
      await expect(page.locator("#selection b")).toHaveText("R2");
      // the location goes to the record in the netlist
      await thread.locator(".comment-where").click();
      await expect(page.locator("#pane-netlist")).toBeVisible();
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
