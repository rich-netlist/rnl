import { dialogGone, expect, showSource, test } from "../viewer.js";
// Smoke tests of the web viewer (apps/web): the site that build.mjs makes with the samples, served by
// serve.mjs, with the web shell and the real core as WebAssembly in its Worker. It opens netlists by
// URL, files set on its file inputs, a folder and dropped files, and each Document is the one
// `rnl view` builds for the same files but for the paths that name them in the workspace.

import { execFileSync, spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import { createHash } from "node:crypto";
import os from "node:os";
import path from "node:path";
import { PICK, root, UNCALLED } from "../fixtures.js";
import { packageLocks, publicPackageDir, publicPackagesAvailable, publicPackageText } from "../../../scripts/packages.mjs";
import { zh } from "../zh.js";
const hasPublicPackages = publicPackagesAvailable();
/** The built-in standard packages, as the Library names them: the files of the one series, 0.4. */
const STANDARD = fs.readdirSync(path.join(root, "libraries", "standard", "0.4")).filter((f) => f.endsWith(".rnl")).map((f) => `0.4/${f}`);
/** A public package as packages.lock.json locks it, its first version: that version, and the language of its own VERSION. */
const locked = (name) => {
  const { version } = packageLocks.find((p) => p.name === name);
  const language = hasPublicPackages ? /@VERSION\("([^"]+)"\)/.exec(publicPackageText(name, version))?.[1] ?? "0.3" : "0.3";
  return { version, language };
};
test.beforeEach(async ({ page }) => {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
});

test("the preload hints name the scripts the page loads and the files it reads when it starts", async ({ page }) => {
  const requested = new Map();
  page.on("response", response => {
    const url = new URL(response.url());
    if (url.origin === new URL(process.env.RNL_WEB_URL).origin) requested.set(url.pathname.replace(/^\//, ""), response.status());
  });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  const hints = await page.evaluate(() => ({
    modules: [...document.querySelectorAll('link[rel="modulepreload"]')].map(l => l.getAttribute("href")),
    fetched: [...document.querySelectorAll('link[rel="preload"][as="fetch"]')].map(l => l.getAttribute("href")),
  }));
  expect(hints.modules.length).toBeGreaterThan(50);
  expect(new Set(hints.modules).size).toBe(hints.modules.length);
  // everything hinted is read ...
  for (const href of [...hints.modules, ...hints.fetched]) expect(requested.get(href), href).toBe(200);
  // ... the core and the files read at start are among them ...
  expect(hints.fetched).toEqual(expect.arrayContaining(["core/rnl_runtime_wasm.wasm", "about.json", "commands.json", "libraries/bundled.json", "locales/languages.json", "locales/keys.json"]));
  // ... and every script the page runs to start is hinted, but those of the modes this page is not in
  const modes = new Set(["embed.js", "full-viewer-api.js", "shells/desktop.js"]);
  const scripts = [...requested].filter(([path, status]) => path.endsWith(".js") && status === 200 && !modes.has(path)).map(([path]) => path);
  expect(scripts.filter(path => !hints.modules.includes(path) && path !== "startup.js" && path !== "main.js")).toEqual([]);
});

test("panel keys work at once while the WebAssembly core is still loading", async ({ page }) => {
  // a browser that runs WebAssembly without JIT takes long to have the core ready
  let release;
  const ready = new Promise(resolve => release = resolve);
  await page.route("**/*.wasm", async route => { await ready; await route.continue(); });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page.locator("#startup")).toHaveCount(0);
  await page.keyboard.press("3");
  await expect(page.locator("#pane-hierarchy")).toBeVisible();
  await page.keyboard.press("1");
  await expect(page.locator("#pane-files")).toBeVisible();
  release();
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await expect(page.locator("#pane-files")).toBeVisible();
});

test('usage inspection and overlay selection work with the real WASM core', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('usages-shown', 'true')); // kept on: the usage frames are off to begin with
  await start(page);
  const doc = await opened(page, () => page.locator('#file-input').setInputFiles({
    name: 'usage-inspector.sp', mimeType: 'text/plain',
    buffer: fs.readFileSync(path.join(root, 'tests/viewer/inputs/usage-inspector.sp')),
  }));
  const pair = doc.levels[0].usages.find(u => u.id === '%pair1');
  expect(pair.roles.every(r => r.bounds && r.objects.length)).toBe(true);
  await page.keyboard.press('5');
  await page.locator('#usage-expand-all').click(); // the groups are folded to begin with
  await page.getByRole('button', { name: '%pair1', exact: true }).click();
  await expect(page.locator(`#canvas .usage-frame[data-usage="${pair.object}"]`)).toHaveClass(/selected/);
  await expect(page.locator('.usage-source')).toContainText('%pair1');
  await page.keyboard.press('Control+r');
  await expect(page.locator('#canvas .usage-frame')).toHaveCount(1);
  await page.keyboard.press('Escape');
  await expect(page.locator('#canvas .usage-frame')).toHaveCount(0);
});

test('unkeyed wire net labels have independent colours in the real web core', async ({ page }) => {
  await start(page);
  const doc = await opened(page, () => page.locator('#file-input').setInputFiles({
    name: 'wire-labels.sp', mimeType: 'text/plain',
    buffer: fs.readFileSync(path.join(root, 'tests/viewer/inputs/wire-labels.sp')),
  }));
  const labels = doc.levels[0].hits.filter(h => h.kind === 'label' && h.objects.length === 1
    && doc.objects[h.objects[0]].kind === 'net');
  expect(labels).toHaveLength(2);
  expect(labels.every(h => h.id)).toBe(true);
  expect(labels[0].id).not.toBe(labels[1].id);
  const text = h => page.locator(`#canvas g[data-id=${JSON.stringify(h.id)}] text`).first();
  for (const background of ['light', 'dark']) {
    await page.evaluate(b => window.viewer.command(`background-${b}`), background);
    for (const label of labels) {
      await page.evaluate(async object => (await import('./selection.js')).select(object, 'drawing'), label.objects[0]);
      await expect(text(label)).toHaveCSS('fill', 'rgb(232, 89, 12)');
      for (const other of labels.filter(h => h !== label)) await expect(text(other)).not.toHaveCSS('fill', 'rgb(232, 89, 12)');
      await page.keyboard.press('Escape');
      await expect(text(label)).not.toHaveCSS('fill', 'rgb(232, 89, 12)');
    }
  }
});

test("the web core supplies semantic lines and the actual parent symbol", async ({ page }) => {
  await start(page);
  await opened(page, () => page.locator('#file-input').setInputFiles({
    name: 'symbol-inspector.sp', mimeType: 'text/plain',
    buffer: fs.readFileSync(path.join(root, 'tests/viewer/inputs/symbol-inspector.sp')),
  }));
  await page.locator('#tab-netlist').click();
  await page.locator('#rnl-only').check();
  await page.locator('#semantics-only').check();
  expect(await page.locator('#source .file:not([hidden]) .ln').evaluateAll(es => es.map(e => Number(e.dataset.line)))).toEqual([14, 33]);
  await page.evaluate(async () => {
    const index = window.viewer.doc.objects.findIndex(o => o.kind === 'instance' && o.name === 'Xparent');
    await (await import('./subcircuits.js')).descend(index);
  });
  await page.locator('#tab-symbol').click();
  await expect(page.locator('.symbol-bounds')).toHaveText('Box = [-4, -2, 4, 2]');
  await expect(page.locator('.symbol-definition')).toContainText('width=8');
  await expect(page.locator('.symbol-source-lines')).toHaveText('Lines 23–28');
  await page.locator('#symbol-pins').uncheck();
  await expect(page.locator('.symbol-pin-marks')).toBeHidden();
});

test("the comment files of a netlist are found among the files given, by what the core finds they include", async ({ page }) => {
  await start(page);
  const comment = (name) => ({ name, mimeType: "text/plain", buffer: Buffer.from(`* comments for amp.sp\n.include "amp.sp"\n`) });
  // in the Library: two that include it, one of another netlist's name, one that includes another file, one in capitals
  await page.locator("#include-input").setInputFiles([
    comment("amp.sp.comment.rnl"), comment("amp.sp.agent.comment.rnl"), comment("other.sp.comment.rnl"), comment("AMP.SP.comment.rnl"),
    { name: "amp.sp.wrong.comment.rnl", mimeType: "text/plain", buffer: Buffer.from(`* c\n.include "other.sp"\n`) },
  ]);
  await expect(page.getByRole("button", { name: "Exclude amp.sp.comment.rnl", exact: true })).toBeVisible();
  const changed = page.evaluate(() => new Promise((resolve) => window.addEventListener("comment-files-changed", resolve, { once: true })));
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "amp.sp", mimeType: "text/plain", buffer: Buffer.from("* amp\nR1 a 0 1k\n.end\n") }));
  await changed;
  expect(await page.evaluate(async () => (await import("./comment-files.js")).commentFiles())).toEqual({
    role: "netlist", netlist: { path: "/amp.sp", name: "amp.sp" }, more: false,
    files: [
      { path: "/amp.sp.comment.rnl", name: "amp.sp.comment.rnl", label: null },
      { path: "/amp.sp.agent.comment.rnl", name: "amp.sp.agent.comment.rnl", label: "agent" },
    ],
  });
  // the bar opens one of them, from the Library, and the comment file leads back to its netlist
  const bar = page.locator("#comment-bar");
  await expect(bar).toContainText("Comment files about this file:");
  await opened(page, () => bar.getByRole("button", { name: "amp.sp.comment.rnl", exact: true }).click());
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].name)).toBe("amp.sp.comment.rnl");
  await expect(bar).toContainText("Comments on amp.sp.");
  await opened(page, () => bar.getByRole("button", { name: "Open amp.sp" }).click());
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].name)).toBe("amp.sp");
});

test("a first comment makes the netlist's comment file among the files given, shows it, and leaves it not saved", async ({ page }) => {
  await start(page);
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "amp.sp", mimeType: "text/plain", buffer: Buffer.from("* amp\nR1 a 0 1k\n.end\n") }));
  const target = () => page.evaluate(async () => (await import("./comment-files.js")).commentTarget());
  await expect.poll(target).toMatchObject({ kind: "comment-file", path: "/amp.sp.comment.rnl", exists: false });
  const writing = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", anchor: "#R1", text: "Why 1k?", by: "reviewer" }, person: true,
  }));
  const chooser = page.getByRole("dialog", { name: "Where New Comments Go" });
  await expect(chooser.getByRole("option").first()).toHaveText("New comment file amp.sp.comment.rnl");
  await chooser.getByRole("button", { name: "Choose" }).click();
  const done = await writing;
  expect(await page.evaluate(() => window.viewer.doc.files[0].name)).toBe("amp.sp.comment.rnl");
  await expect.poll(() => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).map((c) => c.text))).toEqual(["Why 1k?"]);
  // the page's copy holds it, not saved, for File › Download File; the netlist is unchanged
  expect((await page.evaluate(() => window.viewer.edits)).unsaved).toEqual([done.path]);
});

const upload = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });

async function openMain(page, value, sidecar) {
  const files = [upload("main.sp", `* Title\nR1 a 0 ${value}\n.end\n`)];
  if (sidecar) files.push(upload("main.sp.comment.rnl", sidecar));
  await opened(page, () => page.locator("#file-input").setInputFiles(files));
  await page.evaluate(async () => (await import("./comment-files.js")).refreshCommentFiles());
}

const targetForMain = (page) => page.evaluate(async () => (await import("./comment-files.js")).commentTarget());

async function postAndDownload(page, text, direct = false) {
  const writing = page.evaluate(async (text) => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", anchor: "#R1", text }, person: true,
  }), text);
  const chooser = page.getByRole("dialog", { name: "Where New Comments Go" });
  await expect(chooser.getByRole("option").first()).toHaveText("New comment file main.sp.comment.rnl");
  if (direct) await chooser.getByRole("option", { name: "This netlist, main.sp" }).click();
  await chooser.getByRole("button", { name: "Choose" }).click();
  expect(await writing).toBeTruthy();
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe(direct ? "main.sp" : "main.sp.comment.rnl");
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  return fs.readFileSync(await download.path(), "utf8");
}

test("same-name uploads keep sidecars and downloads with their own netlist on A to B to A", async ({ page }) => {
  await start(page);
  await openMain(page, "1k");
  await page.evaluate(async () => { window.firstNetlist = (await import("./open.js")).currentSource(); });
  const a = await postAndDownload(page, "A-only");
  expect(a).toContain("A-only");
  await openMain(page, "99k");
  expect(await targetForMain(page)).toMatchObject({ kind: "comment-file", exists: false });
  const b = await postAndDownload(page, "B-only");
  expect(b).toContain("B-only");
  expect(b).not.toContain("A-only");
  const texts = () => page.evaluate(() => window.viewer.doc.files.map((f) => f.text));
  expect((await texts())[1]).toContain("99k");
  const bar = page.locator("#comment-bar");
  await opened(page, () => bar.getByRole("button", { name: "Open main.sp" }).click());
  expect((await texts())[0]).toContain("99k");
  await opened(page, () => bar.getByRole("button", { name: "Open Comment File" }).click());
  expect((await texts())[0]).toBe(b);
  await opened(page, () => page.evaluate(async () => (await import("./open.js")).openChosen(window.firstNetlist)));
  expect((await texts())[0]).toContain("1k");
  await opened(page, () => bar.getByRole("button", { name: "Open Comment File" }).click());
  expect((await texts())[0]).toBe(a);
  expect((await texts())[1]).toContain("1k");
  await openMain(page, "99k", b);
  await opened(page, () => bar.getByRole("button", { name: "Open Comment File" }).click());
  expect((await texts())[0]).toBe(b);
  expect((await texts())[1]).toContain("99k");
});

test("same-name uploads ask again after choosing to comment directly in a netlist", async ({ page }) => {
  await start(page);
  await openMain(page, "1k");
  expect(await postAndDownload(page, "A-only", true)).toContain("A-only");
  await openMain(page, "99k");
  expect(await targetForMain(page)).toMatchObject({ kind: "comment-file", exists: false });
  expect(await postAndDownload(page, "B-only")).not.toContain("A-only");
});

test("same-name uploads do not inherit sidecar formats or a separately included review", async ({ page }) => {
  await start(page);
  const path = "/main.sp.comment.rnl";
  await page.locator("#include-input").setInputFiles(upload(path.slice(1), '* Review\n.include "main.sp"\n'));
  await expect(page.getByRole("button", { name: "Exclude main.sp.comment.rnl", exact: true })).toBeVisible();
  await openMain(page, "1k");
  expect(await targetForMain(page)).toMatchObject({ kind: "comment-file", exists: true });
  const format = () => page.evaluate(async (path) => {
    const { currentSource } = await import("./open.js");
    return (await import("./formats.js")).fileFormats(currentSource())[path];
  }, path);
  expect(await format()).toBe("spice");
  await page.evaluate(async (path) => (await import("./formats.js")).chooseFormat(path, "spectre"), path);
  expect(await format()).toBe("spectre");
  await openMain(page, "99k");
  expect(await targetForMain(page)).toMatchObject({ kind: "comment-file", exists: false });
  expect(await format()).toBeUndefined();
});

test("a sidecar that no longer includes the selected netlist receives no comment", async ({ page }) => {
  await start(page);
  await openMain(page, "1k", '* Review\n.include "main.sp"\n');
  expect(await targetForMain(page)).toMatchObject({ kind: "comment-file", exists: true });
  const result = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    const files = currentSource().files;
    files.set("/main.sp.comment.rnl", () => new File(['* Changed\n.include "other.sp"\n'], "main.sp.comment.rnl"));
    files.set("/other.sp", () => new File(["* Other\nR1 a 0 99k\n.end\n"], "other.sp"));
    return (await import("./comment-files.js")).writeComment({ op: { op: "add-comment", text: "Wrong target" } });
  });
  expect(result).toBeNull();
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).not.toContain("Wrong target");
});

test("downloading after a subcircuit comment saves the comment file and keeps the subcircuit shown", async ({ page }) => {
  await start(page);
  const buffer = Buffer.from('* Review\n.subckt stage a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n.end\n');
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "amp.sp", mimeType: "text/plain", buffer }));
  await expect(page.locator("#level-name")).toHaveText("stage");
  await page.evaluate(() => {
    window.viewer.command("panel-hide");
    window.viewer.command("comment-selection");
  });
  const card = page.locator("#comment-float");
  const words = card.getByRole("textbox", { name: "Add a comment…" });
  await words.fill("Check this stage");
  await words.press("Control+Enter");
  await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  await expect(card.locator(".comment-text")).toHaveText("Check this stage");
  await expect(page.locator("#level-name")).toHaveText("stage");
  expect(await page.evaluate(async () => window.viewer.doc.files[(await import("./text.js")).fileShown].name)).toBe("amp.sp.comment.rnl");
  const reply = card.locator(".comment-reply-box textarea");
  await expect(reply).toBeFocused();
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe("amp.sp.comment.rnl");
  expect(fs.readFileSync(await download.path(), "utf8")).toMatch(/scope="stage".*text="Check this stage"/);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await expect(page.locator("#level-name")).toHaveText("stage");
  // The same shortcut on macOS saves the file, without posting the reply or taking its focus.
  await expect(reply).toBeFocused();
  await page.keyboard.type("Still drafting");
  const [again] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Meta+s")]);
  expect(again.suggestedFilename()).toBe("amp.sp.comment.rnl");
  expect(fs.readFileSync(await again.path(), "utf8")).toBe(fs.readFileSync(await download.path(), "utf8"));
  await expect(reply).toHaveValue("Still drafting");
  await expect(reply).toBeFocused();
});

test("a clipboard comment has one target and posts without a target chooser", async ({ page }) => {
  await start(page);
  await pasteText(page, "* Clipboard\nR1 a 0 1k\n.end\n");
  await page.evaluate(() => {
    window.viewer.command("panel-hide");
    window.viewer.command("comment-selection");
  });
  const card = page.locator("#comment-float");
  await expect(card.locator(".comment-target-label")).toHaveText("Into clipboard.sp");
  await expect(card.getByRole("button", { name: "Change…" })).toHaveCount(0);
  const words = card.getByRole("textbox", { name: "Add a comment…" });
  await words.fill("Review the clipboard");
  await words.press("Control+Enter");
  await expect(card.locator(".comment-text")).toHaveText("Review the clipboard");
  await expect(page.getByRole("dialog", { name: "Where New Comments Go" })).toBeHidden();
});

test("an agent's comment with marks in the level's coordinates: the core makes them offsets from the anchor, and refuses what it cannot move", async ({ page }) => {
  await start(page);
  const amp = `* amp
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
* @RNL { #R1 @PLACE(4, 2) }
.end
`;
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "amp.sp", mimeType: "text/plain", buffer: Buffer.from(amp) }));
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget())).toMatchObject({ kind: "comment-file", path: "/amp.sp.comment.rnl", exists: false });
  const run = (args) => page.evaluate((a) => window.rnlViewer.run("comment-selection", a), args);
  const written = await run({ text: "Too close", anchor: "#R1", by: "agent", marks: ["@RECTANGLE {(2, 0) (6, 4)}", "(4, 5) @TEXT(\"here\")"] });
  expect(written).toMatchObject({ ok: true, result: { path: "amp.sp.comment.rnl" } });
  await expect(page.getByRole("dialog", { name: "Where New Comments Go" })).toBeHidden();
  const comment = await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].comments.find((c) => c.text === "Too close"));
  expect(comment).toMatchObject({ anchor: "#R1", by: "agent", origin: [4, 2] });
  expect(comment.marks.map((mk) => [mk.kind, mk.points])).toEqual([["RECTANGLE", [[-2, -2], [2, 2]]], ["TEXT", [[0, 3]]]]);
  // a statement that is no mark, a point that is not two numbers, an anchor not found: refused, nothing written
  for (const [anchor, mark] of [["#R1", "@PLACE {(0, 0) (1, 1)}"], ["#R1", "@LINE {(4, $Y) (6, 4)}"], ["#R9", "@LINE {(0, 0) (1, 1)}"]]) {
    const refused = await run({ text: "No", anchor, marks: [mark] });
    expect(refused, mark).toMatchObject({ ok: false });
    expect(refused.message, mark).toMatch(/RNL\d{4}/);
  }
  expect(await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].comments.filter((c) => c.text === "No"))).toEqual([]);
});

