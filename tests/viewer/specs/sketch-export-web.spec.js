// Comment-aware image export (apps/viewer-ui/export-image.js):
// Default export follows Show comments (on by default, off when hidden or comments:false);
// unified core rendering emits committed comments in 5-layer light/dark colors with viewer paper
// (never uncommitted drafts or floating UI), honors status/hidden layers, and supports context crop.

import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const wide = `* export-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
R3 c 0 3k
* @RNL {
*   $SPAN = @DEFINE(roles=["{members}"]) {};
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(20, 0);
*   #R3 @PLACE(40, 0);
*   %span = {#R1 #R3} @AS $SPAN
* }
* @RNL(type="comment", id="ink-red", anchor="#R1", layer="red", text="check R1") {
*   @LINE(cap="round", join="round") {(-1, 2) (1, 2) (1, 3)};
* }
* @RNL(type="comment", id="ink-blue", anchor="#R3", layer="blue", text="check R3") {
*   @LINE(cap="round", join="round") {(-1, 2) (1, 2)};
* }
* @RNL(type="comment", id="ink-purple", anchor="#R2", text="default layer") {
*   @LINE(cap="round", join="round") {(-1, -2) (1, -2)};
* }
* @RNL(type="comment", id="ink-resolved", anchor="#R2", status="resolved", text="resolved note") {
*   @RECTANGLE {(-2, 1) (2, 3)};
* }
.end
`;

async function open(page) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "export-stage.sp", mimeType: "text/plain", buffer: Buffer.from(wide) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
  await page.evaluate(async () => {
    window.sketch = await import("./comment-sketch.js");
    const { shell } = await import("./shell.js");
    shell.agentPath = async (p) => p;
    shell.agentChoose = () => {};
    shell.agentChosen = () => ({ used: true, exists: null });
  });
}

/** Run export-svg or export-png via rnlViewer.run and capture the downloaded file bytes. */
async function runExport(page, command, args) {
  const downloadPromise = page.waitForEvent("download");
  const result = await page.evaluate(([cmd, a]) => window.rnlViewer.run(cmd, a), [command, args]);
  expect(result.ok, result.message || JSON.stringify(result)).toBe(true);
  const dl = await downloadPromise;
  return { name: dl.suggestedFilename(), bytes: fs.readFileSync(await dl.path()) };
}

/** Count pixels in a PNG matching RGB predicate tests. */
async function countPixels(page, bytes) {
  return page.evaluate(async (b64) => {
    const bmp = await createImageBitmap(new Blob([Uint8Array.from(atob(b64), (c) => c.charCodeAt(0))], { type: "image/png" }));
    const canvas = Object.assign(document.createElement("canvas"), { width: bmp.width, height: bmp.height });
    const ctx = canvas.getContext("2d");
    ctx.drawImage(bmp, 0, 0);
    const { data } = ctx.getImageData(0, 0, bmp.width, bmp.height);
    let red = 0, blue = 0, green = 0;
    for (let i = 0; i < data.length; i += 4) {
      const [r, g, b] = [data[i], data[i + 1], data[i + 2]];
      // light red #d6334c / dark red #ff6b7f
      if (r > 180 && g < 130 && b < 145) red++;
      // light blue #0b7285 / dark blue #3bc9db
      if (r < 90 && g > 95 && b > 115) blue++;
      // light green #2b8a3e / dark green #69db7c
      if (g > 115 && g > r + 40 && g > b + 20) green++;
    }
    return { width: bmp.width, height: bmp.height, red, blue, green };
  }, bytes.toString("base64"));
}

function viewBoxOf(svgText) {
  const m = /viewBox="([^"]+)"/.exec(svgText);
  return m ? m[1].trim().split(/\s+/).map(Number) : null;
}

