// Where a new comment goes (comment-files.js `commentTarget`, `chooseCommentTarget`): a netlist's comment file by
// default, the one without a label, made at the first comment when it is not there, then shown and written into; or one
// of its other comment files, or the netlist itself, as the user chooses. A shell that makes no file writes into the
// file shown. The fake shell makes a file only when a test says so (`createFiles`), and records it.
import { join } from "node:path";
import { expect, test } from "../viewer.js";

/** The path the page names the netlist shown by, and its folder. */
const shown = async (page) => {
  const path = await page.evaluate(async () => {
    const { sourcePath } = await import("./source-path.js");
    return sourcePath(window.viewer.doc, window.viewer.doc.files[0]);
  });
  return { path, dir: path.slice(0, path.lastIndexOf("/")) };
};

const target = (page) => page.evaluate(async () => (await import("./comment-files.js")).commentTarget());
const write = (page, request) => page.evaluate(async (request) => (await import("./comment-files.js")).writeComment(request), request);
const chooser = (page) => page.getByRole("dialog", { name: "Where New Comments Go" });
const composer = (page) => page.locator("#comment-float .composer");

async function compose(page, text) {
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("comment-selection"));
  const skip = composer(page).getByRole("button", { name: "Skip" });
  if (await skip.isVisible()) await skip.click();
  const words = composer(page).getByRole("textbox", { name: "Add a comment…" });
  await words.fill(text);
  return words;
}

/** Set what the fake shell lists, confirms and makes, and read the netlist again until its comment files are looked at. */
async function lookAgain(page, viewer, set) {
  await page.evaluate((set) => {
    Object.assign(window.fakeShell, set);
    window.lookedAgain = false;
    window.addEventListener("comment-files-changed", () => { window.lookedAgain = true; }, { once: true });
  }, set);
  await viewer.build(() => page.evaluate(() => window.viewer.command("reload")));
  await expect.poll(() => page.evaluate(() => window.lookedAgain)).toBe(true);
}

/** The netlist 04-hierarchy shown on the desktop, with the comment file at `dir/04-hierarchy.sp.comment.rnl` openable. */
async function netlist(page, viewer, set = () => ({})) {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const { path, dir } = await shown(page);
  const comments = `${dir}/04-hierarchy.sp.comment.rnl`;
  await lookAgain(page, viewer, {
    createFiles: true, commentNamesGiven: [], confirmed: [],
    fileSources: { [comments]: { name: "04-hierarchy.sp.comment.rnl", fixture: "04-hierarchy-comments" } },
    ...set(comments),
  });
  return { path, dir, comments };
}

test("desktop: a first comment makes the netlist's comment file, shows it and writes there, at its file level", async ({ page, viewer }) => {
  const { comments } = await netlist(page, viewer, () => ({}));
  expect(await target(page)).toEqual({ kind: "comment-file", path: comments, label: null, exists: false, writable: true, sealed: false });
  const builds = await viewer.builds();
  const done = await write(page, { op: { op: "add-comment", anchor: "#X1", text: "Why here?", by: "reviewer" } });
  expect(await viewer.builds()).toBeGreaterThan(builds);
  // the core's text for it, in the netlist's dialect, made by the shell, then opened and written into
  expect(await viewer.calls("commentFile")).toEqual([["04-hierarchy.sp", "spice"]]);
  expect(await viewer.calls("createFile")).toEqual([[comments, "* comments for 04-hierarchy.sp\n"]]);
  expect((await viewer.calls("sourceForPath")).at(-1)).toEqual([comments]);
  const shownNow = await shown(page);
  expect(shownNow.path).toBe(comments);
  const [file, op] = (await viewer.calls("editComments")).at(-1);
  expect(file).toBe(done.path);
  expect(op).toEqual({ op: "add-comment", anchor: "#X1", text: "Why here?", by: "reviewer" });
  // and the comment file shown takes the next one itself
  expect(await target(page)).toMatchObject({ kind: "comment-file", exists: true });
});

test("desktop: a comment about a subcircuit goes into the comment file's file level, with scope=", async ({ page, viewer }) => {
  await netlist(page, viewer, () => ({}));
  const k = await page.evaluate(() => window.viewer.doc.levels.findIndex((l) => l.kind === "subckt"));
  const title = await page.evaluate((k) => window.viewer.doc.levels[k].title, k);
  await write(page, { op: { op: "add-comment", text: "This block?" }, level: k });
  expect((await viewer.calls("editComments")).at(-1)[1]).toEqual({ op: "add-comment", text: "This block?", scope: title });
  await expect(page.locator("#level-name")).toHaveText(title);
  await expect(page.locator("#up-name")).toHaveText("04-hierarchy.sp.comment.rnl");
});