test("a netlist opened by its address looks for no comment file on the server", async ({ page }) => {
  const asked = [];
  page.on("request", (request) => { if (/comment\.rnl/i.test(request.url())) asked.push(request.url()); });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await shown(page);
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentFiles().role)).toBe("netlist");
  expect((await page.evaluate(async () => (await import("./comment-files.js")).commentFiles())).files).toEqual([]);
  expect(asked).toEqual([]);
});

test("Auto Include resolves indexed library subcircuits, warns on conflicts and reloads the library", async ({ page }) => {
  await start(page);
  const cell = ".subckt cell p n\nR1 p n 1k\n.ends\n";
  await page.locator("#include-input").setInputFiles({ name: "cell.inc", mimeType: "text/plain", buffer: Buffer.from(cell) });
  await expect(page.getByRole("button", { name: "Exclude cell.inc", exact: true })).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "top.netlist", mimeType: "text/plain", buffer: Buffer.from("* top\nX1 a 0 cell\n.end\n") });
  await shown(page);
  await page.locator("#tab-netlist").click();
  await expect(page.locator("#auto-include")).toBeChecked();
  const imported = await page.evaluate(() => window.viewer.doc);
  expect(imported.files).toHaveLength(2);
  expect(imported.files[0].text).toBe("* top\nX1 a 0 cell\n.end\n");
  expect(imported.diagnostics.some((d) => d.severity === "hint" && d.message.startsWith("subcircuit cell was added from") && d.message.endsWith("cell.inc by Auto Include"))).toBe(true);
  const conflict = await opened(page, () => page.locator("#include-input").setInputFiles({ name: "duplicate.inc", mimeType: "text/plain", buffer: Buffer.from(cell) }));
  expect(conflict.files).toHaveLength(1);
  expect(conflict.diagnostics.some((d) => d.message.includes("times in the Library"))).toBe(true);
  expect(conflict.levels[0].children[0].candidates.map((c) => c.line)).toEqual([1, 1]);
  await opened(page, () => page.getByRole("button", { name: "Exclude duplicate.inc", exact: true }).click());
  const reloaded = await opened(page, () => page.evaluate(() => window.viewer.command("reload-library")));
  expect(reloaded.files).toHaveLength(2);
  const replacement = cell.replace("cell", "replacement");
  const replaced = await opened(page, () => page.locator("#include-input").setInputFiles({ name: "cell.inc", mimeType: "text/plain", buffer: Buffer.from(replacement) }));
  expect(replaced.files).toHaveLength(1);
  const refreshed = await opened(page, () => page.locator("#file-input").setInputFiles({ name: "fresh.sp", mimeType: "text/plain", buffer: Buffer.from("* fresh\nX2 a 0 replacement\n.end\n") }));
  expect(refreshed.files).toHaveLength(2);
  await page.locator("#tab-netlist").click();
  const disabled = await opened(page, () => page.locator("#auto-include").uncheck());
  expect(disabled.files).toHaveLength(1);
});

test("an instance whose subcircuit the Library defines twice asks which definition to enter, and opens that file as a view of its own", async ({ page }) => {
  await start(page);
  // (the first line of a file opened on its own is its title)
  const define = (resistance) => `* library\n.subckt cell p n wn=1u\nR1 p n ${resistance}\n.ends\n`;
  await page.locator("#include-input").setInputFiles([
    { name: "cell_a.inc", mimeType: "text/plain", buffer: Buffer.from(define("1k")) },
    { name: "cell_b.inc", mimeType: "text/plain", buffer: Buffer.from(define("2k")) },
  ]);
  await expect(page.getByRole("button", { name: "Exclude cell_b.inc", exact: true })).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "top.netlist", mimeType: "text/plain", buffer: Buffer.from("* top\nX1 a 0 cell wn=3u\n.end\n") });
  const top = await shown(page);
  expect(top.levels[0].children[0].level).toBeNull();
  expect(top.levels[0].children[0].candidates).toHaveLength(2);
  const choose = async () => {
    await page.evaluate(async () => {
      const o = window.viewer.doc.objects.findIndex((x) => x.kind === "instance" && x.name === "X1");
      (await import("./selection.js")).select(o, "list", { usage: false });
    });
    await page.keyboard.press("e");
    const dialog = page.locator("dialog.dialog");
    await expect(dialog.locator(".dialog-title")).toHaveText("Choose a definition of cell");
    return dialog;
  };
  const dialog = await choose();
  await expect(dialog.locator(".dialog-option")).toHaveText(["/cell_a.inc:2", "/cell_b.inc:2"]);
  // Escape opens nothing
  await page.keyboard.press("Escape");
  // (a dialog is closed only when its close event comes, after the key: until then the page's keys wait)
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(() => window.viewer.doc.path)).toMatch(/top\.netlist$/);
  // the second definition, as a view of its own file, at its subcircuit
  await page.evaluate(() => { window.seen = new WeakSet([window.viewer.doc]); });
  await page.keyboard.press("e");
  await expect(dialog.locator(".dialog-title")).toHaveText("Choose a definition of cell");
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  const entered = await shown(page);
  expect(entered.path).toMatch(/cell_b\.inc$/);
  await expect(page.locator("#level-name")).toHaveText("cell");
  await expect(page.locator("#source")).toContainText("R1 p n 2k");
  // with the parameters the instance wrote, as its own
  await expect(page.locator("#params-bar .param")).toHaveText(["wn = 3ufrom X1"]);
  // the instance selected in the netlist is no selection of this document
  await expect(page.locator("#selection")).toHaveText("");
  // back to the netlist, which is as it was: entering asks again
  await page.evaluate(() => { window.seen = new WeakSet([window.viewer.doc]); });
  await page.evaluate(() => window.viewer.command("ascend"));
  const again = await shown(page);
  expect(again.path).toMatch(/top\.netlist$/);
  expect(again.levels[0].children[0].candidates).toHaveLength(2);
  await choose();
  await page.keyboard.press("Escape");
});

test("the parameters of a subcircuit entered through an instance are built again with the values written, by the real core", async ({ page }) => {
  await start(page);
  await page.locator("#file-input").setInputFiles({ name: "top.netlist", mimeType: "text/plain", buffer: Buffer.from("* top\n.subckt amp a b wn=1u l=0.18u\nR1 a b 1k\n.ends\nX1 in out AMP wn=2u\n.end\n") });
  await shown(page);
  await expect(page.locator("#params-bar")).toBeHidden();
  await page.evaluate(async () => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === "instance" && x.name === "X1");
    (await import("./selection.js")).select(o, "list", { usage: false });
  });
  await page.evaluate(() => document.activeElement?.blur());
  await page.keyboard.press("e");
  const params = page.locator("#params-bar .param");
  await expect(params).toHaveText(["wn = 2ufrom X1", "l = 0.18udefault"]);
  await page.locator("#params-bar .params-edit").click();
  const dialog = page.locator("dialog.dialog");
  await dialog.locator(".params-table tbody tr").nth(1).locator("input").fill("0.25u");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(params).toHaveText(["wn = 2ufrom X1", "l = 0.25uchanged"]);
  await expect(page.locator("#level-name")).toHaveText("amp");
  // the numbers the core evaluated are in the Document, and the netlist's text is as it was
  expect(await page.evaluate(() => window.viewer.doc.levels.find((l) => l.title === "amp").params.map((p) => [p.name, p.value, p.number, p.from]))).toEqual([["wn", "2u", 2e-6, "bound"], ["l", "0.25u", 2.5e-7, "bound"]]);
  await expect(page.locator("#source")).toContainText(".subckt amp a b wn=1u l=0.18u");
  // an expression is the core's to evaluate; one it cannot is kept as written, with a question mark
  await page.locator("#params-bar .params-edit").click();
  await dialog.locator(".params-table tbody tr").nth(1).locator("input").fill("{2*nothing}");
  await dialog.getByRole("button", { name: "Apply" }).click();
  await expect(params.nth(1)).toHaveText("l = {2*nothing} ?changed");
});

test("a subcircuit defined in a Library file opens as a view of that file, in the context of the entry, with the parameters its instance writes", async ({ page }) => {
  await start(page);
  await page.locator("#include-input").setInputFiles([{ name: "amp.inc", mimeType: "text/plain", buffer: Buffer.from("* library\n.subckt amp a b wn=1u l=0.18u\nR1 a b 1k\n.ends\n") }]);
  await expect(page.getByRole("button", { name: "Exclude amp.inc", exact: true })).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "top.netlist", mimeType: "text/plain", buffer: Buffer.from("* top\nX1 in out AMP wn=2u\n.end\n") });
  await shown(page);
  await page.evaluate(async () => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === "instance" && x.name === "X1");
    (await import("./selection.js")).select(o, "list", { usage: false });
  });
  await page.evaluate(() => document.activeElement?.blur());
  await page.evaluate(() => { window.seen = new WeakSet([window.viewer.doc]); });
  await page.keyboard.press("e");
  const entered = await shown(page);
  expect(entered.path).toBe("/top.netlist");
  expect(entered.file).toMatch(/amp\.inc$/);
  await expect(page.locator("#level-name")).toHaveText("amp");
  await expect(page.locator("#params-bar .param")).toHaveText(["wn = 2ufrom X1", "l = 0.18udefault"]);
  // the file is built with the values bound, which changes no more than the lists of parameters
  expect(await page.evaluate(() => window.viewer.doc.levels.find((l) => l.title === "amp").params.map((p) => [p.name, p.value, p.from]))).toEqual([["wn", "2u", "bound"], ["l", "0.18u", "default"]]);
});

test("Auto Include imports the actual nested definition without pulling its testbench into the web document", async ({ page }) => {
  await start(page);
  const results = await page.evaluate(async () => {
    const { startCore } = await import('./core/client.js');
    const core = startCore();
    const files = {
      '/top.scs': 'simulator lang=spectre\nX1 (a b) cell\n// @RNL { #X1 @PLACE(0, 0) }\n',
      '/tb.scs': 'include "top.scs"\ninclude "cells/cell.scs"\nXtb (a b) cell\n// @RNL { #Xtb @PLACE(0, 0) }\n',
      '/cells/cell.scs': 'subckt cell (p n)\nR1 (p n) resistor r=1k\nends cell\n',
    };
    try {
      await core.library({ library: { reload: true }, pool: ['/tb.scs'], files });
      const results = [];
      // A pool source and an independently opened source use different namespaces.
      for (const prefix of ['', '/<pool>']) {
        const request = { entry: '/top.scs', files: {
          ...Object.fromEntries(Object.entries(files).map(([p, text]) => [prefix + p, text])),
          '/top.scs': files['/top.scs'],
        }, pool: [prefix + '/tb.scs'], library_prefix: prefix, auto_include: true, svg: true };
        results.push({ on: await core.build(request), off: await core.build({ ...request, auto_include: false }) });
      }
      return results;
    } finally { core.terminate(); }
  });
  for (const { on, off } of results) {
    expect(on.files).toHaveLength(2);
    expect(on.files.some(f => f.path.endsWith('/cell.scs'))).toBe(true);
    expect(on.files.some(f => f.path.endsWith('tb.scs'))).toBe(false);
    expect(on.objects.find(o => o.name === 'X1').opens).not.toBeNull();
    expect(on.diagnostics.filter(d => d.severity === 'error')).toEqual([]);
    expect(on.diagnostics.some(d => d.message.includes('cells/cell.scs') && d.message.includes('by Auto Include'))).toBe(true);
    expect(off.files).toHaveLength(1);
    expect(off.objects.find(o => o.name === 'X1').opens).toBeNull();
  }
});

test("visit keys separate same-path collections and unit bindings without changing disk identity", async ({ page }) => {
  await start(page);
  const checks = await page.evaluate(async () => {
    const { fileView, sameSource, sameEntry } = await import("./visit-source.js");
    const library = { root: "/lib", name: "rnl.lib.json" };
    const a = { path: "/lib/main.sp", files: new Map(), unit: { library, id: "a" } };
    const view = fileView(a, "extra.inc");
    return {
      disk: sameSource({ path: "D:\\Lib\\Top.sp" }, { path: "d:/lib/top.sp" }),
      copied: sameSource(a, { ...a, files: new Map() }),
      otherUnit: sameEntry(view, { ...a, unit: { library, id: "b" } }),
      otherManifest: sameSource(a, { ...a, unit: { library: { ...library, name: "other.rnl.lib.json" }, id: "a" } }),
      sameView: sameSource(view, fileView({ ...a }, "extra.inc")),
      sameEntry: sameEntry(view, a),
      otherView: sameSource(view, a),
    };
  });
  expect(checks).toEqual({ disk: true, copied: false, otherUnit: false, otherManifest: false,
    sameView: true, sameEntry: true, otherView: false });
});

test("New Window groups readers within the visit and keeps same-path Library rows separate", async ({ page }) => {
  await start(page);
  const result = await page.evaluate(async () => {
    const { packWindowSession, unpackWindowSession } = await import("./shells/web.js");
    const { fileView, sameEntry, workspaceId } = await import("./visit-source.js");
    const path = "/main.sp";
    const item = (text) => {
      const read = () => new File([text], "main.sp");
      return { path, name: "main.sp", read, source: { path, files: new Map([[path, read]]) } };
    };
    const a = item("A"), b = item("B");
    const entry = fileView(b.source, "part.inc");
    const packed = await packWindowSession({ entry, pool: [a, b], path: [{ entry: a.source }, { entry: b.source }] },
      { path, files: [{ path, text: "B applied" }] });
    const child = unpackWindowSession(JSON.parse(JSON.stringify(packed)));
    return {
      texts: await Promise.all(child.pool.map(async (row) => (await row.read()).text())),
      route: await Promise.all(child.path.map(({ entry }) => entry.read(path))),
      entries: child.path.map((step) => sameEntry(child.entry, step.entry)),
      owners: child.pool.map(({ source }) => workspaceId(source) === workspaceId(child.entry)),
    };
  });
  expect(result).toEqual({ texts: ["A", "B applied"], route: ["A", "B applied"], entries: [false, true], owners: [false, true] });
});

test("New Window hands local files, applied text, visit history and Library to a new tab", async ({ page }, info) => {
  await start(page);
  await page.evaluate(async () => {
    await (await import("./pool.js")).toggleIncludeStd(false);
    // A later preference change in another window must not change this visit.
    await (await import("./util.js")).save("include-std", true);
  });
  const top = '* local top\n.include "part.inc"\nX1 a 0 part\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n';
  const part = '* part\n.subckt part p q\nR1 p q 1k\n.ends\n* @RNL(scope="part") { #R1 @PLACE(0, 0) }\n';
  await page.locator("#file-input").setInputFiles({ name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(top) });
  await shown(page);
  await opened(page, () => page.locator("#include-input").setInputFiles({ name: "part.inc", mimeType: "text/plain", buffer: Buffer.from(part) }));
  await page.locator("#tab-netlist").click();
  await page.evaluate(async () => {
    const { select } = await import('./selection.js');
    select(window.viewer.doc.objects.findIndex((o) => o.name === 'X1'), 'drawing');
  });
  await page.locator('#canvas').focus();
  await opened(page, () => page.keyboard.press("e"));
  await expect(page.locator("#level-name")).toHaveText("part");
  await page.keyboard.press("Control+q");
  await page.locator("#source textarea:visible").fill(part.replaceAll("R1", "R7"));
  await opened(page, () => page.keyboard.press("Control+Enter"));
  await page.evaluate(async () => {
    const { select } = await import('./selection.js');
    select(window.viewer.doc.objects.findIndex((o) => o.name === 'R7'), 'drawing');
    (await import('./background.js')).setBackground('dark');
  });
  const before = await page.evaluate(() => ({ level: window.viewer.level, path: window.viewer.path, selected: window.viewer.selected }));
  // Unapplied text must stay in this tab, while its applied predecessor is handed to the child.
  await page.keyboard.press("Control+q");
  await page.locator("#source textarea:visible").fill(part.replaceAll("R1", "R8"));
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  const popup = page.waitForEvent("popup");
  await page.locator('[data-id="new-window"]').click();
  const child = await popup;
  try {
    await expect(child.locator("#level-name")).toHaveText("part");
    await expect(child.locator("#include-std")).not.toBeChecked();
    expect(await child.evaluate(async () => (await import("./util.js")).load("include-std"))).toBe(true);
    await expect.poll(() => child.evaluate(() => window.viewer.path)).toEqual(before.path);
    expect(await child.evaluate(() => window.viewer.doc.objects[window.viewer.selected].name)).toBe("R7");
    expect(await child.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("R8")))).toBe(false);
    await expect(child.locator("#pool-list .pool-row")).toHaveCount(2);
    expect(await child.evaluate(async () => (await import('./util.js')).load('background'))).toBe("dark");
    expect(await page.evaluate(() => ({ level: window.viewer.level, path: window.viewer.path, selected: window.viewer.selected }))).toEqual(before);
    if (process.env.RNL_NAV_SCREENSHOTS && info.project.name === "chromium") {
      await child.screenshot({ path: path.join(process.env.RNL_NAV_SCREENSHOTS, "web-new-tab.png") });
      fs.writeFileSync(path.join(process.env.RNL_NAV_SCREENSHOTS, "web-tabs.json"), JSON.stringify({ parent: page.url(), child: child.url(), path: before.path }, null, 2));
    }
  } finally { await child.close(); }
});

test("Shift double click opens a subcircuit in a real new tab and pop-up blocking is explained", async ({ page }, info) => {
  await start(page, "?url=samples/cases/04-hierarchy.sp");
  await shown(page);
  await page.locator("#canvas").focus();
  await page.keyboard.press("f");
  const target = await page.evaluate(async () => {
    const { view } = await import('./drawing.js');
    const { doc, level } = window.viewer;
    const hit = doc.levels[level].hits.find((h) => h.kind === 'box' && h.objects.some((o) => doc.objects[o].name === 'X2'));
    const [a, b] = hit.points;
    const canvas = document.getElementById('canvas'), rect = canvas.getBoundingClientRect();
    return { x: rect.left + ((a[0] + b[0]) / 2 - view.x) * view.k, y: rect.top + ((a[1] + b[1]) / 2 - view.y) * view.k };
  });
  const before = await page.evaluate(() => ({ path: window.viewer.path, selected: window.viewer.selected }));
  const popup = page.waitForEvent("popup");
  await page.keyboard.down("Shift");
  await page.mouse.dblclick(target.x, target.y);
  await page.keyboard.up("Shift");
  const child = await popup;
  try {
    await expect(child.locator("#level-name")).toHaveText("amp");
    expect(await page.evaluate(() => ({ path: window.viewer.path, selected: window.viewer.selected }))).toEqual(before);
    if (process.env.RNL_NAV_SCREENSHOTS && info.project.name === "chromium") await child.screenshot({ path: path.join(process.env.RNL_NAV_SCREENSHOTS, "shift-double-click-new-window.png") });
  } finally { await child.close(); }
  await page.evaluate(() => { window.open = () => null; });
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('[data-id="new-window"]').click();
  await expect(page.locator("dialog.dialog")).toContainText("The browser blocked the new viewer tab");
});

const visitFiles = {
  'visit-top.sp': '* top\n.include "cell.inc"\n.include "leaf.inc"\nXcell a 0 cell\n* @RNL { #Xcell @PLACE(0, 0) }\n.end\n',
  'cell.inc': '* cell\n.subckt cell p n\nXleaf p n leaf\n* @RNL { #Xleaf @PLACE(0, 0) }\n.ends\n',
  'leaf.inc': '* leaf\n.subckt leaf p n\nRleaf p n 1k\n* @RNL { #Rleaf @PLACE(0, 0) }\n.ends\n',
};
const descendNamed = (page, name) => page.evaluate(async name => {
  const o = window.viewer.doc.objects.findIndex(o => o.kind === 'instance' && o.name === name);
  await (await import('./subcircuits.js')).descend(o);
}, name);
const visitTitles = page => page.locator('#level-path .crumb').evaluateAll(es => es.map(e => e.querySelector('.name, #level-name')?.textContent));

