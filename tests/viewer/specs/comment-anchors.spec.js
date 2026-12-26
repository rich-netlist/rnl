import { expect, test } from "../viewer.js";

const badge = (page, id) => page.locator(`#canvas .comment-badge[data-thread="${id}"]`);
const highlight = (page) => page.locator("#canvas .comment-anchor-highlight");
const command = (page, id) => page.evaluate((name) => window.viewer.command(name), id);

async function centred(viewer, locator, x, y) {
  const expected = await viewer.point(x, y);
  const actual = await viewer.middle(locator);
  expect(actual.x).toBeCloseTo(expected.x, 2);
  expect(actual.y).toBeCloseTo(expected.y, 2);
}

for (const platform of ["web", "desktop"]) {
  test(`${platform}: comment centres follow the transformed symbol, bent wire, group and fixed-size points`, async ({ page, viewer }) => {
    await viewer.open("comment-anchors", { platform });
    await command(page, "panel-hide");
    await command(page, "fit");
    const point = page.locator('[data-comment="point"] .comment-point');
    const free = page.locator('[data-comment="free"] .comment-point');
    const group = await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].usages.find((u) => u.id === "%pair").frame.bounds);
    for (const mode of ["light", "dark"]) {
      await command(page, `background-${mode}`);
      await command(page, "zoom-out");
      await viewer.drag({ x: 280, y: 310 }, { x: 305, y: 325 }, "middle");
      // The R90 symbol's label lies to its left. The elbow runs (14,0) -> (168,0) -> (168,-42).
      await centred(viewer, badge(page, "part"), 168, -56);
      await centred(viewer, badge(page, "wire"), 91, 0);
      await centred(viewer, badge(page, "pair"), (group[0] + group[2]) / 2, (group[1] + group[3]) / 2);
      await centred(viewer, point.locator("circle"), 0, 0);
      await centred(viewer, free.locator("circle"), 56, 84);
      // Measure the SVG path itself; Playwright's box also includes the stroke's miter allowance.
      const cross = await point.locator("path").evaluate((el) => el.getBoundingClientRect().toJSON());
      expect(cross.width).toBeCloseTo(16, 2);
      expect(cross.height).toBeCloseTo(16, 2);
      await expect(point.locator("circle")).not.toHaveCSS("fill", "none");
      const bubble = await badge(page, "point").evaluate((el) => el.getBoundingClientRect().toJSON());
      expect(bubble.y + bubble.height).toBeLessThan(cross.y);
      expect(bubble.x + bubble.width / 2).toBeCloseTo(cross.x + cross.width / 2, 2);
    }
    await point.locator(".point-hit").click();
    await expect(page.locator("#comment-float")).toContainText("Measure here.");
    await expect(highlight(page).locator("rect")).toHaveCount(1);
    await page.locator("#comment-float .comment-close").click();
    await free.locator(".point-hit").click();
    await expect(page.locator("#comment-float")).toContainText("Probe here.");
    await expect(highlight(page)).toHaveCount(0);
    await page.locator("#comment-float .comment-close").click();
    await badge(page, "wire").click();
    await expect(highlight(page).locator("polyline")).toHaveAttribute("points", "14,0 168,0 168,-42");
    await command(page, "panel-comments");
    await page.locator('#comments-list [data-thread="pair"]').click({ position: { x: 80, y: 12 } });
    await expect(page.locator("#selection b")).toHaveText("%pair");
    await centred(viewer, highlight(page).locator("rect"), (group[0] + group[2]) / 2, (group[1] + group[3]) / 2);
    await expect(page.locator(".comment-float")).toHaveCount(2);
    await command(page, "panel-hide");
    await expect(highlight(page)).toHaveCount(2);
  });
}