test("default export follows Show comments, comments:false excludes comments, and light/dark paper never leaks drafts or UI", async ({ page }) => {
  await open(page);
  expect(await page.evaluate(async () => (await import("./export-image.js")).supportsCommentExport)).toBe(true);

  // Create an uncommitted green sketch draft AND open a floating card + keep #sketch-toolbar visible.
  await page.evaluate(() => {
    window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "ink-red" } }));
    window.viewer.command("comment-pen");
    window.sketch.setSketchLayer("green");
    window.sketch.beginStroke("pen");
    window.sketch.finishStroke([{ kind: "LINE", points: [[10, 5], [15, 5]], text: null, params: { cap: "round", join: "round" } }]);
  });
  await expect(page.locator("#sketch-toolbar")).toBeVisible();
  await expect(page.locator('.comment-float[data-thread="ink-red"]')).toBeVisible();

  // 1. Default export while comments are shown includes visible open comments (never resolved, green draft, or UI).
  const defaultSvg = (await runExport(page, "export-svg", { path: "default.svg" })).bytes.toString();
  expect(defaultSvg).toContain('class="comment-marks"');
  expect(defaultSvg).toContain('class="comment-badge"');
  expect(defaultSvg).toContain('data-comment="ink-red"');
  expect(defaultSvg).toContain('data-comment="ink-blue"');
  expect(defaultSvg).toContain('data-comment="ink-purple"');
  expect(defaultSvg).not.toContain('data-comment="ink-resolved"');
  expect(defaultSvg).toContain("#d6334c");
  expect(defaultSvg).toContain("#0b7285");
  expect(defaultSvg).toContain("#7048e8");
  expect(defaultSvg).not.toContain("#2b8a3e");
  expect(defaultSvg).not.toContain("sketch-toolbar");
  expect(defaultSvg).not.toContain("comment-float");

  const defaultPng = await countPixels(page, (await runExport(page, "export-png", { path: "default.png" })).bytes);
  expect(defaultPng.red).toBeGreaterThan(20);
  expect(defaultPng.blue).toBeGreaterThan(20);
  expect(defaultPng.green).toBe(0);

  // 2. Explicit comments:false excludes ALL comments even when comment marks are shown.
  const plainSvg = (await runExport(page, "export-svg", { path: "plain.svg", comments: false })).bytes.toString();
  expect(plainSvg).not.toContain("data-comment=");
  expect(plainSvg).not.toContain("#d6334c");
  expect(plainSvg).not.toContain("#2b8a3e");
  const plainPng = await countPixels(page, (await runExport(page, "export-png", { path: "plain.png", comments: false })).bytes);
  expect(plainPng.red).toBe(0);
  expect(plainPng.blue).toBe(0);
  expect(plainPng.green).toBe(0);

  // 3. Toggling comments off hides them from default export, while comments:true still exports them.
  await page.locator("#viewer-comments").click();
  await expect(page.locator("#viewer-comments")).toHaveAttribute("aria-pressed", "false");
  const hiddenDefaultSvg = (await runExport(page, "export-svg", { path: "hidden-default.svg" })).bytes.toString();
  expect(hiddenDefaultSvg).not.toContain("data-comment=");
  const forcedOnSvg = (await runExport(page, "export-svg", { path: "forced-on.svg", comments: true })).bytes.toString();
  expect(forcedOnSvg).toContain('data-comment="ink-red"');
  await page.locator("#viewer-comments").click();
  await expect(page.locator("#viewer-comments")).toHaveAttribute("aria-pressed", "true");

  // 4. Dark theme uses Viewer's exact --drawing-background (#18181c), dark comment palette, dark-bubble ink (#111317), and zero draft.
  await page.evaluate(() => window.viewer.command("background-dark"));
  const darkSvg = (await runExport(page, "export-svg", { path: "dark.svg", comments: true })).bytes.toString();
  expect(darkSvg).toContain("#18181c");
  expect(darkSvg).toContain("#ff6b7f");
  expect(darkSvg).toContain("#3bc9db");
  expect(darkSvg).toContain("#9775fa");
  expect(darkSvg).toContain('class="comment-badge"');
  expect(darkSvg).toContain('fill="#111317"');
  expect(darkSvg).not.toContain("#69db7c");
});

