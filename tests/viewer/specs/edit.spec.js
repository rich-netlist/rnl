import { showSource } from "../viewer.js";
// Editing the text (apps/viewer-ui/editor.js, edits.js; decision 0011): the netlist pane switched to
// edit, a text box for each file; a change shown as not applied until Apply Changes builds the
// Document again from the texts in memory (the fake shell answers with a fixture, as the core would
// answer with the Document of the edited text); nothing written until Save, which the fake shell
// records instead of writing; changes not saved asked about before a document, or the window, is left;
// and a solve of the text applied. The fixture "edit" has one file, "edit-changed" is it after C1 was
// renamed C2; "04-hierarchy" has an include.

import { expect, test } from "../viewer.js";

const DESKTOP = { platform: "desktop" };

/** Whether a check-mark command is checked, as the page says. */
const checked = (page, id) => page.evaluate((id) => window.viewer.checked(id), id);

/** The dialog shown. */
const dialog = (page) => page.locator("dialog.dialog");

/** The text box of the file shown, while the pane is in edit. */
const area = (page) => page.locator("#source .editor:not([hidden]) textarea");

/** The state the bar above the text shows. */
const state = (page) => page.locator("#edit-state");

/** The tab of a file, by its name. */
const tab = (page) => page.locator("#netlist-file");

/** The text of the file shown: what the page's `edit` would give. */
const text = (page) => area(page).inputValue();

/** Switch the pane to edit, with Ctrl+E, and wait for the text box. */
async function begin(page) {
  await page.keyboard.press("Control+q");
  await expect(page.locator("#source .editor:not([hidden]) textarea")).toBeVisible();
}

/** Put `edited` in the text box of the file shown, as typing it would. */
const type = (page, edited) => area(page).fill(edited);

/** The Document's text of the file with this name, from the page. */
const original = (page, name) =>
  page.evaluate((n) => window.viewer.doc.files.find((f) => f.name === n).text, name);

/** Open the fixture on the desktop and switch to edit. */
async function open(viewer, page, fixture = "edit") {
  await viewer.open(fixture, DESKTOP);
  await begin(page);
}

/** Rename C1 as C2 in the text of the file shown, as the fixture "edit-changed" has it. */
async function rename(page) {
  const was = await text(page);
  await type(page, was.replace(/C1/g, "C2"));
}

/** Press a button of the dialog shown, and wait for it to go. */
async function answer(page, button) {
  await dialog(page).getByRole("button", { name: button }).click();
  await expect(dialog(page)).toHaveCount(0);
}

