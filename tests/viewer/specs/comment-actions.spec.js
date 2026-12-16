// What the comment cards change (apps/viewer-ui/comment-card.js, comment-actions.js): a reply from the box at the foot of
// the card picked, a thread resolved or opened again, a comment's words edited and a comment deleted with its replies,
// from each comment's "…" menu; each one change written through `writeComment` (comment-files.js) into the file the
// comment is in. The fake shell records each change as ["editComments", file, op]. The fixture, inputs/comments-04.sp,
// has a resolved thread of three on #R1 (c1, its reply c2, and c3, resolved, which answers c2) and an open comment c4
// on #R2.

import { expect, test } from "../viewer.js";

const card = (page, text) => page.locator("#comments-list .comment-card").filter({ hasText: text });
/** The ops the core was asked to write, with the file each went into. */
const ops = (viewer) => viewer.calls("editComments");
const opsOnly = async (viewer) => (await ops(viewer)).map(([, op]) => op);

async function openPanel(page, viewer, platform) {
  await viewer.open("comments-04", { platform });
  await page.evaluate(() => window.viewer.command("panel-comments"));
}

/** Pick a card, which opens it, by a click on its head. */
const pick = (page, text) => card(page, text).click({ position: { x: 120, y: 12 } });

/** Choose an item of the "…" menu of the `n`th comment of a card. */
async function menu(page, text, item, n = 0) {
  await card(page, text).locator(".comment-entry").nth(n).locator(".comment-more-button").click();
  await page.locator(".comment-menu button", { hasText: item }).click();
}

