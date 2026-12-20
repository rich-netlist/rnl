// Excluding the currently open file from the Library panel closes it and restores the initial
// empty state, while guarding unsaved changes, edit mode, solve preview and companion comments.
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

const dialog = (page) => page.locator("dialog.dialog");
const filesGroup = (page) => page.locator('.lib-group[data-group="files"]');
const command = (page, id) => page.evaluate((cmd) => window.viewer.command(cmd), id);

async function sketch(page) {
  await command(page, "comment-pen");
  await page.evaluate(async () => {
    const s = await import("./comment-sketch.js");
    if (!s.beginStroke() || !s.finishStroke([{ kind: "LINE", points: [[0, 0], [2, 1]] }])) throw Error("No sketch");
  });
  await expect(page.locator("#sketch-toolbar")).toBeVisible();
}

async function excludeWithSketch(page, button, discard) {
  await button.click();
  await expect(dialog(page).locator(".dialog-title")).toHaveText("Discard unfinished sketches?");
  await dialog(page).getByRole("button", { name: discard ? "Discard" : "Cancel", exact: true }).click();
  if (!discard) {
    await dialogGone(page);
    await expect(button).toBeVisible();
    await expect(page.locator("#sketch-toolbar")).toBeVisible();
    expect(await page.evaluate(async () => (await import("./comment-sketch.js")).sketchState().marks)).toHaveLength(1);
  }
}

async function expectSketchClosed(page) {
  await expectEmptyState(page);
  await expect(page.locator("#sketch-toolbar")).toBeHidden();
  expect(await page.evaluate(async () => (await import("./comment-sketch.js")).hasSketchDrafts())).toBe(false);
  expect(await page.evaluate(() => window.viewer.checked("comment-pen"))).toBe(false);
}

async function expectEmptyState(page) {
  await expect.poll(() => page.evaluate(() => window.viewer.doc)).toBeNull();
  await expect.poll(() => page.evaluate(async () => (await import("./open.js")).currentSource())).toBeNull();
  await expect(page.locator("#canvas > svg")).toHaveCount(0);
  await expect(page.locator("#empty")).toBeVisible();
  await expect(page.locator("#empty")).toContainText("Open a SPICE or Spectre netlist with File › Open File (Ctrl+O).");
  await expect(page.locator("#level-name")).toHaveText("");
  await expect(page.locator("#level-kind")).toHaveText("");
  await expect(page.locator("#up")).toBeHidden();
  await expect(page.locator("#comment-bar")).toBeHidden();
  await expect(page.locator(".comment-float")).toHaveCount(0);
  await expect(page.locator("#comments-tab-count")).toHaveText("");
  await expect(page.locator("#unplaced-tab-count")).toHaveText("");
  await expect(page.locator("#manifest-bar")).toBeHidden();
  await expect(page.locator("#params-bar")).toBeHidden();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect(page.locator("#preview-close")).toBeHidden();
  await expect(page.locator("#preview-apply")).toBeHidden();
  await expect(page.locator("#solve-status")).toBeHidden();
  await expect(page.locator("body")).not.toHaveClass(/\bpreview\b/);
  await expect(page.locator("#edit-state")).toBeHidden();
  await expect(page.locator("#apply-edits")).toBeHidden();
  await expect(page.locator("#discard-edits")).toBeHidden();
  await expect(page.locator("#pane-netlist")).not.toHaveClass(/\bediting\b/);
  await expect(page.locator("#source")).not.toHaveClass(/\bediting\b/);
  await expect(page.locator("#source .placeholder")).toHaveText("No file is open.");
  await expect(page.locator("#netlist-file")).toBeHidden();
  await expect(page.locator("#source-context")).toBeHidden();
  await expect(page.locator("#diags .nothing")).toHaveText("No file is open.");
  await expect(page.locator("#counts")).toBeEmpty();
  await expect(page.locator("#problems-scope")).toBeHidden();
  await expect(page.locator(".pool-row.current")).toHaveCount(0);
  expect(await page.evaluate(() => ({
    title: document.title,
    selected: window.viewer.selected,
    edits: window.viewer.edits,
    editChecked: window.viewer.checked("toggle-edit"),
    agent: window.rnlViewer.state(),
  }))).toMatchObject({
    title: "RNL Viewer",
    selected: null,
    edits: { unsaved: [], unapplied: [] },
    editChecked: false,
    agent: {
      file: null,
      files: [],
      circuits: [],
      circuit: null,
      path: [],
      selected: null,
      solve: { running: false, preview: false },
    },
  });
}