// (the text of a file not read names no objects: its spans are in that file's reading, so a click in it opens nothing)
for (const method of ['descend', 'tree', 'index']) {
  test(`cross-file ${method} reads that file in the context of the entry, adds nothing to Files and starts the correct history`, async ({page}) => {
    await page.addInitScript(() => localStorage.setItem('auto-include', 'false'));
    await start(page);
    await opened(page, () => page.locator('#file-input').setInputFiles(Object.entries(visitFiles).map(([name,text]) =>
      ({name,mimeType:'text/plain',buffer:Buffer.from(text)}))));
    await expect(page.locator('#pool-list .pool-row')).toHaveCount(1);
    await page.evaluate(() => window.viewer.command('zoom-in'));
    const view = await page.locator('#canvas > svg').getAttribute('viewBox');
    const child = await opened(page, async () => {
      if (method === 'descend') return descendNamed(page, 'Xcell');
      await page.locator('#tab-hierarchy').click();
      return page.locator(method === 'tree' ? '.tree-row[data-path="0/0"]' : '.index-row').filter({hasText:/cell/}).first().click();
    });
    // the entry stays, and the file read is cell.inc: the other files are the entry's, and leaf in leaf.inc
    expect(child.path).toBe('/visit-top.sp');
    expect(child.file).toBe('cell.inc');
    expect(child.files.map(f => f.name)).toEqual(['visit-top.sp', 'cell.inc', 'leaf.inc']);
    expect(child.objects.find(o => o.name === 'Xleaf').opens).toBeNull();
    expect(child.levels.map(l => l.title)).toEqual(['cell']);
    await expect(page.locator('#netlist-file')).toHaveText(/cell\.inc$/);
    await expect(page.locator('#pool-list .pool-row')).toHaveCount(1);
    expect(await visitTitles(page)).toEqual(['visit-top.sp', 'cell']);
    await expect(page.locator('#auto-include')).not.toBeChecked();
    await expect(page.locator('#up')).toBeVisible();
    if (method !== 'descend') {
      await expect(page.locator('#level-path .crumb.current .via')).toHaveCount(0);
      await opened(page, () => page.locator('#up').click());
      expect(await visitTitles(page)).toEqual(['visit-top.sp']);
      expect(await page.evaluate(() => window.viewer.selected)).toBeNull();
      return;
    }
    // on down into the third file, and back up the path to the entry, with its view and the instance left through
    await opened(page, () => descendNamed(page, 'Xleaf'));
    expect(await visitTitles(page)).toEqual(['visit-top.sp','cell','leaf']);
    expect(await page.evaluate(() => window.viewer.doc.file)).toBe('leaf.inc');
    await expect(page.locator('#pool-list .pool-row')).toHaveCount(1);
    await opened(page, () => page.locator('#level-path .crumb[data-depth="0"]').click());
    expect(await visitTitles(page)).toEqual(['visit-top.sp']);
    expect(await page.locator('#canvas > svg').getAttribute('viewBox')).toBe(view);
    expect(await page.evaluate(() => window.viewer.doc.objects[window.viewer.selected].name)).toBe('Xcell');
    await opened(page, () => descendNamed(page, 'Xcell'));
    await opened(page, () => page.locator('#up').click());
    expect(await visitTitles(page)).toEqual(['visit-top.sp']);
  });
}

test('in-netlist include link locates included source without rebuilding while Library include open keeps cross-file visit history', async ({page}) => {
  await page.addInitScript(() => localStorage.setItem('auto-include', 'false'));
  await start(page);
  await opened(page, () => page.locator('#file-input').setInputFiles(Object.entries(visitFiles).map(([name,text]) =>
    ({name,mimeType:'text/plain',buffer:Buffer.from(text)}))));
  await page.locator('#tab-netlist').click();
  await page.locator('#source .file:not([hidden]) .include-link').filter({hasText:'cell.inc'}).click();
  expect(await page.evaluate(() => window.viewer.doc.file)).toBe('visit-top.sp');
  await expect(page.locator('#netlist-file')).toHaveText(/cell\.inc$/);
  await expect(page.locator('#source .file:not([hidden]) .ln .code').nth(1)).toContainText('.subckt cell');
  await expect(page.locator('#up')).toBeHidden();
  await expect(page.locator('#source-context')).toBeVisible();
  await expect(page.locator('#source-context button.source-crumb')).toHaveText([/visit-top\.sp$/]);
  await page.locator('#source-context button.source-crumb').first().click();
  await expect(page.locator('#netlist-file')).toHaveText(/visit-top\.sp$/);
  await expect(page.locator('#source-context')).toBeHidden();

  // Explicit Library include open still opens cell.inc in the entry's context with #up history.
  await page.locator('#tab-files').click();
  const child = await opened(page, () => page.locator('.lib-group[data-group="files"] .pool-include')
    .getByRole('button', { name: 'Open cell.inc', exact: true }).click());
  expect(child.path).toBe('/visit-top.sp');
  expect(child.file).toBe('cell.inc');
  expect(child.levels.map(l => l.title)).toEqual(['cell']);
  await expect(page.locator('#up')).toBeVisible();
  await opened(page, () => page.locator('#up').click());
  expect(await visitTitles(page)).toEqual(['visit-top.sp']);
});

test('a URL descent transfers the view of the file and the visit history to a new window', async ({page, context}) => {
  await page.addInitScript(() => localStorage.setItem('auto-include', 'false'));
  await context.route('**/visits/*', route => route.fulfill({contentType:'text/plain', body:visitFiles[new URL(route.request().url()).pathname.split('/').pop()] || ''}));
  await start(page, '?url=visits/visit-top.sp');
  await shown(page);
  await page.evaluate(async () => (await import('./selection.js')).select(window.viewer.doc.objects.findIndex(o => o.name === 'Xcell'), 'drawing'));
  const popup = page.waitForEvent('popup');
  await page.keyboard.press('Shift+e');
  const child = await popup;
  try {
    await expect(child.locator('#level-name')).toHaveText('cell');
    const doc = await shown(child);
    expect(doc.path).toBe('/visits/visit-top.sp');
    expect(doc.file).toBe('cell.inc');
    expect(doc.files).toHaveLength(3);
    expect(doc.objects.find(o => o.name === 'Xleaf').opens).toBeNull();
    expect(await visitTitles(child)).toEqual(['visit-top.sp','cell']);
    await opened(child, () => child.locator('#up').click());
    expect(await visitTitles(child)).toEqual(['visit-top.sp']);
    expect(await child.evaluate(() => window.viewer.doc.file)).toBe('visit-top.sp');
    await opened(child, () => descendNamed(child, 'Xcell'));
    await opened(child, () => child.evaluate(() => window.viewer.command('reload')));
    expect(await visitTitles(child)).toEqual(['visit-top.sp','cell']);
    expect(await child.evaluate(() => window.viewer.doc.file)).toBe('cell.inc');
    expect(await visitTitles(page)).toEqual(['visit-top.sp']);
  } finally { await child.close(); }
});

test('a transferred URL snapshot can open a child after the server becomes unavailable', async ({page,context}) => {
  const host=await server({'/top.sp':visitFiles['visit-top.sp'],'/cell.inc':visitFiles['cell.inc'],'/leaf.inc':visitFiles['leaf.inc']});
  await start(page, '?url='+encodeURIComponent(host+'/top.sp')); await shown(page);
  const popup=page.waitForEvent('popup');
  await page.evaluate(()=>window.viewer.command('new-window'));
  const child=await popup;
  try {
    await shown(child);
    await context.route(host+'/**',route=>route.abort());
    const d=await opened(child,()=>descendNamed(child,'Xcell'));
    expect(d.path).toBe('/top.sp');
    expect(d.file).toBe('cell.inc');
    expect(d.levels.some(l=>l.title==='cell')).toBe(true);
    expect(await visitTitles(child)).toEqual(['top.sp','cell']);
  } finally {await child.close();}
});

test('canceling a dirty cross-file descent preserves the entry and visit history', async ({page}) => {
  await start(page);
  await opened(page, () => page.locator('#file-input').setInputFiles(Object.entries(visitFiles).map(([name,text]) =>
    ({name,mimeType:'text/plain',buffer:Buffer.from(text)}))));
  await page.locator('#tab-netlist').click();
  await page.keyboard.press('Control+q');
  await page.locator('#source textarea:visible').fill(visitFiles['visit-top.sp']+'* pending\n');
  await page.evaluate(async () => {
    const {descend}=await import('./subcircuits.js');
    window.pendingDescent=descend(window.viewer.doc.objects.findIndex(o=>o.name==='Xcell'));
  });
  await page.getByRole('button',{name:'Cancel',exact:true}).click();
  await page.evaluate(()=>window.pendingDescent);
  expect(await visitTitles(page)).toEqual(['visit-top.sp']);
  expect(await page.evaluate(()=>window.viewer.doc.path)).toBe('/visit-top.sp');
  await expect(page.locator('#pool-list .pool-row')).toHaveCount(1);
  expect(await page.locator('#source textarea:visible').inputValue()).toContain('* pending');
});

test('a file of a served netlist that redirects is read in the context of the entry', async ({page}) => {
  const host = await server({
    '/alias/top.sp':'* top\n.include "cell.inc"\nXcell a 0 cell\n.end\n',
    '/actual/cell.inc':'* cell\n.include "parts.inc"\n.subckt cell p n\nXleaf p n leaf\n.ends\n',
    '/actual/parts.inc':visitFiles['leaf.inc'],
  }, {'/alias/cell.inc':'/actual/cell.inc'});
  await start(page, `?url=${encodeURIComponent(host+'/alias/top.sp')}`);
  await shown(page);
  const child = await opened(page, () => descendNamed(page,'Xcell'));
  expect(child.path).toBe('/alias/top.sp');
  expect(child.file).toBe('cell.inc');
  expect(child.levels.map(l => l.title)).toEqual(['cell']);
  expect(child.files.find(f => f.path === 'cell.inc').text).toBe('* cell\n.include "parts.inc"\n.subckt cell p n\nXleaf p n leaf\n.ends\n');
});

test("include links show the file included in this tab and a Shift-opened tab", async ({ page }) => {
  await start(page);
  await opened(page, () => page.locator('#file-input').setInputFiles({name:'top.sp', mimeType:'text/plain',
    buffer:Buffer.from('* Top\n.include "models.inc"\nR1 a 0 1k\n.end\n')}));
  await opened(page, () => page.locator('#include-input').setInputFiles({name:'models.inc', mimeType:'text/plain',
    buffer:Buffer.from('.param bias=1.2\n.model example d\n')}));
  await page.locator('#tab-netlist').click();
  const link = page.locator('#source .file:not([hidden]) .include-link');
  const popup = page.waitForEvent('popup');
  await link.click({modifiers:['Shift']});
  const child = await popup;
  try {
    await expect(child.locator('#netlist-file')).toHaveText(/models\.inc$/);
    await expect(child.locator('#source .file:not([hidden]) .ln').first()).toContainText('.param bias=1.2');
    // the file is read in the context of the netlist that includes it
    expect(await child.evaluate(() => window.viewer.doc.name)).toBe('top.sp');
    expect(await child.evaluate(() => window.viewer.doc.file)).toMatch(/models\.inc$/);
    await expect(page.locator('#netlist-file')).toHaveText(/top\.sp$/);
    await link.click();
    await expect(page.locator('#netlist-file')).toHaveText(/models\.inc$/);
    await expect(page.locator('#source .file:not([hidden]) .ln').first()).toContainText('.param bias=1.2');
    await expect(page.locator('#up')).toBeHidden();
    await expect(page.locator('#source-context')).toBeVisible();
    await page.locator('#source-context button.source-crumb').first().click();
    await expect(page.locator('#netlist-file')).toHaveText(/top\.sp$/);
    await expect(page.locator('#source-context')).toBeHidden();
  } finally { await child.close(); }
});

for (const [kind, directive, line] of [
  ['backslash', 'include \\\n  "models.scs"', '3'],
  ['comment', 'include // explanation\n+ "models.scs"', '3'],
  ['continued comment', 'include \\\n // explanation\n+ "models.scs"', '4'],
]) test(`continued Spectre include links point at the filename on its physical line: ${kind}`, async ({page}) => {
  await start(page);
  await opened(page, () => page.locator('#file-input').setInputFiles({name:'top.scs',mimeType:'text/plain',
    buffer:Buffer.from(`simulator lang=spectre\n${directive}\n`)}));
  await opened(page, () => page.locator('#include-input').setInputFiles({name:'models.scs',mimeType:'text/plain',
    buffer:Buffer.from('parameters bias=1.2\n')}));
  await page.locator('#tab-netlist').click();
  const link = page.locator('#source .include-link');
  await expect(link).toHaveText('"models.scs"');
  await expect(link.locator('..').locator('..')).toHaveAttribute('data-line',line);
  await link.click();
  await expect(page.locator('#netlist-file')).toHaveText(/models\.scs$/);
  await expect(page.locator('#source .file:not([hidden]) .ln').first()).toContainText('parameters bias=1.2');
});

test("Shift Library opens a previous URL with its includes, and the child retains URL pool sources", async ({ page }) => {
  await start(page, "?url=samples/cases/04-hierarchy.sp");
  const expected = await shown(page);
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "other.sp", mimeType: "text/plain", buffer: Buffer.from("R1 a 0 1k\n.end\n") }));
  await page.locator("#tab-files").click();
  const before = await page.evaluate(() => ({ path: window.viewer.path, text: window.viewer.doc.files[0].text }));
  const popup = page.waitForEvent("popup");
  await page.locator("#pool-list .pool-open").filter({ hasText: "04-hierarchy.sp" }).click({ modifiers: ["Shift"] });
  const child = await popup;
  try {
    await expect(child.locator("#level-name")).toHaveText("04-hierarchy.sp");
    expect((await shown(child)).files).toEqual(expected.files);
    expect(await page.evaluate(() => ({ path: window.viewer.path, text: window.viewer.doc.files[0].text }))).toEqual(before);
    await expect(page.locator("#pane-files")).toBeVisible();
    // Switch away and reopen the inherited URL pool row: its relative include still resolves.
    await child.locator("#tab-files").click();
    await opened(child, () => child.locator("#pool-list .pool-open").filter({ hasText: /^other.sp$/ }).click());
    await opened(child, () => child.locator("#pool-list .pool-open").filter({ hasText: "04-hierarchy.sp" }).click());
    expect(await child.evaluate(() => window.viewer.doc.files)).toEqual(expected.files);
  } finally { await child.close(); }
});

// Playwright builds and serves the site when the run can include these tests (playwright.config.js)
test.skip(!process.env.RNL_WEB_URL, "the site is not built: RNL_WEB=0");

/** The site that the web server serves. */
const site = path.join(root, "apps", "web", "dist");

/** Open the web viewer with `query`, such as "?url=...", and wait until it has started. */
async function start(page, query = "") {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html${query}`);
  await expect(page.locator("#menubar")).toBeVisible();
}

/** Wait until a Document is shown that `seen` does not hold, and nothing is being read; return it. */
async function shown(page) {
  await page.waitForFunction(
    () => {
      const doc = window.viewer.doc;
      return doc && !(window.seen && window.seen.has(doc)) && !document.body.classList.contains("busy");
    },
  );
  return page.evaluate(() => window.viewer.doc);
}

/** Run `action`, which opens or reads a document, and return the Document shown after it. */
async function opened(page, action) {
  await page.evaluate(() => {
    window.seen = new WeakSet(window.viewer.doc ? [window.viewer.doc] : []);
  });
  await action();
  return shown(page);
}

/**
 * The Document that `rnl view` prints for a file, named as given, from the repository's root, with
 * its flylines and hints, as the page asks for them; with `name`, the reading of that file of the document alone, in the
 * context of its entry (`--file`), as the web viewer reads the file it shows.
 */
function rnlView(file, name) {
  const args = ["view", file, ...(name === undefined ? [] : ["--file", name]), "--flylines", "--hints", "--include-std"];
  const out = execFileSync(process.env.RNL_BIN, args, { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  return JSON.parse(out);
}

/**
 * A Document without what names its files in the workspace: the entry's path, and the paths of the
 * files missing, which keep only where they are from the entry's directory, such as ../x.inc.
 */
function unnamed(doc) {
  const names = (p) => p.replaceAll("\\", "/").split("/").filter(Boolean);
  const dir = names(doc.path).slice(0, -1);
  const fromDir = (file) => {
    const to = names(file);
    let k = 0;
    while (k < dir.length && k < to.length - 1 && to[k] === dir[k]) k += 1;
    return [...dir.slice(k).map(() => ".."), ...to.slice(k)].join("/");
  };
  return { ...doc, path: null, missing: doc.missing.map(fromDir) };
}

/**
 * The Document without the drawings of the objects that have no position, as the web viewer asks
 * the core for it (`lazy_unplaced`) and then asks for those of the rows its list shows. The
 * equality test (bindings/runtime-wasm/tests/equality.mjs) compares them with `rnl view`'s.
 */
function lazily(doc) {
  const levels = doc.levels.map((l) => ({ ...l, unplaced: l.unplaced.map(({ svg, primitives, ...u }) => u) }));
  return { ...doc, levels };
}

/**
 * A reading of one file as both sides give it: without the outline the page keeps with it, the texts it fills in of
 * the other files for the netlist pane (the reading has the text of its own file only), and the names of the core and of
 * the entry, which the page gives as the workspace names them.
 */
function asRead(doc) {
  const { outline, inputs, ...rest } = doc;
  const { core, entry, ...kept } = inputs;
  return { ...rest, files: rest.files.map((f) => (f.path === doc.file ? f : { ...f, text: "" })), inputs: kept };
}

/**
 * The same Document as `rnl view` builds for `file`, but for the paths that name the files and the drawings of the
 * objects without a position: of the page that reads the file shown alone, the same reading of that file as
 * `rnl view --file` gives, whole.
 */
function sameAsRnl(doc, file) {
  if (doc.file === undefined) return expect(unnamed(doc)).toEqual(unnamed(lazily(rnlView(file))));
  expect(unnamed(asRead(doc))).toEqual(unnamed(asRead(lazily(rnlView(file, doc.file)))));
}

/** The directories the test made, removed after it, and the servers it started, stopped after it. */
const dirs = [];
const servers = [];
test.afterEach(async () => {
  for (const dir of dirs.splice(0)) fs.rmSync(dir, { recursive: true, force: true });
  for (const s of servers.splice(0)) {
    s.closeAllConnections();
    await new Promise((resolve) => s.close(resolve));
  }
});

/**
 * A web server of the test's own on 127.0.0.1, which lets any page read what it serves (CORS): each
 * of `files` by its path, and a redirect for each path of `moved` to the path it gives. Its address.
 */
async function server(files, moved = {}) {
  const s = http.createServer((request, response) => {
    const at = decodeURIComponent(new URL(request.url, "http://host").pathname);
    response.setHeader("Access-Control-Allow-Origin", "*");
    if (at in moved) response.writeHead(302, { Location: moved[at] }).end();
    else if (at in files) response.writeHead(200, { "Content-Type": "text/plain" }).end(files[at]);
    else response.writeHead(404).end();
  });
  servers.push(s);
  await new Promise((resolve) => s.listen(0, "127.0.0.1", resolve));
  return `http://127.0.0.1:${s.address().port}`;
}

/** A new directory under `parent` with files, each a text or bytes by its path in it. */
function folder(files, parent = os.tmpdir()) {
  const dir = fs.mkdtempSync(path.join(parent, "rnl-web-"));
  dirs.push(dir);
  write(dir, files);
  return dir;
}

/** Write files into a directory, each a text or bytes by its path in it. */
function write(dir, files) {
  for (const [name, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, name)), { recursive: true });
    fs.writeFileSync(path.join(dir, name), content);
  }
}

/** What the page shows of the Document: the drawing, the text, the problems and the hierarchy. */
async function showsDocument(page, doc) {
  await expect(page).toHaveTitle(`${doc.name} - RNL Viewer`);
  // the drawing of the first level, the SVG the core wrote
  await expect(page.locator("#level-name")).toHaveText(doc.levels[0].title);
  const groups = doc.levels[0].svg.split("<g data-id=").length - 1;
  await expect(page.locator("#canvas > svg g[data-id]")).toHaveCount(groups);
  // the text: a tab for each file, and the lines of the first
  await expect(page.locator("#netlist-file")).toHaveText(doc.path);
  const lines = doc.files[0].text.replace(/\r?\n$/, "").split(/\r?\n/).length;
  await expect(page.locator("#source .file:not([hidden]) .ln")).toHaveCount(lines);
  // Core diagnostics retain their counts; viewer-only package remedies follow the relevant error.
  await expect(page.locator("#diags .diag:not(.package-hint):not(.geo)")).toHaveCount(doc.diagnostics.length + (doc.failed ? 1 : 0));
  // the hierarchy: the top level, and every subcircuit in the index
  await page.locator("#tab-hierarchy").click();
  await expect(page.locator("#tree .tree-row").first()).toContainText(doc.levels[0].title);
  // (the levels of every file, from the outline, when the page reads the file shown alone)
  const levels = doc.outline ? doc.outline.levels.filter((l) => l.circuit).length : doc.levels.length;
  await expect(page.locator("#index .index-row:not(.top)")).toHaveCount(levels - 1);
  await page.locator("#tab-netlist").click();
}

