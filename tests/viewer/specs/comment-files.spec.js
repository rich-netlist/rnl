// Writing comment records (comment-files.js `writeComment`): the core writes one change into the text of one file
// (`shell.editComments`), with the time and a seed; on the desktop and in the local program the page writes it where
// File › Save writes, at once, and reads the document again; a file with changes not saved, and every file on the web,
// takes it as a change not saved. A new comment goes into the file shown, in its level, or with scope= for a subcircuit
// another file defines. The fake shell gives the file's text with a line added that names the op.
import { expect, test } from "../viewer.js";

/** Call `writeComment` with `request` in the page: its answer, or `{ error, code }` when it rejects. */
const write = (page, request) => page.evaluate(async (request) => {
  try {
    return await (await import("./comment-files.js")).writeComment(request);
  } catch (e) {
    return { error: e.message, code: e.code ?? null, name: e.diagnosticName ?? null };
  }
}, request);

/** The index of the level titled `title` in the document shown. */
const levelOf = (page, title) => page.evaluate((title) => window.viewer.doc.levels.findIndex((l) => l.title === title), title);

/** The paths the document shown names its files by. */
const paths = (page) => page.evaluate(() => window.viewer.doc.files.map((f) => f.path));

test("desktop: a new comment is written into the file shown at once, with a stamp, and the document is read again", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry] = await paths(page);
  const before = Date.now() / 1000;
  const answer = await write(page, { op: { op: "add-comment", anchor: "#X1", text: "Why here?", by: "reviewer" }, level: 0 });
  expect(answer).toEqual({ id: "k3f9ab", path: entry, replies: 0 });
  // the core was asked for the change in the file shown, at its file level, with the op as given
  expect(await viewer.calls("editComments")).toEqual([[entry, { op: "add-comment", anchor: "#X1", text: "Why here?", by: "reviewer" }]]);
  const [stamp] = await page.evaluate(() => window.fakeShell.commentStamps);
  expect(stamp.seconds).toBeGreaterThanOrEqual(Math.floor(before));
  expect(stamp.seconds).toBeLessThanOrEqual(Math.ceil(Date.now() / 1000));
  expect(Number.isSafeInteger(stamp.seed) && stamp.seed >= 0).toBe(true);
  // written where it was read, not over a file another program changed (the text read is given), then read again
  const [[written]] = await page.evaluate(() => window.fakeShell.writes);
  expect(written.path).toBe(entry);
  expect(written.text.endsWith("* comment: add-comment\n")).toBe(true);
  // (the text as the file has it, with its line ends; what was read, with `\n`)
  expect(written.text.replace(/\r\n?/g, "\n").startsWith(written.read)).toBe(true);
  expect(await page.evaluate(() => window.fakeShell.overwrites)).toEqual([false]);
  await expect.poll(() => viewer.builds()).toBe(2);
  // nothing is left as not saved
  expect(await page.evaluate(async () => (await import("./edits.js")).dirtyPaths())).toEqual([]);
});

test("desktop: a new comment about a subcircuit is written in its level when the file shown defines it, else with scope=", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await write(page, { op: { op: "add-comment", text: "Own subcircuit" }, level: await levelOf(page, "amp") });
  await write(page, { op: { op: "add-comment", text: "From the library" }, level: await levelOf(page, "rdiv") });
  const ops = (await viewer.calls("editComments")).map(([, op]) => op);
  expect(ops).toEqual([
    { op: "add-comment", text: "Own subcircuit", level: "amp" },
    { op: "add-comment", text: "From the library", scope: "rdiv" },
  ]);
});

test("desktop: a change to a comment goes into the file it is in; marks go with a new one", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry, lib] = await page.evaluate(() => [window.viewer.doc.files[0].path, window.viewer.doc.files.find((f) => /lib\.inc$/.test(f.path)).path]);
  const name = await page.evaluate(() => window.viewer.doc.files.find((f) => /lib\.inc$/.test(f.path)).name);
  await write(page, { op: { op: "reply", to: "k3f9ab", text: "Done", by: "agent" }, file: name });
  await write(page, { op: { op: "set-status", id: "k3f9ab", status: "resolved" }, file: lib });
  await write(page, { op: { op: "add-comment", text: "Here" }, level: 0, marks: ["@RECTANGLE {(-2, -3) (10, 6)}"] });
  expect(await viewer.calls("editComments")).toEqual([
    [lib, { op: "reply", to: "k3f9ab", text: "Done", by: "agent" }],
    [lib, { op: "set-status", id: "k3f9ab", status: "resolved" }],
    [entry, { op: "add-comment", text: "Here", marks: ["@RECTANGLE {(-2, -3) (10, 6)}"] }],
  ]);
});

test("desktop: a refusal of the core comes back as it is, and nothing is written", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await page.evaluate(() => {
    window.fakeShell.commentFail = { message: "RNL8412 writeback-comment-not-found: no comment record has the id zzz", code: "RNL8412", diagnosticName: "writeback-comment-not-found" };
  });
  const [entry] = await paths(page);
  expect(await write(page, { op: { op: "edit-text", id: "zzz", text: "x" }, file: entry })).toEqual({
    error: "RNL8412 writeback-comment-not-found: no comment record has the id zzz", code: "RNL8412", name: "writeback-comment-not-found",
  });
  expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  expect(await viewer.builds()).toBe(1);
});