for (const platform of ["desktop", "web"]) {
  test(`${platform}: excluding the current file restores the empty state, exits edit mode, and guards unsaved changes`, async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform, pool: "1" });
    await page.evaluate(() => {
      window.fakeShell.includes = [{ path: "/lib/other.sp", name: "other.sp", source: { name: "01-rc-lowpass", fixture: "01-rc-lowpass" } }];
    });
    await page.locator("#tab-files").click();
    await viewer.build(() => page.locator("#include-file").click());
    await expect(filesGroup(page).locator(".pool-row")).toHaveCount(2);

    // Descend, select, and edit without saving: Cancel must keep both the open file and its Library row.
    await viewer.click("X2");
    await command(page, "descend");
    await expect(page.locator("#up")).toBeVisible();
    await page.locator("#tab-netlist").click();
    await command(page, "toggle-edit");
    const area = page.locator("#source textarea:not([hidden])").first();
    const edited = (await area.inputValue()) + "* unsaved draft\n";
    await area.fill(edited);
    await page.locator("#tab-files").click();
    await filesGroup(page).getByRole("button", { name: "Exclude 04-hierarchy", exact: true }).click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
    await dialog(page).getByRole("button", { name: "Cancel", exact: true }).click();
    await dialogGone(page);
    await expect(filesGroup(page).locator(".pool-row.current")).toHaveCount(1);
    await page.locator("#tab-netlist").click();
    await expect(area).toHaveValue(/unsaved draft/);

    // Apply edits (still unsaved) while remaining in edit mode: confirming discard closes and resets everything.
    await viewer.build(() => page.locator("#apply-edits").click());
    await page.locator("#tab-files").click();
    await filesGroup(page).getByRole("button", { name: "Exclude 04-hierarchy", exact: true }).click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
    await dialog(page).getByRole("button", { name: platform === "desktop" ? "Don't Save" : "Discard Changes", exact: true }).click();
    await dialogGone(page);

    await expectEmptyState(page);
    await expect(filesGroup(page).locator(".pool-row")).toHaveCount(1);
    await expect(filesGroup(page).getByRole("button", { name: "Open other.sp", exact: true })).toBeVisible();
    if (platform === "desktop") {
      expect(await page.evaluate(() => window.fakeShell.watched)).toEqual([]);
      await expect.poll(async () => (await viewer.calls("watchCommentFolder")).at(-1)).toEqual([null]);
      expect((await viewer.calls("setDirty")).at(-1)).toEqual([false]);
    }

    // Reopen remaining file and enter clean edit mode: excluding closes immediately without prompting.
    await viewer.build(() => filesGroup(page).getByRole("button", { name: "Open other.sp", exact: true }).click());
    await expect(page.locator("#level-name")).toHaveText("01-rc-lowpass.sp");
    await page.locator("#tab-netlist").click();
    await command(page, "toggle-edit");
    await expect(page.locator("#apply-edits")).toBeVisible();
    await page.locator("#tab-files").click();
    await filesGroup(page).getByRole("button", { name: "Exclude other.sp", exact: true }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expectEmptyState(page);
    await expect(filesGroup(page).locator(".pool-row")).toHaveCount(0);
  });
}

test("desktop: excluding the current file while in Solve preview and edit mode guards edits and closes cleanly", async ({ page, viewer }) => {
  await viewer.open("T4-miller-conflicts", { platform: "desktop", pool: "1" });
  await command(page, "solve");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  await expect(page.locator("#preview-badge")).toBeVisible();

  // Edit while viewing the Solve preview: Cancel keeps both the Solve preview and the Library row.
  await page.locator("#tab-netlist").click();
  await command(page, "toggle-edit");
  const area = page.locator("#source textarea:not([hidden])").first();
  await area.fill((await area.inputValue()) + "* preview draft\n");
  await page.locator("#tab-files").click();
  await filesGroup(page).getByRole("button", { name: "Exclude T4-miller-conflicts", exact: true }).click();
  await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
  await dialog(page).getByRole("button", { name: "Cancel", exact: true }).click();
  await dialogGone(page);
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("body")).toHaveClass(/\bpreview\b/);
  await expect(filesGroup(page).locator(".pool-row.current")).toHaveCount(1);

  // Confirm Don't Save: exits both Solve preview and edit mode and restores the empty state.
  await filesGroup(page).getByRole("button", { name: "Exclude T4-miller-conflicts", exact: true }).click();
  await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
  await dialog(page).getByRole("button", { name: "Don't Save", exact: true }).click();
  await dialogGone(page);
  await expectEmptyState(page);
  await expect(filesGroup(page).locator(".pool-row")).toHaveCount(0);
  expect(await page.evaluate(() => window.fakeShell.watched)).toEqual([]);
  await expect.poll(async () => (await viewer.calls("watchCommentFolder")).at(-1)).toEqual([null]);
});