/** Netlists of the samples, by their paths under samples/; build.mjs copies cases-0.4/from-0.2 as samples/cases and equivalence-0.4 as samples/equivalence. */
const SAMPLES = ["cases/04-hierarchy.sp", "cases/01-rc-lowpass.sp", "cases/12-diagnostics.sp", "equivalence/inverter-chain.scs"];
const corpus = (file) => `tests/conformance/${file.replace(/^cases\//, "cases-0.4/from-0.2/").replace(/^equivalence\//, "equivalence-0.4/")}`;

for (const file of SAMPLES) {
  test(`?url=samples/${file} opens it as rnl view does`, async ({ page }) => {
    await start(page, `?url=samples/${file}`);
    const doc = await shown(page);
    expect(doc.path).toBe(`/samples/${file}`);
    sameAsRnl(doc, corpus(file));
    await showsDocument(page, doc);
    await page.locator("#tab-files").click();
    await expect(page.locator("#pool-list .pool-row.current")).toHaveAttribute("data-path", `/samples/${file}`);
    await expect(page.locator("#pool-list .pool-row.current")).toHaveAttribute("aria-current", "true");
    // the core builds in a Worker
    expect(page.workers().map((w) => new URL(w.url()).pathname)).toContain("/core/worker.js");
  });
}

test("a URL's include is read from its server, and the levels, files and problems are shown", async ({ page }) => {
  await start(page, "?url=samples/cases/04-hierarchy.sp");
  const doc = await shown(page);
  expect(doc.files.map((f) => f.path)).toEqual(["04-hierarchy.sp", "04-hierarchy-lib.inc"]);
  expect(doc.missing).toEqual([]);
  await page.locator("#tab-hierarchy").click();
  await expect(page.locator("#tree .tree-row")).toHaveText(["04-hierarchy.sptop", "X1amp", "X2amp", "X3rdiv"]);
  // the include's subcircuit opens, and its file is shown
  await page.locator("#index .index-row", { hasText: "rdiv" }).click();
  await expect(page.locator("#level-name")).toHaveText("rdiv");
  await page.locator("#tab-netlist").click();
  await showSource(page, "04-hierarchy-lib.inc");
  const first = doc.files[1].text.split(/\r?\n/)[0];
  await expect(page.locator("#source .file:not([hidden]) .ln").first()).toContainText(first);

  // the problems of 12-diagnostics, with their files and lines
  await start(page, "?url=samples/cases/12-diagnostics.sp");
  const diagnostics = await shown(page);
  const errors = diagnostics.diagnostics.filter((d) => d.severity === "error");
  expect(errors.length).toBeGreaterThan(0);
  await expect(page.locator("#counts .n-error")).toHaveText(`${errors.length} ${errors.length === 1 ? "error" : "errors"}`);
  const [e] = errors;
  // the line is of the file the text pane shows, so the place is the line and the column, without the file
  await expect(page.locator("#diags .diag.error .loc").first()).toHaveText(`${e.line}${e.col ? `:${e.col}` : ""}`);
  expect(diagnostics.diagnostics.filter((d) => d.line > 0).every((d) => d.file_index === 0)).toBe(true);
});

test("a URL that redirects opens as the one it redirects to, with its includes above it", async ({ page }) => {
  const base = await server(
    {
      "/a/b/top.sp": "* top\n.include \"x.inc\"\n.include \"../lib.inc\"\nX1 a 0 inner\nX2 a 0 outer\n.end\n",
      "/a/b/x.inc": "* x\n.subckt inner p q\nR1 p q 1k\n.ends\n",
      "/a/lib.inc": "* lib\n.subckt outer p q\nR2 p q 1k\n.ends\n",
    },
    { "/short": "/a/b/top.sp", "/top.sp": "/a/b/top.sp" },
  );
  await start(page, `?url=${base}/a/b/top.sp`);
  const doc = await shown(page);
  expect(doc.path).toBe("/a/b/top.sp");
  expect(doc.files.map((f) => f.path)).toEqual(["top.sp", "x.inc", "/a/lib.inc"]);
  expect(doc.missing).toEqual([]);
  expect(doc.diagnostics.filter((d) => d.severity === "error")).toEqual([]);
  // a short address, and a netlist at the server's root, that the server sends on to it
  for (const from of ["/short", "/top.sp"]) {
    await start(page, `?url=${base}${from}`);
    expect(await shown(page)).toEqual(doc);
  }
  await showsDocument(page, doc);
});

test("a netlist served at the root of its server is named after the server", async ({ page }) => {
  // named as the page names it, for rnl view
  const files = {
    "127.0.0.1": "* top\n.include \"x.inc\"\nX1 a 0 inner\n.end\n",
    "x.inc": "* x\n.subckt inner p q\nR1 p q 1k\n.ends\n",
  };
  const base = await server({ "/": files["127.0.0.1"], "/x.inc": files["x.inc"] });
  await start(page, `?url=${base}/`);
  const doc = await shown(page);
  expect([doc.path, doc.name]).toEqual(["/127.0.0.1", "127.0.0.1"]);
  expect(doc.files.map((f) => f.path)).toEqual(["127.0.0.1", "x.inc"]);
  // every problem is at a line of one of the files
  expect(doc.diagnostics.length).toBeGreaterThan(0);
  for (const d of doc.diagnostics) expect(doc.files[d.file_index]?.name).toBe(d.file);
  sameAsRnl(doc, path.join(folder(files), "127.0.0.1"));
  await showsDocument(page, doc);
});

test("the web viewer, which solves in the browser, offers to solve a netlist opened with components not drawn, and asks nothing", async ({ page }) => {
  await start(page);
  await page.locator("#file-input").setInputFiles({ name: "bare.sp", mimeType: "text/plain", buffer: Buffer.from("* none placed\nR1 a b 1k\nC1 b 0 1p\n.end\n") });
  await expect.poll(() => page.evaluate(() => window.viewer.doc?.name)).toBe("bare.sp");
  // nothing is drawn: the page that says why has the link that solves
  const empty = page.locator("#empty");
  await expect(empty).toContainText("Nothing on this level has a position yet, so nothing is drawn.");
  await expect(empty.getByRole("button", { name: "Solve (F9)" })).toBeVisible();
  await page.waitForTimeout(300);
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
});

test("files set on the file input open as with Open, and the page asks which is the netlist", async ({ page }) => {
  // three netlists of 0.4 opened, each compared with a debug build of rnl: near 30 s in Chromium on a runner
  test.setTimeout(90000);
  await start(page);
  const cases = (...names) => names.map((name) => path.join(root, "tests", "conformance", "cases-0.4", "from-0.2", name));
  // a netlist and its include: the include is mostly included, so the netlist opens
  let doc = await opened(page, () =>
    page.locator("#file-input").setInputFiles(cases("04-hierarchy.sp", "04-hierarchy-lib.inc")),
  );
  expect(doc.path).toBe("/04-hierarchy.sp");
  expect(doc.files.map((f) => f.path)).toEqual(["04-hierarchy.sp", "04-hierarchy-lib.inc"]);
  sameAsRnl(doc, "tests/conformance/cases-0.4/from-0.2/04-hierarchy.sp");
  await showsDocument(page, doc);

  // two netlists: the page asks, the netlists first, and opens the one chosen
  await page.locator("#file-input").setInputFiles(cases("04-hierarchy-lib.inc", "12-diagnostics.sp", "01-rc-lowpass.sp"));
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("Open");
  await expect(dialog.locator(".dialog-option")).toHaveText(["01-rc-lowpass.sp", "12-diagnostics.sp", "04-hierarchy-lib.inc"]);
  doc = await opened(page, async () => {
    await dialog.locator(".dialog-option", { hasText: "12-diagnostics.sp" }).click();
    await dialog.getByRole("button", { name: "Open" }).click();
  });
  await expect(dialog).toHaveCount(0);
  expect(doc.path).toBe("/12-diagnostics.sp");
  sameAsRnl(doc, "tests/conformance/cases-0.4/from-0.2/12-diagnostics.sp");

  // cancelled, the dialog opens nothing
  await page.locator("#file-input").setInputFiles(cases("12-diagnostics.sp", "01-rc-lowpass.sp"));
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/12-diagnostics.sp");
});

test("Include Folder adds netlists and packages, and clicking a pooled file opens it", async ({ page }) => {
  await start(page);
  const dir = folder({
    "top.sp": "* top\n.include \"lib/parts.inc\"\nX1 a 0 part\n.end\n",
    "lib/parts.inc": ".subckt part p q\nR1 p q 1k\n.ends\n",
    "notes.txt": "notes\n",
    // nothing hidden is listed, as on the desktop: the core lists the folder (rnl_view::folder, whose tests have the other rules)
    ".hidden/skipped.sp": "* skipped\n.end\n",
  });
  const setting = page.locator("#folder-input").setInputFiles(dir).catch(() => {});
  const name = path.basename(dir);
  const row = page.locator("#pool-list .pool-row", { has: page.getByRole("button", { name: `Open ${name}/top.sp`, exact: true }) });
  await expect(row).toBeVisible();
  await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
  expect(await page.evaluate(() => window.viewer.doc)).toBeNull();
  await expect(page.locator("#pool-list")).not.toContainText("notes.txt");
  await expect(page.locator("#pool-list")).not.toContainText("skipped.sp");
  const doc = await opened(page, () => row.locator(".pool-open").click());
  expect(doc.path).toBe(`/${name}/top.sp`);
  expect(doc.files.map((f) => f.path)).toEqual(["top.sp", "lib/parts.inc"]);
  sameAsRnl(doc, path.join(dir, "top.sp"));
  await showsDocument(page, doc);
});

test("files dropped on the page open as with Open", async ({ browserName, page }) => {
  // A drop made in the page: Chromium gives its items no entries, so the page opens the files as
  // with Open, and Firefox gives them entries that read the files, as a drop from the computer does.
  // WebKit gives them entries whose files cannot be read (NotFoundError), which a drop from the
  // computer does not.
  test.skip(browserName === "webkit", "WebKit's entries of a drop made in the page cannot read their files");
  await start(page);
  const files = {
    "top.sp": "* top\n.include \"parts.inc\"\nX1 a 0 part\n.end\n",
    "parts.inc": ".subckt part p q\nR1 p q 1k\n.ends\n",
  };
  const dataTransfer = await page.evaluateHandle((files) => {
    const transfer = new DataTransfer();
    for (const [name, text] of Object.entries(files)) transfer.items.add(new File([text], name));
    return transfer;
  }, files);
  const doc = await opened(page, () => page.dispatchEvent("#app", "drop", { dataTransfer }));
  await expect(page.locator("#pool-list .pool-row.current")).toHaveCount(1);
  expect(doc.path).toBe("/top.sp");
  expect(doc.files.map((f) => f.path)).toEqual(["top.sp", "parts.inc"]);
  sameAsRnl(doc, path.join(folder(files), "top.sp"));
  await showsDocument(page, doc);
});

test("a Latin-1 file is read as rnl reads it", async ({ page }) => {
  await start(page);
  const [micro, degree] = [0xb5, 0xb0].map((c) => String.fromCharCode(c));
  const bytes = Buffer.from(`* 10${micro}s at 25${degree}C\nR1 a 0 1k\n.end\n`, "latin1");
  const doc = await opened(page, () =>
    page.locator("#file-input").setInputFiles({ name: "latin1.sp", mimeType: "text/plain", buffer: bytes }),
  );
  expect(doc.files[0].text.split("\n")[0]).toBe(`* 10${micro}s at 25${degree}C`);
  sameAsRnl(doc, path.join(folder({ "latin1.sp": bytes }), "latin1.sp"));
  await expect(page.locator("#source .ln").first()).toContainText(`10${micro}s at 25${degree}C`);
});

test("a netlist of subcircuits alone opens on the one nothing calls, as the core reads it", async ({ page }) => {
  await start(page);
  const open = (name, lines) => {
    const text = lines.concat("").join(String.fromCharCode(10));
    return { text, file: { name, mimeType: "text/plain", buffer: Buffer.from(text) } };
  };
  const [name, lines] = UNCALLED.uncalled;
  const { text, file } = open(name, lines);
  const doc = await opened(page, () => page.locator("#file-input").setInputFiles(file));
  sameAsRnl(doc, path.join(folder({ [name]: text }), name));
  expect(doc.levels.map((l) => l.title)).toEqual(["uncalled.sp", "ota_5t", "Testbench"]);
  // the top level has no objects: the testbench opens under the top level, drawn, and the status bar says why
  await expect(page.locator("#level-name")).toHaveText("Testbench");
  await expect(page.locator("#notice")).toHaveText("The top level is empty; showing Testbench.");
  expect(await visitTitles(page)).toEqual(["uncalled.sp", "Testbench"]);
  await expect(page.locator("#up")).toBeVisible();
  await expect(page.locator("#canvas > svg g[data-id]")).not.toHaveCount(0);
  await page.locator("#tab-hierarchy").click();
  await expect(page.locator("#tree .tree-row")).toHaveText(["uncalled.sptop", "Testbenchnot called", "XDUTota_5t"]);
  await page.locator('#tree .tree-row[data-path="r2/0"]').click();
  await expect(page.locator("#level-name")).toHaveText("ota_5t");
  expect(await visitTitles(page)).toEqual(["uncalled.sp", "ota_5t"]);
  await expect(page.locator("#notice")).toBeHidden();
  await page.keyboard.press("Backspace");
  await expect(page.locator("#level-name")).toHaveText("uncalled.sp");
  await expect(page.locator("#entry-card")).toBeVisible();

  // a file with no object at all says so, and has no hierarchy to point to
  const empty = open(...UNCALLED.nothing);
  await opened(page, () => page.locator("#file-input").setInputFiles(empty.file));
  await expect(page.locator("#level-name")).toHaveText("nothing.sp");
  await expect(page.locator("#empty")).toHaveText("This level has no objects, so nothing is drawn.");
});

test("an include that is not there is missing, and a problem at its line", async ({ page }) => {
  await start(page);
  const text = "* top\n.include \"gone.inc\"\nR1 a 0 1k\n.end\n";
  const doc = await opened(page, () =>
    page.locator("#file-input").setInputFiles({ name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(text) }),
  );
  expect(doc.missing).toEqual(["/gone.inc"]);
  const problem = doc.diagnostics.find((d) => d.message.includes("gone.inc cannot be found"));
  expect(problem).toMatchObject({ severity: "error", file: "top.sp", file_index: 0, line: 2 });
  sameAsRnl(doc, path.join(folder({ "top.sp": text }), "top.sp"));
  await expect(page.locator("#diags .diag.error .msg")).toContainText(["gone.inc cannot be found"]);
  await expect(page.locator("#source .ln").nth(1)).toHaveClass(/\bd-error\b/);
});

test("an include above the files opened is missing, not a file of that name opened with them", async ({ page }) => {
  await start(page);
  // top.sp and x.inc chosen in sub/, whose top.sp includes the x.inc above it, which is not there
  const dir = folder({
    "sub/top.sp": "* top\n.include \"../x.inc\"\nX1 a 0 inner\n.end\n",
    "sub/x.inc": "* sub's own x.inc\n.subckt inner p q\nR1 p q 1k\n.ends\n",
  });
  const doc = await opened(page, () =>
    page.locator("#file-input").setInputFiles(["top.sp", "x.inc"].map((name) => path.join(dir, "sub", name))),
  );
  expect(doc.path).toBe("/top.sp");
  expect(doc.files.map((f) => f.path)).toEqual(["top.sp"]);
  expect(doc.missing).toEqual(["/../x.inc"]);
  const problem = doc.diagnostics.find((d) => d.message === "the included file ../x.inc cannot be found");
  expect(problem).toMatchObject({ severity: "error", file: "top.sp", file_index: 0, line: 2 });
  sameAsRnl(doc, path.join(dir, "sub", "top.sp"));
});

test("Reload reads a served netlist again after it changed, with an include that now is there", async ({ page }) => {
  // a directory of the site, served like the samples
  const dir = folder({ "top.sp": "* top\n.include \"parts.inc\"\nR1 a 0 1k\n* @RNL {#R1 @PLACE(0, 0)}\n.end\n" }, site);
  const name = path.basename(dir);
  await start(page, `?url=${name}/top.sp`);
  let doc = await shown(page);
  expect(doc.missing).toEqual([`/${name}/parts.inc`]);
  expect(doc.diagnostics.some((d) => d.message.includes("parts.inc cannot be found"))).toBe(true);
  sameAsRnl(doc, path.join(dir, "top.sp"));

  write(dir, {
    "top.sp": "* top, changed\n.include \"parts.inc\"\nR1 a 0 2k\nX1 a 0 part\n* @RNL {#R1 @PLACE(0, 0)}\n.end\n",
    "parts.inc": ".subckt part p q\nR2 p q 1k\n.ends\n",
  });
  doc = await opened(page, () => page.keyboard.press("F5"));
  expect(doc.missing).toEqual([]);
  expect(doc.files.map((f) => f.path)).toEqual(["top.sp", "parts.inc"]);
  expect(doc.files[0].text).toContain("R1 a 0 2k");
  sameAsRnl(doc, path.join(dir, "top.sp"));
  await showsDocument(page, doc);
  // the page was not loaded again
  expect(await page.evaluate(() => !!window.seen)).toBe(true);
});

test("Help > About names the version and the commit the site was built from", async ({ page }) => {
  await start(page, "?url=samples/cases/01-rc-lowpass.sp");
  await shown(page);
  // what build.mjs wrote: the workspace's version, and the commit when git knows it
  const about = JSON.parse(fs.readFileSync(path.join(site, "about.json"), "utf8"));
  expect(about.version).toMatch(/^\d+\.\d+\.\d+/);
  await page.locator("#menubar .menu-title", { hasText: "Help" }).click();
  await page.locator('#menubar .menu-item[data-id="about"]').click();
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("About RNL Viewer");
  await expect(dialog.locator(".dialog-name")).toHaveText(`RNL Viewer ${about.version}${about.commit ? ` (${about.commit})` : ""}`);
  // the box is the page's, the same in every shell: the core's version, what is done with the files and where the core runs
  await expect(dialog).toContainText(`RNL core ${about.coreVersion}`);
  await expect(dialog).toContainText("Download File downloads the file shown.");
  await expect(dialog).toContainText("The RNL core runs in this page as WebAssembly.");
  await expect(dialog).toContainText("Noto Sans SC");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.locator("#level-name")).toHaveText("01-rc-lowpass.sp");
});

test("Help > Desktop Viewer opens the site's page of the tools in a new tab", async ({ context, page }) => {
  // the tab is given a page of the test's own instead of the site's
  await context.route("https://rich-netlist.github.io/**", (route) =>
    route.fulfill({ contentType: "text/html", body: "<!doctype html><title>RNL tools</title>" }),
  );
  await start(page, "?url=samples/cases/01-rc-lowpass.sp");
  await shown(page);
  await page.locator("#menubar .menu-title", { hasText: "Help" }).click();
  const [tab] = await Promise.all([
    context.waitForEvent("page"),
    page.locator('#menubar .menu-item[data-id="desktop-viewer"]').click(),
  ]);
  // Playwright's browsers prefer en-US, so the English page
  await expect(tab).toHaveURL("https://rich-netlist.github.io/rnl/en/tools.html");
  expect(await tab.evaluate(() => window.opener)).toBe(null);
  await tab.close();
  await expect(page.locator("#level-name")).toHaveText("01-rc-lowpass.sp");
});

test("File > Load from Clipboard opens the text alone, as rnl view reads it in a file of its own", async ({ page }) => {
  const text = fs.readFileSync(path.join(root, "tests", "conformance", "cases-0.4", "from-0.2", "04-hierarchy.sp"), "utf8");
  await start(page);
  // the test gives the page the clipboard's text, as a browser would once it lets the page read it
  await page.evaluate((t) => {
    navigator.clipboard.readText = async () => t;
  }, text);
  const doc = await opened(page, async () => {
    await page.locator("#menubar .menu-title", { hasText: "File" }).click();
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await page.locator('#menubar .menu-item[data-id="load-clipboard"]').click();
    await page.locator("dialog.dialog").getByRole("button", { name: "Load" }).click();
  });
  expect([doc.name, doc.files.length, doc.missing]).toEqual(["clipboard.sp", 1, ["/04-hierarchy-lib.inc"]]);
  sameAsRnl(doc, path.join(folder({ "clipboard.sp": text }), "clipboard.sp"));
  await showsDocument(page, doc);
});