test("layer filter, thread context crop (SVG and PNG), and invalid-option rejection", async ({ page }) => {
  await open(page);

  const fullSvg = (await runExport(page, "export-svg", { path: "full.svg", comments: true })).bytes.toString();
  const fullVb = viewBoxOf(fullSvg);
  const fullPng = await countPixels(page, (await runExport(page, "export-png", { path: "full.png", comments: true })).bytes);

  // Filter by red layer.
  const redOnly = (await runExport(page, "export-svg", { path: "red.svg", comments: true, layer: "red" })).bytes.toString();
  expect(redOnly).toContain('data-comment="ink-red"');
  expect(redOnly).not.toContain('data-comment="ink-blue"');
  expect(redOnly).not.toContain('data-comment="ink-purple"');

  // Filter by purple maps cleanly to default layer.
  const purpleOnly = (await runExport(page, "export-svg", { path: "purple.svg", comments: true, layer: "purple" })).bytes.toString();
  expect(purpleOnly).toContain('data-comment="ink-purple"');
  expect(purpleOnly).not.toContain('data-comment="ink-red"');

  // Context crop around ink-red yields a strictly smaller viewBox and PNG.
  const croppedSvg = (await runExport(page, "export-svg", {
    path: "crop.svg", comments: true, thread: "ink-red", crop: "context",
  })).bytes.toString();
  expect(croppedSvg).toContain('data-comment="ink-red"');
  expect(croppedSvg).not.toContain('data-comment="ink-blue"');
  const cropVb = viewBoxOf(croppedSvg);
  expect(cropVb[2]).toBeLessThan(fullVb[2] * 0.7);

  const cropPng = await countPixels(page, (await runExport(page, "export-png", {
    path: "crop.png", comments: true, thread: "ink-red", crop: "context",
  })).bytes);
  expect(cropPng.width).toBeLessThan(fullPng.width * 0.7);
  expect(cropPng.red).toBeGreaterThan(20);
  expect(cropPng.blue).toBe(0);

  // Validation and clean failure without blocking modal dialogs.
  const noThread = await page.evaluate(() => window.rnlViewer.run("export-svg", { path: "bad.svg", comments: true, crop: "context" }));
  expect(noThread).toMatchObject({ ok: false, reason: "invalid-args" });
  const offWithLayer = await page.evaluate(() => window.rnlViewer.run("export-svg", { path: "bad.svg", comments: false, layer: "red" }));
  expect(offWithLayer).toMatchObject({ ok: false, reason: "invalid-args" });
  const missingThread = await page.evaluate(() => window.rnlViewer.run("export-svg", {
    path: "missing.svg", comments: true, thread: "does-not-exist", crop: "context",
  }));
  expect(missingThread).toMatchObject({ ok: false, reason: "failed" });
  await expect(page.getByRole("dialog")).toHaveCount(0);
});

test("unified shell.exportSvg honors status filter, hidden color layers, resolved fade and context crop without shell.commentSvg", async ({ page }) => {
  await open(page);
  const fullSvg = (await runExport(page, "export-svg", { path: "full.svg", comments: true })).bytes.toString();
  const fullVb = viewBoxOf(fullSvg);

  // Remove shell.commentSvg to verify export-image.js routes strictly through unified shell.exportSvg.
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    shell.commentSvg = undefined;
  });

  // 1. Status "all" includes resolved thread with faded opacity; "resolved" exports only resolved.
  await page.evaluate(async () => {
    const { setThreadStatus } = await import("./comments.js");
    setThreadStatus("all", { persist: false });
  });
  const allSvg = (await runExport(page, "export-svg", { path: "all.svg" })).bytes.toString();
  expect(allSvg).toContain('data-comment="ink-red"');
  expect(allSvg).toContain('data-comment="ink-resolved"');
  expect(allSvg).toContain('opacity="0.35"');

  await page.evaluate(async () => {
    const { setThreadStatus } = await import("./comments.js");
    setThreadStatus("resolved", { persist: false });
  });
  const resolvedSvg = (await runExport(page, "export-svg", { path: "resolved.svg" })).bytes.toString();
  expect(resolvedSvg).toContain('data-comment="ink-resolved"');
  expect(resolvedSvg).not.toContain('data-comment="ink-red"');

  // 2. Hidden color layers exclude that layer in UI-following export, while explicit layer still exports it.
  await page.evaluate(async () => {
    const { setThreadStatus, setLayerVisible } = await import("./comments.js");
    setThreadStatus("open", { persist: false });
    setLayerVisible("blue", false);
  });
  const withoutBlue = (await runExport(page, "export-svg", { path: "no-blue.svg" })).bytes.toString();
  expect(withoutBlue).toContain('data-comment="ink-red"');
  expect(withoutBlue).not.toContain('data-comment="ink-blue"');
  const explicitBlue = (await runExport(page, "export-svg", { path: "explicit-blue.svg", layer: "blue" })).bytes.toString();
  expect(explicitBlue).toContain('data-comment="ink-blue"');
  expect(explicitBlue).not.toContain('data-comment="ink-red"');

  // 3. Explicit thread ID exports even a resolved thread with context crop and compact viewBox,
  // and enabling wide usage frames must not cause setOut() to expand the cropped viewBox back to the full level.
  await page.evaluate(() => window.viewer.command("toggle-usages"));
  const croppedResolved = (await runExport(page, "export-svg", {
    path: "crop-resolved.svg", comments: true, thread: "ink-resolved", crop: "context",
  })).bytes.toString();
  expect(croppedResolved).toContain('data-comment="ink-resolved"');
  expect(croppedResolved).not.toContain('data-comment="ink-red"');
  expect(viewBoxOf(croppedResolved)[2]).toBeLessThan(fullVb[2] * 0.7);
  await page.evaluate(() => window.viewer.command("toggle-usages"));

  const cropPng = await countPixels(page, (await runExport(page, "export-png", {
    path: "crop-red.png", comments: true, thread: "ink-red", crop: "context",
  })).bytes);
  expect(cropPng.red).toBeGreaterThan(20);
  expect(cropPng.blue).toBe(0);
});