test("desktop: a comment file there is shown and written into, not made again", async ({ page, viewer }) => {
  const { comments } = await netlist(page, viewer, (comments) => ({ commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [comments] }));
  expect(await target(page)).toMatchObject({ kind: "comment-file", path: comments, exists: true });
  await write(page, { op: { op: "add-comment", anchor: "#X1", text: "Again" } });
  expect(await viewer.calls("createFile")).toEqual([]);
  expect((await shown(page)).path).toBe(comments);
});

test("desktop: an agent's first comment waits for the destination lookup without a chooser", async ({ page, viewer }) => {
  await viewer.open(null, { platform: "desktop" });
  await viewer.build(() => page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    shell.commentNames = async (_source, path) => {
      window.fakeShell.createFiles = true;
      window.fakeShell.fileSources = {
        [`${path}.comment.rnl`]: { name: "04-hierarchy.sp.comment.rnl", fixture: "04-hierarchy-comments" },
      };
      await new Promise((resolve) => { window.finishCommentListing = resolve; });
      return { names: [], caseless: false };
    };
    window.fakeShell.open("04-hierarchy");
  }));
  await page.waitForFunction(() => window.finishCommentListing);
  await page.evaluate(() => {
    window.agentComment = window.rnlViewer.run("comment-selection", { text: "From the agent", anchor: "#X1" });
  });
  expect(await viewer.calls("editComments")).toEqual([]);
  await expect(chooser(page)).toBeHidden();
  await page.evaluate(() => window.finishCommentListing());
  expect(await page.evaluate(() => window.agentComment)).toMatchObject({
    ok: true, result: { path: expect.stringMatching(/04-hierarchy\.sp\.comment\.rnl$/) },
  });
  expect((await viewer.calls("editComments")).map(([path]) => path)).toEqual([expect.stringMatching(/04-hierarchy\.sp\.comment\.rnl$/)]);
  await expect(chooser(page)).toBeHidden();
});

test("desktop: Change… stays clickable beside a long filename and updates the open card", async ({ page, viewer }) => {
  const label = "review_".repeat(18);
  const name = `04-hierarchy.sp.${label}.comment.rnl`;
  const { path } = await netlist(page, viewer, (comments) => ({
    commentNamesGiven: [name], confirmed: [comments.replace("04-hierarchy.sp.comment.rnl", name)],
  }));
  const words = await compose(page, "Here");
  const change = composer(page).getByRole("button", { name: "Change…" });
  const dialog = chooser(page);
  await words.press("Control+Enter");
  await expect(composer(page).locator(".comment-target-label")).toHaveText("Into 04-hierarchy.sp.comment.rnl");
  await expect(dialog.getByRole("option")).toHaveText([
    "New comment file 04-hierarchy.sp.comment.rnl", `Comment file ${name}`, "This netlist, 04-hierarchy.sp",
  ]);
  await expect(dialog.getByRole("option", { selected: true })).toHaveText("New comment file 04-hierarchy.sp.comment.rnl");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await change.click();
  await dialog.getByRole("option", { name: `Comment file ${name}` }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect(composer(page).locator(".comment-target-label")).toHaveText(`Into ${name}`);
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "comment-long-destination.png") });
  }
  await change.click();
  await expect(dialog.getByRole("option", { selected: true })).toHaveText(`Comment file ${name}`);
  await dialog.getByRole("option", { name: "This netlist, 04-hierarchy.sp" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect(composer(page).locator(".comment-target-label")).toHaveText("Into 04-hierarchy.sp");
  await words.press("Control+Enter");
  await expect.poll(() => viewer.calls("editComments")).toHaveLength(1);
  await expect(dialog).toBeHidden();
  expect(await viewer.calls("createFile")).toEqual([]);
  expect((await shown(page)).path).toBe(path);
});