test("a card points to its object through drag, pan and zoom without replacing the selection", async ({ page, viewer }) => {
  await viewer.open("comment-anchors");
  await command(page, "panel-hide");
  await command(page, "fit");
  await viewer.click("R3");
  await badge(page, "part").click();
  await expect(page.locator("#selection b")).toHaveText("R3");
  const card = page.locator("#comment-float");
  const line = page.locator("#canvas .comment-link");
  await expect(line).toHaveCSS("pointer-events", "none");
  const head = await card.locator(".comment-card-top").boundingBox();
  await viewer.drag({ x: head.x + 40, y: head.y + 8 }, { x: 830, y: 460 });
  await command(page, "zoom-out");
  await viewer.drag({ x: 280, y: 310 }, { x: 320, y: 330 }, "middle");
  await centred(viewer, highlight(page).locator("rect"), 168, -56);
  const [start, end] = await line.evaluate((el) => [1, 2].map((n) => {
    const p = new DOMPoint(el["x" + n].baseVal.value, el["y" + n].baseVal.value).matrixTransform(el.getScreenCTM());
    return [p.x, p.y];
  }));
  const bounds = await card.boundingBox();
  expect(start[0]).toBeCloseTo(bounds.x, 0);
  expect(start[1]).toBeCloseTo(bounds.y, 0);
  const anchor = await viewer.point(168, -56);
  const corner = await viewer.point(182, -42);
  expect(Math.max(Math.abs(end[0] - anchor.x), Math.abs(end[1] - anchor.y))).toBeCloseTo(corner.x - anchor.x, 2);
  await command(page, "toggle-comment-marks");
  await expect(card).toBeHidden();
  await expect(line).toHaveCount(0);
  await expect(highlight(page)).toHaveCount(0);
  await command(page, "toggle-comment-marks");
  await expect(card).toBeVisible();
  await expect(line).toHaveCount(1);
  await expect(highlight(page)).toHaveCount(1);
  expect(await card.boundingBox()).toEqual(bounds);
  await card.getByRole("button", { name: "Close" }).click();
  await expect(line).toHaveCount(0);
  await expect(highlight(page)).toHaveCount(0);
});

test("two threads share the symbol centre and remain individually clickable", async ({ page, viewer }) => {
  await viewer.open("comment-anchors");
  await command(page, "panel-hide");
  await command(page, "fit");
  const a = await viewer.middle(badge(page, "a"));
  const b = await viewer.middle(badge(page, "b"));
  const part = await viewer.where("R4");
  expect((a.x + b.x) / 2).toBeCloseTo(part.x, 2);
  expect(a.y).toBeCloseTo(part.y, 2);
  expect(b.x - a.x).toBeCloseTo(26, 2);
  await expect(page.locator('[data-comment="b"] circle:not(.hit)')).toHaveAttribute("r", "21");
  await badge(page, "a").click();
  await expect(page.locator("#comment-float")).toContainText("First thread");
  await badge(page, "b").click();
  await expect(page.locator("#comment-float")).toContainText("Second thread");
  await badge(page, "a").click();
  await expect(page.locator("#comment-float")).toContainText("First thread");
  await expect(page.locator(".comment-float")).toHaveCount(2);
  await page.locator("#comment-float .comment-close").click();
  await expect(page.locator("#comment-float")).toContainText("Second thread");
  await expect(highlight(page)).toHaveCount(1);
});

test("changing levels suspends the card and restores its anchor and draft on return", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy-comments", { platform: "desktop" });
  await command(page, "panel-hide");
  await command(page, "fit");
  await badge(page, "k3f9ab").click();
  await page.locator("#comment-float textarea").fill("level draft");
  await expect(highlight(page)).toHaveCount(1);
  await page.evaluate(async () => {
    const { goTo } = await import("./subcircuits.js");
    goTo(window.viewer.doc.levels.findIndex((l) => l.kind === "subckt"));
  });
  await expect(page.locator("#comment-float")).toBeHidden();
  await expect(page.locator("#canvas .comment-link")).toHaveCount(0);
  await page.evaluate(async () => (await import("./subcircuits.js")).goTo(0));
  await expect(badge(page, "k3f9ab")).toBeVisible();
  await expect(highlight(page)).toHaveCount(1);
  await expect(page.locator("#comment-float textarea")).toHaveValue("level draft");
});

