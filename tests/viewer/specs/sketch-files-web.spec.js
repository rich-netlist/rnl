import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const main = "* stage\nR1 a 0 1k\n.end\n";
const drawing = `* stage
* @RNL(type="comment", id="ink", layer="red", by="reviewer") {
*   @LINE {(0,0) (1,0) (2,0) (3,0) (4,0)};
* }
* @RNL(type="comment", id="answer", reply="ink", text="checking") {}
R1 a 0 1k
.end
`;

async function open(page, text = drawing) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "stage.sp", mimeType: "text/plain", buffer: Buffer.from(text) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
  await page.evaluate(async () => {
    window.sketch = await import("./comment-sketch.js");
    window.comments = await import("./comments.js");
    (await import("./panels.js")).setPane("comments");
  });
}

const list = (page, args) => page.evaluate(args => window.rnlViewer.run("list-comments", args), args);
const state = page => page.evaluate(() => window.sketch.sketchState());

test("a sketch is private until Finish and downloads as a textless sidecar", async ({ page }) => {
  await open(page, main);
  expect(await page.evaluate(() => {
    const s = window.sketch;
    return [s.beginStroke("eraser"), s.finishStroke([]), s.beginStroke(),
      s.finishStroke([{ kind: "LINE", points: [[0, 0], [2, 3]] }])];
  })).toEqual([false, false, true, true]);
  await expect(page.locator("#comment-float")).toHaveCount(0);
  const box = page.locator(".comment-sketch");
  await box.locator("select").selectOption("blue");
  expect(await list(page)).toMatchObject({ ok: true, result: { total: 0 } });
  await box.getByText("Finish", { exact: true }).click();
  const choose = page.getByRole("dialog", { name: "Where New Comments Go" });
  await choose.getByRole("button", { name: "Cancel" }).click();
  await expect.poll(() => state(page)).toMatchObject({ mode: "new", canFinish: true });
  await box.getByText("Finish", { exact: true }).click();
  await choose.getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => state(page)).toMatchObject({ mode: "idle", saving: false });
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain('layer="blue"');
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe("stage.sp.comment.rnl");
  const text = fs.readFileSync(await download.path(), "utf8");
  expect(text).toContain('layer="blue"');
  expect(text).toContain("@LINE");
  expect(text).not.toContain("linecolor");
});

test("only a selected record can be erased, with undo and one atomic update", async ({ page }) => {
  await open(page);
  const result = await list(page, { limit: 1, layer: "red" });
  expect(result).toMatchObject({ ok: true, result: { total: 1, comments: [
    { id: "ink", mark_count: 1, point_count: 5, bounds: expect.any(Array), nearby: expect.any(Array) },
  ] } });
  expect(result.result.comments[0]).not.toHaveProperty("marks");
  expect(await list(page, { offset: 1 })).toMatchObject({ result: { total: 2, comments: [{ id: "answer" }] } });
  expect(await list(page, { limit: 0 })).toMatchObject({ reason: "invalid-args" });
  expect(await page.evaluate(() => {
    window.comments.setActiveThread("ink");
    return window.sketch.beginStroke("eraser");
  })).toBe(false);
  await page.locator('#comments-list [data-comment="ink"] .comment-more-button').click();
  await page.locator(".comment-menu").getByText("Sketch…").click();
  expect(await state(page)).toMatchObject({ mode: "selected", canErase: true });
  await page.evaluate(() => {
    const s = window.sketch;
    s.beginStroke("eraser");
    s.finishStroke([]);
  });
  expect(await state(page)).toMatchObject({ canFinish: false, canUndo: true, error: expect.stringContaining("undo") });
  const box = page.locator(".comment-sketch");
  await box.getByRole("button", { name: "Undo" }).click();
  await box.getByRole("button", { name: "Redo" }).click();
  await box.getByRole("button", { name: "Undo" }).click();
  await page.evaluate(() => {
    const s = window.sketch;
    const [line] = s.sketchState().marks;
    s.beginStroke("eraser");
    s.finishStroke([line.points.slice(0, 2), line.points.slice(2)].map(points => ({ ...line, points })));
  });
  await box.locator("select").selectOption("purple");
  await box.locator("textarea").fill("new words");
  expect(await page.evaluate(() => window.sketch.finishSketch())).toBe(true);
  const reread = await list(page);
  expect(reread.result.comments).toEqual(expect.arrayContaining([
    expect.objectContaining({ id: "ink", layer: "default", by: "reviewer", modified: expect.any(String), text: "new words", mark_count: 2 }),
    expect.objectContaining({ id: "answer", reply: "ink", text: "checking" }),
  ]));
  expect(await page.evaluate(() => window.viewer.doc.levels[0].comments.find(c => c.id === "ink").marks.map(m => m.points)))
    .toEqual([[[0, 0], [1, 0]], [[2, 0], [3, 0], [4, 0]]]);
});