test("the Not drawn list asks the core for the drawings of its rows, which the Document does not carry", async ({ page }) => {
  const text = '* none placed\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4") }\nR1 a b 1k\nC1 b 0 1p\nM1 d g s 0 nmos\n.model nmos nmos\n.end\n';
  await start(page);
  await page.evaluate((t) => {
    navigator.clipboard.readText = async () => t;
  }, text);
  const doc = await opened(page, async () => {
    await page.locator("#menubar .menu-title", { hasText: "File" }).click();
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await page.locator('#menubar .menu-item[data-id="load-clipboard"]').click();
    await page.locator("dialog.dialog").getByRole("button", { name: "Load" }).click();
  });
  const listed = doc.levels[0].unplaced;
  expect(listed.length).toBeGreaterThanOrEqual(3);
  expect(listed.some((u) => u.svg || u.primitives)).toBe(false);
  await page.locator("#tab-unplaced").click();
  const rows = page.locator("#unplaced-list .unplaced-row");
  await expect(rows).toHaveCount(listed.length);
  await expect(rows.locator(".thumb svg")).toHaveCount(listed.length);
  // each is drawn with its own symbol and the nets at its pins: the three of the standard $NMOS
  const nets = rows.filter({ has: page.locator(".name", { hasText: /^M1$/ }) }).locator(".thumb svg text");
  expect((await nets.allTextContents()).sort()).toEqual(["d", "g", "s"]);
});

test("the core's labels are clicked and marked, the pointer shows names, and a click on two objects lists them", async ({ page }) => {
  await start(page);
  await page.evaluate((t) => {
    navigator.clipboard.readText = async () => t;
  }, PICK.concat("").join("\n"));
  const doc = await opened(page, async () => {
    await page.locator("#menubar .menu-title", { hasText: "File" }).click();
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await page.locator('#menubar .menu-item[data-id="load-clipboard"]').click();
    await page.locator("dialog.dialog").getByRole("button", { name: "Load" }).click();
  });
  const labels = doc.levels[0].hits.filter((h) => h.kind === "label");
  expect(labels.map((h) => h.id).sort()).toEqual(["#C1::name", "#C1::value", "#R1::name", "#R1::value", "#R2::name", "#R2::value", "a text"]);
  // R1's first terminal's label stands for the net of its pin, as the pin does
  const terminal = labels.find((h) => h.id === "a text");
  expect(terminal.objects.map((o) => doc.objects[o].name)).toEqual(["a"]);
  expect(terminal.objects).toEqual(doc.levels[0].hits.find((h) => h.kind === "pin" && h.objects.includes(terminal.objects[0])).objects);
  expect(labels.filter((h) => h.objects.length === 0)).toEqual([]);
  /** The page point of a point of the drawing, in its pixels. */
  const point = ([u, v]) =>
    page.evaluate(
      ([u, v]) => {
        const canvas = document.getElementById("canvas");
        const [x, y, w] = document.querySelector("#canvas > svg").getAttribute("viewBox").split(" ").map(Number);
        const r = canvas.getBoundingClientRect();
        const k = canvas.clientWidth / w;
        return { x: r.left + (u - x) * k, y: r.top + (v - y) * k };
      },
      [u, v],
    );
  const middle = (h) => [(h.points[0][0] + h.points[1][0]) / 2, (h.points[0][1] + h.points[1][1]) / 2];
  const selected = () => page.evaluate(() => (window.viewer.selected === null ? null : window.viewer.doc.objects[window.viewer.selected].name));
  // a click on C1's value selects C1, and its two labels are marked
  const value = await point(middle(labels.find((h) => h.id === "#C1::value")));
  await page.mouse.click(value.x, value.y);
  await expect.poll(selected).toBe("C1");
  await expect(page.locator("#canvas svg .overlay rect.label")).toHaveCount(2);
  // the pointer at rest on C1's symbol shows its name
  const c1 = await point(middle(doc.levels[0].hits.find((h) => h.kind === "box" && h.objects.some((o) => doc.objects[o].name === "C1"))));
  await page.mouse.move(c1.x, c1.y);
  await expect(page.locator("#hover-tip")).toHaveText("C1");
  // a click where R1's box and R2's overlap lists both
  const box = (name) => doc.levels[0].hits.find((h) => h.kind === "box" && h.objects.some((o) => doc.objects[o].name === name)).points;
  const [[a0, b0], [a1, b1]] = [box("R1"), box("R2")];
  const both = await point([(Math.max(a0[0], a1[0]) + Math.min(b0[0], b1[0])) / 2, (Math.max(a0[1], a1[1]) + Math.min(b0[1], b1[1])) / 2]);
  await page.mouse.click(both.x, both.y);
  await expect(page.locator("#pick-list .pick-row")).toHaveText(["instanceR1", "instanceR2"]);
  await page.keyboard.press("ArrowDown");
  await page.keyboard.press("Enter");
  await expect.poll(selected).toBe("R2");
});

test("the text edited and applied is built by the core as rnl view builds the same files, and Save downloads the file shown", async ({ page }) => {
  const top = "* top\n.include \"parts.inc\"\nR1 a 0 1k\nX1 a 0 part\n* @RNL {#R1 @PLACE(0, 0)}\n.end\n";
  const parts = ".subckt part p q\nR2 p q 1k\n.ends\n";
  const dir = folder({ "top.sp": top, "parts.inc": parts }, site);
  await start(page, `?url=${path.basename(dir)}/top.sp`);
  await shown(page);
  // edit the netlist and its include, each in the text box of its own tab
  await page.keyboard.press("Control+q");
  const area = page.locator("#source .editor:not([hidden]) textarea");
  const editedTop = top.replace("R1 a 0 1k", "R1 a 0 2k");
  const editedParts = parts.replace("R2", "R7");
  await area.fill(editedTop);
  await showSource(page, "parts.inc");
  await area.fill(editedParts);
  await expect(page.locator("#edit-state")).toHaveText("Changes not applied yet");
  // applied, the core builds the files with the texts in place of what is read, as it builds the same texts from disk
  const doc = await opened(page, () => page.locator("#apply-edits").click());
  expect(doc.files.map((f) => [f.path, f.text])).toEqual([["top.sp", editedTop], ["parts.inc", editedParts]]);
  // the file shown is read, with the text of the other applied: its subcircuit calls the subcircuit as edited
  expect(doc.objects.some((o) => o.kind === "instance" && o.name === "R1")).toBe(true);
  sameAsRnl(doc, path.join(folder({ "top.sp": editedTop, "parts.inc": editedParts }), "top.sp"));
  await expect(page.locator("#source .editor")).toHaveCount(0);
  // the server's files are as they were: nothing was written
  expect(fs.readFileSync(path.join(dir, "parts.inc"), "utf8")).toBe(parts);
  // Save downloads the file shown, as the text box holds it
  await page.evaluate(() => window.viewer.command('language-zh'));
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe("parts.inc");
  expect(fs.readFileSync(await download.path(), "utf8")).toBe(editedParts);
  await expect(page.locator("#note")).toHaveText(zh("Downloaded {0}.", "parts.inc"));
  await expect(page.locator('dialog.dialog')).toHaveCount(0);
  await page.evaluate(() => window.viewer.command('language-en'));
  await expect(page.locator("#note")).toHaveText("Downloaded parts.inc.");
  // the file downloaded is what was read from now on; the netlist's change is still not saved
  await expect(page.locator("#netlist-file[data-unsaved='true']")).toHaveText(/parts\.inc$/);
});


test("Save before Apply retains a newly typed USE-PACKAGE through repeated edit and library rebuilds", async ({ page }) => {
  await start(page);
  const original = '* save before apply\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4") }\nR1 a 0 1k\n.end\n';
  const edited = original.replace('@VERSION("0.4")', '@VERSION("0.4"); @USE-PACKAGE(name="save-regression", version="0.1")');
  await opened(page, () => page.locator('#file-input').setInputFiles({name:'save-first.sp',mimeType:'text/plain',buffer:Buffer.from(original)}));
  await page.keyboard.press('Control+q');
  const area = page.locator('#source .editor:not([hidden]) textarea');
  await area.fill(edited);
  const [download] = await Promise.all([page.waitForEvent('download'), page.keyboard.press('Control+s')]);
  expect(fs.readFileSync(await download.path(),'utf8')).toBe(edited);
  await expect(page.locator('#note')).toHaveText('Downloaded save-first.sp.');
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(original);
  const applied = await opened(page, () => page.keyboard.press('Control+q'));
  expect(applied.files[0].text).toBe(edited);
  expect(applied.diagnostics.some(d => d.message.includes('package save-regression 0.1 cannot be found'))).toBe(true);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({unsaved:[],unapplied:[]});
  await page.keyboard.press('Control+q');
  await expect(area).toHaveValue(edited);
  await page.keyboard.press('Control+q');
  await expect(area).toHaveCount(0);
  const rebuilt = await opened(page, () => page.evaluate(() => window.viewer.command('reload-library')));
  expect(rebuilt.files[0].text).toBe(edited);
});

async function mockPackageCatalog(page, versions = ['0.1'], names = ['offer-test']) {
  const packages = names.flatMap(name => versions.map(version => {
    // (a package of 0.4 with nothing but its header is an alias package, which USE-PACKAGE does not load: 16.5)
    const text = `@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="${name}", version="${version}") }\n@RNL { $mock = @DEFINE-STYLE(linewidth=1) {} }\n`;
    const relative = `mock/${name}-${version}.rnl`;
    return {name,version,path:relative,url:relative,kind:'extension',summary:{en:'Test package',zh:'测试包'},
      sha256:createHash('sha256').update(text).digest('hex'),text};
  }));
  for (const pkg of packages) await page.route(`**/public-packages/${pkg.url}`, route => route.fulfill({body:pkg.text}));
  const catalog = {schemaVersion:1,packages:packages.map(({text,...pkg})=>pkg)};
  await page.route('**/public-packages/catalog.json',route=>route.fulfill({json:catalog}));
  return catalog;
}
const packageTop = reference => `* package offers\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); ${reference} }\nR1 a 0 1k\n.end\n`;
const packageFile = (text, name='offer.sp') => ({name,mimeType:'text/plain',buffer:Buffer.from(text)});

test('clipboard Save then Apply can subsequently return to the original text',async({page})=>{
  await start(page);
  const original='* clipboard source baseline\nR1 a 0 1k\n.end\n';
  const edited=original.replace('1k','2k');
  await page.evaluate(text=>{navigator.clipboard.readText=async()=>text;window.viewer.command('load-clipboard');},original);
  await opened(page,()=>page.getByRole('dialog').getByRole('button',{name:'Load',exact:true}).click());
  await page.keyboard.press('Control+q');
  const area=page.locator('#source .editor:not([hidden]) textarea');
  await area.fill(edited);
  await Promise.all([page.waitForEvent('download'),page.keyboard.press('Control+s')]);
  await expect(page.locator('#note')).toHaveText('Downloaded clipboard.sp.');
  const first=await opened(page,()=>page.keyboard.press('Control+q'));
  const pinned = '* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}';
  expect(first.files[0].text).toBe(edited.replace('R1 a', pinned + '\nR1 a'));
  await page.keyboard.press('Control+q');
  await area.fill(original);
  const restored=await opened(page,()=>page.keyboard.press('Control+q'));
  expect(restored.files[0].text).toBe(original);
  expect(await page.evaluate(()=>window.viewer.edits.unapplied)).toEqual([]);
});

test('automatic package offers wait for an existing manual Library download',async({page})=>{
  const catalog=await mockPackageCatalog(page,['0.1'],['offer-test','offer-other']);
  let catalogRequest, downloadRequest;
  await page.route('**/public-packages/catalog.json',route=>{catalogRequest=route;});
  await page.route('**/public-packages/mock/offer-other-0.1.rnl',route=>{downloadRequest=route;});
  await start(page);
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(packageTop('@USE-PACKAGE(name="offer-test", version="0.1")'))));
  await page.evaluate(()=>window.viewer.command('include-library'));
  await catalogRequest.fulfill({json:catalog});
  const chooser=page.getByRole('dialog',{name:'Include Public Package'});
  await chooser.locator('input[type=search]').fill('offer-other');
  await chooser.locator('input[type=search]').press('Enter');
  await expect.poll(()=>!!downloadRequest).toBe(true);
  // Allow a full automatic-offer polling interval while the manual download stays blocked.
  await page.evaluate(()=>new Promise(resolve=>setTimeout(resolve,350)));
  await dialogGone(page);
  await downloadRequest.fallback();
  const prompt=page.getByRole('dialog',{name:'Public Packages Found'});
  await expect(prompt).toBeVisible();
  const built=await opened(page,()=>prompt.getByRole('button',{name:'Add to Library',exact:true}).click());
  expect(built.diagnostics.filter(d=>d.severity==='error')).toEqual([]);
});

for (const auto of [false,true]) test(`public package offers are independent of Auto Include (${auto}) and batch duplicate references`, async ({page}) => {
  await page.addInitScript(auto => localStorage.setItem('auto-include',JSON.stringify(auto)),auto);
  await mockPackageCatalog(page,['0.1'],['offer-test','offer-other']);
  await start(page);
  const text = packageTop('@USE-PACKAGE(name="offer-test", version="0.1"); @USE-PACKAGE(name="offer-test", version="0.1"); @USE-PACKAGE(name="offer-other", version="0.1")');
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(text)));
  const prompt=page.getByRole('dialog',{name:'Public Packages Found'});
  await expect(prompt).toBeVisible();
  await expect(prompt.locator('li')).toHaveText(['offer-test 0.1','offer-other 0.1']);
  const built=await opened(page,()=>prompt.getByRole('button',{name:'Add to Library',exact:true}).click());
  expect(built.diagnostics.filter(d=>d.severity==='error')).toEqual([]);
  await page.locator('#tab-files').click();
  for (const name of ['offer-test','offer-other']) await expect(page.getByRole('button',{name:`Exclude ${name} 0.1`,exact:true})).toBeVisible();
});

test('public package offers choose the newest unpinned version and remember Cancel across Library rebuilds',async({page})=>{
  await mockPackageCatalog(page,['0.1','0.2']);
  await start(page);
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(packageTop('@USE-PACKAGE(name="offer-test")'))));
  const prompt=page.getByRole('dialog',{name:'Public Packages Found'});
  await expect(prompt.locator('li')).toHaveText(['offer-test 0.2']);
  await prompt.getByRole('button',{name:'Cancel',exact:true}).click();
  await opened(page,()=>page.evaluate(()=>window.viewer.command('reload-library')));
  await dialogGone(page);
  await expect(page.locator('.package-hint button')).toHaveText('Include');
});

test('unresolved symbols do not offer packages and delayed catalog results cannot affect a different file',async({page})=>{
  const catalog=await mockPackageCatalog(page);
  let pending;
  await page.route('**/public-packages/catalog.json',route=>{pending=route;});
  await start(page);
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(packageTop('@USE-PACKAGE(name="offer-test", version="0.1")'))));
  const plain='* no package reference\nR1 a 0 1k\n* @RNL { #R1 @SET-SYMBOL $MISSING_SYMBOL }\n.end\n';
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(plain,'other.sp')));
  await pending.fulfill({json:catalog});
  await page.evaluate(async()=>{await (await import('./shells/web.js')).default.publicPackages();});
  await dialogGone(page);
  await expect(page.locator('.package-hint')).toHaveCount(0);
  await page.locator('#tab-files').click();
  await expect(page.getByRole('button',{name:'Exclude offer-test 0.1',exact:true})).toHaveCount(0);
});

test('a stalled public catalog times out after ten seconds while viewing and editing continue',async({page})=>{
  const catalog=await mockPackageCatalog(page);
  let pending;
  await page.route('**/public-packages/catalog.json',route=>{pending=route;});
  await start(page);
  const text=packageTop('@USE-PACKAGE(name="offer-test", version="0.1")');
  await opened(page,()=>page.locator('#file-input').setInputFiles(packageFile(text)));
  await expect(page.locator('body')).not.toHaveClass(/busy/);
  await page.keyboard.press('Control+q');
  const area=page.locator('#source .editor:not([hidden]) textarea');
  await area.fill(text+'* typed while offline\n');
  await opened(page,()=>page.keyboard.press('Control+q'));
  expect(await page.evaluate(()=>window.viewer.doc.files[0].text)).toContain('* typed while offline');
  await expect(page.locator('#public-package-status')).toContainText('timed out after 10 seconds',{timeout:15000});
  await dialogGone(page);
  await pending.fulfill({json:catalog}).catch(()=>{});
  await dialogGone(page);
});

test("Include File resolves a package with a different filename and Exclude removes it from search", async ({ page }) => {
  await start(page);
  await page.locator("#file-input").setInputFiles({ name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(
    '* top\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); @USE-PACKAGE(name="acme", version="1.0") }\nR1 a 0 1k\n.end\n') });
  await shown(page);
  await page.locator("#tab-files").click();
  expect(await page.locator("#pool-list .pool-row").count()).toBe(1);
  const d = await opened(page, () => page.locator("#include-input").setInputFiles({ name: "custom.rnl", mimeType: "text/plain", buffer: Buffer.from(
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0") }\n@RNL { $acme = @DEFINE-STYLE(linewidth=1) {} }\n') }));
  expect(d.diagnostics.some((d) => d.message.includes("acme 1.0 cannot be found"))).toBe(false);
  const excluded = await opened(page, () => page.getByRole("button", { name: "Exclude custom.rnl", exact: true }).click());
  expect(excluded.diagnostics.some((d) => d.message.includes("acme 1.0 cannot be found"))).toBe(true);
});

test("the web library adds SKY130 without duplicating built-ins, which open read-only", async ({ page }) => {
  await start(page);
  await page.locator("#tab-files").click();
  await page.locator('[data-group="builtin"] .lib-toggle').click();
  await expect(page.getByRole("button", { name: "Open 0.4/rnl-std-all.rnl", exact: true })).toBeVisible();
  await expect(page.locator('[data-group="builtin"]').getByRole("button", { name: /Exclude/ })).toHaveCount(0);
  await page.locator("#include-library").click();
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-option")).toContainText(["pdk-sky130"]);
  await expect(dialog.locator(".dialog-option")).not.toContainText(["rnl-std-basic"]);
  await dialog.locator("input[type=search]").fill("sky130");
  await dialog.locator("input[type=search]").press("Enter");
  const sky = locked("pdk-sky130");
  await expect(page.getByRole("button", { name: `Exclude pdk-sky130 ${sky.version}`, exact: true })).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "sky.sp", mimeType: "text/plain", buffer: Buffer.from(
    `* sky\n* @RNL(type="header") { @VERSION("${sky.language}"); @USE-PACKAGE(name="pdk-sky130", version="${sky.version}") }\nXM1 d g 0 0 sky130_fd_pr__nfet_01v8\n.end\n`) });
  const doc = await shown(page);
  expect(doc.diagnostics.filter((d) => d.severity === "error")).toEqual([]);
  await page.locator("#tab-files").click();
  const builtin = await opened(page, () => page.getByRole("button", { name: "Open 0.4/rnl-std-basic.rnl", exact: true }).click());
  expect(builtin.path).toContain("<bundled>");
  await expect(page.locator("#source")).toContainText("@PACKAGE");
  // read only limits saving, not editing
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  expect(await page.evaluate(() => window.viewer.checked("toggle-edit"))).toBe(true);
  await expect(page.locator("#source .editor:not([hidden]) textarea")).toHaveJSProperty("readOnly", false);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
});

test("a missing published Canvas package offers Include and rebuilds; other versions offer the File menu hint", async ({ page }, info) => {
  test.skip(!hasPublicPackages, "Run python scripts/packages.py download");
  await start(page);
  const source = fs.readFileSync(path.join(root, "tests/viewer/inputs/missing-canvas-package.sp"));
  const before = await opened(page, () => page.locator("#file-input").setInputFiles({ name: "canvas.sp", mimeType: "text/plain", buffer: source }));
  expect(before.diagnostics.some(d => d.message.includes("package analog-canvas-extensions 0.7 cannot be found"))).toBe(true);
  await expect(page.locator(".package-hint")).toContainText("This package is published.");
  const prompt = page.getByRole('dialog', { name: 'Public Packages Found' });
  await expect(prompt).toBeVisible();
  await prompt.getByRole('button', { name: 'Cancel', exact: true }).click();
  await dialogGone(page);
  if (process.env.RNL_PACKAGE_SCREENSHOTS && info.project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_PACKAGE_SCREENSHOTS, "web-missing-canvas-include.png") });
  }
  const after = await opened(page, () => page.locator(".package-hint").getByRole("button", { name: "Include", exact: true }).click());
  expect(after.diagnostics.filter(d => d.severity === "error")).toEqual([]);
  await expect(page.locator(".package-hint")).toHaveCount(0);
  await page.locator("#tab-files").click();
  await expect(page.getByRole("button", { name: "Exclude analog-canvas-extensions 0.7", exact: true })).toBeVisible();
  const builtin = page.locator('[data-group="builtin"]');
  await builtin.locator(".lib-toggle").click();
  await expect(builtin.locator(".pool-row")).toHaveCount(STANDARD.length);
  expect([...await builtin.locator(".pool-open").allTextContents()].sort()).toEqual([...STANDARD].sort());
  if (process.env.RNL_PACKAGE_SCREENSHOTS && info.project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_PACKAGE_SCREENSHOTS, "web-library-standard-builtins.png") });
  }
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "canvas-newer.sp", mimeType: "text/plain", buffer: Buffer.from(source.toString().replace('version="0.7"', 'version="99.0"')) }));
  await expect(page.locator(".package-hint")).toContainText("Look for it in File › Include Public Package...");
  await expect(page.locator(".package-hint button")).toHaveCount(0);
});


