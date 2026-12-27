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
    const [thread] = window.comments.threadsOf(window.viewer.doc.levels[0]);
    window.comments.setActiveThread(thread.key);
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
  await open(page, drawing.replace('reply="ink"', 'reply="ink", layer="red"'));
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
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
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

test("a partial projection cannot replace the original strokes or block another record", async ({ page }) => {
  const long = "@LINE {" + "(1,2) ".repeat(4097) + "}";
  const input = drawing.replace("R1 a", `* @RNL(type="comment", id="long", text="A") { ${long}; @LINE {(0,0) (1,1)} }
R1 a`);
  await open(page, input);
  const row = (await list(page, { id: "long" })).result.comments[0];
  expect(row).toMatchObject({ incomplete: true, mark_count: 1 });
  await page.locator('#comments-list [data-comment="long"] .comment-text').click();
  expect(await state(page)).toMatchObject({ mode: "idle", canErase: false });
  await page.locator('#comments-list [data-comment="long"] .comment-more-button').click();
  await page.locator(".comment-menu").getByText("Sketch…").click();
  await expect(page.locator(".comment-sketch .comment-error")).toContainText("Edit the source file");
  expect(await page.evaluate(async () => {
    const s = window.sketch;
    return [s.sketchState().canErase, s.beginStroke("pen"), s.beginStroke("eraser"), s.finishStroke([]), await s.finishSketch()];
  })).toEqual([false, false, false, false, false]);
  // Exercise the persistence boundary independently of the disabled controls.
  await expect(page.evaluate(async () => {
    const source = window.viewer.doc.files[0];
    const c = window.viewer.doc.levels[0].comments.find(c => c.id === "long");
    await (await import("./comment-files.js")).writeComment({
      file: source.path, op: { op: "update-comment", id: c.id, marks: [] },
      expected: { file: source.path, id: c.id, record: JSON.stringify(c), source: source.text },
    });
  })).rejects.toThrow(/Edit the source file/);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(input);
  const saved = await page.evaluate(async () => {
    const s = window.sketch;
    s.cancelSketch();
    s.selectSketch(window.viewer.doc.levels[0].comments.find(c => c.id === "ink"));
    const marks = s.sketchState().marks;
    if (!s.beginStroke() || !s.finishStroke([...marks, { kind: "LINE", points: [[2, 3], [3, 4]] }])) return false;
    if (!s.beginStroke("eraser") || !s.finishStroke(s.sketchState().marks.slice(1))) return false;
    return s.finishSketch();
  });
  expect(saved).toBe(true);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain(long);
  expect((await list(page, { id: "ink" })).result.comments[0].point_count).toBe(2);
});

test("layer visibility filters individual records but keeps full thread actions", async ({ page }) => {
  await open(page, drawing.replace('reply="ink", text="checking") {}',
    'reply="ink", layer="blue", text="checking") { @LINE {(1,0) (2,1)} }')
    .replace(".end", "* @RNL { #R1 @PLACE(0,0) }\n.end"));
  await page.evaluate(() => window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "ink" } })));
  const badge = page.locator('#canvas .comment-badge[data-thread="ink"]');
  const card = page.locator('.comment-float[data-thread="ink"]');
  const toggle = (layer, on) => page.evaluate(([name, visible]) => window.comments.setLayerVisible(name, visible), [layer, on]);
  const check = async (ids, color) => {
    for (const selector of ["#comments-list .comment-entry", ".comment-float .comment-entry", "#canvas g.comment"]) {
      await expect.poll(() => page.locator(selector).evaluateAll(els => els.map(el => el.dataset.comment))).toEqual(ids);
    }
    await expect(badge.locator("text")).toHaveText(String(ids.length));
    await expect(badge).toHaveAttribute("data-layer", color);
  };
  await check(["ink", "answer"], "red");
  await toggle("blue", false);
  await check(["ink"], "red");
  await expect(card).not.toContainText("checking");
  expect(await page.evaluate(async () => {
    const [t] = window.comments.shownThreads(window.viewer.doc.levels[0]);
    return (await import("./comment-actions.js")).repliesTo(t.root, t).length;
  })).toBe(1);
  await toggle("blue", true);
  await toggle("red", false);
  await check(["answer"], "blue");
  await expect(card).toContainText("checking");
  await toggle("blue", false);
  await expect(card).toHaveCount(0);
  await expect(badge).toHaveCount(0);
  await toggle("blue", true);
  await check(["answer"], "blue");
  await toggle("red", true);
  await toggle("blue", false);
  await card.locator(".comment-entry").first().locator(".comment-delete-button").click();
  const dialog = page.getByRole("dialog", { name: "Delete the comment" });
  await expect(dialog).toContainText("1 replies");
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[0].comments ?? [])).toEqual([]);
});

