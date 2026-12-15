// Comment on Selection and the floating card (apps/viewer-ui/comment-float.js, comment-card.js, comment-actions.js): a
// new comment about the object selected, or the level when none is, written in a small card over the drawing while the
// Comments panel is closed, or at the top of the panel while it is open; the badges of the threads on the drawing
// (comment-marks.js), which open their thread in the same card; the first-use question for the person's name; and an
// agent's command, which writes with no card. The fake shell records each change as ["editComments", file, op]. The
// fixture, inputs/comments-04.sp, has R1 to R3 placed, a resolved thread of three on #R1 and an open comment c4 on #R2.

import { expect, test } from "../viewer.js";

/** The ops the core was asked to write. */
const ops = async (viewer) => (await viewer.calls("editComments")).map(([, op]) => op);
const float = (page) => page.locator("#comment-float");
const words = (page) => float(page).getByRole("textbox", { name: "Add a comment…" });

/** Open the comments in a window with the Comments panel closed. */
async function openClosed(page, viewer, platform) {
  await viewer.open("comments-04", { platform });
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("fit"));
}

for (const platform of ["desktop", "web"]) {
  test.describe(`on the ${platform}`, () => {
    test("Comment on Selection with the panel closed opens a card beside the selection, not modal; the first time it asks for a name, which Skip leaves out", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      // The centre now opens the badge. Click the exposed part of the symbol beside it.
      const right = await viewer.point(122, 0);
      await page.mouse.click(right.x, right.y);
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await expect(float(page)).toBeVisible();
      await expect(float(page)).toHaveAttribute("aria-modal", "false");
      await expect(page.locator("dialog[open]")).toHaveCount(0);
      await expect(float(page).locator(".comment-anchor")).toHaveText("#R2");
      await expect(float(page).locator(".comment-target")).toContainText("Into comments-04.sp");
      // This fixture's shell offers only the netlist itself.
      await expect(float(page).getByRole("button", { name: "Change…" })).toHaveCount(0);
      await expect(float(page).locator(".comment-me .comment-by")).toHaveText("Anonymous");
      // the card is beside R2, not over it
      const card = await float(page).boundingBox();
      const r2 = await viewer.where("R2");
      expect(card.x > r2.x || card.x + card.width < r2.x).toBe(true);
      // the question for the name: Skip, and it is not asked again
      await expect(float(page).locator(".comment-name-prompt")).toBeVisible();
      await float(page).getByRole("button", { name: "Skip" }).click();
      await expect(float(page).locator(".comment-name-prompt")).toHaveCount(0);
      await words(page).pressSequentially("first line");
      await words(page).press("Enter");
      await words(page).pressSequentially("second line");
      await words(page).press("Control+Enter");
      await expect.poll(() => ops(viewer)).toEqual([{ op: "add-comment", anchor: "#R2", text: "first line\nsecond line" }]);
      await page.keyboard.press("Escape");
      await viewer.click("R1");
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await expect(float(page).locator(".comment-name-prompt")).toHaveCount(0);
    });

    test("the name given in the question is written with the comment and kept in the panel; Escape and × close the card", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.locator("#canvas").click({ position: { x: 5, y: 5 } });
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await expect(float(page).locator(".comment-anchor")).toHaveText("This level");
      await float(page).getByRole("textbox", { name: "Your name" }).fill("reviewer two");
      await float(page).getByRole("button", { name: "Save" }).click();
      await expect(float(page).locator(".comment-me .comment-by")).toHaveText("reviewer two");
      await words(page).fill("ok");
      await float(page).locator(".comment-post").click();
      await expect.poll(() => ops(viewer)).toEqual([{ op: "add-comment", text: "ok", by: "reviewer two" }]);
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(page.locator("#comments-name")).toHaveValue("reviewer two");
      await page.evaluate(() => window.viewer.command("panel-hide"));
      // Escape closes the card, and × does
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await expect(words(page)).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(float(page)).toBeHidden();
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await float(page).getByRole("button", { name: "Close" }).click();
      await expect(float(page)).toBeHidden();
    });

    test("a click on a thread's badge opens it in the card, to read and to reply", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      const badge = page.locator('#canvas .comment-badge[data-thread="c4"]');
      await expect(badge.locator("text")).toHaveText("1");
      await badge.click();
      await expect(float(page).locator(".comment-text")).toHaveText("Tap here");
      await expect(badge).toHaveClass(/\bactive\b/);
      const reply = float(page).getByRole("textbox", { name: "Reply…" });
      await expect(reply).toBeFocused();
      await reply.fill("moved it");
      await reply.press("Control+Enter");
      await expect.poll(() => ops(viewer)).toEqual([{ op: "reply", to: "c4", text: "moved it" }]);
      await page.keyboard.press("Escape");
      await expect(float(page)).toBeVisible();
      await float(page).locator(".comment-close").click();
      await expect(float(page)).toBeHidden();
      await expect(badge).not.toHaveClass(/\bactive\b/);
    });

    test("the badges: one to each thread with a place, its count, the same size at every zoom; a resolved one faint", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      // the open threads with a place: #R2 and the net b, and the level's comment, by its first mark
      expect(await page.locator("#canvas .comment-badge").evaluateAll((bs) => bs.map((b) => b.dataset.thread).sort())).toEqual(["c4", "c5", "c6"]);
      const size = () => page.locator('#canvas .comment-badge[data-thread="c4"]').evaluate((b) => Math.round(b.getBoundingClientRect().width));
      const before = await size();
      await page.evaluate(() => window.viewer.command("zoom-in"));
      expect(await size()).toBe(before);
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await page.locator("#comments-filter").click();
      await page.locator(".comment-menu button", { hasText: /^All$/ }).click();
      await expect(page.locator('#canvas .comment-badge.resolved[data-thread="c1"] text')).toHaveText("3");
    });

    test("with the panel open, Comment on Selection puts the new comment's card at the top of the list, and a badge picks its card there", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await viewer.click("R1");
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await expect(float(page)).toBeHidden();
      const composer = page.locator("#comments-list .comment-card.composer");
      await expect(composer).toHaveCount(1);
      await expect(page.locator("#comments-list .comment-card").first()).toHaveClass(/\bcomposer\b/);
      await composer.getByRole("button", { name: "Skip" }).click();
      await composer.getByRole("textbox", { name: "Add a comment…" }).fill("from the panel");
      await composer.getByRole("textbox", { name: "Add a comment…" }).press("Control+Enter");
      await expect.poll(() => ops(viewer)).toEqual([{ op: "add-comment", anchor: "#R1", text: "from the panel" }]);
      await page.locator('#canvas .comment-badge[data-thread="c4"]').click();
      await expect(float(page)).toBeVisible();
      await expect(page.locator('#comments-list .comment-card.open[data-thread="c4"]')).toHaveCount(1);
      // the bar's button asks as the menu does
      await page.locator("#comments-new").click();
      await expect(composer).toHaveCount(1);
    });

    test("a refusal of the core is shown in the card, with the words kept", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.evaluate(() => {
        window.fakeShell.commentFail = { message: "RNL8411 writeback-comment-refused: no", code: "RNL8411", diagnosticName: "writeback-comment-refused" };
      });
      await page.evaluate(() => window.viewer.command("comment-selection"));
      await float(page).getByRole("button", { name: "Skip" }).click();
      await words(page).fill("kept words");
      await words(page).press("Control+Enter");
      await expect(float(page).locator(".comment-error")).toHaveText("RNL8411 writeback-comment-refused: no");
      await expect(words(page)).toHaveValue("kept words");
    });

    test("an agent gives the words, and nothing is asked or shown: no card, no question, never the person's name", async ({ page, viewer }) => {
      await openClosed(page, viewer, platform);
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await page.locator("#comments-name").fill("the person");
      await page.locator("#comments-name").press("Enter");
      await page.evaluate(() => window.viewer.command("panel-hide"));
      const run = (args) => page.evaluate((a) => window.rnlViewer.run("comment-selection", a), args);
      expect((await run({ text: "from the agent", anchor: "#R1" })).ok).toBe(true);
      expect((await run({ text: "signed", anchor: null, by: "agent" })).ok).toBe(true);
      const refused = await run({ text: "  " });
      expect(refused.ok).toBe(false);
      expect(refused.message).toBe("Write the words of the comment first.");
      expect(await ops(viewer)).toEqual([
        { op: "add-comment", anchor: "#R1", text: "from the agent" },
        { op: "add-comment", text: "signed", by: "agent" },
      ]);
      await expect(float(page)).toBeHidden();
      const listed = await page.evaluate(() => window.rnlViewer.commands().find((c) => c.id === "comment-selection"));
      expect(listed.agent).toBe("args");
      expect(listed.args).toEqual({ text: "string", anchor: "any?", by: "string?", marks: "any?" });
    });

    test("an agent's marks go with its comment in the coordinates of the level; marks not a list of statements are refused first", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      const run = (args) => page.evaluate((a) => window.rnlViewer.run("comment-selection", a), args);
      expect((await run({ text: "Too close", anchor: "#R2", by: "agent", marks: [" @RECTANGLE {(6, -2) (10, 2)} ", '@LINE(arrow="end") {(11, -5) (16, 0)}'] })).ok).toBe(true);
      expect(await ops(viewer)).toEqual([{
        op: "add-comment", anchor: "#R2", text: "Too close", by: "agent", marks_at: "scene",
        marks: ["@RECTANGLE {(6, -2) (10, 2)}", '@LINE(arrow="end") {(11, -5) (16, 0)}'],
      }]);
      // no marks, or an empty list, write none and no marks_at
      expect((await run({ text: "plain", anchor: null, marks: [] })).ok).toBe(true);
      expect((await ops(viewer)).at(-1)).toEqual({ op: "add-comment", text: "plain" });
      for (const marks of ["@RECTANGLE {(0, 0) (1, 1)}", [1, 2], [""], Array(101).fill("(0, 0) @CIRCLE(radius=1)")]) {
        const refused = await run({ text: "x", marks });
        expect(refused).toMatchObject({ ok: false, message: "The marks are a list of at most 100 statements, such as @RECTANGLE {(0, 0) (4, 2)}." });
      }
      expect(await ops(viewer)).toHaveLength(2);
    });

    test("a pin is named by its own reference, a net by &, a named usage by its name", async ({ page, viewer }) => {
      await viewer.open("comments-04", { platform });
      const anchors = await page.evaluate(async () => {
        const { anchorOf } = await import("./comment-actions.js");
        const objects = window.viewer.doc.objects;
        const find = (test) => objects.findIndex(test);
        return [
          anchorOf(find((o) => o.kind === "pin" && o.pin.reference === "#R1:1")),
          anchorOf(find((o) => o.kind === "net" && o.name === "b")),
          anchorOf(find((o) => o.kind === "instance" && o.name === "R2")),
          anchorOf(null),
        ];
      });
      expect(anchors).toEqual(["#R1:1", "&b", "#R2", null]);
    });
  });
}

