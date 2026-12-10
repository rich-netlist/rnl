// Where a new comment goes (comment-files.js `commentTarget`, `chooseCommentTarget`): a netlist's comment file by
// default, the one without a label, made at the first comment when it is not there, then shown and written into; or one
// of its other comment files, or the netlist itself, as the user chooses. A shell that makes no file writes into the
// file shown. The fake shell makes a file only when a test says so (`createFiles`), and records it.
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
async function netlist(page, viewer, set = {}) {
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
});

test("desktop: a comment file there is shown and written into, not made again", async ({ page, viewer }) => {
  const { comments } = await netlist(page, viewer, (comments) => ({ commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [comments] }));
  expect(await target(page)).toMatchObject({ kind: "comment-file", path: comments, exists: true });
  await write(page, { op: { op: "add-comment", anchor: "#X1", text: "Again" } });
  expect(await viewer.calls("createFile")).toEqual([]);
  expect((await shown(page)).path).toBe(comments);
});

test("desktop: Change… chooses the netlist itself, which then takes new comments as it did", async ({ page, viewer }) => {
  const { path } = await netlist(page, viewer, () => ({}));
  const told = page.evaluate(() => new Promise((resolve) => window.addEventListener("comment-target-changed", resolve, { once: true })));
  const chosen = page.evaluate(async () => (await import("./comment-files.js")).chooseCommentTarget());
  const dialog = page.getByRole("dialog");
  await expect(dialog.getByRole("option")).toHaveText(["New comment file 04-hierarchy.sp.comment.rnl", "This netlist, 04-hierarchy.sp"]);
  await dialog.getByRole("option", { name: "This netlist, 04-hierarchy.sp" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  expect(await chosen).toMatchObject({ kind: "netlist", exists: true });
  await told;
  await write(page, { op: { op: "add-comment", anchor: "#X1", text: "Here" } });
  expect(await viewer.calls("createFile")).toEqual([]);
  expect((await shown(page)).path).toBe(path);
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