test("replacing sketch strokes drops only their old line colors", async ({ page }) => {
  const input = drawing.replace("@LINE {", `(4,3) @CIRCLE(radius=2, linecolor="#123456");
*   @BEZIER(linecolor="#999999") {(0,0) (1,1) (2,1) (3,0)};
*   @LINE(linecolor="#999999", arrow="end", linewidth=0.2) {`);
  await open(page, input);
  const result = await page.evaluate(async () => {
    const s = window.sketch;
    const ink = () => window.viewer.doc.levels[0].comments.find(c => c.id === "ink");
    const before = ink().marks;
    s.selectSketch(ink());
    s.beginStroke();
    s.finishStroke([...before, { kind: "LINE", points: [[2, 1], [3, 4]], params: { LineColor: "#999999" } }]);
    const saved = await s.finishSketch();
    return { saved, before, after: ink().marks, text: window.viewer.doc.files[0].text, error: s.sketchState().error };
  });
  expect(result.saved, result.error).toBe(true);
  expect(result.before[0].params.linecolor).toBe("#123456");
  expect(result.after[0]).toEqual(result.before[0]);
  expect(result.after[2].params).toMatchObject({ arrow: "end", linewidth: 0.2 });
  expect(result.text).not.toContain("#999999");
  expect(result.text).toContain("#123456");
});

test("same-ID roots keep separate replies, selections, floating cards and connectors", async ({ page }) => {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  const source = `* circuit
R1 a 0 1k
R2 b 0 2k
* @RNL { #R1 @PLACE(0,0); #R2 @PLACE(16,0) }
* @RNL(type="comment", id="r", anchor="#R2", text="B root") {}
* @RNL(type="comment", id="s", reply="r", text="B sketch") { @LINE {(10,2) (12,2)} }
* @RNL(type="comment", id="unique", text="netlist only") {}
.end
`;
  const side = `* review
.include "stage.sp"
* @RNL(type="comment", id="r", anchor="#R1", text="A root") {}
* @RNL(type="comment", id="child", reply="unique", text="sidecar reply") {}
`;
  const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
  await page.locator("#file-input").setInputFiles([file("stage.sp", source), file("stage.sp.comment.rnl", side)]);
  await page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
  await page.waitForFunction(() => window.viewer.doc?.files[0].name.endsWith(".comment.rnl") && !document.body.classList.contains("busy"));
  await page.evaluate(async () => {
    window.sketch = await import("./comment-sketch.js");
    window.comments = await import("./comments.js");
    window.viewer.command("panel-comments");
    window.viewer.command("fit");
  });
  const a = page.locator('#comments-list [data-thread="r"]').filter({ hasText: "A root" });
  const b = page.locator('#comments-list [data-thread="r"]').filter({ hasText: "B root" });
  await expect(a).not.toContainText("B sketch");
  await expect(b).toContainText("B sketch");
  const unique = page.locator('#comments-list [data-thread="unique"]');
  await expect(unique).toContainText("sidecar reply");
  // The sidecar reply is visible here, but deleting the netlist record cannot remove it.
  await unique.locator('[data-comment="unique"] .comment-more-button').click();
  await page.locator(".comment-menu").getByText("Delete", { exact: true }).click();
  const dialog = page.getByRole("dialog", { name: "Delete the comment" });
  await expect(dialog).toContainText("Its record is taken out of the file.");
  await expect(dialog).not.toContainText("replies are deleted");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  const badges = page.locator('#canvas .comment-badge[data-thread="r"]');
  await expect(badges).toHaveCount(2);
  await badges.filter({ hasText: "A root" }).click();
  expect((await state(page)).canErase).toBe(false);
  await expect(a).toHaveClass(/open/);
  await expect(b).not.toHaveClass(/open/);
  await badges.filter({ hasText: "B root" }).click();
  expect((await state(page)).exactSelection).toEqual({ file: "stage.sp", id: "s" });
  await expect(b).toHaveClass(/open/);
  await expect(a).not.toHaveClass(/open/);
  await expect(page.locator("#canvas .comment-badge.active")).toHaveCount(1);
  await expect(page.locator('.comment-float[data-thread="r"]')).toHaveCount(2);
  await expect(page.locator('#canvas .comment-link[data-anchor-thread="r"]')).toHaveCount(2);
  await a.locator(".comment-text").click();
  expect((await state(page)).mode).toBe("idle");
  await expect(page.locator("#comment-float")).toContainText("A root");
  await expect(page.locator("#comment-float")).not.toContainText("B sketch");
  await b.locator('[data-comment="s"] .comment-text').click();
  expect(await page.evaluate(async () => {
    window.sketch.setSketchLayer("green");
    return window.sketch.finishSketch();
  })).toBe(true);
  const files = await page.evaluate(() => window.viewer.doc.files.map(f => [f.name, f.text]));
  expect(files).toContainEqual(["stage.sp.comment.rnl", side]);
  expect(files).toContainEqual(["stage.sp", expect.stringContaining('layer="green"')]);
});