test("an intervening edit blocks a stale sketch and leaves it recoverable", async ({ page }) => {
  await open(page);
  await page.evaluate(async () => {
    const c = window.viewer.doc.levels[0].comments.find(c => c.id === "ink");
    window.sketch.selectSketch(c);
    window.sketch.setSketchText("my draft");
    await (await import("./comment-files.js")).writeComment({ file: c.file, op: { op: "edit-text", id: c.id, text: "external" } });
  });
  expect(await page.evaluate(() => window.sketch.finishSketch())).toBe(false);
  expect(await state(page)).toMatchObject({ mode: "edit", text: "my draft", error: expect.stringContaining("changed") });
  expect((await list(page, { id: "ink" })).result.comments[0].text).toBe("external");
});

test("visibility applies to pinned cards and clears an inactive erase selection", async ({ page }) => {
  await open(page);
  const floating = page.locator('.comment-float[data-thread="ink"]');
  await page.evaluate(() => {
    window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "ink" } }));
    window.sketch.selectSketch(window.viewer.doc.levels[0].comments.find(c => c.id === "ink"));
  });
  await expect(floating).toBeVisible();
  await page.evaluate(() => window.comments.setLayerVisible("red", false));
  await expect(floating).toHaveCount(0);
  await expect(page.locator('#comments-list [data-comment="ink"]')).toHaveCount(0);
  expect(await state(page)).toMatchObject({ mode: "idle", canErase: false });
  await page.evaluate(() => window.comments.setLayerVisible("red", true));
  await expect(floating).toBeVisible();
  await page.evaluate(() => window.comments.setThreadStatus("resolved"));
  await expect(floating).toHaveCount(0);
  expect(await list(page)).toMatchObject({ result: { total: 2 } });
});

test("a changed disk baseline never triggers a second sketch write", async ({ page }) => {
  await open(page);
  const result = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const saves = [];
    shell.platform = "local";
    shell.save = async (_, files) => {
      saves.push(files[0]);
      return { changed: [files[0].path] };
    };
    window.sketch.selectSketch(window.viewer.doc.levels[0].comments.find(c => c.id === "ink"));
    window.sketch.setSketchText("check before saving");
    const saved = await window.sketch.finishSketch();
    return { saved, saves };
  });
  expect(result.saved).toBe(false);
  expect(result.saves).toHaveLength(1);
  expect(result.saves[0].read).toBe(drawing);
  expect(result.saves[0].text).toContain("check before saving");
  expect(await state(page)).toMatchObject({ text: "check before saving", error: expect.stringContaining("changed on disk") });
});

test("read-only edits download a copy and keep the source and custom layer intact", async ({ page }) => {
  const custom = drawing.replace('layer="red"', 'layer="review"');
  await open(page, custom);
  await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    currentSource().readonly = true;
    window.sketch.selectSketch(window.viewer.doc.levels[0].comments.find(c => c.id === "ink"));
    window.sketch.setSketchText("copy only");
  });
  const finish = page.locator(".comment-sketch").getByRole("button", { name: "Finish" });
  await finish.click();
  const dialog = page.getByRole("dialog", { name: "Save Comment Copy" });
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(finish).toBeEnabled();
  await finish.click();
  const [download] = await Promise.all([
    page.waitForEvent("download"), dialog.getByRole("button", { name: "Download Copy" }).click(),
  ]);
  const copy = fs.readFileSync(await download.path(), "utf8");
  expect(copy).toContain('layer="review"');
  expect(copy).toContain("copy only");
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(custom);
});

test("same-name uploads never inherit a sketch, reopening the original restores it", async ({ page }) => {
  await open(page);
  await page.evaluate(async () => {
    window.original = (await import("./open.js")).currentSource();
    window.sketch.beginStroke();
    window.sketch.finishStroke([{ kind: "LINE", points: [[0, 0], [1, 1]] }]);
    window.sketch.setSketchText("first");
  });
  const { key } = await state(page);
  await page.locator("#file-input").setInputFiles({ name: "stage.sp", mimeType: "text/plain", buffer: Buffer.from(main) });
  await expect.poll(async () => (await state(page)).key).not.toBe(key);
  expect(await state(page)).toMatchObject({ mode: "idle", canErase: false });
  await page.evaluate(async () => (await import("./open.js")).openSource(window.original, false));
  expect(await state(page)).toMatchObject({ mode: "new", text: "first", canFinish: true });
});