for (const platform of ["desktop", "web"]) {
  test.describe(`on the ${platform}`, () => {
    test("the card picked has a box to reply at its foot: Post writes a reply to its first comment, with the name the panel gives", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await page.locator("#comments-name").fill("reviewer two");
      await page.locator("#comments-name").press("Enter");
      await pick(page, "Tap here");
      const box = card(page, "Tap here").getByRole("textbox", { name: "Reply…" });
      await expect(card(page, "Tap here").locator(".comment-post")).toBeDisabled();
      await box.fill("Done:\nmoved it");
      await box.press("Control+Enter");
      await expect.poll(() => ops(viewer)).toEqual([["comments-04.sp", { op: "reply", to: "c4", text: "Done:\nmoved it", by: "reviewer two" }]].map(([f, op]) => [expect.stringContaining(f), op]));
      // the name is kept
      await viewer.open("comments-04", { platform });
      await page.evaluate(() => window.viewer.command("panel-comments"));
      await expect(page.locator("#comments-name")).toHaveValue("reviewer two");
    });

    test("an empty name writes no by=", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await expect(page.locator("#comments-name")).toHaveAttribute("placeholder", "Anonymous");
      await pick(page, "Tap here");
      await card(page, "Tap here").getByRole("textbox", { name: "Reply…" }).fill("ok");
      await card(page, "Tap here").locator(".comment-post").click();
      await expect.poll(() => opsOnly(viewer)).toEqual([{ op: "reply", to: "c4", text: "ok" }]);
    });

    test("Resolve resolves the thread's first comment; Reopen opens every resolved comment of the thread", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await menu(page, "Tap here", "Resolve");
      await expect.poll(() => opsOnly(viewer)).toEqual([{ op: "set-status", id: "c4", status: "resolved" }]);
      await page.locator("#comments-filter").click();
      await page.locator(".comment-menu button", { hasText: /^All$/ }).click();
      // a reply's menu has neither: the thread is resolved or opened as a whole
      await card(page, "Why 1k here?").locator(".comment-entry").nth(1).locator(".comment-more-button").click();
      await expect(page.locator(".comment-menu button", { hasText: /^(Resolve|Reopen)$/ })).toHaveCount(0);
      await page.keyboard.press("Escape");
      await menu(page, "Why 1k here?", "Reopen");
      await expect.poll(() => opsOnly(viewer)).toEqual([
        { op: "set-status", id: "c4", status: "resolved" },
        { op: "set-status", id: "c3", status: "open" },
      ]);
    });

    test("Edit writes the new words of one comment in place; Delete asks first, counting the replies deleted with it", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await menu(page, "Tap here", "Edit");
      const box = card(page, "Tap here").getByRole("textbox", { name: "Edit the comment" });
      await expect(box).toHaveValue("Tap here");
      await expect(box).toBeFocused();
      await box.fill("Tap here, at the gate");
      await card(page, "Tap here").getByRole("button", { name: "Save" }).click();
      await expect.poll(() => opsOnly(viewer)).toEqual([{ op: "edit-text", id: "c4", text: "Tap here, at the gate" }]);
      // Escape gives an edit up
      await menu(page, "Tap here", "Edit");
      await card(page, "Tap here").getByRole("textbox", { name: "Edit the comment" }).press("Escape");
      await expect(card(page, "Tap here").locator(".comment-box")).toHaveCount(0);
      // the root of a thread with two replies
      await page.locator("#comments-filter").click();
      await page.locator(".comment-menu button", { hasText: /^All$/ }).click();
      await menu(page, "Why 1k here?", "Delete");
      const dialog = page.getByRole("dialog");
      await expect(dialog).toContainText("Its 2 replies are deleted with it");
      await dialog.getByRole("button", { name: "Cancel" }).click();
      expect((await ops(viewer)).length).toBe(1);
      await menu(page, "Why 1k here?", "Delete");
      await page.getByRole("dialog").getByRole("button", { name: "Delete" }).click();
      await expect.poll(async () => (await opsOnly(viewer)).at(-1)).toEqual({ op: "delete-comment", id: "c1" });
    });

    test("a refusal of the core is shown in its card as it is, and the words stay in their box", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await page.evaluate(() => {
        window.fakeShell.commentFail = { message: "RNL8411 writeback-comment-refused: no", code: "RNL8411", diagnosticName: "writeback-comment-refused" };
      });
      await pick(page, "Tap here");
      await card(page, "Tap here").getByRole("textbox", { name: "Reply…" }).fill("a long answer");
      await card(page, "Tap here").getByRole("textbox", { name: "Reply…" }).press("Control+Enter");
      await expect(card(page, "Tap here").locator(".comment-error")).toHaveText("RNL8411 writeback-comment-refused: no");
      await expect(card(page, "Tap here").getByRole("textbox", { name: "Reply…" })).toHaveValue("a long answer");
    });

    test("the words being written come back when the document is read again, as an agent's reply comes in", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await pick(page, "Tap here");
      await card(page, "Tap here").getByRole("textbox", { name: "Reply…" }).fill("half a thought");
      // the panel made again, as after a reading
      await page.evaluate(() => window.dispatchEvent(new Event("viewer-level")));
      await expect(card(page, "Tap here").getByRole("textbox", { name: "Reply…" })).toHaveValue("half a thought");
    });

    test("the menus are kept to the keyboard: the arrows move, Escape closes and gives the focus back", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      const more = card(page, "Tap here").locator(".comment-more-button");
      await card(page, "Tap here").hover();
      await more.focus();
      await page.keyboard.press("Enter");
      await expect(page.locator(".comment-menu button").first()).toBeFocused();
      await page.keyboard.press("ArrowDown");
      await expect(page.locator(".comment-menu button").nth(1)).toBeFocused();
      await page.keyboard.press("Escape");
      await expect(page.locator(".comment-menu")).toHaveCount(0);
      await expect(more).toBeFocused();
    });

    test("floating cards place Delete below the menu button, drop it from the menu, and hide it while editing", async ({ page, viewer }) => {
      await openPanel(page, viewer, platform);
      await page.locator("#comments-filter").click();
      await page.locator(".comment-menu button", { hasText: /^All$/ }).click();
      await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "c1" } })));

      const floatCard = page.locator("#comment-float");
      await expect(floatCard).toBeVisible();
      const entries = floatCard.locator(".comment-entry");
      await expect(entries).toHaveCount(3);
      for (let i = 0; i < 3; i++) {
        const entry = entries.nth(i);
        const more = entry.locator(".comment-more-button");
        const del = entry.locator(".comment-delete-button");
        const text = entry.locator(".comment-text");
        await expect(del).toBeVisible();
        await expect(del).toHaveAttribute("aria-label", "Delete");
        await expect(del).toHaveAttribute("aria-keyshortcuts", "Delete");
        const [moreBox, delBox, textBox] = await Promise.all([more.boundingBox(), del.boundingBox(), text.boundingBox()]);
        expect(Math.abs((delBox.x + delBox.width) - (moreBox.x + moreBox.width))).toBeLessThanOrEqual(1.5);
        expect(delBox.y).toBeGreaterThanOrEqual(moreBox.y + moreBox.height - 0.5);
        expect(textBox.x + textBox.width).toBeLessThanOrEqual(delBox.x + 0.5);
      }

      // Neither root nor reply "…" menu in the floating card contains Delete or a trailing divider.
      for (const i of [0, 1]) {
        await entries.nth(i).locator(".comment-more-button").click();
        await expect(page.locator(".comment-menu")).toBeVisible();
        await expect(page.locator(".comment-menu button", { hasText: "Delete" })).toHaveCount(0);
        await expect(page.locator(".comment-menu .comment-menu-line")).toHaveCount(0);
        await page.keyboard.press("Escape");
      }

      // Editing hides only that entry's delete button and restores it on cancel.
      await entries.nth(0).locator(".comment-more-button").click();
      await page.locator(".comment-menu button", { hasText: "Edit" }).click();
      await expect(entries.nth(0).locator(".comment-delete-button")).toBeHidden();
      await expect(entries.nth(1).locator(".comment-delete-button")).toBeVisible();
      await entries.nth(0).getByRole("textbox", { name: "Edit the comment" }).press("Escape");
      await expect(entries.nth(0).locator(".comment-delete-button")).toBeVisible();

      // Clicking the inline delete button triggers the confirmation dialog with the reply count.
      await entries.nth(0).locator(".comment-delete-button").click();
      const dialog = page.getByRole("dialog", { name: "Delete the comment" });
      await expect(dialog).toContainText("Its 2 replies are deleted with it");
      await dialog.getByRole("button", { name: "Cancel" }).click();
      expect((await ops(viewer)).length).toBe(0);
      await entries.nth(0).locator(".comment-delete-button").click();
      await dialog.getByRole("button", { name: "Delete" }).click();
      await expect.poll(() => opsOnly(viewer)).toEqual([{ op: "delete-comment", id: "c1" }]);

      // The sidebar list card keeps Delete inside its "…" menu with no inline delete button.
      const listCard = card(page, "Tap here");
      await expect(listCard.locator(".comment-delete-button")).toHaveCount(0);
      await listCard.locator(".comment-more-button").click();
      await expect(page.locator(".comment-menu .comment-menu-line")).toHaveCount(1);
      await expect(page.locator(".comment-menu button", { hasText: "Delete" })).toHaveCount(1);
      await page.keyboard.press("Escape");
    });
  });
}