test("ambiguous external replies stay orphaned and missing file indices use file names", async ({ page }) => {
  await open(page);
  const groups = await page.evaluate(async () => {
    const { threadCard } = await import("./comment-card.js");
    const [sample] = window.viewer.doc.levels[0].comments;
    const root = file => ({ ...sample, id: "r", file, file_index: null, reply: null });
    const reply = (file, id) => ({ ...root(file), id: "s", reply: id });
    const comments = [root("a"), root("b"), reply("b", "r"), reply("c", "r"), reply("d", "absent")];
    return window.comments.threadsOf({ comments }).map(t => {
      const card = threadCard(t, { open: false });
      return [t.root.file, t.comments.length, t.orphan, t.ambiguous, card.querySelector(".comment-hint")?.textContent];
    });
  });
  expect(groups).toEqual([
    ["a", 1, false, false, undefined],
    ["b", 2, false, false, undefined],
    ["c", 1, true, true, "It answers r, which matches more than one comment on this level."],
    ["d", 1, true, false, "It answers absent, which is not on this level."],
  ]);
});

test("publishing a floating comment opens its new sidecar thread", async ({ page }) => {
  await open(page, main);
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("comment-selection"));
  const words = page.locator("#comment-float .composer textarea");
  await words.fill("new floating note");
  await words.press("Control+Enter");
  await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  await expect(page.locator("#comment-float .comment-text")).toHaveText("new floating note");
  const id = await page.evaluate(() => window.viewer.doc.levels[0].comments[0].id);
  await expect(page.locator("#comment-float")).toHaveAttribute("data-thread", id);
});