test("independent public EDA packages draw their gallery and custom terminal markers", async ({ page }) => {
  test.skip(!hasPublicPackages, "Run python scripts/packages.py download");
  await start(page);
  const { packages: index } = await (await page.request.get(`${process.env.RNL_WEB_URL}/public-packages/catalog.json`)).json();
  for (const name of ["eda-style", "eda-symbol"]) {
    const entries = index.filter((p) => p.name === name);
    expect(entries.map((p) => p.version)).toEqual(packageLocks.filter((p) => p.name === name).map((p) => p.version));
    for (const p of entries) expect(p.path).toMatch(new RegExp(`^${name}/(?:${p.version.replace(".", "\\.")}/)?${name}\\.rnl$`));
  }
  expect(index.every((p) => p.path.endsWith(".rnl"))).toBe(true);
  const bundled = await (await page.request.get(`${process.env.RNL_WEB_URL}/libraries/bundled.json`)).json();
  expect(Object.keys(bundled).some((p) => /eda-(style|symbol)/.test(p))).toBe(false);
  for (const name of ["eda-style", "eda-symbol"]) {
    await page.locator("#tab-files").click();
    await page.locator("#include-library").click();
    const dialog = page.locator("dialog.dialog");
    await dialog.locator("input[type=search]").fill(name);
    const { version } = locked(name);
    await dialog.getByRole("option", { name: new RegExp(`^${name} ${version.replace(".", "\\.")} —`) }).dblclick();
    await expect(page.getByRole("button", { name: `Exclude ${name} ${version}`, exact: true })).toBeVisible();
    if (name === "eda-style") {
      await expect(page.getByRole("button", { name: `Exclude eda-symbol ${locked("eda-symbol").version}`, exact: true })).toHaveCount(0);
    }
  }
  const doc = await opened(page, () => page.locator("#file-input").setInputFiles(path.join(publicPackageDir("eda-style"), "eda-style-gallery.scs")));
  expect(doc.diagnostics.filter((d) => ["error", "warning"].includes(d.severity))).toEqual([]);
  expect(doc.levels).toHaveLength(7);
  const svg = doc.levels[0].svg;
  expect(svg).toContain("#00cc66");
  expect(svg).toContain("#ff0000");
  expect(svg).toContain('font-family="Lucida Console, Monaco, DejaVu Sans Mono, Consolas, monospace"');
  const custom = await opened(page, () => page.locator("#file-input").setInputFiles(path.join(publicPackageDir("eda-style"), "examples/custom-symbol.sp")));
  expect(custom.diagnostics.filter((d) => ["error", "warning"].includes(d.severity))).toEqual([]);
  expect(await page.evaluate((svg) => new DOMParser().parseFromString(svg, "image/svg+xml").querySelectorAll('rect[fill="#ff0000"]').length, custom.levels[0].svg)).toBe(6);
});

test("relative files win over pooled files with the same name, including deferred URL collection", async ({ page }) => {
  await start(page);
  await page.locator("#include-input").setInputFiles({ name: "part.inc", mimeType: "text/plain", buffer: Buffer.from("Rpool a 0 1k\n") });
  await page.locator("#tab-files").click();
  await expect(page.getByRole("button", { name: "Exclude part.inc", exact: true })).toBeVisible();
  const local = await opened(page, () => page.locator("#file-input").setInputFiles([
    { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from('* top\n.include "part.inc"\n.end\n') },
    { name: "part.inc", mimeType: "text/plain", buffer: Buffer.from("Rrelative a 0 2k\n") },
  ]));
  expect(local.files[1].text).toContain("Rrelative");
  await page.route("**/priority/top.sp", (route) => route.fulfill({ body: '* top\n.include "part.inc"\n.end\n', contentType: "text/plain" }));
  await page.route("**/priority/part.inc", (route) => route.fulfill({ body: "Rremote a 0 3k\n", contentType: "text/plain" }));
  await page.evaluate(() => window.viewer.command("open-url"));
  const dialog = page.locator("dialog.dialog");
  await dialog.locator("input").fill(`${process.env.RNL_WEB_URL}/priority/top.sp`);
  const remote = await opened(page, () => dialog.locator("input").press("Enter"));
  expect(remote.files[1].text).toContain("Rremote");
  expect(remote.diagnostics.some((d) => d.message.includes("resolved through"))).toBe(false);
});

/** Load actual clipboard content through the shared preview and the WebAssembly shell. */
async function pasteText(page, text) {
  await page.evaluate((text) => {
    navigator.clipboard.readText = async () => text;
    window.viewer.command("load-clipboard");
  }, text);
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("Load from Clipboard");
  return opened(page, () => page.locator("dialog.dialog").getByRole("button", { name: "Load", exact: true }).click());
}

test("opened web files join Files once; Exclude closes the open root and removes package lookup", async ({ page }) => {
  await start(page);
  const pkg = { name: "custom.rnl", mimeType: "text/plain", buffer: Buffer.from(
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme-open", version="1.0") }\n@RNL { $acme = @DEFINE-STYLE(linewidth=1) {} }\n') };
  const top = { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(
    '* top\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); @USE-PACKAGE(name="acme-open", version="1.0") }\nR1 a 0 1k\n.end\n') };
  await opened(page, () => page.locator("#file-input").setInputFiles(pkg));
  await opened(page, () => page.locator("#file-input").setInputFiles(pkg));
  await expect(page.locator("#pool-list .pool-row")).toHaveCount(1);
  const loaded = await opened(page, () => page.locator("#file-input").setInputFiles(top));
  expect(loaded.diagnostics.some((d) => d.message.includes("acme-open 1.0 cannot be found"))).toBe(false);
  await page.locator("#tab-files").click();
  await opened(page, () => page.getByRole("button", { name: "Open custom.rnl", exact: true }).click());
  await page.locator("#tab-files").click();
  await page.getByRole("button", { name: "Exclude custom.rnl", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc)).toBeNull();
  await expect(page.locator("#empty")).toBeVisible();
  await expect(page.getByRole("button", { name: "Open custom.rnl", exact: true })).toHaveCount(0);
  const missing = await opened(page, () => page.getByRole("button", { name: "Open top.sp", exact: true }).click());
  expect(missing.diagnostics.some((d) => d.message.includes("acme-open 1.0 cannot be found"))).toBe(true);
  // Excluding a non-current package file keeps top.sp open and rebuilds it without package lookup.
  const restored = await opened(page, () => page.locator("#include-input").setInputFiles(pkg));
  expect(restored.diagnostics.some((d) => d.message.includes("acme-open 1.0 cannot be found"))).toBe(false);
  await page.locator("#tab-files").click();
  const rebuilt = await opened(page, () => page.getByRole("button", { name: "Exclude custom.rnl", exact: true }).click());
  expect(rebuilt.name).toBe("top.sp");
  expect(rebuilt.diagnostics.some((d) => d.message.includes("acme-open 1.0 cannot be found"))).toBe(true);
  await expect(page.getByRole("button", { name: "Open custom.rnl", exact: true })).toHaveCount(0);
});

test("temporary package is absent from include and USE-PACKAGE lookup; applied text survives switching", async ({ page }) => {
  await start(page);
  const pkg = '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme-temp", version="1.0") }\n@RNL { $acme = @DEFINE-STYLE(linewidth=1) {} }\n';
  await pasteText(page, pkg);
  await expect(page.locator(".pool-temporary.current")).toHaveAttribute("aria-current", "true");
  await expect(page.locator("#pool-list .pool-row")).toHaveCount(0);
  const text = '* top\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); @USE-PACKAGE(name="acme-temp", version="1.0") }\n.include "clipboard.rnl"\n.end\n';
  const top = { name: "other.sp", mimeType: "text/plain", buffer: Buffer.from(text) };
  const missing = await opened(page, () => page.locator("#file-input").setInputFiles(top));
  expect(missing.missing).toContain("/clipboard.rnl");
  expect(missing.diagnostics.some((d) => d.message.includes("acme-temp 1.0 cannot be found"))).toBe(true);
  await page.locator("#tab-files").click();
  await opened(page, () => page.locator(".pool-temporary .pool-open").click());
  await page.locator("#tab-netlist").click();
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const edited = pkg.replace("1.0", "2.0");
  await page.locator("#source textarea").fill(edited);
  await opened(page, () => page.locator("#apply-edits").click());
  await page.locator("#tab-files").click();
  await page.getByRole("button", { name: "Open other.sp", exact: true }).click();
  await opened(page, () => page.locator("dialog.dialog").getByRole("button", { name: "Discard Changes", exact: true }).click());
  await page.locator("#tab-files").click();
  const back = await opened(page, () => page.locator(".pool-temporary .pool-open").click());
  expect(back.files[0].text).toBe(edited);
  await pasteText(page, "* next paste\nR2 b 0 2k\n.end\n");
  await expect(page.locator(".pool-temporary")).toHaveCount(1);
  expect((await page.evaluate(() => window.viewer.doc)).files[0].text).toContain("R2 b 0 2k");
});

// ---- files by an external manifest (?manifest=, core/manifest.js) ----

const MANIFEST_BASE = "https://raw.githubusercontent.com/someone/design/0123456789abcdef0123456789abcdef01234567/";
const MANIFEST_URL = "https://manifests.test/designs/demo.json";
const MANIFEST_TREE = "https://github.com/someone/design/tree/0123456789abcdef0123456789abcdef01234567/examples/demo";
const MANIFEST_REMOTE = "https://rich-netlist.github.io/rnl-packages/demo-remote/2.0/demo-remote.rnl";
const manifestDir = path.join(root, "tests/viewer/inputs/manifest");
const manifestFiles = ["top.sp", "cells/amp.sp", "cells/stage.sp", "lib/models.inc", "pkg/demo-local.rnl"];
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

/** The fixture design's manifest, with `change` over it. */
function demoManifest(change = {}) {
  const remote = fs.readFileSync(path.join(root, "tests/viewer/inputs/manifest-remote.rnl"));
  return {
    format: 1, id: "demo", title: { en: "Manifest demo", zh: "清单示例" }, author: "someone",
    source: { repo: "someone/design", commit: "0123456789abcdef0123456789abcdef01234567", url: MANIFEST_TREE },
    license: "MIT", base: MANIFEST_BASE, entry: "top.sp", level: "amp",
    files: [
      ...manifestFiles.map((file) => {
        const bytes = fs.readFileSync(path.join(manifestDir, file));
        return { path: file, sha256: sha256(bytes), size: bytes.length };
      }),
      { path: ".packages/demo-remote/2.0/demo-remote.rnl", sha256: sha256(remote), size: remote.length, url: MANIFEST_REMOTE },
    ],
    // a bare include and a package by name look in the pool, in its order
    pool: ["lib/models.inc", "pkg/demo-local.rnl", ".packages/demo-remote/2.0/demo-remote.rnl"],
    ...change,
  };
}

/** Serve the manifest, its files from raw GitHub and the remote package; count the manifest's fetches. */
async function manifestRoutes(page, manifest, served = {}) {
  const counts = { manifest: 0 };
  await page.route(MANIFEST_URL, (route) => {
    counts.manifest += 1;
    return route.fulfill({ status: 200, contentType: "application/json", headers: { "Access-Control-Allow-Origin": "*" }, body: JSON.stringify(manifest) });
  });
  await page.route(`${MANIFEST_BASE}**`, (route) => {
    const file = new URL(route.request().url()).pathname.split("/").slice(4).join("/");
    const body = served[file] ?? (manifestFiles.includes(file) ? fs.readFileSync(path.join(manifestDir, file)) : null);
    return body === null ? route.fulfill({ status: 404, body: "missing" })
      : route.fulfill({ status: 200, contentType: "text/plain", headers: { "Access-Control-Allow-Origin": "*" }, body });
  });
  await page.route(MANIFEST_REMOTE, (route) => route.fulfill({ status: 200, contentType: "text/plain",
    headers: { "Access-Control-Allow-Origin": "*" }, body: fs.readFileSync(path.join(root, "tests/viewer/inputs/manifest-remote.rnl")) }));
  return counts;
}

test("?manifest= opens the files of a manifest: its pool and packages, its level, the source bar and a read-only Library group", async ({ page }) => {
  // "(top)": the top level of the entry; a level in another file opens that file, as the next tests show
  const counts = await manifestRoutes(page, demoManifest({ level: "(top)" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  const doc = await shown(page);
  // the relative include, the bare one on the search path and both packages are found
  expect(doc.diagnostics.filter((d) => d.severity === "error")).toEqual([]);
  expect(doc.files.map((f) => f.name)).toEqual(expect.arrayContaining(["top.sp", "cells/amp.sp", "lib/models.inc"]));
  expect(await page.evaluate(() => window.viewer.level)).toBe(0);
  const bar = page.locator("#manifest-bar");
  await expect(bar).toBeVisible();
  await expect(bar.locator(".manifest-title")).toHaveText("Manifest demo");
  await expect(bar).toContainText("someone");
  await expect(bar.locator(".manifest-source")).toHaveText("Source: someone/design@0123456");
  await expect(bar.locator(".manifest-source")).toHaveAttribute("href", MANIFEST_TREE);
  // the source is the bar's only link
  await expect(bar.locator("a")).toHaveCount(1);
  await page.locator("#tab-files").click();
  const group = page.locator('.lib-group[data-group="external"]');
  await expect(group.locator(".lib-title")).toHaveText("From external manifest · demo · read only");
  await expect(group.locator(".pool-open")).toHaveText([".packages/demo-remote/2.0/demo-remote.rnl", "cells/amp.sp", "cells/stage.sp", "lib/models.inc", "pkg/demo-local.rnl", "top.sp"]);
  await expect(group.getByRole("button", { name: /Exclude/ })).toHaveCount(0);
  // read only limits saving, not editing: the text of a manifest's file is edited (below, with a solve)
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  await expect(page.locator("#source .editor:not([hidden]) textarea")).toHaveCount(1);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  // Chinese: the title and the way back follow the language
  await page.evaluate(() => window.viewer.command("language-zh"));
  await expect(bar.locator(".manifest-title")).toHaveText("清单示例");
  await page.evaluate(() => window.viewer.command("language-en"));
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_REVIEW_DIR, "external-manifest.png") });
  }
  // Reload reads the manifest again
  const before = counts.manifest;
  await opened(page, () => page.keyboard.press("F5"));
  expect(counts.manifest).toBe(before + 1);
});

test("a comment in a sealed manifest file downloads a changed copy with a seal notice", async ({ page }) => {
  await manifestRoutes(page, demoManifest());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  const before = await shown(page);
  await expect(page.locator("#manifest-bar")).toBeVisible();
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget()?.kind)).toBe("comment-file");
  const target = page.evaluate(async () => (await import("./comment-files.js")).chooseCommentTarget());
  const choose = page.getByRole("dialog", { name: "Where New Comments Go" });
  await choose.getByRole("option", { name: "This netlist, top.sp" }).click();
  await choose.getByRole("button", { name: "Choose" }).click();
  expect(await target).toMatchObject({ kind: "netlist", writable: false, sealed: true });
  const write = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Keep the sealed original" }, person: true,
  }));
  const copy = page.getByRole("dialog", { name: "Save Comment Copy" });
  await expect(copy).toContainText("The copy will no longer match the original file's seal.");
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_REVIEW_DIR, "comment-copy-seal.png") });
  }
  const downloaded = page.waitForEvent("download");
  await copy.getByRole("button", { name: "Download Copy" }).click();
  const file = await downloaded;
  expect(file.suggestedFilename()).toBe("top-copy.sp");
  expect(fs.readFileSync(await file.path(), "utf8")).toContain('text="Keep the sealed original"');
  expect(await write).toMatchObject({ path: "top-copy.sp" });
  expect((await shown(page)).files[0].text).toBe(before.files[0].text);
});

test("a sealed manifest's default comment file is made in the viewer workspace", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "(top)" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  const original = await shown(page);
  const target = () => page.evaluate(async () => (await import("./comment-files.js")).commentTarget());
  await expect.poll(target).toMatchObject({ kind: "comment-file", exists: false });
  const writing = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Review the manifest" }, person: true,
  }));
  const chooser = page.getByRole("dialog", { name: "Where New Comments Go" });
  await chooser.getByRole("button", { name: "Choose" }).click();
  await writing;
  const commented = await shown(page);
  expect(commented.files[0].name).toBe("top.sp.comment.rnl");
  await expect.poll(async () => (await shown(page)).levels[0].comments?.map((comment) => comment.text)).toContain("Review the manifest");
  expect(commented.files.find((file) => file.name === "top.sp").text).toBe(original.files[0].text);
});

test("returning from a manifest subcircuit comment file keeps the sidecar in the comment bar and retains downloaded comments", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "amp" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe("amp");
  const originalTop = await page.evaluate(() => window.viewer.doc.files.find((f) => f.name === "top.sp")?.text);
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget())).toMatchObject({
    kind: "comment-file", path: "/demo/top.sp.comment.rnl", exists: false,
  });
  const writing = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Check amp gain" }, person: true,
  }));
  await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  await writing;
  await expect(page.locator("#level-name")).toHaveText("amp");
  const bar = page.locator("#comment-bar");
  await expect(bar).toContainText("Comments on top.sp.");
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe("top.sp.comment.rnl");
  expect(fs.readFileSync(await download.path(), "utf8")).toMatch(/scope="amp".*text="Check amp gain"/);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);

  await opened(page, () => bar.getByRole("button", { name: "Open top.sp" }).click());
  await expect(bar).toContainText("top.sp.comment.rnl has comments on this file.");
  await expect(bar.getByRole("button", { name: "Open Comment File" })).toBeVisible();
  expect(await page.evaluate(async () => (await import("./comment-files.js")).commentFiles().files)).toEqual([
    { path: "/demo/top.sp.comment.rnl", name: "top.sp.comment.rnl", label: null },
  ]);
  await opened(page, () => bar.getByRole("button", { name: "Open Comment File" }).click());
  expect(await page.evaluate(() => window.viewer.doc.files[0].name)).toBe("top.sp.comment.rnl");
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toMatch(/scope="amp".*text="Check amp gain"/);

  // Adding a second comment after reopening the sidecar keeps the first comment in both UI and download.
  await page.evaluate(() => window.rnlViewer.run("go-level", { name: "amp" }));
  await expect(page.locator("#level-name")).toHaveText("amp");
  await expect.poll(() => page.evaluate(() => (window.viewer.doc.levels[window.viewer.level].comments ?? []).map((c) => c.text))).toEqual(["Check amp gain"]);
  await page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Check amp bias" }, person: true,
  }));
  await expect.poll(() => page.evaluate(() => (window.viewer.doc.levels[window.viewer.level].comments ?? []).map((c) => c.text).sort())).toEqual([
    "Check amp bias", "Check amp gain",
  ]);
  const [secondDownload] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(secondDownload.suggestedFilename()).toBe("top.sp.comment.rnl");
  const secondText = fs.readFileSync(await secondDownload.path(), "utf8");
  expect(secondText).toMatch(/scope="amp".*text="Check amp gain"/);
  expect(secondText).toMatch(/scope="amp".*text="Check amp bias"/);
  expect(await page.evaluate(() => window.viewer.doc.files.find((f) => f.name === "top.sp")?.text)).toBe(originalTop);
});