test("desktop: a file another program changed is read again and the change made over it, once", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry] = await paths(page);
  const name = entry.split(/[\\/]/).pop();
  await page.evaluate((name) => { window.fakeShell.changedOnDisk = [name]; }, name);
  expect(await write(page, { op: { op: "add-comment", text: "Again" } })).toEqual({ id: "k3f9ab", path: entry, replies: 0 });
  // asked twice, read again in between, and written the second time
  expect((await viewer.calls("editComments")).length).toBe(2);
  expect((await page.evaluate(() => window.fakeShell.writes)).length).toBe(1);
  await expect.poll(() => viewer.builds()).toBe(3);
  // when it changes again, nothing is written, and the user is told why
  await page.evaluate(async (name) => {
    const { shell } = await import("./shell.js");
    const save = shell.save;
    shell.save = async (...args) => { window.fakeShell.changedOnDisk = [name]; return save(...args); };
  }, name);
  expect(await write(page, { op: { op: "add-comment", text: "Twice" } })).toEqual({
    error: `${name} changed on disk while the comment was written, so it was not written.`, code: null, name: null,
  });
  expect((await page.evaluate(() => window.fakeShell.writes)).length).toBe(1);
});

test("desktop: retryOnChange false and clear-comments pin the shown text and do not retry on disk change", async ({ page, viewer }) => {
  await viewer.open("comments-04", { platform: "desktop" });
  const [entry] = await paths(page);
  const name = entry.split(/[\\/]/).pop();
  const shownText = await page.evaluate(() => window.viewer.doc.files[0].text);
  const expectedError = `${name} changed on disk while the comment was written, so it was not written.`;

  await page.evaluate((n) => { window.fakeShell.changedOnDisk = [n]; }, name);
  expect(await write(page, { op: { op: "add-comment", text: "Pinned" }, retryOnChange: false })).toEqual({
    error: expectedError, code: null, name: null,
  });
  expect((await viewer.calls("editComments")).length).toBe(1);
  expect(await page.evaluate((p) => window.fakeShell.commentEdits[0][p], entry)).toBe(shownText);
  expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  expect(await viewer.builds()).toBe(1);

  await page.evaluate((n) => { window.fakeShell.changedOnDisk = [n]; }, name);
  const cleared = await page.evaluate(() => window.rnlViewer.run("clear-comments", { status: "resolved" }));
  expect(cleared).toMatchObject({ ok: false, reason: "failed", message: expectedError });
  expect((await viewer.calls("editComments")).length).toBe(2);
  expect(await page.evaluate((p) => window.fakeShell.commentEdits[1][p], entry)).toBe(shownText);
  expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  expect(await viewer.builds()).toBe(1);
});

test("desktop: a file with changes not saved takes the comment as one more, applied and not saved", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry] = await paths(page);
  // an edit applied and not saved
  await page.evaluate(async (path) => {
    const edits = await import("./edits.js");
    edits.setText(path, `${edits.textOf(path)}* edited\n`);
    await (await import("./open.js")).applyEdits();
  }, entry);
  await write(page, { op: { op: "add-comment", text: "Kept with the edit" } });
  // the core read the file with the edit, and the page holds its answer, applied, as a change not saved
  const [edits] = await page.evaluate(() => window.fakeShell.commentEdits);
  expect(edits[entry]).toMatch(/\* edited\r?\n$/);
  expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  const state = await page.evaluate(async (path) => {
    const edits = await import("./edits.js");
    return { dirty: edits.dirtyPaths(), unapplied: edits.unappliedPaths(), text: edits.textOf(path), shown: window.viewer.doc.files[0].text };
  }, entry);
  expect(state.dirty).toEqual([entry]);
  expect(state.unapplied).toEqual([]);
  expect(state.text.endsWith("* edited\n* comment: add-comment\n")).toBe(true);
  expect(state.shown.replace(/\r\n?/g, "\n")).toBe(state.text);
});

test("desktop: changes not applied, or a document being read, write nothing and say why", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry] = await paths(page);
  await page.evaluate(async (path) => {
    const edits = await import("./edits.js");
    edits.setText(path, `${edits.textOf(path)}* typing\n`);
  }, entry);
  expect((await write(page, { op: { op: "add-comment", text: "x" } })).error).toBe("Apply or discard the changes in the netlist first.");
  expect(await viewer.calls("editComments")).toEqual([]);
});

test("web: a comment is a change not saved, which Download File downloads; nothing is written", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  const [entry] = await paths(page);
  expect(await write(page, { op: { op: "add-comment", text: "On the web" } })).toEqual({ id: "k3f9ab", path: entry, replies: 0 });
  expect(await page.evaluate(() => window.fakeShell.writes)).toEqual([]);
  expect(await page.evaluate(async () => (await import("./edits.js")).dirtyPaths())).toEqual([entry]);
  expect(await viewer.calls("setDirty")).toContainEqual([true]);
});

test("the target of a new comment is the file shown, and is told when it changes", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const target = await page.evaluate(async () => (await import("./comment-files.js")).commentTarget());
  expect(target).toEqual({ kind: "netlist", path: (await paths(page))[0], label: null, exists: true, writable: true, sealed: false });
  expect(await page.evaluate(async () => {
    const { isCommentFile } = await import("./comment-files.js");
    return ["amp.scs.comment.rnl", "amp.scs.agent.COMMENT.RNL", "amp.comment.rnl.sp", "amp.rnl"].map(isCommentFile);
  })).toEqual([true, true, false, false]);
  // another document shown: the event is sent
  await page.evaluate(() => {
    window.targetChanges = 0;
    window.addEventListener("comment-target-changed", () => { window.targetChanges++; });
  });
  await page.evaluate(() => { window.fakeShell.picks.push("flylines"); });
  await page.evaluate(() => window.viewer.command("open"));
  await expect.poll(() => page.evaluate(() => window.targetChanges)).toBe(1);
});