test("desktop: Save in Changes Not Saved writes edits before excluding and closing", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", pool: "1" });
  await page.locator("#tab-netlist").click();
  await command(page, "toggle-edit");
  const area = page.locator("#source textarea:not([hidden])").first();
  await area.fill((await area.inputValue()) + "* saved on exclude\n");
  await page.locator("#tab-files").click();
  await filesGroup(page).getByRole("button", { name: "Exclude 04-hierarchy", exact: true }).click();
  await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
  await dialog(page).getByRole("button", { name: "Save", exact: true }).click();
  await dialogGone(page);
  await expectEmptyState(page);
  expect((await viewer.calls("save")).length).toBe(1);
  expect((await viewer.calls("setDirty")).at(-1)).toEqual([false]);
});

test.describe("real web runtime", () => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

  const upload = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
  const mainNetlist = () => upload("main.sp", '* Title\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n');
  const sideName = "main.sp.comment.rnl";
  const sideFile = (text) => upload(sideName, `* Review\n.include "main.sp"\n* @RNL(type="comment", id="c1", text="${text}") {}\n`);

  async function change(page, action) {
    await page.evaluate(() => { window.previous = window.viewer.doc; });
    await action();
    await page.waitForFunction(() => window.viewer.doc && window.viewer.doc !== window.previous && !document.body.classList.contains("busy"));
  }

  test.beforeEach(async ({ page }) => {
    await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(page.locator("#menubar")).toBeVisible();
  });

  test("a sketch on another level survives an aborted removal but not a successful close", async ({ page }) => {
    const top = upload("main.sp", "* Title\nX1 a b leaf\n* @RNL { #X1 @PLACE(0,0) }\n.subckt leaf a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0,0) }\n.ends leaf\n.end\n");
    await change(page, () => page.locator("#file-input").setInputFiles(top));
    await page.evaluate(async () => {
      const { currentSource } = await import("./open.js");
      window.entry = currentSource();
      window.topName = window.viewer.doc.levels[0].title;
    });
    const leaf = () => page.evaluate(() => window.rnlViewer.run("go-level", { name: "leaf" }));
    expect(await leaf()).toMatchObject({ ok: true });
    await sketch(page);
    await page.evaluate(() => window.rnlViewer.run("go-level", { name: window.topName }));
    const active = () => page.evaluate(async () => (await import("./comment-sketch.js")).sketchState().mode);
    expect(await active()).toBe("idle");
    const failed = page.evaluate(async () => (await import("./open.js")).closeDocument({ beforeClose: () => false }));
    await dialog(page).getByRole("button", { name: "Discard", exact: true }).click();
    expect(await failed).toBe(false);
    await leaf();
    expect(await active()).toBe("new");
    await command(page, "panel-files");
    await excludeWithSketch(page, page.getByRole("button", { name: "Exclude main.sp", exact: true }), true);
    await expectSketchClosed(page);
    await page.evaluate(async () => (await import("./open.js")).openSource(window.entry, false));
    await leaf();
    expect(await active()).toBe("idle");
  });

  test("pending library removal blocks new strokes and releases the sketch after failure", async ({ page }) => {
    await change(page, () => page.locator("#file-input").setInputFiles(mainNetlist()));
    await command(page, "comment-pen");
    await command(page, "panel-files");
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      window.sketch = await import("./comment-sketch.js");
      shell.setPool = () => new Promise((_, reject) => { window.failRemoval = () => reject(Error("Removal failed")); });
    });
    const exclude = page.getByRole("button", { name: "Exclude main.sp", exact: true });
    await exclude.click();
    await page.waitForFunction(() => !!window.failRemoval);
    const box = await page.locator("#canvas > svg").boundingBox();
    const draw = async () => {
      await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      await page.mouse.down();
      await page.mouse.move(box.x + box.width / 2 + 50, box.y + box.height / 2);
      await page.mouse.up();
    };
    await draw();
    expect(await page.evaluate(() => window.sketch.sketchState().mode)).toBe("idle");
    await page.evaluate(() => window.failRemoval());
    await dialog(page).getByRole("button", { name: "Close" }).click();
    await expect(exclude).toBeVisible();
    await draw();
    expect(await page.evaluate(() => window.sketch.sketchState().marks)).toHaveLength(1);

    // A confirmed draft must stay unchanged until the removal actually succeeds.
    await page.evaluate(() => { window.failRemoval = null; });
    await excludeWithSketch(page, exclude, true);
    await page.waitForFunction(() => !!window.failRemoval);
    expect(await page.evaluate(async () => {
      const s = window.sketch;
      s.setSketchText("too late");
      return [s.beginStroke("eraser"), s.undoSketch(), s.cancelSketch(), await s.finishSketch()];
    })).toEqual([false, false, false, false]);
    await page.evaluate(() => window.failRemoval());
    await dialog(page).getByRole("button", { name: "Close" }).click();
    expect(await page.evaluate(() => window.sketch.sketchState())).toMatchObject({
      mode: "new", text: "", canUndo: true, canFinish: true,
    });
  });

  test("Exclude protects sketches on borrowed comment files", async ({ page }) => {
    await change(page, () => page.locator("#file-input").setInputFiles(mainNetlist()));
    await page.locator("#include-input").setInputFiles(sideFile("Borrowed"));
    await change(page, () => page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click());
    await sketch(page);
    await command(page, "panel-files");
    const exclude = page.getByRole("button", { name: `Exclude ${sideName}`, exact: true });
    await excludeWithSketch(page, exclude, false);
    await excludeWithSketch(page, exclude, true);
    await expectSketchClosed(page);
  });

  test("Exclude defers discarding sketches until edits and removal are confirmed", async ({ page }) => {
    await change(page, () => page.locator("#file-input").setInputFiles(mainNetlist()));
    await sketch(page);
    await command(page, "toggle-edit");
    const area = page.locator("#source textarea:not([hidden])").first();
    const text = (await area.inputValue()) + "* draft\n";
    await area.fill(text);
    await command(page, "panel-files");
    const exclude = page.getByRole("button", { name: "Exclude main.sp", exact: true });
    await excludeWithSketch(page, exclude, false);
    await excludeWithSketch(page, exclude, true);
    const edits = page.getByRole("dialog", { name: "Changes Not Saved" });
    await edits.getByRole("button", { name: "Cancel" }).click();
    await expect(area).toHaveValue(text);
    await expect(exclude).toBeVisible();
    await excludeWithSketch(page, exclude, true);
    await edits.getByRole("button", { name: "Discard Changes" }).click();
    await expectSketchClosed(page);
  });

  test("companion comment file flows stay consistent when excluding the netlist or the comment file", async ({ page }) => {
    // 1. Open netlist + companion comment file together: excluding the open netlist hides the comment bar too.
    await change(page, () => page.locator("#file-input").setInputFiles([mainNetlist(), sideFile("Initial note")]));
    await expect(page.locator("#comment-bar")).toBeVisible();
    await expect(page.locator("#comment-bar")).toContainText(sideName);
    await command(page, "panel-files");
    await page.locator('.pool-row[data-path="/main.sp"]').getByRole("button", { name: "Exclude main.sp", exact: true }).click();
    await expectEmptyState(page);

    // 2. Open companion comment file directly, post an unsaved comment, verify Cancel keeps it and Discard closes cleanly.
    await change(page, () => page.locator("#file-input").setInputFiles([mainNetlist(), sideFile("Thread note")]));
    await change(page, () => page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click());
    await expect(page.locator("#comment-bar")).toContainText("Comments on main.sp.");
    await command(page, "panel-hide");
    await command(page, "comment-selection");
    const card = page.locator("#comment-float");
    await card.locator(".composer textarea").fill("Unsaved web comment");
    await card.locator(".composer textarea").press("Control+Enter");
    await expect(card.locator(".comment-text").filter({ hasText: "Unsaved web comment" })).toBeVisible();
    await command(page, "panel-files");
    await page.locator(`.pool-row[data-path="/${sideName}"]`).getByRole("button", { name: `Exclude ${sideName}`, exact: true }).click();
    await expect(dialog(page).locator(".dialog-title")).toHaveText("Changes Not Saved");
    await dialog(page).getByRole("button", { name: "Cancel", exact: true }).click();
    await dialogGone(page);
    await expect(page.locator("#comment-float")).toBeVisible();
    await expect(page.locator(`.pool-row[data-path="/${sideName}"].current`)).toHaveCount(1);

    await page.locator(`.pool-row[data-path="/${sideName}"]`).getByRole("button", { name: `Exclude ${sideName}`, exact: true }).click();
    await dialog(page).getByRole("button", { name: "Discard Changes", exact: true }).click();
    await dialogGone(page);
    await expectEmptyState(page);

    // 3. Excluding the non-current main netlist while viewing its companion comment file keeps the comment file consistent.
    await change(page, () => page.locator("#file-input").setInputFiles([mainNetlist(), sideFile("Keep open")]));
    await change(page, () => page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click());
    await command(page, "panel-files");
    await change(page, () => page.locator('.pool-row[data-path="/main.sp"]').getByRole("button", { name: "Exclude main.sp", exact: true }).click());
    await expect(page.locator(`.pool-row[data-path="/${sideName}"].current`)).toHaveCount(1);
    await expect(page.locator('.pool-row[data-path="/main.sp"]')).toHaveCount(0);
    await expect(page.locator("#canvas > svg")).toHaveCount(1);
    await expect(page.locator("#comment-bar")).toContainText("Comments on main.sp.");
  });

  test("excluding a pool-only included dependency keeps the current netlist open and rebuilds it", async ({ page }) => {
    const top = upload("top.sp", '* Top\n.include "sub.sp"\nX1 a 0 leaf\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n');
    const sub = upload("sub.sp", '* Sub\n.subckt leaf p n\nR1 p n 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends leaf\n');
    await change(page, () => page.locator("#file-input").setInputFiles(top));
    await change(page, () => page.locator("#include-input").setInputFiles(sub));
    await expect.poll(() => page.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").length)).toBe(0);
    await command(page, "panel-files");
    await change(page, () => page.locator('.pool-row[data-path="/sub.sp"]').getByRole("button", { name: "Exclude sub.sp", exact: true }).click());
    await expect(page.locator('.pool-row[data-path="/top.sp"].current')).toHaveCount(1);
    await expect(page.locator('.pool-row[data-path="/sub.sp"]')).toHaveCount(0);
    expect(await page.evaluate(() => window.viewer.doc.diagnostics.some((d) => d.severity === "error"))).toBe(true);
    // Excluding the current top netlist itself then closes cleanly to the empty state.
    await page.locator('.pool-row[data-path="/top.sp"]').getByRole("button", { name: "Exclude top.sp", exact: true }).click();
    await expectEmptyState(page);
  });

  test("excluding the currently open format-2 library unit closes it and clears the manifest current state", async ({ page }) => {
    const folder = fs.mkdtempSync(path.join(os.tmpdir(), "rnl-exclude-unit-"));
    const files = {
      "library.json": JSON.stringify({
        format: 2,
        title: "Units",
        entries: ["top"],
        units: { top: { dir: "top", entry: "top.sp" } },
      }),
      "top/top.sp": "* top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n",
    };
    try {
      for (const [name, text] of Object.entries(files)) {
        const at = path.join(folder, name);
        fs.mkdirSync(path.dirname(at), { recursive: true });
        fs.writeFileSync(at, text);
      }
      await page.getByRole("menuitem", { name: "File", exact: true }).click();
      await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
      const chooser = page.waitForEvent("filechooser");
      await page.locator('[data-id="open-library"]').click();
      const setting = (await chooser).setFiles(folder).catch(() => {});
      await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
      await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"), null, { timeout: 30_000 });
      await command(page, "panel-files");
      const unit = page.locator('.lib-unit[data-unit="top"]');
      await expect(unit).toHaveClass(/\bcurrent\b/);
      await sketch(page);
      const exclude = unit.getByRole("button", { name: /^Exclude / });
      await excludeWithSketch(page, exclude, false);
      await excludeWithSketch(page, exclude, true);
      await expectSketchClosed(page);
      await expect(page.locator('[data-group="manifests"]')).toHaveCount(0);
    } finally {
      fs.rmSync(folder, { recursive: true, force: true });
    }
  });
});