test("solve preview exports and lists comments committed during preview, not the stale solve snapshot", async ({ page }) => {
  test.setTimeout(120000);
  const solvable = `* rc-solve-preview
* @RNL(type="header") { @VERSION("0.4") }
V1 in 0 DC 1
R1 in out 1k
C1 out 0 1u
* @RNL(type="comment", id="ink-red", anchor="#R1", layer="red", text="recolor in preview") {
*   @LINE(cap="round", join="round") {(-1, 2) (1, 2)};
* }
.end
`;
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "rc-preview.sp", mimeType: "text/plain", buffer: Buffer.from(solvable) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
  await page.evaluate(async () => {
    window.sketch = await import("./comment-sketch.js");
    window.solve = await import("./solve.js");
    const { shell } = await import("./shell.js");
    shell.agentPath = async (p) => p;
    shell.agentChoose = () => {};
    shell.agentChosen = () => ({ used: true, exists: null });
  });

  // Enter Solve preview.
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  expect(await page.evaluate(() => window.solve.previewShown())).toBe(true);

  // Initial Solve preview export still reflects the solved layout and original red comment.
  const beforeSvg = (await runExport(page, "export-svg", { path: "before.svg", comments: true })).bytes.toString();
  expect(beforeSvg).toContain('data-comment="ink-red"');
  expect(beforeSvg).toContain("#d6334c");

  // 1. Recolor ink-red -> green and finish while staying in Solve preview.
  const recolored = await page.evaluate(async () => {
    const c = window.viewer.doc.levels[0].comments.find((item) => item.id === "ink-red");
    window.sketch.selectSketch(c);
    window.sketch.setSketchLayer("green");
    return window.sketch.finishSketch();
  });
  expect(recolored).toBe(true);
  expect(await page.evaluate(() => window.solve.previewShown())).toBe(true);

  // 2. Add a brand-new blue sketch comment while still in Solve preview.
  const added = await page.evaluate(async () => {
    window.sketch.setSketchLayer("blue");
    window.sketch.beginStroke("pen");
    window.sketch.finishStroke([{ kind: "LINE", points: [[2, 4], [6, 4]], text: null, params: { cap: "round", join: "round" } }]);
    return window.sketch.finishSketch();
  });
  expect(added).toBe(true);
  expect(await page.evaluate(() => window.solve.previewShown())).toBe(true);

  // 3. list-comments sees both the recolored green comment and the newly added blue comment with fresh bounds,
  // and withMarks/withContext exposes their updated statements and solved preview context.
  const listed = await page.evaluate(() => window.rnlViewer.run("list-comments", {}));
  expect(listed.ok).toBe(true);
  const byId = Object.fromEntries(listed.result.comments.map((c) => [c.id, c]));
  expect(byId["ink-red"]).toMatchObject({ id: "ink-red", layer: "green" });
  const addedComment = listed.result.comments.find((c) => c.id !== "ink-red");
  expect(addedComment).toMatchObject({ layer: "blue", mark_count: 1, bounds: expect.any(Array) });
  const richListed = await page.evaluate(() => window.rnlViewer.run("list-comments", { withMarks: true, withContext: true }));
  expect(richListed.ok).toBe(true);
  expect(richListed.result.revision?.document_sha256).toMatch(/^[0-9a-f]{64}$/);
  const richAdded = richListed.result.comments.find((c) => c.id === addedComment.id);
  expect(richAdded.marks).toHaveLength(1);
  expect(richAdded.marks[0].statement).toContain("@LINE");
  expect(richAdded.context?.objects).toBeInstanceOf(Array);

  // 4. Full comment export uses the updated preview snapshot (green + blue, no stale red).
  const afterSvg = (await runExport(page, "export-svg", { path: "after.svg", comments: true })).bytes.toString();
  expect(afterSvg).toContain('data-comment="ink-red"');
  expect(afterSvg).toContain(`data-comment="${addedComment.id}"`);
  expect(afterSvg).toContain("#2b8a3e");
  expect(afterSvg).toContain("#0b7285");
  expect(afterSvg).not.toContain("#d6334c");

  // 5. Context crop by the newly added comment's ID succeeds for both SVG and PNG.
  const cropSvg = (await runExport(page, "export-svg", {
    path: "preview-crop.svg", comments: true, thread: addedComment.id, crop: "context",
  })).bytes.toString();
  expect(cropSvg).toContain(`data-comment="${addedComment.id}"`);
  expect(cropSvg).not.toContain('data-comment="ink-red"');
  expect(cropSvg).toContain("#0b7285");

  const cropPng = await countPixels(page, (await runExport(page, "export-png", {
    path: "preview-crop.png", comments: true, thread: addedComment.id, crop: "context",
  })).bytes);
  expect(cropPng.blue).toBeGreaterThan(20);
  expect(cropPng.red).toBe(0);
});