test.describe("on the desktop", () => {
  test("Edit Text switches the pane to a text box for each file, and back", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", DESKTOP);
    await expect(page.locator("#source .editor")).toHaveCount(0);
    await begin(page);
    expect(await checked(page, "toggle-edit")).toBe(true);
    // a text box for each of the two files, the tabs as they were, and the first shown
    await expect(page.locator("#source .editor")).toHaveCount(2);
    await expect(page.locator("#netlist-file")).toHaveText(/04-hierarchy\.sp$/);
    expect(await text(page)).toBe((await original(page, "04-hierarchy.sp")).replace(/\r\n/g, "\n"));
    await expect(page.locator("#source .file:not([hidden])")).toHaveCount(0);
    // line numbers beside it, one for each line
    const lines = (await text(page)).split("\n").length;
    await expect(page.locator("#source .editor:not([hidden]) .gutter")).toHaveText(
      Array.from({ length: lines }, (_, k) => k + 1).join("\n"),
    );
    await expect(state(page)).toHaveText("No changes");
    await expect(page.locator("#apply-edits")).toBeEnabled();
    // the other file's tab shows the other file's text box
    await showSource(page, "lib.inc");
    expect(await text(page)).toBe((await original(page, "04-hierarchy-lib.inc")).replace(/\r\n/g, "\n"));
    // Ctrl+E again: the highlighted text, as before
    await page.keyboard.press("Control+q");
    await expect(page.locator("#source .editor")).toHaveCount(0);
    await expect(page.locator("#source .file:not([hidden])")).toBeVisible();
    expect(await checked(page, "toggle-edit")).toBe(false);
    // the menu command does the same as the key
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await expect(area(page)).toBeVisible();
  });

  test("a change is shown as not applied, and nothing is built until it is applied", async ({ page, viewer }) => {
    await open(viewer, page);
    const builds = await viewer.builds();
    await rename(page);
    await expect(state(page)).toHaveText("Changes not applied yet");
    await expect(page.locator("#apply-edits")).toBeEnabled();
    await expect(tab(page, "edit.sp")).toHaveAttribute("data-unsaved", "true");
    await expect(tab(page, "edit.sp")).toHaveAttribute("data-unapplied", "true");
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["edit.sp"], unapplied: ["edit.sp"] });
    // the drawing and the problems are those of the text applied
    expect(await viewer.builds()).toBe(builds);
    expect(await page.evaluate(() => window.viewer.doc.objects.some((o) => o.name === "C1"))).toBe(true);
    // the platform is told that changes are not saved, and the window's title, which the page writes, has its dot
    expect(await viewer.calls("setDirty")).toEqual([[true]]);
    await expect(page).toHaveTitle("\u25cf edit.sp - RNL Viewer");
    // and nothing applies itself, however long the text is left
    await page.keyboard.type(" ");
    expect(await viewer.builds()).toBe(builds);
  });

  test("New Window carries the changes applied and not saved, and the new window shows them as not saved", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    const edited = await text(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    // a change not applied yet stays here, and the user is told so
    await begin(page);
    await type(page, `${edited}\n* not applied`);
    await page.evaluate(() => { void window.viewer.command("new-window"); });
    await expect(dialog(page)).toContainText("The new window shows the changes applied here, but not those not applied yet.");
    await answer(page, "Open Anyway");
    await expect.poll(() => viewer.calls("newWindow")).toHaveLength(1);
    const [[session]] = await viewer.calls("newWindow");
    expect(session.edits).toEqual({ "edit.sp": edited });
    // the new window, started with that session: the file read from disk, the change applied over it, not saved
    await page.addInitScript((s) => { window.fakeInitialSession = s; }, session);
    await page.reload();
    await expect.poll(() => page.evaluate(() => window.viewer?.edits)).toEqual({ unsaved: ["edit.sp"], unapplied: [] });
    expect(await page.evaluate(() => window.fakeShell.buildEdits.at(-1))).toEqual({ "edit.sp": edited });
    await expect(page).toHaveTitle("\u25cf edit.sp - RNL Viewer");
    await expect(page.locator("#source .file:not([hidden]) .ln").nth(2)).toContainText("C2 b 0 1p");
  });

  test("Apply and Exit builds text and leaves editing", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    const edited = await text(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    expect(await page.evaluate(() => window.fakeShell.buildEdits.at(-1))).toEqual({ "edit.sp": edited });
    await expect(area(page)).toHaveCount(0);
    expect(await checked(page, "toggle-edit")).toBe(false);
    await expect(tab(page, "edit.sp")).toHaveAttribute("data-unapplied", "false");
    await expect(tab(page, "edit.sp")).toHaveAttribute("data-unsaved", "true");
    await expect(page.locator("#source .file:not([hidden]) .ln").nth(2)).toContainText("C2 b 0 1p");
    await begin(page);
    expect(await text(page)).toBe(edited);
  });

  test("Ctrl+Enter exits on failure, reports Problems and keeps the buffer", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.fail = "cannot read edit.sp"));
    await page.keyboard.press("Control+Enter");
    await expect(area(page)).toHaveCount(0);
    await expect(page.locator("#diags")).toContainText("The changes could not be applied: cannot read edit.sp");
    await begin(page);
    expect(await text(page)).toContain("C2");
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.keyboard.press("Control+Enter"));
    await expect(area(page)).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["edit.sp"], unapplied: [] });
  });

  test("each file of an include has its own text, its own marks, and its own changes", async ({ page, viewer }) => {
    await open(viewer, page, "04-hierarchy");
    await showSource(page, "lib.inc");
    const lib = await text(page);
    await type(page, `* a comment\n${lib}`);
    await expect(tab(page, "lib.inc")).toHaveAttribute("data-unsaved", "true");
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["04-hierarchy-lib.inc"]);
    await expect(page.locator("#netlist-file[data-unsaved='true']")).toHaveCount(1);
    // the first file is as it was
    await showSource(page, "04-hierarchy.sp");
    expect(await text(page)).toBe((await original(page, "04-hierarchy.sp")).replace(/\r\n/g, "\n"));
    // the include's edit is built by its path, and only it
    await viewer.build(() => page.locator("#apply-edits").click());
    const edits = await page.evaluate(() => window.fakeShell.buildEdits.at(-1));
    expect(Object.keys(edits)).toEqual(["04-hierarchy-lib.inc"]);
    expect(edits["04-hierarchy-lib.inc"].startsWith("* a comment")).toBe(true);
  });

  test("exiting applies automatically; Discard confirms and exits without building", async ({ page, viewer }) => {
    await open(viewer, page);
    const was = await text(page);
    await rename(page);
    await page.evaluate(() => window.viewer.command("discard-edits"));
    await answer(page, "Cancel");
    expect(await text(page)).toContain("C2");
    const builds = await viewer.builds();
    await page.evaluate(() => window.viewer.command("discard-edits"));
    await answer(page, "Discard Changes");
    await expect(area(page)).toHaveCount(0);
    expect(await viewer.builds()).toBe(builds);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
    await begin(page);
    expect(await text(page)).toBe(was);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.keyboard.press("Control+q"));
    await expect(area(page)).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["edit.sp"], unapplied: [] });
    await begin(page);
    const applied = await text(page);
    await type(page, applied + "* pending\n");
    await page.evaluate(() => window.viewer.command("discard-edits"));
    await answer(page, "Discard Changes");
    await begin(page);
    expect(await text(page)).toBe(applied);
    await page.keyboard.press("Control+q");
    expect(await viewer.builds()).toBe(builds + 1);
  });

  test("Discard Changes button and Ctrl+Shift+Backspace exit cleanly without changes, confirm on pending edits, and preserve prior applied unsaved edits across files", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", DESKTOP);
    const discard = page.locator("#discard-edits");
    await expect(discard).toBeHidden();
    // Outside edit mode, the shortcut does not open a dialog or enter editing.
    await page.keyboard.press("Control+Shift+Backspace");
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toHaveCount(0);

    // Entering edit mode shows the Discard Changes button beside Apply with its shortcut tooltip.
    await begin(page);
    await expect(discard).toBeVisible();
    await expect(discard).toBeEnabled();
    await expect(discard).toHaveText("Discard and Exit Editing");
    await expect(discard).toHaveAttribute("title", /Ctrl\+Shift\+Backspace/);

    // With no changes made in this edit session, clicking the button exits immediately without confirmation or rebuild.
    const builds0 = await viewer.builds();
    await discard.click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toHaveCount(0);
    await expect(discard).toBeHidden();
    expect(await viewer.builds()).toBe(builds0);

    // Typing and reverting back to the exact pre-edit text also exits without confirmation via shortcut.
    await begin(page);
    const topOriginal = await text(page);
    await type(page, `${topOriginal}x`);
    await type(page, topOriginal);
    await page.keyboard.press("Control+Shift+Backspace");
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toHaveCount(0);
    expect(await viewer.builds()).toBe(builds0);

    // Apply unsaved edits in both top file and included file first.
    await begin(page);
    const topApplied = `${topOriginal}\n* applied top\n`;
    await type(page, topApplied);
    await showSource(page, "lib.inc");
    const libOriginal = await text(page);
    const libApplied = `* applied lib\n${libOriginal}`;
    await type(page, libApplied);
    await viewer.build(() => page.keyboard.press("Control+Enter"));
    await expect(area(page)).toHaveCount(0);
    expect((await page.evaluate(() => window.viewer.edits)).unsaved.sort()).toEqual(["04-hierarchy-lib.inc", "04-hierarchy.sp"]);

    // Re-enter edit mode, verify Ctrl+Backspace deletes text without triggering Discard, and edit both files again.
    await begin(page);
    await type(page, `${libApplied}* pending word`);
    await area(page).focus();
    await area(page).evaluate((el) => el.setSelectionRange(el.value.length, el.value.length));
    await page.keyboard.press("Control+Backspace");
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toBeVisible();
    expect(await text(page)).toBe(`${libApplied}* pending `);

    await showSource(page, "04-hierarchy.sp");
    await type(page, `${topApplied}* pending top\n`);
    const buildsAfterApply = await viewer.builds();

    // Clicking Discard Changes asks for confirmation; Escape cancels and preserves both pending edits.
    await discard.click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Discard Changes");
    await page.keyboard.press("Escape");
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toBeVisible();
    expect(await text(page)).toBe(`${topApplied}* pending top\n`);

    // Pressing Ctrl+Shift+Backspace asks again; confirming discards pending edits in both files while keeping applied unsaved edits.
    await area(page).focus();
    await page.keyboard.press("Control+Shift+Backspace");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Discard Changes");
    await answer(page, "Discard Changes");
    await expect(area(page)).toHaveCount(0);
    await expect(discard).toBeHidden();
    expect(await viewer.builds()).toBe(buildsAfterApply);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({
      unsaved: expect.arrayContaining(["04-hierarchy.sp", "04-hierarchy-lib.inc"]),
      unapplied: [],
    });

    // Re-entering edit mode confirms both files kept their previously applied unsaved text (not reset from disk).
    await begin(page);
    expect(await text(page)).toBe(topApplied);
    await showSource(page, "lib.inc");
    expect(await text(page)).toBe(libApplied);
    await discard.click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(area(page)).toHaveCount(0);

    // Keyboard Shortcuts help lists Ctrl+Shift+Backspace while keeping the Esc-then-Tab contract documented.
    await page.evaluate(() => window.viewer.command("shortcuts"));
    await expect(dialog(page)).toContainText("Ctrl+Shift+Backspace: Discard Changes.");
    await expect(dialog(page)).toContainText("Esc, then Tab, leaves the text.");
    await answer(page, "Close");
  });

  test("Discard Changes preserves an active Solve preview and a canceled Save conflict baseline", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    const builds = await viewer.builds();
    await page.keyboard.press("Control+q");
    await expect(area(page)).toBeVisible();
    const applied = await text(page);
    await type(page, `${applied}\n* preview throwaway`);
    await page.locator("#discard-edits").click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Discard Changes");
    await answer(page, "Discard Changes");
    await expect(area(page)).toHaveCount(0);
    await expect(page.locator("body")).toHaveClass(/preview/);
    await expect(page.locator("#preview-badge")).toHaveText("Solved preview: the files are unchanged");
    expect(await viewer.builds()).toBe(builds);
    expect((await viewer.calls("solve")).length).toBe(1);

    // Cancel a Save conflict while editing, then discard pending edits: original disk baseline and applied text stay intact.
    await begin(page);
    expect(await text(page)).toBe(applied);
    await type(page, `${applied}\n* conflict draft`);
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["T4-miller-conflicts.sp"]));
    await page.keyboard.press("Control+s");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("File Changed on Disk");
    await answer(page, "Cancel");
    await expect(area(page)).toBeVisible();
    await page.keyboard.press("Control+Shift+Backspace");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Discard Changes");
    await answer(page, "Discard Changes");
    await expect(area(page)).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["T4-miller-conflicts.sp"], unapplied: [] });

    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["T4-miller-conflicts.sp"]));
    await page.keyboard.press("Control+s");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("File Changed on Disk");
    await answer(page, "Cancel");
    expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  });

  /** Solve the fixture with a note typed in the text first: the preview of T4, and the pane back to reading. */
  async function previewWithNote(viewer, page) {
    await open(viewer, page, "T4-miller-conflicts");
    // Solve exits editing, applying the pending text first
    await type(page, `${await text(page)}\n* a note`);
    await page.evaluate(() => window.viewer.command("solve"));
    await shownPreview(page);
    expect(Object.values(await page.evaluate(() => window.fakeShell.solveEdits.at(-1)))[0]).toContain("* a note");
    await expect(page.locator("#solve-step")).not.toContainText("Changes not applied yet are not in it.");
    expect(await checked(page, "toggle-edit")).toBe(false);
  }

  /** Wait for a preview shown, with nothing under way. */
  const shownPreview = (page) =>
    page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving") && !document.body.classList.contains("busy"));

  test("a preview is edited as the file was written, and the preview stays as it was while the text is not applied", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await expect(dialog(page)).toHaveCount(0);
    // the text boxes hold the file as written with the changes applied, not the solved text, and the preview is still shown
    expect(await checked(page, "toggle-edit")).toBe(true);
    expect((await text(page)).endsWith("\n* a note")).toBe(true);
    expect(await text(page)).not.toContain('@RNL(type="generated"');
    await expect(page.locator("body")).toHaveClass(/preview/);
    await expect(page.locator("#preview-badge")).toHaveText("Solved preview: the edits are not in it");
    // nothing to apply: leaving asks nothing and the preview stays
    const builds = await viewer.builds();
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await expect(dialog(page)).toHaveCount(0);
    await expect(page.locator("#source .editor")).toHaveCount(0);
    await expect(page.locator("body")).toHaveClass(/preview/);
    await expect(page.locator("#preview-badge")).toHaveText("Solved preview: the files are unchanged");
    expect(await viewer.builds()).toBe(builds);
    expect((await viewer.calls("solve")).length).toBe(1);
  });

  test("applying text edited in a preview asks whether to solve again, and Enter says yes", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await type(page, `${await text(page)}\n* more`);
    await page.keyboard.press("Control+q");
    // the question has Yes for its default, No, and Cancel
    await expect(dialog(page)).toContainText("Solve the netlist again with these changes?");
    await expect(dialog(page).getByRole("button", { name: "Yes" })).toHaveClass(/default/);
    await expect(dialog(page).getByRole("button", { name: "No" })).toBeVisible();
    await expect(dialog(page).getByRole("button", { name: "Cancel" })).toBeVisible();
    await page.keyboard.press("Enter");
    await expect(dialog(page)).toHaveCount(0);
    // the changes were applied and the text applied solved again: a new preview
    await expect.poll(async () => (await viewer.calls("solve")).length).toBe(2);
    await shownPreview(page);
    expect(Object.values(await page.evaluate(() => window.fakeShell.buildEdits.at(-1)))[0]).toMatch(/\* a note\r?\n\* more$/);
    expect(Object.values(await page.evaluate(() => window.fakeShell.solveEdits.at(-1)))[0]).toMatch(/\* a note\r?\n\* more$/);
    await expect(page.locator("#source .editor")).toHaveCount(0);
    expect(await checked(page, "toggle-edit")).toBe(false);
    await expect(page.locator("#preview-badge")).toHaveText("Solved preview: the files are unchanged");
    await expect(page.locator("#solve-step")).not.toContainText("Changes not applied yet are not in it.");
  });

  test("a preview made by Respace is made again by yes", async ({ page, viewer }) => {
    await open(viewer, page, "T4-miller-conflicts");
    await page.evaluate(() => window.viewer.command("solve-respace"));
    await shownPreview(page);
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await expect(page.locator("#preview-badge")).toHaveText("Respaced preview: the edits are not in it");
    await type(page, `${await text(page)}\n* a note`);
    await page.locator("#apply-edits").click();
    await page.keyboard.press("Enter");
    await expect.poll(async () => (await viewer.calls("solve")).length).toBe(2);
    await shownPreview(page);
    expect((await viewer.calls("solve")).map(([, settings]) => settings.respace === true)).toEqual([true, true]);
    await expect(page.locator("#preview-badge")).toHaveText("Respaced preview: the files are unchanged");
  });

  test("No applies the changes and closes the preview, and Cancel goes on editing", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await type(page, `${await text(page)}\n* more`);
    // Cancel: still editing, still not applied, the preview as it was
    const builds = await viewer.builds();
    await page.keyboard.press("Control+q");
    await answer(page, "Cancel");
    expect(await checked(page, "toggle-edit")).toBe(true);
    await expect(state(page)).toHaveText("Changes not applied yet");
    await expect(page.locator("body")).toHaveClass(/preview/);
    expect(await viewer.builds()).toBe(builds);
    expect((await viewer.calls("solve")).length).toBe(1);
    // Escape is Cancel as well
    await page.keyboard.press("Control+q");
    await page.keyboard.press("Escape");
    await expect(dialog(page)).toHaveCount(0);
    expect(await checked(page, "toggle-edit")).toBe(true);
    // No: applied, the preview closed, nothing solved
    await page.keyboard.press("Control+q");
    await viewer.build(() => answer(page, "No"));
    expect(Object.values(await page.evaluate(() => window.fakeShell.buildEdits.at(-1)))[0]).toMatch(/\* a note\r?\n\* more$/);
    await expect(page.locator("body")).not.toHaveClass(/preview/);
    await expect(page.locator("#preview-badge")).toBeHidden();
    await expect(page.locator("#source .editor")).toHaveCount(0);
    expect(await checked(page, "toggle-edit")).toBe(false);
    expect((await viewer.calls("solve")).length).toBe(1);
    // the netlist is shown with the changes, which are applied and not saved
    await begin(page);
    expect((await text(page)).endsWith("\n* a note\n* more")).toBe(true);
    await expect(state(page)).toHaveText("Applied, not saved");
  });

  test("Solve while a preview is edited applies the text and solves it, without asking", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    await type(page, `${await text(page)}\n* more`);
    await page.keyboard.press("F9");
    await expect.poll(async () => (await viewer.calls("solve")).length).toBe(2);
    await shownPreview(page);
    await expect(dialog(page)).toHaveCount(0);
    expect(Object.values(await page.evaluate(() => window.fakeShell.solveEdits.at(-1)))[0]).toMatch(/\* a note\r?\n\* more$/);
    await expect(page.locator("#source .editor")).toHaveCount(0);
  });

  test("closing the preview shows the netlist again, and the changes are still there to apply", async ({ page, viewer }) => {
    await previewWithNote(viewer, page);
    await viewer.build(() => page.locator("#preview-close").click());
    expect(Object.values(await page.evaluate(() => window.fakeShell.buildEdits.at(-1)))[0]).toContain("* a note");
    await begin(page);
    expect((await text(page)).endsWith("\n* a note")).toBe(true);
    await expect(state(page)).toHaveText("Applied, not saved");
  });

  test("a solve is of the text applied, and closing the preview shows that text, not the file", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    const applied = (await page.evaluate(() => window.fakeShell.buildEdits.at(-1)))["edit.sp"];
    await page.evaluate(() => (window.fakeShell.next = null));
    // the fake shell has no preview of this fixture: it says so, and the solve is asked for all the same
    await page.evaluate(() => window.viewer.command("solve"));
    await expect(dialog(page)).toContainText("there is no such preview");
    expect(await page.evaluate(() => window.fakeShell.solveEdits.at(-1))).toEqual({ "edit.sp": applied });
    await answer(page, "Close");
  });

  test("a click on a problem shows its line in the text box", async ({ page, viewer }) => {
    await viewer.open("12-diagnostics", DESKTOP);
    await begin(page);
    const located = page.locator("#diags .diag.located").first();
    const line = await located.evaluate((el) => el.querySelector(".loc").place[2]);
    await located.click();
    // the line is selected in the text box
    const selected = await area(page).evaluate((el) => el.value.slice(el.selectionStart, el.selectionEnd));
    expect(selected).toBe((await text(page)).split("\n")[line - 1]);
  });
});