for (const platform of ["web", "desktop"]) {
  test(`${platform}: each card keeps its own position, connector and reply through a redraw`, async ({ page, viewer }) => {
    await viewer.open("comment-anchors", { platform });
    await command(page, "panel-hide");
    await command(page, "fit");
    const card = (id) => page.locator(`.comment-float[data-thread="${id}"]`);
    const reply = (id) => card(id).locator(".comment-reply-box textarea");
    const line = (id) => page.locator(`.comment-link[data-anchor-thread="${id}"]`);
    await badge(page, "part").click();
    await reply("part").fill("Keep this draft");
    await badge(page, "point").click();
    await reply("point").fill("Send this reply");
    const point = await card("point").boundingBox();
    const startX = (await card("part").boundingBox()).x;
    const head = await card("part").locator(".comment-card-top").boundingBox();
    await viewer.drag({ x: head.x + 40, y: head.y + 8 }, { x: 840, y: 475 });
    expect(await card("point").boundingBox()).toEqual(point);
    const part = await card("part").boundingBox();
    expect(part.x).toBeCloseTo(startX + 840 - head.x - 40, 0);
    await page.locator("#canvas").click({ position: { x: 5, y: 5 } });
    await command(page, "zoom-out");
    await viewer.drag({ x: 310, y: 140 }, { x: 325, y: 145 }, "middle");
    for (const id of ["part", "point"]) {
      await expect(line(id)).toHaveCount(1);
      const start = await line(id).evaluate((el) => {
        const p = new DOMPoint(el.x1.baseVal.value, el.y1.baseVal.value).matrixTransform(el.getScreenCTM());
        return [p.x, p.y];
      });
      const { x, y, width, height } = await card(id).boundingBox();
      expect(Math.min(Math.abs(start[0] - x), Math.abs(start[0] - x - width),
        Math.abs(start[1] - y), Math.abs(start[1] - y - height))).toBeLessThan(1);
    }
    await reply("point").press("Control+Enter");
    await expect.poll(async () => (await viewer.calls("editComments")).map(([, op]) => op))
      .toEqual([{ op: "reply", to: "point", text: "Send this reply" }]);
    await expect(reply("point")).toHaveValue("");
    await expect(reply("part")).toHaveValue("Keep this draft");
    expect(await card("part").boundingBox()).toEqual(part);
    await command(page, "panel-comments");
    const listed = page.locator('#comments-list .comment-card[data-thread="part"]');
    await listed.press("Enter");
    await expect(page.locator("#comment-float")).toHaveAttribute("data-thread", "part");
    await expect(listed.locator("textarea")).toHaveValue("Keep this draft");
    await listed.locator("textarea").fill("Changed in list");
    await expect(reply("part")).toHaveValue("Changed in list");
    await card("part").locator(".comment-close").click();
    await expect(card("part")).toHaveCount(0);
    await expect(line("part")).toHaveCount(0);
    await expect(card("point")).toBeVisible();
  });
}

test("hiding comments hides floating cards while preserving drafts, scroll and positions, and auto-reopens on comment actions", async ({ page, viewer }) => {
  await viewer.open("comment-anchors", { platform: "desktop" });
  await command(page, "panel-hide");
  await command(page, "fit");
  await badge(page, "part").click();
  const card = page.locator('.comment-float[data-thread="part"]');
  const reply = card.locator(".comment-reply-box textarea");
  await reply.fill("Unsent reply draft");
  // Make the card scrollable and scroll it down to verify scrollTop restoration across display:none.
  const scrollTarget = await card.evaluate((el) => {
    el.style.maxHeight = "120px";
    el.scrollTop = 40;
    return el.scrollTop;
  });
  expect(scrollTarget).toBeGreaterThan(0);
  const head = await card.locator(".comment-card-top").boundingBox();
  await viewer.drag({ x: head.x + 40, y: head.y + 8 }, { x: 760, y: 380 });
  const beforeBox = await card.boundingBox();

  // Toggle comments off from the floating toolbar button: marks, links, highlights and floating cards all hide.
  const toggleBtn = page.locator("#viewer-comments");
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);
  await expect(page.locator("#canvas .comment-link")).toHaveCount(0);
  await expect(highlight(page)).toHaveCount(0);
  await expect(card).toBeHidden();

  // Delete key while hidden must not delete the hidden card's comment.
  await page.locator("#canvas").focus();
  await page.keyboard.press("Delete");
  expect(await viewer.calls("editComments")).toEqual([]);

  // Toggle comments back on: card, position, scrollTop, draft, highlight and connector all restore.
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
  await expect(card).toBeVisible();
  await expect(reply).toHaveValue("Unsent reply draft");
  expect(await card.boundingBox()).toEqual(beforeBox);
  expect(await card.evaluate((el) => el.scrollTop)).toBe(scrollTarget);
  await expect(page.locator("#canvas .comment-link")).toHaveCount(1);
  await expect(highlight(page)).toHaveCount(1);

  // Auto-reopen 1: picking a thread from the Comments sidebar while comments are hidden turns comments back on.
  await card.locator(".comment-close").click();
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await command(page, "panel-comments");
  await page.locator('#comments-list [data-thread="part"]').click({ position: { x: 80, y: 12 } });
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(1);
  await expect(page.locator('.comment-float[data-thread="part"]')).toBeVisible();
  await page.locator('.comment-float[data-thread="part"] .comment-close').click();

  // Auto-reopen 2: starting a new comment while hidden turns comments back on and shows the composer.
  await command(page, "panel-hide");
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await command(page, "comment-selection");
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#comment-float .comment-box textarea")).toBeVisible();
  await page.keyboard.press("Escape");

  // Auto-reopen 3: enabling a comment drawing tool while hidden turns comments back on.
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await command(page, "comment-rectangle");
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(1);
  await page.keyboard.press("Escape");
});

