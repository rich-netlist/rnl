// Comment-aware image export (apps/viewer-ui/export-image.js):
// Default export excludes all comments; opt-in { comments, thread, layer, crop } includes ONLY
// committed comments in 5-layer light/dark colors (never uncommitted drafts or floating UI),
// supports context cropping for SVG and PNG, validates arguments, and supports Desktop fallback.

import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const wide = `* export-stage
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
R3 c 0 3k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(20, 0);
*   #R3 @PLACE(40, 0)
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

test("default export excludes comments; comments:true exports committed marks in light/dark and never leaks drafts or UI", async ({ page }) => {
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

  // 1. Default export excludes ALL comments.
  const plainSvg = (await runExport(page, "export-svg", { path: "plain.svg" })).bytes.toString();
  expect(plainSvg).not.toContain("data-comment=");
  expect(plainSvg).not.toContain("#d6334c");
  expect(plainSvg).not.toContain("#2b8a3e");
  const plainPng = await countPixels(page, (await runExport(page, "export-png", { path: "plain.png" })).bytes);
  expect(plainPng.red).toBe(0);
  expect(plainPng.blue).toBe(0);
  expect(plainPng.green).toBe(0);

  // 2. Light theme comments:true includes committed red/blue/purple, never green draft or UI.
  const lightSvg = (await runExport(page, "export-svg", { path: "light.svg", comments: true })).bytes.toString();
  expect(lightSvg).toContain('data-comment="ink-red"');
  expect(lightSvg).toContain('data-comment="ink-blue"');
  expect(lightSvg).toContain('data-comment="ink-purple"');
  expect(lightSvg).toContain("#d6334c");
  expect(lightSvg).toContain("#0b7285");
  expect(lightSvg).toContain("#7048e8");
  expect(lightSvg).not.toContain("#2b8a3e");
  expect(lightSvg).not.toContain("sketch-toolbar");
  expect(lightSvg).not.toContain("comment-float");

  const lightPng = await countPixels(page, (await runExport(page, "export-png", { path: "light.png", comments: true })).bytes);
  expect(lightPng.red).toBeGreaterThan(20);
  expect(lightPng.blue).toBeGreaterThan(20);
  expect(lightPng.green).toBe(0);

  // 3. Dark theme comments:true uses dark palette and dark backdrop, still zero uncommitted draft.
  await page.evaluate(() => window.viewer.command("background-dark"));
  const darkSvg = (await runExport(page, "export-svg", { path: "dark.svg", comments: true })).bytes.toString();
  expect(darkSvg).toContain("#17191d");
  expect(darkSvg).toContain("#ff6b7f");
  expect(darkSvg).toContain("#3bc9db");
  expect(darkSvg).toContain("#9775fa");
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

test("desktop fallback (without shell.commentSvg) exports committed comments with crop and excludes drafts", async ({ page }) => {
  await open(page);
  const fullSvg = (await runExport(page, "export-svg", { path: "full.svg", comments: true })).bytes.toString();
  const fullVb = viewBoxOf(fullSvg);

  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    shell.commentSvg = undefined;
    window.sketch.setSketchLayer("green");
    window.sketch.beginStroke("pen");
    window.sketch.finishStroke([{ kind: "LINE", points: [[10, 5], [16, 5]], text: null, params: { cap: "round", join: "round" } }]);
  });

  const fbSvg = (await runExport(page, "export-svg", {
    path: "fallback.svg", comments: true, thread: "ink-red", crop: "context",
  })).bytes.toString();
  expect(fbSvg).toContain('data-comment="ink-red"');
  expect(fbSvg).toContain("#d6334c");
  expect(fbSvg).not.toContain('data-comment="ink-blue"');
  expect(fbSvg).not.toContain("#2b8a3e");
  expect(fbSvg).not.toContain("sketch-toolbar");
  expect(viewBoxOf(fbSvg)[2]).toBeLessThan(fullVb[2] * 0.7);
  const left = await page.evaluate(async () => {
    const { doc, current } = await import("./state.js");
    const { targetObject } = await import("./comments.js");
    const { objectBox } = await import("./drawing.js");
    const level = doc.levels[current];
    const red = level.comments.find(c => c.id === "ink-red");
    const anchor = objectBox(targetObject(doc, level.host, red.target));
    return Math.min(red.bounds[0] * level.scale, anchor.x0) - 8 * level.scale;
  });
  expect(viewBoxOf(fbSvg)[0]).toBeCloseTo(left, 5);

  const fbPng = await countPixels(page, (await runExport(page, "export-png", {
    path: "fallback-blue.png", comments: true, layer: "blue",
  })).bytes);
  expect(fbPng.blue).toBeGreaterThan(20);
  expect(fbPng.red).toBe(0);
  expect(fbPng.green).toBe(0);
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

  // 3. list-comments sees both the recolored green comment and the newly added blue comment with fresh bounds.
  const listed = await page.evaluate(() => window.rnlViewer.run("list-comments", {}));
  expect(listed.ok).toBe(true);
  const byId = Object.fromEntries(listed.result.comments.map((c) => [c.id, c]));
  expect(byId["ink-red"]).toMatchObject({ id: "ink-red", layer: "green" });
  const addedComment = listed.result.comments.find((c) => c.id !== "ink-red");
  expect(addedComment).toMatchObject({ layer: "blue", mark_count: 1, bounds: expect.any(Array) });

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
