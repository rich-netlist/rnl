// The comment tools (apps/viewer-ui/comment-tools.js): Edit › Comment with a Rectangle (R), an Arrow (A) or a Point
// (P). A drag, or a click for a point, draws the mark as a draft and opens the card of a new comment about what the mark
// is on; Post writes the mark in the coordinates of the level, with marks_at "scene", which the core makes offsets
// from where the anchor is drawn. The fake shell records each change as ["editComments", file, op]. The fixture,
// inputs/comments-04.sp, places R1, R2 and R3 at (0, 0), (8, 0) and (16, 0).

import { expect, test } from "../viewer.js";

const ops = async (viewer) => (await viewer.calls("editComments")).map(([, op]) => op);
const float = (page) => page.locator("#comment-float");
const words = (page) => float(page).getByRole("textbox", { name: "Add a comment…" });
const draft = (page) => page.locator("#canvas g.comment-draft");

/** Where a point of the scene, y up, is on the page. */
async function at(page, viewer, x, y) {
  const scale = await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].scale);
  return viewer.point(x * scale, -y * scale);
}

/** Drag on the drawing between two points of the scene. */
async function drag(page, viewer, [x0, y0], [x1, y1]) {
  const a = await at(page, viewer, x0, y0), b = await at(page, viewer, x1, y1);
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  await page.mouse.move((a.x + b.x) / 2, (a.y + b.y) / 2, { steps: 3 });
  await page.mouse.move(b.x, b.y, { steps: 3 });
  await page.mouse.up();
}

/** The numbers of a mark's statement. */
const numbers = (statement) => [...statement.matchAll(/-?\d+(\.\d+)?/g)].map((x) => Number(x[0]));

/** Expect the one op written to be a new comment with one mark of `kind`, near the numbers `near`. */
async function expectMark(viewer, { anchor, text, kind, near }) {
  await expect.poll(async () => (await ops(viewer)).length).toBe(1);
  const [op] = await ops(viewer);
  expect(op).toMatchObject({ op: "add-comment", text, marks_at: "scene", ...(anchor ? { anchor } : {}) });
  if (!anchor) expect(op.anchor).toBeUndefined();
  expect(op.marks).toHaveLength(1);
  expect(op.marks[0]).toMatch(kind);
  const got = numbers(op.marks[0]);
  expect(got).toHaveLength(near.length);
  got.forEach((v, i) => expect(Math.abs(v - near[i])).toBeLessThan(0.3));
}

async function openClosed(page, viewer, platform) {
  await viewer.open("comments-04", { platform });
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("fit"));
}

/** Write the words in the floating card and post them, skipping the question for the name. */
async function post(page, text) {
  if (await float(page).locator(".comment-name-prompt").count()) await float(page).getByRole("button", { name: "Skip" }).click();
  await words(page).fill(text);
  await words(page).press("Control+Enter");
}

test("a comment mark opens its floating card while minimal mode hides the Comments panel", async ({ page, viewer }) => {
  await viewer.open("comments-04");
  await page.keyboard.press("8");
  const panel = page.locator("#pane-comments");
  await expect(panel).toBeVisible();
  await page.keyboard.press("m");
  await expect(panel).toBeHidden();
  await page.keyboard.press("p");
  await viewer.click("R1");
  await expect(float(page)).toBeVisible();
  await expect(float(page).locator(".comment-anchor")).toHaveText("#R1");
  await expect(panel.locator(".comment-card.composer")).toHaveCount(0);
  await float(page).getByRole("button", { name: "Close" }).click();
  await expect(draft(page)).toHaveCount(0);
  await page.keyboard.press("m");
  await expect(panel).toBeVisible();
});