test("overlay options do not bypass agent path checks or silently save a plain image", async ({ page }) => {
  await open(page);
  const run = args => page.evaluate(args => window.rnlViewer.run("export-svg", args), args);
  const request = { path: "notes.svg", comments: true, thread: "ink", crop: "context" };
  expect(await run(request)).toMatchObject({ reason: "refused" });
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    window.choices = [];
    shell.agentPath = async (path, kind) => {
      window.choices.push(kind);
      return path;
    };
    shell.agentChoose = path => window.choices.push(path);
    shell.agentChosen = () => window.choices.push("done");
  });
  expect(await run({ ...request, crop: "other" })).toMatchObject({ reason: "invalid-args" });
  expect(await run({ ...request, marks: [] })).toMatchObject({ reason: "invalid-args" });
  if (!await page.evaluate(async () => (await import("./export-image.js")).supportsCommentExport)) {
    expect(await run(request)).toMatchObject({ reason: "failed" });
    expect(await page.evaluate(() => window.choices)).toEqual(["write", "notes.svg", "done"]);
  }
});

test("preselect a layer, cancel a gesture and protect a draft on close", async ({ page }) => {
  await open(page, main);
  const result = await page.evaluate(() => {
    const s = window.sketch;
    const veto = () => !window.dispatchEvent(new Event("beforeunload", { cancelable: true }));
    s.setSketchLayer("green");
    s.beginStroke();
    s.cancelStroke();
    const empty = veto();
    s.beginStroke();
    s.finishStroke([{ kind: "BEZIER", points: [[0, 0], [1, 1], [2, 1], [3, 0]] }]);
    const active = veto();
    const layer = s.sketchState().layer;
    s.cancelSketch();
    return { empty, active, layer, cancelled: veto() };
  });
  expect(result).toEqual({ empty: false, active: true, layer: "green", cancelled: false });
});

test("desktop protects sketches and unsaved files independently on close", async ({ page }) => {
  await open(page, main);
  // A web build omits the native bridge. Serve just that module to exercise its real close handler.
  await page.route("**/shells/desktop.js", route => route.fulfill({
    contentType: "text/javascript", body: fs.readFileSync(new URL("../../../apps/viewer-ui/shells/desktop.js", import.meta.url)),
  }));
  await page.evaluate(async () => {
    window.guard = [];
    window.__TAURI__ = {
      core: { invoke: async (command, args) => { if (command === "set_dirty") window.guard.push(args.dirty); } },
      event: { listen: (_, handler) => { window.requestClose = handler; } },
    };
    window.desktop = (await import("./shells/desktop.js")).default;
    window.desktop.onCloseRequested(() => window.guard.push("close"));
    window.sketch.beginStroke();
    window.sketch.finishStroke([{ kind: "LINE", points: [[0, 0], [1, 1]] }]);
    window.desktop.setDirty(false);
    void window.requestClose();
  });
  await page.getByRole("dialog", { name: "Discard unfinished sketches?" }).getByRole("button", { name: "Cancel" }).click();
  expect(await page.evaluate(() => {
    window.desktop.setDirty(true);
    window.sketch.cancelSketch();
    return window.guard;
  })).toEqual([true]);
  expect(await page.evaluate(() => {
    window.desktop.setDirty(false);
    return window.guard;
  })).toEqual([true, false]);
});

test("finishing a panel post cannot steal a later badge selection", async ({ page }) => {
  await open(page);
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const edit = shell.editComments.bind(shell);
    shell.editComments = async args => {
      await new Promise(resolve => { window.releasePost = resolve; });
      return edit(args);
    };
  });
  await page.locator("#comments-new").click();
  const card = page.locator("#comments-list .composer");
  await card.getByRole("button", { name: "Skip" }).click();
  await card.locator("textarea").fill("another thread");
  await card.locator("textarea").press("Control+Enter");
  const dialog = page.getByRole("dialog", { name: "Where New Comments Go" });
  await dialog.getByRole("option", { name: "This netlist, stage.sp" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await page.waitForFunction(() => !!window.releasePost);
  await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "ink" } })));
  await expect(page.locator('#comments-list .open[data-thread="ink"]')).toHaveCount(1);
  await page.evaluate(() => window.releasePost());
  await expect(card).toHaveCount(0);
  await expect(page.locator('#comments-list .open[data-thread="ink"]')).toHaveCount(1);
});