test("Delete shortcut confirms deleting the focused, canvas-backed, or sidebar comment and respects guards", async ({ page, viewer }) => {
  await viewer.open("comments-04", { platform: "desktop" });
  await page.evaluate(() => window.viewer.command("panel-hide"));
  const confirm = page.locator("dialog.dialog[open]");
  const floatCard = page.locator("#comment-float");

  // With no open floating card, Delete on the canvas does nothing.
  await page.locator("#canvas").focus();
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(0);

  // Open floating card for c4: empty reply box is auto-focused.
  await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "c4" } })));
  await expect(floatCard).toBeVisible();
  const replyBox = floatCard.locator(".comment-reply-box textarea");
  await expect(replyBox).toBeFocused();
  const delBtn = floatCard.locator(".comment-delete-button");
  await expect(delBtn).toHaveAttribute("aria-label", "Delete");
  await expect(delBtn).toHaveAttribute("aria-keyshortcuts", "Delete");

  // Modifiers and repeated Delete events are ignored.
  await page.keyboard.press("Shift+Delete");
  await expect(confirm).toHaveCount(0);
  await page.evaluate(() => {
    document.activeElement.dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", repeat: true, bubbles: true, cancelable: true }));
  });
  await expect(confirm).toHaveCount(0);

  // Plain Delete in the empty reply box opens confirmation; Cancel keeps it.
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(1);
  await expect(confirm).toContainText("Delete the comment");
  await expect(confirm).toContainText("Tap here");
  await confirm.getByRole("button", { name: "Cancel" }).click();
  await expect(confirm).toHaveCount(0);
  expect(await ops(viewer)).toEqual([]);

  // Non-empty reply box edits text instead of opening confirmation.
  await replyBox.focus();
  await replyBox.fill("abc");
  await replyBox.press("Home");
  await replyBox.press("Delete");
  await expect(replyBox).toHaveValue("bc");
  await expect(confirm).toHaveCount(0);
  await replyBox.fill("");

  // Active inline edit suppresses Delete both inside the edit box and in the sibling empty reply box.
  await floatCard.locator(".comment-more-button").click();
  await page.locator(".comment-menu button", { hasText: "Edit" }).click();
  const editBox = floatCard.getByRole("textbox", { name: "Edit the comment" });
  await expect(editBox).toBeFocused();
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(0);
  await replyBox.focus();
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(0);
  await editBox.focus();
  await page.keyboard.press("Escape");
  await expect(floatCard.locator(".comment-entry .comment-box")).toHaveCount(0);

  // Escape from the reply box returns focus to the canvas; Delete still targets the open card and confirms deletion.
  await replyBox.focus();
  await page.keyboard.press("Escape");
  await expect(page.locator("#canvas")).toBeFocused();
  await page.keyboard.press("Delete");
  await expect(confirm).toContainText("Delete the comment");
  await expect(confirm).toContainText("Tap here");
  await confirm.getByRole("button", { name: "Delete" }).click();
  await expect.poll(async () => (await opsOnly(viewer)).at(-1)).toEqual({ op: "delete-comment", id: "c4" });
  await floatCard.locator(".comment-close").click();
  await expect(floatCard).toHaveCount(0);

  // New-comment composer suppresses Delete.
  await page.evaluate(() => window.viewer.command("comment-selection"));
  await expect(page.locator(".comment-card.composer")).toBeVisible();
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(page.locator(".comment-card.composer")).toHaveCount(0);

  // In a multi-entry thread, open menu suppresses Delete, and focusing a reply's button targets only that reply.
  await page.evaluate(() => window.viewer.command("panel-comments"));
  await page.locator("#comments-filter").click();
  await page.locator(".comment-menu button", { hasText: /^All$/ }).click();
  await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "c1" } })));
  const replyMore = floatCard.locator(".comment-entry").nth(1).locator(".comment-more-button");
  await replyMore.click();
  await expect(page.locator(".comment-menu")).toBeVisible();
  await page.keyboard.press("Delete");
  await expect(confirm).toHaveCount(0);
  await page.keyboard.press("Escape");
  await expect(replyMore).toBeFocused();
  await page.keyboard.press("Delete");
  await expect(confirm).toContainText("It sets the bias.");
  await expect(confirm).toContainText("Its 1 replies are deleted with it");
  await confirm.getByRole("button", { name: "Cancel" }).click();
  await expect(confirm).toHaveCount(0);
  await floatCard.locator(".comment-close").click();

  // Sidebar list card triggers Delete confirmation when focused.
  const listCard = card(page, "Tap here");
  await listCard.focus();
  await page.keyboard.press("Delete");
  await expect(confirm).toContainText("Delete the comment");
  await expect(confirm).toContainText("Tap here");
  await confirm.getByRole("button", { name: "Cancel" }).click();
  await expect(confirm).toHaveCount(0);

  // Read-only shell (without editComments) suppresses Delete on both sidebar and floating cards.
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    window.__savedEditComments = shell.editComments;
    delete shell.editComments;
  });
  try {
    await listCard.focus();
    await page.keyboard.press("Delete");
    await expect(confirm).toHaveCount(0);
    await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "c4" } })));
    await expect(floatCard).toBeVisible();
    await page.locator("#canvas").focus();
    await page.keyboard.press("Delete");
    await expect(confirm).toHaveCount(0);
  } finally {
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      shell.editComments = window.__savedEditComments;
      delete window.__savedEditComments;
    });
  }
});