test("multi-file Solve All preview exports levels from included files after clearing per-file request scope", async ({ page }) => {
  test.setTimeout(120000);
  const topText = `* multi-solve-all
* @RNL(type="header") { @VERSION("0.4") }
.include sub.inc
V1 in 0 DC 1
X1 in out sub
* @RNL {
*   #V1 @PLACE(0, 0);
*   #X1 @PLACE(12, 0);
* }
.end
`;
  const subText = `.subckt sub a b
R1 a b 1k
R2 b 0 2k
* @RNL(type="comment", id="sub-red", anchor="#R1", layer="red", text="Subcircuit note") {
*   @LINE(cap="round", join="round") {(-1, 2) (2, 2)};
* }
.ends sub
`;
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.route("**/multi-preview/top.sp", (route) => route.fulfill({ contentType: "text/plain", body: topText }));
  await page.route("**/multi-preview/sub.inc", (route) => route.fulfill({ contentType: "text/plain", body: subText }));

  const topUrl = `${process.env.RNL_WEB_URL}/multi-preview/top.sp`;
  await page.goto(`${process.env.RNL_WEB_URL}/?url=${encodeURIComponent(topUrl)}`);
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  expect(await page.evaluate(() => ({ file: window.viewer.doc.file, count: window.viewer.doc.outline?.files?.length ?? 0 })))
    .toEqual({ file: "top.sp", count: 2 });

  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    shell.agentPath = async (p) => p;
    shell.agentChoose = () => {};
    shell.agentChosen = () => ({ used: true, exists: null });
    window.viewer.command("solve-all");
  });
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });

  // Whole-document Solve All preview clears doc.file and exposes subcircuit level `sub` from `sub.inc`.
  const subIndex = await page.evaluate(() => ({
    file: window.viewer.doc.file ?? null,
    sub: window.viewer.doc.levels.findIndex((l) => l.title === "sub"),
  }));
  expect(subIndex.file).toBeNull();
  expect(subIndex.sub).toBeGreaterThan(0);

  await page.evaluate(async (idx) => {
    const { enterRoot } = await import("./subcircuits.js");
    await enterRoot(idx, { here: true });
  }, subIndex.sub);
  expect(await page.evaluate(async () => ({
    preview: (await import("./solve.js")).previewShown(),
    file: window.viewer.doc.file ?? null,
    title: window.viewer.doc.levels[window.viewer.level].title,
  }))).toEqual({ preview: true, file: null, title: "sub" });

  const subListed = await page.evaluate(() => window.rnlViewer.run("list-comments", { withMarks: true, withContext: true }));
  expect(subListed.ok).toBe(true);
  expect(subListed.result.level).toBe("sub");
  expect(subListed.result.revision.sources.map((s) => s.path)).toEqual(expect.arrayContaining(["top.sp", "sub.inc"]));
  expect(subListed.result.comments[0]).toMatchObject({
    id: "sub-red",
    marks: [expect.objectContaining({ kind: "LINE", statement: expect.stringContaining("@LINE") })],
    context: {
      objects: expect.arrayContaining([
        expect.objectContaining({ ref: "#R1", source: expect.objectContaining({ file: "sub.inc" }) }),
      ]),
    },
  });

  const subSvg = (await runExport(page, "export-svg", { path: "sub-preview.svg" })).bytes.toString();
  expect(subSvg).toContain('data-comment="sub-red"');
  expect(subSvg).toContain("#d6334c");

  const subCropPng = await countPixels(page, (await runExport(page, "export-png", {
    path: "sub-crop.png", comments: true, thread: "sub-red", crop: "context",
  })).bytes);
  expect(subCropPng.red).toBeGreaterThan(20);
});