test("agent comment-selection shares the comment write lock with delete-comment and clear-comments", async ({ page, viewer }) => {
  await viewer.open("comments-04", { platform: "desktop" });
  const outcome = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { commentOnSelection, deleteCommentRecord, isCommentBusy } = await import("./comment-actions.js");
    const entry = window.viewer.doc.files[0].path;
    const orig = shell.editComments.bind(shell);
    let editCalls = 0;
    let release = null;
    let entered = null;
    const holdNext = () => {
      const gate = new Promise((r) => { release = r; });
      const started = new Promise((r) => { entered = r; });
      shell.editComments = async (...args) => {
        editCalls += 1;
        entered();
        await gate;
        return orig(...args);
      };
      return started;
    };
    try {
      const delStarted = holdNext();
      const del = deleteCommentRecord({ id: "c4", file: entry, person: false });
      await delStarted;
      const busyDuringDelete = isCommentBusy();
      const addWhileDeleting = await window.rnlViewer.run("comment-selection", { text: "blocked", anchor: "#R1" });
      const callsDuringDelete = editCalls;
      shell.editComments = orig;
      release();
      await del;
      const busyAfterDelete = isCommentBusy();

      const addStarted = holdNext();
      const add = commentOnSelection({ text: "holding", anchor: "#R1" });
      await addStarted;
      const busyDuringAdd = isCommentBusy();
      const delWhileAdding = await window.rnlViewer.run("delete-comment", { id: "c4" });
      const clearWhileAdding = await window.rnlViewer.run("clear-comments", {});
      const callsDuringAdd = editCalls;
      shell.editComments = orig;
      release();
      await add;
      const busyAfterAdd = isCommentBusy();

      const afterAdd = await window.rnlViewer.run("comment-selection", { text: "after", anchor: "#R1" });
      return {
        busyDuringDelete, addWhileDeleting, callsDuringDelete, busyAfterDelete,
        busyDuringAdd, delWhileAdding, clearWhileAdding, callsDuringAdd, busyAfterAdd,
        afterAdd,
      };
    } finally {
      shell.editComments = orig;
      release?.();
    }
  });
  expect(outcome.busyDuringDelete).toBe(true);
  expect(outcome.addWhileDeleting).toMatchObject({ ok: false, reason: "busy" });
  expect(outcome.callsDuringDelete).toBe(1);
  expect(outcome.busyAfterDelete).toBe(false);
  expect(outcome.busyDuringAdd).toBe(true);
  expect(outcome.delWhileAdding).toMatchObject({ ok: false, reason: "busy" });
  expect(outcome.clearWhileAdding).toMatchObject({ ok: false, reason: "busy" });
  expect(outcome.callsDuringAdd).toBe(2);
  expect(outcome.busyAfterAdd).toBe(false);
  expect(outcome.afterAdd).toMatchObject({ ok: true });
});

test("in a narrow window the card is a sheet at the foot of the drawing, still not modal", async ({ page, viewer }) => {
  await page.setViewportSize({ width: 420, height: 760 });
  await viewer.open("comments-04", { platform: "web" });
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("comment-selection"));
  await expect(float(page)).toHaveClass(/\bsheet\b/);
  const sheet = await float(page).boundingBox();
  const canvas = await page.locator("#canvas").boundingBox();
  expect(Math.round(sheet.y + sheet.height)).toBe(Math.round(canvas.y + canvas.height));
  expect(Math.round(sheet.width)).toBe(Math.round(canvas.width));
  await expect(page.locator("dialog[open]")).toHaveCount(0);
});