test("a manifest with level (top) stays on an empty entry that includes one uncalled subcircuit", async ({ page }) => {
  const topText = '* Top\n.include "cells/stage.sp"\n.end\n';
  for (const [label, stageText] of [
    ["without records", ".subckt stage a b\nR1 a b 1k\n.ends\n"],
    ["with subcircuit records", ".subckt stage a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n"],
  ]) {
    await page.unrouteAll();
    await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
    const files = { "top.sp": topText, "cells/stage.sp": stageText };
    const manifest = {
      format: 1, id: "empty-top", title: { en: `Empty top (${label})` }, base: MANIFEST_BASE,
      entry: "top.sp", level: "(top)",
      files: Object.entries(files).map(([file, text]) => {
        const bytes = Buffer.from(text);
        return { path: file, sha256: sha256(bytes), size: bytes.length };
      }),
      pool: [],
    };
    await manifestRoutes(page, manifest, files);
    await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
    await shown(page);
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
    await page.waitForTimeout(200);
    expect(await page.evaluate(() => ({
      file: window.viewer.doc.file, level: window.viewer.doc.levels[window.viewer.level]?.title,
    })), label).toEqual({ file: "top.sp", level: "top.sp" });
    await expect(page.locator("#entry-card"), label).toBeVisible();
    await expect(page.locator("#entry-card .entry-title"), label).toHaveText(["stage"]);
    await expect(page.locator("#up"), label).toBeHidden();
  }
});

test("a file of a manifest whose SHA-256 does not match is named and nothing opens; a missing level is told", async ({ page }) => {
  await manifestRoutes(page, demoManifest(), { "cells/amp.sp": "* changed\n" });
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await expect(page.locator("#diags .diag.error .msg")).toContainText("cells/amp.sp");
  expect(await page.evaluate(() => window.viewer.doc)).toBeNull();
  await expect(page.locator("#manifest-bar")).toBeHidden();

  await page.unrouteAll();
  await manifestRoutes(page, demoManifest({ level: "nothing" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  await expect(page.locator("#notice")).toContainText("no level nothing");
  // a manifest with no title, author or source has no bar
  await page.unrouteAll();
  await manifestRoutes(page, demoManifest({ title: undefined, author: undefined, source: undefined }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  await expect(page.locator("#manifest-bar")).toBeHidden();
  // ?level= wins over the manifest's
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}&level=amp`);
  await shown(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level].title)).toBe("amp");
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/demo/top.sp");
});

test("an embedded canvas opens the files of a manifest by ?manifest=", async ({ page }) => {
  await manifestRoutes(page, demoManifest());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?embed=1&manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await expect(page.locator("#canvas > svg")).toBeVisible();
  await expect(page.locator("#manifest-bar")).toBeHidden();
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.levels[window.viewer.level]?.title)).toBe("amp");
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/demo/top.sp");
});

test("the bar stays while a file of the manifest is shown, goes with another file, and comes back with one of its files", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "(top)" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  const bar = page.locator("#manifest-bar");
  await expect(bar).toBeVisible();
  await page.locator("#tab-files").click();
  const group = page.locator('.lib-group[data-group="external"]');
  // another file of the manifest, opened from the Library
  await opened(page, () => group.locator(".pool-open", { hasText: /^cells\/amp\.sp$/ }).click());
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/demo/cells/amp.sp");
  await expect(bar).toBeVisible();
  await expect(bar.locator(".manifest-title")).toHaveText("Manifest demo");
  // a file of the computer has nothing to do with the manifest
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "local.sp", mimeType: "text/plain", buffer: Buffer.from("* local\nR1 a 0 1k\n.end\n") }));
  await expect(bar).toBeHidden();
  // and the manifest's entry again
  await opened(page, () => group.locator(".pool-open", { hasText: /^top\.sp$/ }).click());
  await expect(bar).toBeVisible();
  await expect(bar.locator(".manifest-source")).toHaveText("Source: someone/design@0123456");
});

test("the bar names a manifest's authors in their order, each with an https address as a link", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "(top)", author: [
    { name: "Ada", url: "https://example.org/ada" }, { name: "Bob" }, { name: "Eve", url: "javascript:alert(1)" },
  ] }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  const authors = page.locator("#manifest-bar .manifest-author");
  await expect(authors).toHaveText("Ada, Bob, Eve");
  const links = authors.locator("a");
  await expect(links).toHaveCount(1);
  await expect(links).toHaveText("Ada");
  await expect(links).toHaveAttribute("href", "https://example.org/ada");
  await expect(links).toHaveAttribute("target", "_blank");
  await expect(links).toHaveAttribute("rel", "noopener noreferrer");
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_REVIEW_DIR, "manifest-authors.png"), clip: { x: 420, y: 0, width: 780, height: 120 } });
  }
});

test("a manifest's source links only an https address, as an author's: another links the commit's tree", async ({ page }) => {
  const source = { repo: "someone/design", commit: "0123456789abcdef0123456789abcdef01234567", url: "javascript:alert(1)" };
  await manifestRoutes(page, demoManifest({ level: "(top)", source }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  const link = page.locator("#manifest-bar .manifest-source");
  await expect(link).toHaveText("Source: someone/design@0123456");
  await expect(link).toHaveAttribute("href", `https://github.com/someone/design/tree/${source.commit}`);
});

test("a manifest's level defined in an included file is shown in the entry's document, with all it includes", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "amp" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level].title)).toBe("amp");
  const doc = await page.evaluate(() => window.viewer.doc);
  // the entry stays the document: amp is entered there, not opened from cells/amp.sp alone
  expect(doc.path).toBe("/demo/top.sp");
  expect(doc.files.map((f) => f.name)).toEqual(expect.arrayContaining(["top.sp", "cells/amp.sp", "lib/models.inc"]));
  expect(doc.levels[await page.evaluate(() => window.viewer.level)].kind).toBe("subckt");
  await expect(page).toHaveTitle(/^top\.sp/);
});

test("the files of a manifest are searched as the Library's: Auto Include finds a subcircuit for a file opened alone", async ({ page }) => {
  await manifestRoutes(page, demoManifest({ level: "(top)" }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
  await shown(page);
  expect(await page.evaluate(() => document.getElementById("auto-include").checked)).toBe(true);
  const defined = () => page.evaluate(() => {
    const doc = window.viewer.doc;
    // (defined in this file's reading, or in another file the reading names)
    return doc.levels.flatMap((l) => l.children).filter((c) => c.master === "amp").map((c) => c.level !== null || c.host != null);
  });
  // a file of the manifest that uses amp without including it, opened from the Library
  await page.locator("#tab-files").click();
  await opened(page, () => page.locator('.lib-group[data-group="external"] .pool-open', { hasText: /^cells\/stage\.sp$/ }).click());
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/demo/cells/stage.sp");
  expect(await defined()).toEqual([true]);
  // a file of the computer that uses amp: the manifest's files are searched for it too
  await opened(page, () => page.locator("#file-input").setInputFiles({ name: "local.sp", mimeType: "text/plain", buffer: Buffer.from("* local\nX9 a b amp\n.end\n") }));
  expect(await defined()).toEqual([true]);
});

/** The site served with the rnl the tests built (serve.mjs --rnl), on a port of its own: the process and the site's address. */
async function solverServer() {
  const server = spawn(process.execPath, [path.join(root, "apps", "web", "serve.mjs"), "--port", "0", "--rnl", process.env.RNL_BIN, "--solver-config", "seconds=300"], { stdio: ["ignore", "pipe", "inherit"] });
  const url = await new Promise((resolve, reject) => {
    let out = "";
    server.stdout.on("data", (chunk) => {
      out += chunk;
      const found = /(http:\/\/127\.0\.0\.1:\d+\/)/.exec(out);
      if (found) resolve(found[1]);
    });
    server.on("exit", () => reject(new Error(`serve.mjs stopped: ${out}`)));
  });
  return { server, url };
}

test("the Solve view lists the constraints of a netlist before any solve; a development server with a solver solves with it, a site without one in the browser", async ({ page }) => {
  // two servers, two page loads in the engine, and a debug build of rnl solving: slow on a loaded runner
  test.setTimeout(120000);
  // the server of the site has no solver service: the page asks it, finds none, and solves in the browser (apps/web/solver-worker.js);
  // before any solve its Solve view lists the constraints the real core gives with the Document
  const sent = [];
  page.on("request", (request) => { if (/rnl-solver\/solve$/.test(request.url())) sent.push(request.url()); });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/10-constraints-and-priority.sp`);
  await expect(page).toHaveTitle(/^10-constraints-and-priority\.sp/);
  await expect(page.locator("#tab-solve")).toBeVisible();
  await expect(page.locator("#menubar .menu-title")).toContainText(["Solve"]);
  await expect(page.locator('#menubar .menu-item[data-id="solve"]')).toHaveCount(1);
  await expect(page.locator('#menubar .menu-item[data-id="toggle-layout"]')).toHaveCount(1);
  await page.keyboard.press("7");
  await expect(page.locator("#pane-solve")).toBeVisible();
  await expect(page.locator("#constraints-list li.constraint")).toHaveCount(22, { timeout: 30000 });
  await expect(page.locator("#constraints-list .st")).toHaveCount(0);
  expect(sent).toEqual([]);
  // the same site served with the rnl the tests built (serve.mjs --rnl), on a port of its own
  const { server, url } = await solverServer();
  try {
    await page.goto(`${url}?url=samples/cases/10-constraints-and-priority.sp`);
    await expect(page).toHaveTitle(/^10-constraints-and-priority\.sp/);
    await expect(page.locator("#tab-solve")).toBeVisible();
    await expect(page.locator("#menubar .menu-title")).toContainText(["Solve"]);
    await expect(page.locator('#menubar .menu-item[data-id="solve"]')).toHaveCount(1);
    // the files the page read go to the service; what comes back is drawn as a preview, with the constraints listed
    const posts = [];
    page.on("request", (request) => { if (request.method() === "POST" && request.url().endsWith("rnl-solver/solve")) posts.push(request.postDataJSON()); });
    // a solve is not begun while the netlist is still being read
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
    await page.keyboard.press("F9");
    await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
    expect(posts).toHaveLength(1);
    expect(posts[0].entry).toMatch(/10-constraints-and-priority\.sp$/);
    // the web viewer's own default over the solver's (solve-settings.js)
    expect(posts[0].config).toBe("reroute_nets=true");
    // the files as the build read them: Auto Include and the Library's place among them
    expect(posts[0].auto_include).toBe(true);
    expect(posts[0].include_std).toBe(true);
    expect(posts[0].library_prefix).toBe("/<pool>");
    expect(posts[0].search_paths).toEqual([]);
    await expect(page.locator("#solve-views")).toBeVisible();
    const rows = page.locator("#constraints-list li.constraint");
    expect(await rows.count()).toBe(22);
    await expect(page.locator("#constraints-count")).toHaveText("22 constraints");
    // and each says what became of it
    await expect(rows.first().locator(".st")).toHaveText(/^[✓✗?!]$/);
    // a click on a row lights up what it acts on in the drawing, and a second click ends it
    const row = rows.filter({ hasText: /\{#/ }).first();
    await row.click();
    await expect(row).toHaveClass(/selected/);
    await expect.poll(() => page.locator(".drawing svg [data-id].usage-muted").count()).toBeGreaterThan(0);
    await row.click();
    await expect(page.locator(".drawing svg [data-id].usage-muted")).toHaveCount(0);
    // Export Image of the preview draws again the texts the service says the solve wrote (`files`), as with the solver
    // in the browser: no message that the document was not loaded in this page
    const download = page.waitForEvent("download");
    await page.evaluate(() => { void window.viewer.command("export-svg"); });
    expect((await download).suggestedFilename()).toMatch(/\.svg$/);
    await expect(page.locator("dialog.dialog")).toHaveCount(0);
    // Close Preview shows the netlist as read
    await page.evaluate(() => window.viewer.command("solve-close"));
    await expect(page.locator("#preview-badge")).toBeHidden();
  } finally {
    server.kill();
  }
});

/**
 * Keep what the page and the solver's Worker say to each other: `window.__solver` gets the requests of
 * the page (without the files' texts) and the names of the events of the solve, in order.
 */
async function watchSolverWorker(page) {
  await page.addInitScript(() => {
    const Original = window.Worker;
    window.__solver = { requests: [], events: [], started: 0, tables: 0, checks: [] };
    window.Worker = class extends Original {
      constructor(url, options) {
        super(url, options);
        if (!/solver-worker\.js/.test(String(url))) return;
        window.__solver.started += 1;
        const post = this.postMessage.bind(this);
        this.postMessage = (message, ...rest) => {
          if (message.request) {
            const { files, ...request } = message.request;
            window.__solver.requests.push({ ...request, files: Object.keys(files) });
          } else if (message.table) window.__solver.tables += 1;
          else if (message.check) window.__solver.checks.push(message.check.solver_config);
          return post(message, ...rest);
        };
        this.addEventListener("message", (e) => {
          if (e.data.event) window.__solver.events.push(e.data.event.event);
        });
      }
    };
  });
}

test("the web viewer solves in the browser: its Worker starts at the first Solve, not before, and tells the events of the solve", async ({ page }) => {
  test.setTimeout(120000);
  await watchSolverWorker(page);
  const requested = [];
  page.on("request", (request) => requested.push(new URL(request.url()).pathname.replace(/^\//, "")));
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  // to look at a netlist the solver is not loaded, nor its Worker started
  expect(requested.filter((p) => /^(solver-worker\.js|core\/solver\.js|core\/rnl_solver_wasm\.wasm)$/.test(p))).toEqual([]);
  expect(await page.evaluate(() => window.__solver.started)).toBe(0);
  // Solve (F9) solves the circuit shown: its title is the level, and the files the page read are the request
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  expect(requested).toEqual(expect.arrayContaining(["solver-worker.js", "core/solver.js", "core/rnl_solver_wasm.wasm"]));
  const { requests, events, started } = await page.evaluate(() => window.__solver);
  expect(started).toBe(1);
  expect(requests).toHaveLength(1);
  expect(requests[0].entry).toMatch(/04-hierarchy\.sp$/);
  expect(requests[0].files).toContain(requests[0].entry);
  expect(requests[0].solver_config).toBe("reroute_nets=true");
  expect(typeof requests[0].level).toBe("string");
  // the events as docs/solver-progress.md has them: the run, the level, and the level done
  expect(events[0]).toBe("run");
  expect(events).toContain("level");
  expect(events).toContain("level-done");
  // the Document is the solved one, with the report of the level in the side panel
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("#solve-report .solve-level")).toHaveCount(1);
  await expect(page.locator("#solve-step")).toContainText("Solved:");
  // Solve All Circuits solves every level, with the Worker the first solve started
  await page.evaluate(() => window.viewer.command("solve-all"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving") && window.__solver.requests.length === 2);
  const all = await page.evaluate(() => window.__solver);
  expect(all.started).toBe(1);
  expect(all.requests[1].level).toBeNull();
  await expect.poll(() => page.locator("#solve-report .solve-level").count()).toBeGreaterThan(1);
  // Close Preview shows the netlist as read
  await page.evaluate(() => window.viewer.command("solve-close"));
  await expect(page.locator("#preview-badge")).toBeHidden();
});

test("a solve in the browser reads the files as the build did: a subcircuit of the Library that Auto Include added is solved too", async ({ page }) => {
  test.setTimeout(120000);
  await watchSolverWorker(page);
  await start(page);
  await page.locator("#include-input").setInputFiles({ name: "cell.inc", mimeType: "text/plain", buffer: Buffer.from("* cell\n.subckt cell p n\nR1 p n 1k\n.ends\n") });
  await expect(page.getByRole("button", { name: "Exclude cell.inc", exact: true })).toBeVisible();
  await page.locator("#file-input").setInputFiles({ name: "top.sp", mimeType: "text/plain", buffer: Buffer.from("* top\nX1 a 0 cell\n.end\n") });
  const built = await shown(page);
  expect(built.files).toHaveLength(2);
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  // the request is the build's: its Library, the directories it searched and Auto Include
  const [request] = await page.evaluate(() => window.__solver.requests);
  expect(request.pool).toEqual(["/<pool>/cell.inc"]);
  expect(request.auto_include).toBe(true);
  expect(request.library_prefix).toBe("/<pool>");
  expect(request).toHaveProperty("package_dirs");
  expect(request).toHaveProperty("search_paths");
  // the solved Document holds the Library's file, as the one built did
  const solved = await page.evaluate(() => window.viewer.doc);
  expect(solved.files.map((f) => f.path)).toEqual(built.files.map((f) => f.path));
  await expect(page.locator("#solve-step")).toContainText("Solved:");
});

test("Save Solved Copy downloads the solve shown: the netlist alone under its name with -solved, else a ZIP of the files in their places", async ({ page }) => {
  test.setTimeout(180000);
  const solve = async (url) => {
    await page.goto(`${process.env.RNL_WEB_URL}/?url=${url}`);
    await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
    await page.keyboard.press("F9");
    await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  };
  const saved = async () => {
    const download = page.waitForEvent("download");
    await page.evaluate(() => window.viewer.command("solve-save"));
    const file = await download;
    const dialog = page.locator("dialog.dialog");
    await expect(dialog.locator(".dialog-title")).toHaveText("Save Solved Copy");
    const said = await dialog.innerText();
    await dialog.getByRole("button").first().click();
    return { name: file.suggestedFilename(), text: fs.readFileSync(await file.path(), "latin1"), said };
  };
  // the netlist alone: one file, the solver's records in it
  await solve("samples/cases/01-rc-lowpass.sp");
  const one = await saved();
  expect(one.name).toBe("01-rc-lowpass-solved.sp");
  expect(one.text).toContain("@RNL");
  expect(one.said).toContain("Downloaded the solved copy as 01-rc-lowpass-solved.sp.");
  expect(one.said).toContain("The files that were opened are unchanged.");
  // a netlist that reads another file: a ZIP of both
  await solve("samples/cases/04-hierarchy.sp");
  const zip = await saved();
  expect(zip.name).toBe("04-hierarchy-solved.zip");
  expect(zip.text.startsWith("PK")).toBe(true);
  expect(zip.text).toContain("04-hierarchy.sp");
  expect(zip.said).toContain("Downloaded 04-hierarchy-solved.zip");
});

test("a solve in the browser is cancelled by stopping its Worker, and the next Solve starts another", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker, which holds the solver's module back here");
  test.setTimeout(120000);
  await watchSolverWorker(page);
  // the solver's module arrives late, so that Cancel is pressed while the solve is under way
  let held = null;
  await page.route("**/core/rnl_solver_wasm.wasm", async (route) => {
    if (!held) await new Promise((resolve) => (held = resolve));
    await route.continue().catch(() => {}); // the request of the Worker that was stopped has gone
  });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.keyboard.press("F9");
  await expect(page.locator("#solve-cancel")).toBeVisible();
  await expect.poll(() => held !== null).toBe(true);
  // Cancel stops the download too
  await expect(page.locator("#solve-step")).toHaveText("Downloading the solver…");
  await page.locator("#solve-cancel").click();
  await expect(page.locator("#solve-step")).toContainText("canceled");
  await expect(page.locator("#preview-badge")).toBeHidden();
  expect(await page.evaluate(() => document.body.classList.contains("solving"))).toBe(false);
  held();
  // the next Solve starts a Worker of its own, and solves
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  expect(await page.evaluate(() => window.__solver.started)).toBe(2);
});

test("a Solve that joins the solver's loading that Settings began says it downloads, and its Cancel opens no dialog", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker, which holds the solver's module back here");
  let held = null;
  await page.route("**/core/rnl_solver_wasm.wasm", async (route) => {
    await new Promise((resolve) => (held = resolve));
    await route.continue().catch(() => {});
  });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  // Solve › Settings reads the table: the solver begins to load
  await page.evaluate(() => window.viewer.command("solve-settings"));
  await expect.poll(() => held !== null).toBe(true);
  await page.keyboard.press("F9");
  await expect(page.locator("#solve-progress .solve-progress-stage")).toHaveText("Downloading the solver…");
  await expect(page.locator("#solve-step")).toHaveText("Downloading the solver…");
  await page.locator("#solve-cancel").click();
  await expect(page.locator("#solve-step")).toContainText("canceled");
  await page.waitForTimeout(300);
  await expect(page.locator("dialog[open]")).toHaveCount(0);
});

test("with settings kept, Cancel stops at once the solver's download that reading them began, and the next Solve downloads again", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker");
  await page.addInitScript(() => localStorage.setItem("solve-config", JSON.stringify({ beam: 8 })));
  let asked = 0;
  await page.route("**/core/rnl_solver_wasm.wasm", async () => { asked++; await new Promise(() => {}); });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.keyboard.press("F9");
  await expect.poll(() => asked).toBe(1);
  await expect(page.locator("#solve-step")).toHaveText("Downloading the solver…");
  await page.locator("#solve-cancel").click();
  await expect(page.locator("#solve-step")).toContainText("canceled", { timeout: 3000 });
  await expect(page.locator("#solve-progress")).toBeHidden();
  await page.keyboard.press("F9");
  await expect.poll(() => asked).toBe(2);
});

test("with settings kept, a solver that cannot be downloaded is asked for once, and says so with no panel behind", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker");
  await page.addInitScript(() => localStorage.setItem("solve-config", JSON.stringify({ beam: 8 })));
  let refused = 0;
  await page.route("**/core/rnl_solver_wasm.wasm", (route) => { refused++; return route.fulfill({ status: 503, body: "busy" }); });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.keyboard.press("F9");
  const dialog = page.locator("dialog.dialog");
  await expect(dialog).toContainText("The netlist could not be solved: the solver could not be downloaded (HTTP 503)");
  await expect(page.locator("#solve-progress")).toBeHidden();
  expect(refused).toBe(1);
  await dialog.getByRole("button").first().click();
  // the settings kept are kept
  expect(await page.evaluate(() => localStorage.getItem("solve-config"))).toBe(JSON.stringify({ beam: 8 }));
});

test("the panel of a solve while the solver downloads says no more bytes come than its size", async ({ page }) => {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  const panel = page.locator("#solve-progress");
  await page.evaluate(async () => {
    const p = await import("./solve-progress.js");
    p.progressBegin("top.sp");
    p.progressEvent({ event: "load", phase: "download", done: 8200000, total: 7500000 });
  });
  await expect(panel.locator(".solve-progress-time")).toHaveText("7.5 of 7.5 MB");
  await expect(panel.locator(".solve-progress-bar")).toHaveAttribute("aria-valuenow", "100");
});

/** Note, from the start, the phases of the solver's loading that its Worker tells the page, and what the panel of the solve says. */
async function watchSolverLoading(page) {
  await page.addInitScript(() => {
    window.__loads = [];
    window.__panel = [];
    const Base = window.Worker;
    window.Worker = class extends Base {
      constructor(url, options) {
        super(url, options);
        this.addEventListener("message", (e) => { if (e.data?.load) window.__loads.push(e.data.load); });
      }
    };
    addEventListener("DOMContentLoaded", () => {
      const host = document.getElementById("solve-progress-host");
      new MutationObserver(() => {
        const stage = host.querySelector(".solve-progress-stage")?.textContent ?? "";
        const time = host.querySelector(".solve-progress-time")?.textContent ?? "";
        const last = window.__panel.at(-1);
        if (!last || last[0] !== stage || last[1] !== time) window.__panel.push([stage, time]);
      }).observe(host, { subtree: true, childList: true, characterData: true });
    });
  });
}
const LOADING = ["Downloading the solver…", "Preparing the solver…"];

test("the first solve in the browser says it downloads the solver, with how much of it came, then prepares it; a later solve does neither", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker, which holds the solver's module back here");
  test.setTimeout(120000);
  await watchSolverLoading(page);
  let held = null;
  await page.route("**/core/rnl_solver_wasm.wasm", async (route) => {
    if (!held) await new Promise((resolve) => (held = resolve));
    await route.continue();
  });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  const bytes = await page.evaluate(() => fetch("solver.json").then((r) => r.json()).then((j) => j.bytes));
  await page.keyboard.press("F9");
  await expect.poll(() => held !== null).toBe(true);
  // while it downloads: the line, the panel, and a bar of the share come, of the size solver.json gives
  const panel = page.locator("#solve-progress");
  await expect(page.locator("#solve-step")).toHaveText("Downloading the solver…");
  await expect(panel.locator(".solve-progress-stage")).toHaveText("Downloading the solver…");
  await expect(panel.locator(".solve-progress-time")).toHaveText(`0.0 of ${(bytes / 1e6).toFixed(1)} MB`);
  await expect(panel.locator(".solve-progress-bar")).toHaveAttribute("aria-valuenow", "0");
  await expect(panel).not.toHaveClass(/indeterminate/);
  await page.waitForTimeout(1500);
  held();
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  // downloaded to the last byte, prepared, ready; and the solve's clock started after
  const loads = await page.evaluate(() => window.__loads);
  expect(loads.map((l) => l.phase).filter((p, k, all) => p !== all[k - 1])).toEqual(["download", "compile", "ready"]);
  const last = loads.filter((l) => l.phase === "download").at(-1);
  expect(last).toEqual({ phase: "download", done: bytes, total: bytes });
  const said = await page.evaluate(() => window.__panel);
  const after = said.findIndex(([stage], k) => k > 0 && !LOADING.includes(stage) && LOADING.includes(said[k - 1][0]));
  expect(after).toBeGreaterThan(0);
  expect(parseFloat(said[after][1])).toBeLessThan(1);
  await expect(page.locator("#solve-step")).toContainText("Solved:");
  // a later solve of the same page: the solver is loaded, and nothing says it loads
  await page.evaluate(() => { window.__panel = []; });
  await page.evaluate(() => window.viewer.command("solve-all"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving") && document.querySelector("#solve-step").textContent.startsWith("Solved:"), null, { timeout: 90000 });
  expect((await page.evaluate(() => window.__loads)).length).toBe(loads.length);
  expect((await page.evaluate(() => window.__panel)).some(([stage]) => LOADING.includes(stage))).toBe(false);
});

test("a solver that cannot be downloaded says so, and the next Solve downloads it again", async ({ page, browserName }) => {
  test.skip(browserName !== "chromium", "only Chromium routes the requests of a Worker");
  test.setTimeout(120000);
  let refused = 0;
  await page.route("**/core/rnl_solver_wasm.wasm", async (route) => {
    if (refused++ === 0) return route.fulfill({ status: 503, body: "busy" });
    await route.continue();
  });
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy\.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.keyboard.press("F9");
  const dialog = page.locator("dialog.dialog");
  await expect(dialog).toContainText("The netlist could not be solved: the solver could not be downloaded (HTTP 503)");
  await dialog.getByRole("button").first().click();
  await expect(page.locator("#solve-progress")).toBeHidden();
  await dialogGone(page);
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  expect(refused).toBe(2);
});

test("the panel of a solve while the solver loads: a moving bar when its size is not known, then preparing, and the solve's clock from when it is ready", async ({ page }) => {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  const panel = page.locator("#solve-progress");
  await page.evaluate(async () => {
    const p = await import("./solve-progress.js");
    window.__progress = p;
    p.progressBegin("top.sp");
    p.progressEvent({ event: "load", phase: "download", done: 1200000, total: null });
  });
  await expect(panel.locator(".solve-progress-stage")).toHaveText("Downloading the solver…");
  await expect(panel.locator(".solve-progress-time")).toHaveText("1.2 MB");
  await expect(panel).toHaveClass(/indeterminate/);
  await expect(panel.locator(".solve-progress-bar")).not.toHaveAttribute("aria-valuenow", /.*/);
  await page.evaluate(() => window.__progress.progressEvent({ event: "load", phase: "compile" }));
  await expect(panel.locator(".solve-progress-stage")).toHaveText("Preparing the solver…");
  await expect(panel.locator(".solve-progress-time")).toHaveText("");
  await expect(panel).toHaveClass(/indeterminate/);
  // the loading took a while: the solve's time does not count it
  await page.waitForTimeout(1200);
  await page.evaluate(() => window.__progress.progressEvent({ event: "load", phase: "ready" }));
  await expect(panel.locator(".solve-progress-stage")).toHaveText("Starting");
  expect(parseFloat(await panel.locator(".solve-progress-time").textContent())).toBeLessThan(0.5);
  await expect(panel).not.toHaveClass(/indeterminate/);
  await page.evaluate(() => window.__progress.progressEnd());
  await expect(panel).toBeHidden();
});

test("Respace in the browser asks the solver's module for a respace of the file, and a level it cannot respace is left as it is, with the reason", async ({ page }) => {
  test.setTimeout(120000);
  await watchSolverWorker(page);
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.evaluate(() => window.viewer.command("solve-respace"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  const [request] = await page.evaluate(() => window.__solver.requests);
  expect(request.respace).toBe(true);
  await expect(page.locator("#solve-step")).toContainText("Respaced:");
  await page.locator("#solve-view-report").click();
  await expect(page.locator("#solve-report .solve-note")).toContainText("A preview of the respace");
  // this sample has no record of the solver that fits: the report says why, and the level is as it was
  await expect(page.locator("#solve-report")).toContainText("not solved");
});

test("the settings dialog of the web viewer is drawn from the solver's module, which checks them, and a solve takes them", async ({ page }) => {
  test.setTimeout(120000);
  await watchSolverWorker(page);
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/04-hierarchy.sp`);
  await expect(page).toHaveTitle(/^04-hierarchy.sp/);
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  expect(await page.evaluate(() => window.__solver.started)).toBe(0);
  await page.evaluate(() => window.viewer.command("solve-settings"));
  const dialog = page.locator("dialog.dialog");
  // the solver has one layout: no setting chooses it
  await expect(dialog.getByLabel("spacing_x", { exact: true })).toHaveValue("0");
  await expect(dialog.getByLabel("layout", { exact: true })).toHaveCount(0);
  // the web viewer routes each net again by default, as the solver does not
  await expect(dialog.getByLabel("reroute_nets", { exact: true })).toBeChecked();
  await dialog.getByLabel("spacing_x", { exact: true }).fill("2");
  await dialog.getByLabel("join_trees", { exact: true }).check();
  await dialog.locator("fieldset", { hasText: "Time for the whole file" }).getByLabel("set").check();
  await dialog.getByLabel("timeall", { exact: true }).fill("45");
  await dialog.getByRole("button", { name: "OK" }).click();
  await expect(dialog).toHaveCount(0);
  // the solver's module gave the table and checked the settings before they were kept
  expect(await page.evaluate(() => [window.__solver.started, window.__solver.tables, window.__solver.checks])).toEqual([1, 1, ["join_trees=true,reroute_nets=true,spacing_x=2"]]);
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 90000 });
  const [request] = await page.evaluate(() => window.__solver.requests);
  expect(request.solver_config).toBe("join_trees=true,reroute_nets=true,spacing_x=2");
  expect(request.timeall).toBe(45); // beside the settings, not among them
});