test.describe("saving", () => {
  test("Save writes the files with changes, those only, and the marks go", async ({ page, viewer }) => {
    await open(viewer, page, "04-hierarchy");
    await showSource(page, "lib.inc");
    await type(page, `* a comment\n${await text(page)}`);
    await showSource(page, "04-hierarchy.sp");
    await type(page, `${await text(page)}\n* another`);
    await page.keyboard.press("Control+s");
    await expect(page.locator("#note")).toHaveText("Saved 04-hierarchy.sp, 04-hierarchy-lib.inc.");
    const written = await page.evaluate(() => window.fakeShell.writes);
    expect(written).toHaveLength(1);
    expect(written[0].map((f) => f.path).sort()).toEqual(["04-hierarchy-lib.inc", "04-hierarchy.sp"]);
    expect(written[0].find((f) => f.path === "04-hierarchy-lib.inc").text.startsWith("* a comment")).toBe(true);
    await expect(page.locator("#netlist-file[data-unsaved='true']")).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
    expect(await viewer.calls("setDirty")).toEqual([[true], [false]]);
    await expect(page).toHaveTitle("04-hierarchy.sp - RNL Viewer");
    // changes not applied are saved too: Save writes what the text boxes hold; and a second Save
    // has nothing to write
    await page.keyboard.press("Control+s");
    await expect(page.locator("#note")).toHaveText("No changes to save.");
    expect(await page.evaluate(() => window.fakeShell.writes)).toHaveLength(1);
    // the file saved is what was read from now on: changing it back is a change
    await showSource(page, "lib.inc");
    await type(page, (await text(page)).replace(/^\* a comment\n/, ""));
    await expect(tab(page, "lib.inc")).toHaveAttribute("data-unsaved", "true");
  });

  test("Save outside edit mode writes the applied changes too, and a write that fails says why", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    await expect(area(page)).toHaveCount(0);
    await page.evaluate(() => (window.fakeShell.writeFail = "access is denied"));
    await page.evaluate(() => window.viewer.command("save"));
    await expect(dialog(page)).toContainText("The changes were not saved: access is denied");
    await answer(page, "Close");
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
    await page.evaluate(() => window.viewer.command("save"));
    await expect(page.locator("#note")).toHaveText("Saved edit.sp.");
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  });

  test("a file is written with the line ends it had", async ({ page, viewer }) => {
    await open(viewer, page, "edit-crlf");
    // the text box has `\n`, as a text box does; the file has `\r\n`
    expect(await text(page)).not.toContain("\r");
    await rename(page);
    await page.evaluate(() => window.viewer.command("save"));
    await expect(page.locator("#note")).toHaveText("Saved edit-crlf.sp.");
    const [file] = (await page.evaluate(() => window.fakeShell.writes))[0];
    expect(file.text).toContain("C2 b 0 1p\r\n");
    expect(file.text.replace(/\r\n/g, "")).not.toContain("\n");
    expect(file.text.split("\r\n")).toHaveLength(6);
  });

  test("a line left as it was keeps its line end, between two edits of a file with both", async ({ page, viewer }) => {
    await open(viewer, page);
    const written = await page.evaluate(async () => {
      const edits = await import("./edits.js");
      const at = (path, text, change) => {
        edits.resetBuffers({ files: [{ path, name: path, text }] });
        edits.setText(path, change(edits.textOf(path)));
        return edits.dirty()[0].text;
      };
      return [
        at("mixed.sp", "* A\r\nR1 a 0 1k\nR2 b 0 2k\r\n* last\n.end\r\n", (t) => "* new\n" + t.replace("* last", "* changed")),
        at("moved.sp", "* A\r\nR1 a 0 1k\nR2 b 0 2k\r\nR3 c 0 3k\n.end\r\n", (t) => t.replace("R1 a 0 1k\n", "").replace("R3 c 0 3k\n", "R3 c 0 3k\nR1 a 0 1k\nR4 d 0 4k\n")),
      ];
    });
    // each untouched line as it was; a line put in the place of one with that one's end, a line added or moved with the most
    expect(written[0]).toBe("* new\r\n* A\r\nR1 a 0 1k\nR2 b 0 2k\r\n* changed\n.end\r\n");
    expect(written[1]).toBe("* A\r\nR2 b 0 2k\r\nR3 c 0 3k\nR1 a 0 1k\r\nR4 d 0 4k\r\n.end\r\n");
  });

  test("the shell is given what was read of each file, to look for on disk", async ({ page, viewer }) => {
    await open(viewer, page, "04-hierarchy");
    await showSource(page, "lib.inc");
    const lib = await text(page);
    await type(page, `* a comment\n${lib}`);
    await page.keyboard.press("Control+s");
    await expect(page.locator("#note")).toHaveText("Saved 04-hierarchy-lib.inc.");
    const [file] = (await page.evaluate(() => window.fakeShell.writes))[0];
    // what was read, with `\n` line ends, and the text written, with the line ends the file had
    expect(file.read).toBe(lib);
    expect(file.text.replace(/\r\n/g, "\n")).toBe(`* a comment\n${lib}`);
    // once saved, what was saved is what was read: the next save is checked against it
    await type(page, `${await text(page)}* more\n`);
    await page.keyboard.press("Control+s");
    await expect.poll(async () => (await page.evaluate(() => window.fakeShell.writes)).length).toBe(2);
    const [again] = (await page.evaluate(() => window.fakeShell.writes))[1];
    expect(again.read).toBe(`* a comment\n${lib}`);
  });

  test("a file changed on disk since it was read is not written over: Cancel, Overwrite or Reload", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    const edited = await text(page);
    // the shell says that another program changed the file: nothing is written, and the user is asked
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["edit.sp"]));
    await page.keyboard.press("Control+s");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("File Changed on Disk");
    await expect(dialog(page)).toContainText("changed by another program since the viewer read it: edit.sp.");
    await expect(dialog(page)).toContainText("Nothing was saved.");
    // Cancel keeps everything as it was: the changes are still not saved
    await answer(page, "Cancel");
    expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
    expect(await text(page)).toBe(edited);
    // Overwrite saves again, saying so, and the text is written
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["edit.sp"]));
    await page.keyboard.press("Control+s");
    await dialog(page).getByRole("button", { name: "Overwrite" }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(page.locator("#note")).toHaveText("Saved edit.sp.");
    expect(await page.evaluate(() => window.fakeShell.overwrites)).toEqual([false, false, true]);
    expect((await page.evaluate(() => window.fakeShell.writes))[0][0].text).toBe(edited);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
    // Reload reads the file again and drops the changes made here, without asking about them again
    await type(page, `${edited}* more\n`);
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["edit.sp"]));
    await page.keyboard.press("Control+s");
    const builds = await viewer.builds();
    await viewer.build(() => dialog(page).getByRole("button", { name: "Reload" }).click());
    expect(await viewer.builds()).toBe(builds + 1);
    await expect(dialog(page)).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
    expect(await text(page)).toContain("C1");
    expect(await page.evaluate(() => window.fakeShell.writes)).toHaveLength(1);
  });

  test("several files changed on disk are named together, and the files are not written one by one", async ({ page, viewer }) => {
    await open(viewer, page, "04-hierarchy");
    await type(page, `${await text(page)}* a\n`);
    await showSource(page, "lib.inc");
    await type(page, `${await text(page)}* b\n`);
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["04-hierarchy.sp", "04-hierarchy-lib.inc"]));
    await page.keyboard.press("Control+s");
    await expect(dialog(page)).toContainText("These files were changed by another program since the viewer read them: 04-hierarchy.sp, 04-hierarchy-lib.inc.");
    await answer(page, "Cancel");
    expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toHaveLength(2);
  });

  test("leaving asks to save, and a file changed on disk keeps the document", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.changedOnDisk = ["edit.sp"]));
    await page.evaluate(() => window.fakeShell.requestClose());
    await dialog(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("File Changed on Disk");
    await answer(page, "Cancel");
    // the window is not closed, and the changes are still there
    expect(await viewer.calls("quit")).toEqual([]);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
  });

  test("Save As writes the netlist that was opened, and opens the file written", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.savedAs = { name: "/copies/other.sp", fixture: "edit-changed" }));
    const edited = await text(page);
    await viewer.build(() => page.evaluate(() => window.viewer.command("save-as")));
    const [file] = await page.evaluate(() => window.fakeShell.writesAs);
    expect(file).toEqual({ path: "edit.sp", name: "edit.sp", text: edited });
    await expect(page.locator("#note")).toHaveText("Saved as /copies/other.sp.");
    // the file written is the document now, and has nothing unsaved
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
    expect((await viewer.calls("build")).at(-1)).toEqual(["/copies/other.sp"]);
    // a place not chosen changes nothing: the change stays unsaved
    await type(page, `${await text(page)}* more\n`);
    await page.evaluate(() => window.viewer.command("save-as"));
    await expect.poll(async () => (await viewer.calls("saveAs")).length).toBe(2);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
  });

  test("Save As is of the netlist opened: not of an include, nor while another file has changes", async ({ page, viewer }) => {
    await open(viewer, page, "04-hierarchy");
    await showSource(page, "lib.inc");
    await type(page, `* a comment\n${await text(page)}`);
    await page.evaluate(() => window.viewer.command("save-as"));
    await expect(dialog(page)).toContainText("Save As only saves the top-level netlist file");
    await answer(page, "Close");
    await showSource(page, "04-hierarchy.sp");
    await page.evaluate(() => window.viewer.command("save-as"));
    await expect(dialog(page)).toContainText("Save the other files with changes first, with File › Save: 04-hierarchy-lib.inc.");
    await answer(page, "Close");
    expect(await viewer.calls("saveAs")).toEqual([]);
  });

  test("a text from the clipboard has no file to save to: Save asks where, and then it is that file", async ({ page, viewer }) => {
    await viewer.open(null, DESKTOP);
    await page.evaluate(() => {
      navigator.clipboard.readText = async () => "* pasted\nR1 a b 1k\nC1 b 0 1p\n";
      window.fakeShell.next = "edit";
    });
    await page.evaluate(() => window.viewer.command("load-clipboard"));
    await viewer.build(() => dialog(page).getByRole("button", { name: "Load" }).click());
    await begin(page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.savedAs = { name: "/saved/clip.sp", fixture: "edit-changed" }));
    await viewer.build(() => page.keyboard.press("Control+s"));
    // asked where, not written where it was read from, and the file written is the document now
    expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
    expect(await viewer.calls("saveAs")).toEqual([["clipboard.sp"]]);
    expect((await viewer.calls("build")).at(-1)).toEqual(["/saved/clip.sp"]);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
  });
});