test("desktop: a disk conflict preserves edits made in another file while saving a comment", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy-comments", { platform: "desktop" });
  const file = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const sidecar = window.viewer.doc.files[0].path;
    window.fakeShell.changedOnDisk = [sidecar];
    const save = shell.save.bind(shell);
    shell.save = async (...args) => {
      await new Promise((resolve) => { window.finishCommentSave = resolve; });
      return save(...args);
    };
    return sidecar;
  });
  const builds = await viewer.builds();
  const pending = page.evaluate(async (file) => {
    try {
      await (await import("./comment-files.js")).writeComment({ op: { op: "reply", to: "k3f9ab", text: "Reply" }, file });
    } catch (error) {
      return error.message;
    }
    return null;
  }, file);
  await page.waitForFunction(() => window.finishCommentSave);
  const include = await page.evaluate(async () => {
    const { setText, textOf } = await import("./edits.js");
    const path = window.viewer.doc.files.find((f) => f.name === "04-hierarchy.sp").path;
    const text = textOf(path) + "\n* Edit made during the save\n";
    setText(path, text);
    window.finishCommentSave();
    return { path, text };
  });
  expect(await pending).toContain("changed on disk");
  expect(await viewer.builds()).toBe(builds);
  expect(await page.evaluate(async (path) => (await import("./edits.js")).textOf(path), include.path)).toBe(include.text);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [include.path], unapplied: [include.path] });
});

test("desktop: first Post confirms the target, and Cancel keeps the draft", async ({ page, viewer }) => {
  await netlist(page, viewer);
  const words = await compose(page, "Draft kept");
  const dialog = chooser(page);
  await words.press("Control+Enter");
  await expect(dialog.getByRole("option")).toHaveText(["New comment file 04-hierarchy.sp.comment.rnl", "This netlist, 04-hierarchy.sp"]);
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "comment-first-post-choice.png") });
  }
  await dialog.getByRole("button", { name: "Cancel" }).click();
  // Cancel closes the dialog before the pending write releases its controls.
  await expect(words).toBeEnabled();
  await expect(words).toHaveValue("Draft kept");
  expect(await viewer.calls("createFile")).toEqual([]);
  expect(await viewer.calls("editComments")).toEqual([]);

  await words.press("Control+Enter");
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect(page.locator("#comment-float .comment-text")).toHaveText("Why here?");
  await expect.poll(() => viewer.calls("createFile")).toHaveLength(1);
  await compose(page, "Another comment");
  await expect(composer(page).getByRole("button", { name: "Change…" })).toHaveCount(0);
});

test("a shell that makes no file writes a new comment into the file shown", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await lookAgain(page, viewer, { commentNamesGiven: [], confirmed: [] });
  expect(await target(page)).toMatchObject({ kind: "netlist", path: "04-hierarchy.sp", exists: true });
});

test("desktop: a comment file the shell cannot make is said, and nothing is opened", async ({ page, viewer }) => {
  await netlist(page, viewer, () => ({ createFail: "04-hierarchy.sp.comment.rnl is there already" }));
  const calls = (await viewer.calls("sourceForPath")).length;
  const error = await page.evaluate(async () => {
    try { await (await import("./comment-files.js")).writeComment({ op: { op: "add-comment", anchor: "#X1", text: "x" } }); }
    catch (e) { return e.message; }
  });
  expect(error).toContain("there already");
  expect((await viewer.calls("sourceForPath")).length).toBe(calls);
  expect(await viewer.calls("editComments")).toEqual([]);
});

test("desktop: a read-only target offers Save As, and cancelling keeps the original", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const before = await shown(page);
  await page.evaluate(() => { window.fakeShell.readOnly = true; });
  const op = { op: "add-comment", anchor: "#X1", text: "Keep the original" };
  const unattended = await page.evaluate(async (op) => {
    try { await (await import("./comment-files.js")).writeComment({ op }); }
    catch (error) { return error.message; }
  }, op);
  expect(unattended).toContain("is read only");
  expect(await page.evaluate(() => window.rnlViewer.run("save-comment-copy"))).toMatchObject({ ok: false, reason: "refused" });

  const dialog = page.getByRole("dialog", { name: "Save Comment Copy" });
  const cancelled = write(page, { op, person: true });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await cancelled).toBeNull();
  expect(await viewer.calls("saveAs")).toEqual([]);
  expect(await shown(page)).toEqual(before);

  await page.evaluate(() => {
    window.fakeShell.savedAs = { name: "04-hierarchy-copy.sp", path: "/copies/04-hierarchy-copy.sp", fixture: "04-hierarchy" };
  });
  const copied = write(page, { op, person: true });
  await dialog.getByRole("button", { name: "Save As" }).click();
  expect((await copied).path).toContain("04-hierarchy-copy.sp");
  const saved = await page.evaluate(() => ({ writes: window.fakeShell.writes, copies: window.fakeShell.writesAs }));
  expect(saved.writes).toEqual([]);
  expect(saved.copies).toEqual([expect.objectContaining({ name: "04-hierarchy-copy.sp", text: expect.stringContaining("* comment: add-comment") })]);
});