test("a manifest's files are edited, downloaded and solved by a development server's solver, with the edit and the manifest's files and pool", async ({ page }) => {
  test.setTimeout(120000);
  const { server, url } = await solverServer();
  try {
    await manifestRoutes(page, demoManifest({ level: "(top)" }));
    await page.goto(`${url}index.html?manifest=${encodeURIComponent(MANIFEST_URL)}`);
    await shown(page);
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
    await expect(page.locator("#menubar .menu-title")).toContainText(["Solve"]);
    // read only limits saving, not editing: the text is edited, and the changes applied
    await page.evaluate(() => window.viewer.command("toggle-edit"));
    const area = page.locator("#source textarea:not([hidden])").first();
    await area.fill((await area.inputValue()).replace("R9 out 0 10k", "R9 out 0 22k"));
    await page.locator("#apply-edits").click();
    await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text.includes("R9 out 0 22k"))).toBe(true);
    expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["top.sp"]);
    // Download File gives the edited text, and nothing is overwritten
    const download = page.waitForEvent("download");
    await page.evaluate(() => window.viewer.command("save"));
    const file = await download;
    expect(fs.readFileSync(await file.path(), "utf8")).toContain("R9 out 0 22k");
    // the solve sends the manifest's files and pool, with the edit
    const posts = [];
    page.on("request", (request) => { if (request.method() === "POST" && request.url().endsWith("rnl-solver/solve")) posts.push(request.postDataJSON()); });
    await page.evaluate(async () => (await import("./drawing.js")).zoomCenter(8));
    const zoomed = await page.evaluate(async () => (await import("./drawing.js")).viewCentre());
    await page.keyboard.press("F9");
    await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
    expect(posts).toHaveLength(1);
    expect(posts[0].entry).toBe("/demo/top.sp");
    expect(posts[0].files["/demo/top.sp"]).toContain("R9 out 0 22k");
    expect(Object.keys(posts[0].files)).toEqual(expect.arrayContaining(["/demo/cells/amp.sp", "/demo/cells/stage.sp", "/demo/lib/models.inc", "/demo/pkg/demo-local.rnl"]));
    expect(posts[0].pool).toEqual(expect.arrayContaining(["/demo/lib/models.inc", "/demo/pkg/demo-local.rnl"]));
    expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("R9 out 0 22k");
    // the solved drawing is fitted to the window, not left in the view it had
    const fitted = async () => {
      const before = await page.evaluate(async () => (await import("./drawing.js")).viewCentre());
      await page.evaluate(async () => (await import("./drawing.js")).fit());
      return [before, await page.evaluate(async () => (await import("./drawing.js")).viewCentre())];
    };
    const [solved, refit] = await fitted();
    expect(solved.scale).toBeCloseTo(refit.scale, 6);
    expect(solved.scale).not.toBeCloseTo(zoomed.scale, 3);
    // Close Preview: the netlist as edited, fitted too
    await page.evaluate(async () => (await import("./drawing.js")).zoomCenter(8));
    // closePreview is awaited, not the command or the badge: the badge goes as the netlist is opened, the text
    // has the edit before and after, and the fit comes last, so any of those would measure the view too early
    await page.evaluate(async () => (await import("./solve.js")).closePreview());
    await expect(page.locator("#preview-badge")).toBeHidden();
    await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text.includes("R9 out 0 22k"))).toBe(true);
    const [closed, again] = await fitted();
    expect(closed.scale).toBeCloseTo(again.scale, 6);
  } finally {
    server.kill();
  }
});

test("Use Standard Package rereads the same source, keeps drafts and persists independently of Auto Include", async ({ page }) => {
  await start(page);
  const text = "* RC\nR1 in out 1k\nC1 out 0 1p\n.end\n";
  const input = { name: "bare.sp", mimeType: "text/plain", buffer: Buffer.from(text) };
  const load = () => opened(page, () => page.locator("#file-input").setInputFiles(input));
  const symbols = doc => doc.levels[0].unplaced.filter(i => i.kind === "instance").map(i => i.symbol);
  const standard = ["$RESISTOR", "$CAPACITOR"];
  const blocks = ["(default block symbol)", "(default block symbol)"];
  const first = await load();
  expect(symbols(first)).toEqual(standard);
  expect(first.files[0].text).toBe(text);
  await page.locator("#tab-netlist").click();
  const box = page.locator("#include-std");
  if (!await box.isVisible()) await page.locator("#netlist-options-button").click();
  await expect(box).toBeChecked();
  const off = await opened(page, () => box.click());
  expect(symbols(off)).toEqual(blocks);
  expect(off.levels[0].lines).toEqual(first.levels[0].lines);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
  await start(page);
  expect(symbols(await load())).toEqual(blocks);
  await expect(box).not.toBeChecked();
  await expect(page.locator("#auto-include")).toBeChecked();
  await page.keyboard.press("Control+q");
  const draft = text.replace("1k", "2k");
  await page.locator("#source .editor:not([hidden]) textarea").fill(draft);
  const on = await opened(page, () => page.evaluate(() => window.viewer.command("toggle-include-std")));
  expect(symbols(on)).toEqual(standard);
  expect(on.files[0].text).toBe(text);
  await expect(page.locator("#source .editor:not([hidden]) textarea")).toHaveValue(draft);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["bare.sp"], unapplied: ["bare.sp"] });
});

test("Use Standard Package respects header choices and leaves other packages in effect", async ({ page }) => {
  await start(page);
  const check = async (name, reference, symbol) => {
    const text = '* RC\n* @RNL(type="header") { @VERSION("0.4"); ' + reference + ' }\nR1 in out 1k\n.end\n';
    const doc = await opened(page, () => page.locator("#file-input").setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from(text) }));
    expect(doc.files[0].text).toBe(text);
    expect(doc.levels[0].unplaced.find(i => i.name === "R1").symbol).toBe(symbol);
  };
  await check("version.sp", "", "$RESISTOR");
  await check("style.sp", '@USE-PACKAGE(name="rnl-std-style", version="0.4")', "$RESISTOR");
  await check("drop.sp", '@USE-PACKAGE(name="rnl-std-all") {}', "(default block symbol)");
  await opened(page, () => page.evaluate(() => window.viewer.command("toggle-include-std")));
  await check("explicit.sp", '@USE-PACKAGE(name="rnl-std-all", version="0.4")', "$RESISTOR");
});

test("Use Standard Package prepares only the solved copy's entry when F9 solves an included file", async ({ page }) => {
  test.setTimeout(120000);
  await watchSolverWorker(page);
  await start(page);
  const main = "* main\n.include child.inc\n.end\n";
  const child = "* child\n.subckt cell a b\nR1 a b 1k\n.ends\n";
  const doc = await opened(page, () => page.locator("#file-input").setInputFiles([
    { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(main) },
    { name: "child.inc", mimeType: "text/plain", buffer: Buffer.from(child) },
  ]));
  expect(doc.file).toBe("child.inc");
  const edited = main.replace("main", "draft");
  const prepare = dependency => page.evaluate(async ({ text, dependency }) => {
    const { entrySource } = await import("./visit-source.js");
    const source = entrySource((await import("./open.js")).currentSource());
    return (await import("./shell.js")).shell.prepareSave({ source, doc: window.viewer.doc,
      file: { path: "top.sp", name: "top.sp", text }, edits: { "top.sp": text, "child.inc": dependency } });
  }, { text: edited, dependency });
  const prepared = await prepare(child);
  expect(prepared).toContain("* draft");
  expect(prepared).toContain("rnl-std-all");
  // A top-level include can also supply the pin through an edited header.
  const pinned = child.replace("* child", '* child\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }');
  expect(await prepare(pinned)).toBe(edited);
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  expect(await page.evaluate(() => window.__solver.requests[0].include_std)).toBe(true);
  const snapshot = await page.evaluate(async () => {
    const copy = (await import("./shells/web.js")).solvedCopySnapshot();
    const saved = await copy.prepare();
    return { saved: saved.files, original: copy.files };
  });
  expect(snapshot.original.find(f => f.path === "/top.sp")).toMatchObject({ text: main, written: false });
  expect(snapshot.saved.find(f => f.path === "/top.sp").text).toContain("rnl-std-all");
  expect(snapshot.saved.find(f => f.path === "/child.inc").text).not.toContain("rnl-std-all");
  const [download] = await Promise.all([page.waitForEvent("download"), page.evaluate(() => window.viewer.command("solve-save"))]);
  const zip = fs.readFileSync(await download.path());
  const entry = await page.evaluate(async bytes => {
    const files = (await import("./zip.js")).readZip(new Uint8Array(bytes));
    const [, file] = [...files].find(([name]) => name.endsWith("top.sp"));
    return new TextDecoder().decode(await file.read());
  }, [...zip]);
  expect(entry).toBe(snapshot.saved.find(f => f.path === "/top.sp").text);
  await page.locator("dialog.dialog").getByRole("button").first().click();
  await dialogGone(page);
  const toggle = () => page.evaluate(() => window.viewer.command("toggle-include-std"));
  await toggle();
  await page.getByRole("dialog").getByRole("button", { name: "Cancel" }).click();
  await dialogGone(page);
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("#include-std")).toBeChecked();
  await toggle();
  const off = await opened(page, () => page.getByRole("dialog").getByRole("button", { name: "Close Preview" }).click());
  expect(off.files[0].text).toBe(main);
  expect(off.levels[0].unplaced.find(i => i.name === "R1").symbol).toBe("(default block symbol)");
  await expect(page.locator("#preview-badge")).toBeHidden();
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
  expect(await page.evaluate(() => window.__solver.requests[1].include_std)).toBe(false);
  const copy = await page.evaluate(async () => (await (await import("./shells/web.js")).solvedCopySnapshot().prepare()).files);
  expect(copy.find(f => f.path === "/top.sp")).toMatchObject({ text: main, written: false });
});