test.describe("leaving with changes not saved", () => {
  test("reading the file again asks, and Cancel leaves everything as it was", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    const builds = await viewer.builds();
    await page.keyboard.press("F5");
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
    await expect(dialog(page)).toContainText("This file has changes that are not saved: edit.sp.");
    await expect(dialog(page)).toContainText("Do you want to read the file again?");
    await answer(page, "Cancel");
    expect(await viewer.builds()).toBe(builds);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
    await begin(page);
    expect(await text(page)).toContain("C2");
  });

  test("Don't Save leaves them behind, Save writes them first", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.next = "edit-changed"));
    await viewer.build(() => page.locator("#apply-edits").click());
    // Save: written, then the file is read again as it now is
    await page.keyboard.press("F5");
    await viewer.build(() => dialog(page).getByRole("button", { name: "Save", exact: true }).click());
    expect(await page.evaluate(() => window.fakeShell.writes)).toHaveLength(1);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
    // Re-enter editing before another change.
    await begin(page);
    await rename(page);
    await page.keyboard.press("F5");
    await viewer.build(() => dialog(page).getByRole("button", { name: "Don't Save" }).click());
    expect(await page.evaluate(() => window.fakeShell.writes)).toHaveLength(1);
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
    await expect(area(page)).toBeVisible();
    expect(await text(page)).toContain("C1");
  });

  test("opening another file asks too, and the file is not opened while Cancel is chosen", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.picks = ["04-hierarchy"]));
    const builds = await viewer.builds();
    await page.evaluate(() => window.viewer.command("open"));
    await expect(dialog(page)).toContainText("Do you want to open another file?");
    await answer(page, "Cancel");
    expect(await viewer.builds()).toBe(builds);
    await expect(page.locator("#level-name")).toHaveText("edit.sp");
    // chosen again, and left unsaved, it opens
    await page.evaluate(() => (window.fakeShell.picks = ["04-hierarchy"]));
    await page.evaluate(() => window.viewer.command("open"));
    await viewer.build(() => dialog(page).getByRole("button", { name: "Don't Save" }).click());
    await expect(page.locator("#level-name")).toHaveText("04-hierarchy.sp");
    expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
    // and the editor is as it was, in edit, with the new document's files
    await expect(page.locator("#source .editor")).toHaveCount(2);
  });

  test("the window asks before it closes, and closes when the user says", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => window.fakeShell.requestClose());
    await expect(dialog(page)).toContainText("Do you want to close the window?");
    await answer(page, "Cancel");
    expect(await viewer.calls("quit")).toEqual([]);
    await page.evaluate(() => window.fakeShell.requestClose());
    await dialog(page).getByRole("button", { name: "Don't Save" }).click();
    await expect.poll(() => viewer.calls("quit")).toEqual([[]]);
    // saved first, it closes once it is saved
    await page.evaluate(() => window.fakeShell.requestClose());
    await dialog(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect.poll(() => viewer.calls("quit")).toEqual([[], []]);
    expect(await page.evaluate(() => window.fakeShell.writes)).toHaveLength(1);
  });

  test("a failed save keeps the document", async ({ page, viewer }) => {
    await open(viewer, page);
    await rename(page);
    await page.evaluate(() => (window.fakeShell.writeFail = "disk full"));
    await page.evaluate(() => window.fakeShell.requestClose());
    await dialog(page).getByRole("button", { name: "Save", exact: true }).click();
    await expect(dialog(page)).toContainText("The changes were not saved: disk full");
    await answer(page, "Close");
    expect(await viewer.calls("quit")).toEqual([]);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["edit.sp"]);
  });
});