for (const platform of ["desktop", "web"]) {
  test.describe(`on the ${platform}`, () => {
    test("R, then a drag around R2: the rectangle is drawn dashed, the card is about #R2, Post writes it in the level's coordinates", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.keyboard.press("r");
      await expect(page.locator("#canvas")).toHaveClass(/\bcomment-tool\b/);
      await expect(page.locator(".comment-tool-hint")).toHaveText("Drag a rectangle around what the comment is about. Esc cancels.");
      expect(await page.evaluate(() => window.viewer.checked("comment-rectangle"))).toBe(true);
      await drag(page, viewer, [6, -2], [10, 2]);
      await expect(page.locator(".comment-tool-hint")).toBeHidden();
      await expect(page.locator("#canvas")).not.toHaveClass(/\bcomment-tool\b/);
      expect(await page.evaluate(() => window.viewer.checked("comment-rectangle"))).toBe(false);
      await expect(draft(page).locator("rect")).toHaveCount(1);
      await expect(float(page).locator(".comment-anchor")).toHaveText("#R2");
      // nothing was selected by the drag, and the drawing did not move
      await expect(page.locator("#selection b")).toHaveCount(0);
      await post(page, "Too close");
      await expectMark(viewer, { anchor: "#R2", text: "Too close", kind: /^@RECTANGLE \{\(.+\) \(.+\)\}$/, near: [6, -2, 10, 2] });
      await expect(draft(page)).toHaveCount(0);
    });

    test("A, a drag from empty space to R3: an arrow about #R3, its head at R3", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.evaluate(() => window.viewer.command("comment-arrow"));
      await expect(page.locator(".comment-tool-hint")).toHaveText("Drag from where the arrow starts to what it points at. Esc cancels.");
      await drag(page, viewer, [11, -5], [16, 0]);
      await expect(draft(page).locator("path.head")).toHaveCount(1);
      await expect(float(page).locator(".comment-anchor")).toHaveText("#R3");
      await post(page, "Look here");
      await expectMark(viewer, { anchor: "#R3", text: "Look here", kind: /^@LINE\(arrow="end"\) \{\(.+\) \(.+\)\}$/, near: [11, -5, 16, 0] });
    });

    test("P, a click on R1: a point about #R1", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.keyboard.press("p");
      await expect(page.locator(".comment-tool-hint")).toHaveText("Click the point the comment is about. Esc cancels.");
      const p = await at(page, viewer, 0, 0);
      await page.mouse.click(p.x, p.y);
      await expect(float(page).locator(".comment-anchor")).toHaveText("#R1");
      await expect(draft(page).locator("circle")).toHaveCount(1);
      await post(page, "Here");
      await expectMark(viewer, { anchor: "#R1", text: "Here", kind: /^\(.+\) @CIRCLE\(radius=0\.5\)$/, near: [0, 0, 0.5] });
    });

    test("over empty space the mark is about the object selected, else the level", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await viewer.click("R1");
      await page.keyboard.press("r");
      await drag(page, viewer, [1, 6], [5, 9]);
      await expect(float(page).locator(".comment-anchor")).toHaveText("#R1");
      await page.keyboard.press("Escape");
      await expect(float(page)).toBeHidden();
      await expect(draft(page)).toHaveCount(0);
      await page.keyboard.press("Escape"); // nothing selected
      await expect(page.locator("#selection b")).toHaveCount(0);
      await page.keyboard.press("r");
      await drag(page, viewer, [1, 6], [5, 9]);
      await expect(float(page).locator(".comment-anchor")).toHaveText("This level");
      await post(page, "On the level");
      await expectMark(viewer, { text: "On the level", kind: /^@RECTANGLE/, near: [1, 6, 5, 9] });
    });

    test("Escape, a right click or the same command again put the tool away; a drag too small draws nothing and keeps it", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.keyboard.press("r");
      await page.keyboard.press("Escape");
      await expect(page.locator(".comment-tool-hint")).toBeHidden();
      await page.keyboard.press("a");
      const p = await at(page, viewer, 4, 4);
      await page.mouse.click(p.x, p.y, { button: "right" });
      await expect(page.locator(".comment-tool-hint")).toBeHidden();
      await page.keyboard.press("r");
      await page.keyboard.press("r");
      await expect(page.locator(".comment-tool-hint")).toBeHidden();
      await page.keyboard.press("r");
      await page.mouse.move(p.x, p.y);
      await page.mouse.down();
      await page.mouse.move(p.x + 2, p.y + 2);
      await page.mouse.up();
      await expect(float(page)).toBeHidden();
      await expect(draft(page)).toHaveCount(0);
      await expect(page.locator(".comment-tool-hint")).toBeVisible();
      // the wheel still zooms while a tool is on
      const before = await page.evaluate(() => document.querySelector("#canvas > svg").getAttribute("viewBox"));
      await page.mouse.wheel(0, -300);
      await expect.poll(() => page.evaluate(() => document.querySelector("#canvas > svg").getAttribute("viewBox"))).not.toBe(before);
      expect(await ops(viewer)).toEqual([]);
    });

    test("with the panel open, the mark's card is the first of the list, and its Close takes the mark away", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await page.locator("#comments-draw").click();
      await page.locator(".comment-menu button", { hasText: "Arrow (A)" }).click();
      await drag(page, viewer, [11, -5], [16, 0]);
      const composer = page.locator("#comments-list .comment-card.composer");
      await expect(composer).toHaveCount(1);
      await expect(composer.locator(".comment-anchor")).toHaveText("#R3");
      await expect(float(page)).toBeHidden();
      await expect(draft(page)).toHaveCount(1);
      await composer.getByRole("button", { name: "Close" }).click();
      await expect(draft(page)).toHaveCount(0);
      // again, posted this time
      await page.locator("#comments-draw").click();
      await expect(page.locator(".comment-menu button", { hasText: "Rectangle (R)" })).toHaveAttribute("aria-checked", "false");
      await page.locator(".comment-menu button", { hasText: "Rectangle (R)" }).click();
      await drag(page, viewer, [6, -2], [10, 2]);
      if (await composer.locator(".comment-name-prompt").count()) await composer.getByRole("button", { name: "Skip" }).click();
      await composer.getByRole("textbox", { name: "Add a comment…" }).fill("From the panel");
      await composer.getByRole("textbox", { name: "Add a comment…" }).press("Control+Enter");
      await expectMark(viewer, { anchor: "#R2", text: "From the panel", kind: /^@RECTANGLE/, near: [6, -2, 10, 2] });
    });

    test("no name shows on hover while a tool is on, nor through the card over the drawing", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      if (!(await page.evaluate(() => window.viewer.checked("toggle-hover-names")))) await page.evaluate(() => window.viewer.command("toggle-hover-names"));
      const r2 = await at(page, viewer, 8, 0);
      await page.mouse.move(r2.x, r2.y);
      await page.mouse.move(r2.x + 1, r2.y + 1);
      await expect(page.locator("#hover-tip")).toBeVisible();
      await page.keyboard.press("p");
      await page.mouse.move(r2.x + 2, r2.y);
      await expect(page.locator("#hover-tip")).toBeHidden();
      await page.mouse.click(r2.x, r2.y);
      await expect(float(page)).toBeVisible();
      const box = await float(page).boundingBox();
      await page.mouse.move(box.x + box.width / 2, box.y + box.height - 12);
      await page.mouse.move(box.x + box.width / 2 + 2, box.y + box.height - 12);
      await expect(page.locator("#hover-tip")).toBeHidden();
    });

    test("the tools are a person's: an agent's run is refused", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      const result = await page.evaluate(() => window.rnlViewer.run("comment-rectangle"));
      expect(result).toMatchObject({ ok: false, reason: "refused" });
      expect(await page.evaluate(() => window.viewer.checked("comment-rectangle"))).toBe(false);
    });
  });
}
