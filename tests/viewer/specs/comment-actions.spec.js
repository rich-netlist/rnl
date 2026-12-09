// What the Comments view changes (apps/viewer-ui/comment-actions.js): a reply, a thread resolved or opened again, a
// comment's words edited, a comment deleted with its replies, each one change written through `writeComment`
// (comment-files.js) into the file the comment is in. The fake shell records each change as ["editComments", file, op].
// The fixture, inputs/comments-04.sp, has a resolved thread of three on #R1 (c1, its reply c2, and c3, resolved, which
// answers c2) and an open comment c4 on #R2.

import { expect, test } from "../viewer.js";

const thread = (page, text) => page.locator("#comments-list .comment-thread").filter({ hasText: text });
/** The ops the core was asked to write, with the file each went into. */
const ops = (viewer) => viewer.calls("editComments");

async function openPanel(page, viewer, platform) {
  await viewer.open("comments-04", { platform });
  await page.evaluate(() => window.viewer.command("panel-comments"));
}

for (const platform of ["desktop", "web"]) {
  test.describe(`on the ${platform}`, () => {
    test("Reply writes a reply to the thread's first comment, with the name given, and Escape closes the box", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await page.locator("#comments-name").fill("reviewer two");
      await page.locator("#comments-name").press("Tab");
      const t = thread(page, "Tap here");
      await t.getByRole("button", { name: "Reply" }).click();
      const box = t.getByRole("textbox", { name: "Write a reply" });
      await expect(box).toBeFocused();
      await box.fill("Done:\nmoved it");
      await box.press("Control+Enter");
      await expect.poll(() => ops(viewer)).toEqual([["comments-04.sp", { op: "reply", to: "c4", text: "Done:\nmoved it", by: "reviewer two" }]].map(([f, op]) => [expect.stringContaining(f), op]));
      // the name is kept
      await viewer.open("comments-04", { platform });
      await expect(page.locator("#comments-name")).toHaveValue("reviewer two");
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await thread(page, "Tap here").getByRole("button", { name: "Reply" }).click();
      await thread(page, "Tap here").getByRole("textbox", { name: "Write a reply" }).press("Escape");
      await expect(thread(page, "Tap here").locator(".comment-box")).toHaveCount(0);
    });

    test("an empty name writes no by=", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      const t = thread(page, "Tap here");
      await t.getByRole("button", { name: "Reply" }).click();
      await expect(t.locator(".comment-box button.primary")).toBeDisabled();
      await t.getByRole("textbox", { name: "Write a reply" }).fill("ok");
      await t.locator(".comment-box button.primary").click();
      await expect.poll(async () => (await ops(viewer)).map(([, op]) => op)).toEqual([{ op: "reply", to: "c4", text: "ok" }]);
    });

    test("Resolve resolves the thread's first comment; Reopen opens every resolved comment of the thread", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await thread(page, "Tap here").getByRole("button", { name: "Resolve" }).click();
      await expect.poll(async () => (await ops(viewer)).map(([, op]) => op)).toEqual([{ op: "set-status", id: "c4", status: "resolved" }]);
      await page.locator("#comments-resolved").check();
      await thread(page, "Why 1k here?").getByRole("button", { name: "Reopen" }).click();
      await expect.poll(async () => (await ops(viewer)).map(([, op]) => op)).toEqual([
        { op: "set-status", id: "c4", status: "resolved" },
        { op: "set-status", id: "c3", status: "open" },
      ]);
    });

    test("Edit writes the new words of one comment; Delete asks first, counting the replies deleted with it", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      const t = thread(page, "Tap here");
      await t.hover();
      await t.getByRole("button", { name: "Edit" }).click();
      const box = t.getByRole("textbox", { name: "Edit the comment" });
      await expect(box).toHaveValue("Tap here");
      await box.fill("Tap here, at the gate");
      await t.getByRole("button", { name: "Save" }).click();
      await expect.poll(async () => (await ops(viewer)).map(([, op]) => op)).toEqual([{ op: "edit-text", id: "c4", text: "Tap here, at the gate" }]);
      // the root of a thread with two replies
      await page.locator("#comments-resolved").check();
      const first = thread(page, "Why 1k here?");
      await first.hover();
      await first.locator(".comment").first().getByRole("button", { name: "Delete" }).click();
      const dialog = page.getByRole("dialog");
      await expect(dialog).toContainText("Its 2 replies are deleted with it");
      await dialog.getByRole("button", { name: "Cancel" }).click();
      expect((await ops(viewer)).length).toBe(1);
      await first.hover();
      await first.locator(".comment").first().getByRole("button", { name: "Delete" }).click();
      await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
      await expect.poll(async () => (await ops(viewer)).map(([, op]) => op).at(-1)).toEqual({ op: "delete-comment", id: "c1" });
    });

    test("a refusal of the core is shown under its thread as it is, and the words stay in their box", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await page.evaluate(() => {
        window.fakeShell.commentFail = { message: "RNL8415 writeback-comment-field-too-long: the field text does not fit on a line", code: "RNL8415", diagnosticName: "writeback-comment-field-too-long" };
      });
      const t = thread(page, "Tap here");
      await t.getByRole("button", { name: "Reply" }).click();
      await t.getByRole("textbox", { name: "Write a reply" }).fill("a long answer");
      await t.getByRole("textbox", { name: "Write a reply" }).press("Control+Enter");
      await expect(t.locator(".comment-error")).toHaveText("RNL8415 writeback-comment-field-too-long: the field text does not fit on a line");
      await expect(t.getByRole("textbox", { name: "Write a reply" })).toHaveValue("a long answer");
    });

    test("the words being written come back when the document is read again, as an agent's reply comes in", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await thread(page, "Tap here").getByRole("button", { name: "Reply" }).click();
      await thread(page, "Tap here").getByRole("textbox", { name: "Write a reply" }).fill("half a thought");
      // the panel made again, as after a reading
      await page.evaluate(() => window.dispatchEvent(new Event("viewer-level")));
      await expect(thread(page, "Tap here").getByRole("textbox", { name: "Write a reply" })).toHaveValue("half a thought");
    });
  });
}