test.describe("on the web", () => {
  test("the page offers Edit and Save, which downloads, and no Save As", async ({ page, viewer }) => {
    await viewer.open("edit");
    await expect(page).toHaveTitle("edit.sp - RNL Viewer");
    await page.keyboard.press("Control+q");
    await expect(area(page)).toBeVisible();
    await rename(page);
    // the tab's title has the dot the desktop's window has
    await expect(page).toHaveTitle("\u25cf edit.sp - RNL Viewer");
    // Save is offered to the shell as it is on the desktop; of what is saved, the web shell
    // downloads the file shown
    await page.keyboard.press("Control+s");
    const written = await page.evaluate(() => window.fakeShell.writes);
    expect(written.map((files) => files.map((f) => f.path))).toEqual([["edit.sp"]]);
    expect(await viewer.calls("saveAs")).toEqual([]);
    await page.evaluate(() => window.viewer.command("save-as"));
    await expect(dialog(page)).toHaveCount(0);
    // leaving with changes unsaved asks, and offers only to leave them
    await type(page, `${await text(page)}* more\n`);
    await page.keyboard.press("F5");
    await expect(dialog(page).getByRole("button", { name: "Don't Save" })).toHaveCount(0);
    await expect(dialog(page).getByRole("button", { name: "Discard Changes" })).toBeVisible();
    await answer(page, "Cancel");
    const menus = await page.evaluate(async () => {
      const table = await (await fetch("commands.json")).json();
      return table.menus.map((m) => [m.label, m.items.filter((i) => i !== "-").map((i) => i.id)]);
    });
    expect(menus.find(([label]) => label === "&Edit")[1]).toEqual(["toggle-edit", "apply-edits", "discard-edits", "find-text", "check-all-files", "descend", "descend-new-window", "ascend", "edit-params", "comment-selection", "comment-rectangle", "comment-arrow", "comment-point"]);
    expect(menus.find(([label]) => label === "&File")[1]).toContain("save");
  });
});


test("desktop UTF-8 save commands carry the explicit choice through overwrite and Save As", async ({ page, viewer }) => {
  await open(viewer, page);
  await rename(page);
  await page.evaluate(() => (window.fakeShell.changedOnDisk = ["edit.sp"]));
  await page.evaluate(() => window.viewer.command("save-utf8"));
  await dialog(page).getByRole("button", { name: "Overwrite" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(page.locator("#note")).toHaveText("Saved edit.sp.");
  expect(await page.evaluate(() => window.fakeShell.encodings)).toEqual([["save", "utf8"], ["save", "utf8"]]);
  await page.evaluate(() => (window.fakeShell.savedAs = { name: "/copies/utf8.sp", fixture: "edit-changed" }));
  await viewer.build(() => page.evaluate(() => window.viewer.command("save-as-utf8")));
  expect(await page.evaluate(() => window.fakeShell.encodings.at(-1))).toEqual(["saveAs", "utf8"]);
});