test("list-comments keeps default output unchanged, supports withMarks/withContext, validates args, and paginates with size budget", async ({ page }) => {
  const placed = `* bundle-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0);
* }
* @RNL(type="comment", id="ink", anchor="#R1", layer="red", by="reviewer", text="Check R1") {
*   @LINE(cap="round") {(0, 0) (1, 0) (2, 1)};
* }
* @RNL(type="comment", id="answer", reply="ink", text="Following up") {}
.end
`;
  await open(page, placed);

  // 1. Invalid non-boolean withMarks / withContext fail with invalid-args.
  expect(await list(page, { withMarks: "true" })).toMatchObject({ ok: false, reason: "invalid-args" });
  expect(await list(page, { withContext: 1 })).toMatchObject({ ok: false, reason: "invalid-args" });

  // 2. Default (and explicit false) omits marks, context, revision, and truncated.
  const def = await list(page, {});
  const explicitFalse = await list(page, { withMarks: false, withContext: false });
  expect(def).toEqual(explicitFalse);
  expect(def.ok).toBe(true);
  expect(def.result).not.toHaveProperty("revision");
  expect(def.result).not.toHaveProperty("truncated");
  expect(def.result.comments).toHaveLength(2);
  expect(def.result.comments[0]).not.toHaveProperty("marks");
  expect(def.result.comments[0]).not.toHaveProperty("context");

  // 3. withMarks: true attaches core marks with scene_points and statement, without context/revision.
  const marksOnly = await list(page, { id: "ink", withMarks: true });
  expect(marksOnly.ok).toBe(true);
  expect(marksOnly.result).not.toHaveProperty("revision");
  expect(marksOnly.result.comments[0]).not.toHaveProperty("context");
  expect(marksOnly.result.comments[0].marks).toHaveLength(1);
  expect(marksOnly.result.comments[0].marks[0]).toMatchObject({
    kind: "LINE",
    points: [[0, 0], [1, 0], [2, 1]],
    scene_points: expect.any(Array),
    params: { cap: "round" },
    statement: expect.stringContaining("@LINE"),
  });

  // 4. withContext: true attaches per-comment context and top-level revision, without marks.
  const contextOnly = await list(page, { id: "ink", withContext: true });
  expect(contextOnly.ok).toBe(true);
  expect(contextOnly.result.comments[0]).not.toHaveProperty("marks");
  expect(contextOnly.result.revision).toMatchObject({
    document_sha256: expect.stringMatching(/^[0-9a-f]{64}$/),
    sources: [expect.objectContaining({ file_index: 0, path: "stage.sp", sha256: expect.stringMatching(/^[0-9a-f]{64}$/) })],
    comment_files: ["stage.sp"],
  });
  expect(contextOnly.result.comments[0].context.objects).toEqual(expect.arrayContaining([
    expect.objectContaining({
      ref: "#R1",
      kind: "instance",
      bounds: expect.any(Array),
      at: expect.any(Array),
      source: expect.objectContaining({ file: "stage.sp", text: expect.stringContaining("R1 a 0 1k") }),
    }),
  ]));

  // 5. Both flags return marks, context, and revision together; empty page omits revision.
  const both = await list(page, { withMarks: true, withContext: true });
  expect(both.ok).toBe(true);
  expect(both.result.revision.document_sha256).toBe(contextOnly.result.revision.document_sha256);
  expect(both.result.comments[0].marks).toHaveLength(1);
  expect(both.result.comments[0].context.objects.length).toBeGreaterThan(0);
  const emptyPage = await list(page, { id: "does-not-exist", withContext: true });
  expect(emptyPage.ok).toBe(true);
  expect(emptyPage.result.comments).toEqual([]);
  expect(emptyPage.result).not.toHaveProperty("revision");

  // 6. Budget guard accounts for base + revision and sets truncated: true so caller can page seamlessly,
  // while a single oversized comment still fails cleanly.
  const paged = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const orig = shell.commentSummary;
    try {
      const bigSources = Array.from({ length: 120 }, (_, i) => ({
        file_index: i,
        path: `lib/subblock_${String(i).padStart(3, "0")}/circuit_definition_${i}.sp`,
        name: `circuit_definition_${i}.sp`,
        sha256: "a".repeat(64),
      }));
      const pad = "x".repeat(40000);
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        for (const g of groups) {
          if (filter.with_context && g.revision) g.revision = { ...g.revision, sources: bigSources };
          for (const row of g.comments) {
            if (filter.with_context) row.context = { objects: [{ ref: "#R1", kind: "instance", note: pad }] };
          }
        }
        return groups;
      };
      const first = await window.rnlViewer.run("list-comments", { withContext: true });
      const second = first.ok && first.result.truncated
        ? await window.rnlViewer.run("list-comments", { withContext: true, offset: first.result.offset + first.result.comments.length })
        : null;

      // Single item exceeding the 100k agent response limit still returns the clear size error.
      const huge = "y".repeat(105000);
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        for (const g of groups) for (const row of g.comments) {
          row.context = { objects: [{ ref: "#R1", kind: "instance", note: huge }] };
        }
        return groups;
      };
      const oversized = await window.rnlViewer.run("list-comments", { id: "ink", withContext: true });

      // Default mode (!withMarks && !withContext) large response paginates without adding `truncated`.
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        for (const g of groups) for (const row of g.comments) {
          row.nearby = [{ ref: "#R1", kind: "instance", evidence: "x".repeat(55000) }];
        }
        return groups;
      };
      const defaultLarge = await window.rnlViewer.run("list-comments", {});

      // Strict (level, host) match: single group from another level/host is never used as fallback.
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        return [{ ...groups[0], host: groups[0].host + 99 }];
      };
      const wrongHostDefault = await window.rnlViewer.run("list-comments", { id: "ink" });
      const wrongHostExtended = await window.rnlViewer.run("list-comments", { id: "ink", withMarks: true });

      // Drift guard: mismatched text or mark_count under withMarks/withContext returns busy instead of mixing snapshots.
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        groups[0].comments = groups[0].comments.map((row) => row.id === "ink" ? { ...row, text: "Externally changed on disk" } : row);
        return groups;
      };
      const driftedText = await window.rnlViewer.run("list-comments", { id: "ink", withContext: true });

      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        groups[0].comments = groups[0].comments.map((row) => row.id === "ink" ? { ...row, mark_count: 99 } : row);
        return groups;
      };
      const driftedMarks = await window.rnlViewer.run("list-comments", { id: "ink", withMarks: true });

      // Missing row in summary under withMarks/withContext returns busy instead of silently omitting marks/context.
      shell.commentSummary = async (shown, filter, preview) => {
        const groups = await orig(shown, filter, preview);
        groups[0].comments = groups[0].comments.filter((row) => row.id !== "ink");
        return groups;
      };
      const missingRow = await window.rnlViewer.run("list-comments", { id: "ink", withMarks: true });

      return { first, second, oversized, defaultLarge, wrongHostDefault, wrongHostExtended, driftedText, driftedMarks, missingRow };
    } finally {
      shell.commentSummary = orig;
    }
  });
  expect(paged.first.ok).toBe(true);
  expect(paged.first.result.truncated).toBe(true);
  expect(paged.first.result.comments).toHaveLength(1);
  expect(paged.first.result.comments[0].id).toBe("ink");
  expect(paged.second.ok).toBe(true);
  expect(paged.second.result).not.toHaveProperty("truncated");
  expect(paged.second.result.comments).toHaveLength(1);
  expect(paged.second.result.comments[0].id).toBe("answer");
  expect(paged.oversized).toMatchObject({ ok: false, reason: "failed", message: expect.stringContaining("size limit") });
  expect(paged.defaultLarge.ok).toBe(true);
  expect(paged.defaultLarge.result.comments).toHaveLength(1);
  expect(paged.defaultLarge.result).not.toHaveProperty("truncated");
  expect(paged.wrongHostDefault.ok).toBe(true);
  expect(paged.wrongHostDefault.result.comments[0]).not.toHaveProperty("explicit_anchor");
  expect(paged.wrongHostExtended).toMatchObject({ ok: false, reason: "busy", message: "The circuit changed." });
  expect(paged.driftedText).toMatchObject({ ok: false, reason: "busy", message: "The circuit changed." });
  expect(paged.driftedMarks).toMatchObject({ ok: false, reason: "busy", message: "The circuit changed." });
  expect(paged.missingRow).toMatchObject({ ok: false, reason: "busy", message: "The circuit changed." });
});