test("toggling comments off hides uncommitted rectangle/point draft marks and composer, and restores both on toggle-on", async ({ page, viewer }) => {
  await viewer.open("comment-anchors", { platform: "desktop" });
  await command(page, "panel-hide");
  await command(page, "fit");

  // Draw a rectangle mark so stopTool() finishes and leaves the uncommitted .comment-draft + floating composer open.
  await command(page, "comment-rectangle");
  const canvasBox = await page.locator("#canvas").boundingBox();
  const start = { x: canvasBox.x + 120, y: canvasBox.y + 120 };
  const end = { x: canvasBox.x + 240, y: canvasBox.y + 200 };
  await page.mouse.move(start.x, start.y);
  await page.mouse.down();
  await page.mouse.move(end.x, end.y, { steps: 6 });
  await page.mouse.up();

  await expect(page.locator("#canvas g.comment-draft")).toHaveCount(1);
  const composerArea = page.locator("#comment-float .comment-box textarea");
  await expect(composerArea).toBeVisible();
  await composerArea.fill("Uncommitted rectangle draft");

  // Toggle comments off: BOTH the uncommitted .comment-draft mark and the floating composer hide.
  const toggleBtn = page.locator("#viewer-comments");
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#canvas g.comment-draft")).toHaveCount(0);
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);
  await expect(page.locator("#comment-float")).toBeHidden();

  // Toggle comments back on: the draft mark and floating composer text restore intact.
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "true");
  await expect(page.locator("#canvas g.comment-draft")).toHaveCount(1);
  await expect(composerArea).toBeVisible();
  await expect(composerArea).toHaveValue("Uncommitted rectangle draft");
});

test("hiding comments while an async comment post is in flight keeps comments hidden when the post finishes", async ({ page, viewer }) => {
  await viewer.open("comment-anchors", { platform: "desktop" });
  await command(page, "panel-hide");
  await command(page, "fit");

  // Hold shell.editComments so the user can toggle comments off while posting is still in flight.
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const orig = shell.editComments.bind(shell);
    window.__postStarted = new Promise((r) => { window.__markPostStarted = r; });
    window.__releasePost = null;
    shell.editComments = async (...args) => {
      window.__markPostStarted();
      await new Promise((r) => { window.__releasePost = r; });
      return orig(...args);
    };
  });

  await command(page, "comment-selection");
  const area = page.locator("#comment-float .comment-box textarea");
  await expect(area).toBeVisible();
  await area.fill("Posted while toggling off");
  await page.locator("#comment-float").getByRole("button", { name: "Post" }).click();
  await page.evaluate(() => window.__postStarted);

  // User turns comments off while the post is still in flight.
  const toggleBtn = page.locator("#viewer-comments");
  await toggleBtn.click();
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);

  // Release the in-flight editComments call and confirm the completion callback does NOT re-enable comments.
  await page.evaluate(() => window.__releasePost());
  await expect.poll(async () => (await viewer.calls("editComments")).length).toBe(1);
  await page.waitForTimeout(150);
  await expect(toggleBtn).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(false);
  await expect(page.locator("#canvas g.comment-marks")).toHaveCount(0);
  await expect(page.locator(".comment-floats")).toBeHidden();
});
