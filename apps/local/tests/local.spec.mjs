// The local program, in a browser: it is started with a netlist, the page opens it, edits are saved where the file is, a change on
// disk is told, Solve runs in the program, the chooser lists the machine's files, and nothing is served to anyone without the
// session. The program is the one built (RNL_LOCAL_BIN, else the debug build), with the web viewer in it or RNL_LOCAL_SITE.

// the page tests' own fixture, which has the page freeze what it keeps (viewer.js `freezeKept`)
import { test, expect } from "../../../tests/viewer/viewer.js";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const exe = process.env.RNL_LOCAL_BIN || resolve(here, "../target/debug", process.platform === "win32" ? "rnl-viewer-local.exe" : "rnl-viewer-local");
const prefix = process.env.RNL_LOCAL_ARGS?.trim().split(/\s+/).filter(Boolean) ?? [];

let work, server, base, address, output;

/** Start the program on a netlist: the address it printed, which works once. */
async function start(...files) {
  const args = [...prefix, "--no-browser", "--settings", join(work, "settings.json"), ...(process.env.RNL_LOCAL_SITE ? ["--site", process.env.RNL_LOCAL_SITE] : []), ...files];
  const child = spawn(exe, args, { stdio: ["ignore", "pipe", "pipe"], env: { ...process.env, XDG_CONFIG_HOME: join(work, "config"), XDG_CACHE_HOME: join(work, "cache") } });
  output = "";
  const ready = new Promise((ok, fail) => {
    child.stdout.on("data", (chunk) => {
      output += chunk;
      const served = /serving on (http:\/\/127\.0\.0\.1:\d+)\//.exec(output);
      const token = /(http:\/\/127\.0\.0\.1:\d+\/__start\?t=[0-9a-f]{64})/.exec(output);
      if (served && token) ok({ base: served[1], address: token[1] });
    });
    child.stderr.on("data", (chunk) => (output += chunk));
    child.on("exit", (code) => fail(new Error(`the program ended with ${code}: ${output}`)));
  });
  const got = await ready;
  return { child, ...got };
}

test.beforeAll(() => {
  expect(existsSync(exe), `the program is built: ${exe}`).toBe(true);
});

test.beforeEach(async () => {
  // (as the file system resolves it, as the program names the folders it keeps: the temporary folder may be named through a
  // link, /var for /private/var on macOS, or by a short name, RUNNER~1 on a Windows runner)
  work = realpathSync.native(mkdtempSync(join(tmpdir(), "rnl-local-test-")));
  mkdirSync(join(work, "proj", "sim"), { recursive: true });
  mkdirSync(join(work, "proj", "models"), { recursive: true });
  writeFileSync(join(work, "proj", "models", "m.inc"), "* a model\n");
  writeFileSync(join(work, "proj", "sim", "extra.inc"), "* beside\n");
  writeFileSync(join(work, "outside.inc"), "* far away\n");
  writeFileSync(
    join(work, "proj", "sim", "top.sp"),
    ["* A top level", ".include extra.inc", ".include ../models/m.inc", ".include ../../outside.inc", "R1 a b 1k", "R2 b 0 1k",
      "* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }", "* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(9, 0); {#R1 #R2} @ALIGN(\"y\") }", ".end", ""].join("\n"),
  );
  writeFileSync(join(work, "proj", "sim", "other.sp"), "* Another\nR9 x 0 9k\n.end\n");
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "top.sp")));
});

test.afterEach(() => {
  server?.kill();
});

const document = (page) => page.evaluate(() => window.viewer.doc);

async function open(page) {
  await page.goto(address);
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"), null, { timeout: 90000 });
}

test("an address that works once opens the page, and nothing is served to anyone without the session", async ({ page, request }) => {
  const without = await request.get(`${base}/api/session`);
  expect(without.status()).toBe(403);
  const file = `${base}/f${join(work, "proj", "sim", "top.sp").replaceAll("\\", "/").replace(/^([^/])/, "/$1")}`;
  expect((await request.get(file)).status()).toBe(403);
  expect((await request.get(`${base}/api/ls?dir=/`)).status()).toBe(403);
  // a wrong Host is no business of the program's
  const foreign = await request.get(`${base}/`, { headers: { Host: "example.com" } });
  expect(foreign.status()).toBe(403);
  // a token that is wrong does not spend the right one (the next request is the user's own address, which still works)
  expect((await request.get(`${base}/__start?t=${"0".repeat(64)}`, { maxRedirects: 0 })).status()).toBe(403);
  await open(page);
  // the token is spent
  const again = await request.get(address, { maxRedirects: 0 });
  expect(again.status()).toBe(403);
  // the page has the key of the session, in its own storage, and the address bar no longer holds the token or the key
  expect(page.url()).not.toContain("__start");
  expect(page.url()).not.toContain("#k=");
  expect(await page.evaluate(() => sessionStorage.getItem("rnl-local-key"))).toMatch(/^[0-9a-f]{64}$/);
  // there is no cookie: a browser sends a cookie to every port of the address, and the key must not go to those
  expect(await page.context().cookies(base)).toEqual([]);
  expect(await page.evaluate(() => document.cookie)).toBe("");
  // nothing frames the page, and what is put in its address by another site does not reach it
  const home = await request.get(`${base}/?shell=local`);
  expect(home.headers()["content-security-policy"]).toContain("frame-ancestors 'none'");
  const stripped = await request.get(`${base}/?shell=local&url=https://evil.example/x.sp`, { maxRedirects: 0 });
  expect([stripped.status(), stripped.headers().location]).toEqual([302, "/?shell=local"]);
});

test("an agent's browser panel: the first line is the address alone, and the page reads again with its own address in the same tab", async ({ page, request }) => {
  // with --no-browser, the first line printed is the one-time address and nothing else, for a program to take as it is
  expect(output.split(/\r?\n/)[0]).toBe(address);
  await open(page);
  // (and, a little after, the way to read the page again, and the process to end to stop the program)
  expect(output).toContain(`${base}/?shell=local`);
  expect(output).toContain(`process ${server.pid},`);
  const own = page.url();
  expect(own).toBe(`${base}/?shell=local`);
  // a panel that is told to go to the page again: its own address, in the same tab, keeps the key of the session
  await page.evaluate(() => { window.before = true; });
  await page.goto(own);
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"), null, { timeout: 90000 });
  expect(await page.evaluate(() => window.before)).toBeUndefined();
  expect((await document(page)).path.replaceAll("\\", "/")).toMatch(/proj\/sim\/top\.sp$/);
  // and F5 too
  await page.reload();
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"), null, { timeout: 90000 });
  expect((await document(page)).path.replaceAll("\\", "/")).toMatch(/proj\/sim\/top\.sp$/);
  // the one-time address, a second time, says so and names the page's own address
  const again = await request.get(address, { maxRedirects: 0 });
  expect(again.status()).toBe(403);
  expect(await again.text()).toContain("/?shell=local");
});

test("the page opens the netlist named on the command line, and the files it includes beside it and above it, not those beyond", async ({ page }) => {
  await open(page);
  const doc = await document(page);
  // (the Document names the entry by its path, and the files it holds by their paths below its folder)
  expect(doc.path.replaceAll("\\", "/")).toMatch(/proj\/sim\/top\.sp$/);
  await expect(page.locator("#canvas > svg")).toBeVisible();
  const names = doc.files.map((f) => f.name);
  expect(names.join(" ")).toContain("extra.inc");
  expect(names.join(" ")).toContain("m.inc");
  expect(names.join(" ")).not.toContain("outside.inc");
  // the one that was refused is said as a missing include, not served
  expect(JSON.stringify(doc.diagnostics) + JSON.stringify(doc.missing)).toContain("outside.inc");
});

for (const disabled of [true, false]) {
  for (const copy of [false, true]) {
    test(`${copy ? "Save As" : "Save"} respects a restored include with the standard package ${disabled ? "disabled" : "implicit"}`, async ({ page }) => {
      const dir = join(work, "proj", "sim");
      const top = join(dir, "top.sp");
      const child = join(dir, "extra.inc");
      const to = copy ? join(dir, "copy.sp") : top;
      const original = '* top\n.include "extra.inc"\nR1 a 0 1k\n.end\n';
      const draft = original.replace("1k", "23k");
      const off = '* off\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all") {} }\n';
      const plain = "* no package\n";
      writeFileSync(top, original);
      writeFileSync(child, disabled ? off : plain);
      await open(page);
      const toggle = () => page.evaluate(() => window.viewer.command("toggle-edit"));
      const area = page.locator("#source .editor:not([hidden]) textarea");
      const crumb = page.locator("#source-context button.source-crumb").first();
      const link = page.locator("#source .file:not([hidden]) .include-link").first();
      await page.evaluate(() => window.viewer.command("panel-netlist"));
      await link.click();
      await toggle();
      await expect(area).toHaveValue(disabled ? off : plain);
      await area.fill(disabled ? plain : off);
      await toggle();
      await expect(area).toBeHidden();
      await page.waitForFunction(() => !document.body.classList.contains("busy"));
      if (!await crumb.isVisible()) await link.click();
      await toggle();
      await expect(area).toHaveValue(disabled ? plain : off);
      await area.fill(disabled ? off : plain);
      await crumb.click();
      await expect(area).toHaveValue(original);
      await area.fill(draft);
      expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["top.sp"]);
      if (copy) {
        const result = await page.evaluate(path => window.rnlViewer.run("save-as", { path }), pagePath(to));
        expect(result).toMatchObject({ ok: true, used: true });
        expect(readFileSync(top, "utf8")).toBe(original);
      } else {
        // Read the acknowledgement at completion, before a later disk
        // notification can replace the shared status line.
        const result = await page.evaluate(async () => {
          const saved = await (await import("./commands.js")).runCommand("save");
          return { saved, note: document.querySelector("#note").textContent, unsaved: window.viewer.edits.unsaved };
        });
        expect(result).toEqual({ saved: true, note: expect.stringContaining("Saved"), unsaved: [] });
      }
      const saved = readFileSync(to, "utf8");
      if (disabled) expect(saved).toBe(draft);
      else {
        expect(saved).toContain('@USE-PACKAGE(name="rnl-std-all", version="0.4")');
        expect(saved.replace(/^\* @RNL.*\n/m, "")).toBe(draft);
      }
      expect(readFileSync(child, "utf8")).toBe(disabled ? off : plain);
    });
  }
}

test("Save follows only the draft's new nested includes and still checks the disk baseline", async ({ page }) => {
  const dir = join(work, "proj", "sim");
  const top = join(dir, "top.sp");
  const original = "* original\nR1 a 0 1k\n.end\n";
  const draft = original.replace("R1", '.include "branch.inc"\nR1');
  const off = '* off\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all") {} }\n';
  writeFileSync(top, original);
  writeFileSync(join(dir, "branch.inc"), '* branch\n.include "off.inc"\n');
  writeFileSync(join(dir, "off.inc"), off);
  const reads = [];
  page.on("request", request => {
    const path = new URL(request.url()).pathname;
    if (path.startsWith("/f/") && path.endsWith(".inc")) reads.push(path.split("/").pop());
  });
  await open(page);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  await area.fill(draft);
  expect(reads).toEqual([]);
  await page.evaluate(() => window.viewer.command("save"));
  await expect(page.locator("#note")).toContainText("Saved");
  expect(reads).toEqual(["branch.inc", "off.inc"]);
  expect(readFileSync(top, "utf8")).toBe(draft);
  expect(readFileSync(join(dir, "off.inc"), "utf8")).toBe(off);
  await area.fill(draft.replace("1k", "2k"));
  writeFileSync(top, original);
  await page.evaluate(() => window.viewer.command("save"));
  await expect(page.getByRole("dialog", { name: "File Changed on Disk" })).toBeVisible();
  expect(readFileSync(top, "utf8")).toBe(original);
  await expect(area).toHaveValue(draft.replace("1k", "2k"));
});

test("File > Save writes the file where it is, and a change on disk is told and asked about", async ({ page }) => {
  await open(page);
  const top = join(work, "proj", "sim", "top.sp");
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  await area.fill(`${await area.inputValue()}* saved by the page\n`);
  await page.locator("#apply-edits").click();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.evaluate(() => window.viewer.command("save"));
  await expect.poll(() => readFileSync(top, "utf8")).toContain("* saved by the page");
  await expect(page.locator("#note")).toContainText("Saved");
  expect((await page.evaluate(() => window.viewer.edits)).unsaved).toEqual([]);
  // another program changes the file: the page says so, within seconds
  writeFileSync(top, readFileSync(top, "utf8") + "* changed elsewhere\n");
  await expect(page.locator("#note")).toContainText("changed on disk", { timeout: 15000 });
  // a second edit, and Save: the file is not what was read, so it asks, and nothing is written until the user says
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  await area.fill(`${await area.inputValue()}* second\n`);
  await page.locator("#apply-edits").click();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.evaluate(() => window.viewer.command("save"));
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("File Changed on Disk");
  expect(readFileSync(top, "utf8")).not.toContain("* second");
  await page.getByRole("button", { name: "Overwrite" }).click();
  await expect.poll(() => readFileSync(top, "utf8")).toContain("* second");
});

test("a first comment makes the netlist's comment file beside it, shows it, and writes there at once; changed and taken out by its id", async ({ page }) => {
  await open(page);
  const sim = join(work, "proj", "sim");
  const top = join(sim, "top.sp");
  const made = join(sim, "top.sp.comment.rnl");
  const netlist = readFileSync(top, "utf8");
  const write = (request) => page.evaluate(async (request) => (await import("./comment-files.js")).writeComment(request), request);
  const comments = () => page.evaluate(() => window.viewer.doc.levels[0].comments ?? []);
  // where it goes, before: the comment file without a label, not there yet
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget())).toMatchObject({ kind: "comment-file", label: null, exists: false });
  const first = write({ op: { op: "add-comment", anchor: "#R1", text: "Why 1k?", by: "reviewer" }, person: true });
  const chooser = page.getByRole("dialog", { name: "Where New Comments Go" });
  await expect(chooser.getByRole("option").first()).toHaveText("New comment file top.sp.comment.rnl");
  expect(existsSync(made)).toBe(false);
  await chooser.getByRole("button", { name: "Choose" }).click();
  const { id, path, replies } = await first;
  expect([path, replies]).toEqual(["top.sp.comment.rnl", 0]);
  expect(id).toMatch(/^[0-9a-z]{6}$/);
  // made beside the netlist, as the core writes a comment file, with the comment in a record of its own; the netlist as it was
  const written = readFileSync(made, "utf8");
  expect(written.startsWith('* comments for top.sp\n.include "top.sp"\n')).toBe(true);
  expect(written).toMatch(new RegExp(`^\\* @RNL\\(type="comment", anchor="#R1", id="${id}", by="reviewer", time="\\d{4}-\\d\\d-\\d\\dT\\d\\d:\\d\\dZ", text="Why 1k\\?"\\) \\{ ?\\}$`, "m"));
  expect(readFileSync(top, "utf8")).toBe(netlist);
  // shown, with the comment in the reading the page shows
  expect(await page.evaluate(() => window.viewer.doc.files[0].name)).toBe("top.sp.comment.rnl");
  await expect.poll(async () => (await comments()).map((c) => [c.id, c.text, c.anchor, c.resolved])).toEqual([[id, "Why 1k?", "#R1", false]]);
  expect((await page.evaluate(() => window.viewer.edits)).unsaved).toEqual([]);
  // The first save conflicts, so the agent's reply is retried against the new disk text.
  writeFileSync(made, written + "* An external change\n");
  const reply = await write({ op: { op: "reply", to: id, text: "Made it 2k", by: "agent" }, file: "top.sp.comment.rnl" });
  expect(readFileSync(made, "utf8")).toContain("* An external change");
  await write({ op: { op: "set-status", id, status: "resolved" }, file: "top.sp.comment.rnl" });
  await expect.poll(async () => (await comments()).map((c) => [c.id, c.reply, c.resolved]).sort()).toEqual([[id, null, true], [reply.id, id, false]].sort());
  // taken out with its thread
  expect((await write({ op: { op: "delete-comment", id }, file: "top.sp.comment.rnl" })).replies).toBe(1);
  await expect.poll(comments).toEqual([]);
  expect(readFileSync(made, "utf8")).not.toContain("type=\"comment\"");
  // a refusal of the core comes back with its kind, and nothing is written
  const before = readFileSync(made, "utf8");
  const refused = await page.evaluate(async () => {
    try { await (await import("./comment-files.js")).writeComment({ op: { op: "edit-text", id: "zzzzzz", text: "x" }, file: "top.sp.comment.rnl" }); }
    catch (e) { return { code: e.code, name: e.diagnosticName }; }
  });
  expect(refused).toEqual({ code: "RNL8412", name: "writeback-comment-not-found" });
  expect(readFileSync(made, "utf8")).toBe(before);
  expect(readFileSync(top, "utf8")).toBe(netlist);

  // The explicit choice of the default is remembered when the netlist is reopened.
  await page.getByRole("button", { name: "Open top.sp" }).click();
  await page.waitForFunction(() => window.viewer.doc?.files[0].name === "top.sp" && !document.body.classList.contains("busy"));
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget())).toMatchObject({ kind: "comment-file", label: null, exists: true });
  expect((await write({ op: { op: "add-comment", text: "Another comment" }, person: true })).path).toBe(path);
  await expect(chooser).toBeHidden();
});

// Type after the real save completes but before writeComment starts its read-back. Removing a one-shot
// network route at this point can leave Chromium's next file request stalled as interception shuts down.
async function typeDuringCommentSave(page, type) {
  await page.exposeFunction("typeDuringCommentSave", type);
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const save = shell.save.bind(shell);
    shell.save = async (...args) => {
      shell.save = save;
      const response = await save(...args);
      await window.typeDuringCommentSave();
      return response;
    };
  });
}

test("replying to, editing, and deleting a comment keeps applied edits to its included subcircuit", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const netlist = join(sim, "review.sp");
  const sidecar = `${netlist}.comment.rnl`;
  const stage = join(sim, "stage.inc");
  const initialStage = ".subckt stage a b\nR1 a b 1k\n.ends\n";
  const initialComments = '* Review\n.include "review.sp"\n* @RNL(type="comment", id="c1", scope="stage", text="Check the stage") {}\n';
  writeFileSync(netlist, '* Circuit\n.include "stage.inc"\n.end\n');
  writeFileSync(stage, initialStage);
  writeFileSync(sidecar, initialComments);
  server.kill();
  ({ child: server, base, address } = await start(sidecar));
  await open(page);
  await expect(page.locator("#level-name")).toHaveText("stage");
  const edited = initialStage.replace("1k", "2k");
  expect(await page.evaluate(async (text) => {
    const { setText } = await import("./edits.js");
    const { applyEdits } = await import("./open.js");
    setText("stage.inc", text);
    return applyEdits();
  }, edited)).toBe(true);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["stage.inc"], unapplied: [] });

  const write = (op) => page.evaluate(async (op) => (await import("./comment-files.js")).writeComment({
    op, file: "review.sp.comment.rnl",
  }), op);
  const comments = () => page.evaluate(() => (window.viewer.doc.levels[window.viewer.level].comments ?? []).map((comment) => comment.text));
  await write({ op: "reply", to: "c1", text: "Use 2k" });
  expect(await comments()).toEqual(["Check the stage", "Use 2k"]);
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual(expect.arrayContaining(["stage.inc", "review.sp.comment.rnl"]));
  await write({ op: "edit-text", id: "c1", text: "Stage checked" });
  expect(await comments()).toEqual(["Stage checked", "Use 2k"]);
  await write({ op: "set-status", id: "c1", status: "resolved" });
  expect(await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].comments[0].resolved)).toBe(true);
  expect(await write({ op: "delete-comment", id: "c1" })).toMatchObject({ replies: 1 });
  expect(await comments()).toEqual([]);
  expect(await page.evaluate(() => window.viewer.edits.unapplied)).toEqual([]);
  expect(await page.evaluate(() => window.viewer.doc.files.find((f) => f.path === "stage.inc").text)).toBe(edited);
  expect(readFileSync(sidecar, "utf8")).toBe(initialComments);
  expect(readFileSync(stage, "utf8")).toBe(initialStage);

  await page.keyboard.press("Control+s");
  await expect.poll(() => readFileSync(stage, "utf8")).toBe(edited);
  await expect.poll(() => readFileSync(sidecar, "utf8")).not.toContain('type="comment"');
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);

  // Saving may clear the dirty flags before the updated document finishes loading.
  await expect.poll(() => page.evaluate(async () => (await import("./open.js")).isLoading())).toBe(false);

  // Typing after the host writes a comment must survive the page's read-back.
  const later = edited.replace("2k", "3k");
  await typeDuringCommentSave(page, () =>
    page.evaluate(async (text) => (await import("./edits.js")).setText("stage.inc", text), later));
  expect(await write({ op: "add-comment", text: "Another review" })).toMatchObject({ path: "review.sp.comment.rnl" });
  expect(readFileSync(sidecar, "utf8")).toContain('text="Another review"');
  expect(readFileSync(stage, "utf8")).toBe(edited);
  expect(await page.evaluate(async () => (await import("./edits.js")).textOf("stage.inc"))).toBe(later);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["stage.inc"], unapplied: ["stage.inc"] });
});

async function openCommentEditor(page, file = "top.sp.comment.rnl") {
  const name = "top.sp.comment.rnl";
  const sidecar = join(work, "proj", "sim", name);
  const before = '* Review\n.include "top.sp"\n';
  writeFileSync(sidecar, before);
  await open(page);
  await page.getByRole("button", { name: "Open Comment File" }).click();
  await page.waitForFunction((name) => window.viewer.doc?.files[0].name === name && !document.body.classList.contains("busy"), name);
  await page.evaluate(async (file) => {
    const { showFile } = await import("./text.js");
    showFile(window.viewer.doc.files.findIndex((f) => f.path === file));
    window.viewer.command("toggle-edit");
  }, file);
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  return { name, sidecar, before, area };
}

test("typing into an included file while a comment is reread keeps the visible draft", async ({ page }) => {
  const top = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(top, "utf8");
  const { name, sidecar, area } = await openCommentEditor(page, "top.sp");
  await expect(area).toHaveValue(original);
  const draft = original.replace("R1 a b 1k", "R1 a b 2k");
  let wroteComment = false;
  let typedDuringRead = false;
  await page.route("**/api/save", async (route) => {
    const response = await route.fetch();
    wroteComment = true;
    await route.fulfill({ response });
  }, { times: 1 });
  await page.route((url) => url.pathname.startsWith("/f/") && url.pathname.endsWith("/top.sp"), async (route) => {
    if (wroteComment && !typedDuringRead) {
      await expect(page.locator("body")).toHaveClass(/\bbusy\b/);
      await area.fill(draft);
      typedDuringRead = true;
    }
    await route.continue();
  });
  expect(await page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Read this review" },
  }))).toMatchObject({ path: name });
  expect(typedDuringRead).toBe(true);
  expect(readFileSync(sidecar, "utf8")).toContain('text="Read this review"');
  expect(readFileSync(top, "utf8")).toBe(original);
  await expect(area).toHaveValue(draft);
  await expect(area).toBeEditable();
  await expect(page.locator("#edit-state")).toHaveAttribute("data-state", "unapplied");
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["top.sp"], unapplied: ["top.sp"] });

  await page.evaluate(() => window.viewer.command("reload"));
  await page.getByRole("dialog", { name: "Changes Not Saved" }).getByRole("button", { name: "Don't Save" }).click();
  await expect(area).toHaveValue(original);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
});

test("saving text typed during a comment save requires resolving the conflict and discarding restores the saved comment", async ({ page }) => {
  const { name, sidecar, before, area } = await openCommentEditor(page);
  await expect(area).toHaveValue(before);

  const draft = before + "* Typed while saving\n";
  await typeDuringCommentSave(page, () => area.fill(draft));
  expect(await page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Saved review" },
  }))).toMatchObject({ path: name });
  const saved = readFileSync(sidecar, "utf8");
  expect(saved).toContain('text="Saved review"');
  await expect(area).toHaveValue(draft);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [name], unapplied: [name] });

  await page.keyboard.press("Control+s");
  const conflict = page.getByRole("dialog", { name: "File Changed on Disk" });
  await expect(conflict).toContainText(name);
  expect(readFileSync(sidecar, "utf8")).toBe(saved);
  await conflict.getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  await page.evaluate(() => window.viewer.command("discard-edits"));
  await page.getByRole("dialog", { name: "Discard Changes" }).getByRole("button", { name: "Discard Changes" }).click();
  await expect(page.locator("#source .editor")).toHaveCount(0);
  expect(await page.evaluate(async (path) => {
    const { changes, textOf } = await import("./edits.js");
    return { ...window.viewer.edits, applied: changes(true), text: textOf(path) };
  }, name)).toEqual({ unsaved: [], unapplied: [], applied: {}, text: saved });
  expect(readFileSync(sidecar, "utf8")).toBe(saved);
});

test("an agent's first comment waits for a folder refresh that supersedes the first lookup", async ({ page }) => {
  const top = join(work, "proj", "sim", "top.sp");
  const sidecar = `${top}.comment.rnl`;
  const original = readFileSync(top, "utf8");
  const first = Promise.withResolvers();
  const second = Promise.withResolvers();
  let lookups = 0;
  let refresh = false;
  await page.route("**/api/comment-names?*", async (route) => {
    lookups++;
    if (lookups === 1) await first.promise;
    else if (lookups === 2) await second.promise;
    await route.continue();
  });
  await page.route("**/api/changes?*", async (route) => {
    const response = await route.fetch();
    const changes = await response.json();
    const commentFilesChanged = refresh;
    refresh = false;
    await route.fulfill({ response, json: { ...changes, commentFilesChanged } });
  });
  try {
    await open(page);
    await expect.poll(() => lookups).toBe(1);
    await page.evaluate(() => {
      window.agentComment = window.rnlViewer.run("comment-selection", { text: "Agent review", anchor: "#R1" });
    });
    refresh = true;
    await expect.poll(() => lookups).toBe(2);
    const firstListed = page.waitForResponse("**/api/comment-names?*");
    first.resolve();
    await (await firstListed).finished();
    await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
    expect(readFileSync(top, "utf8")).toBe(original);
    expect(existsSync(sidecar)).toBe(false);

    second.resolve();
    expect(await page.evaluate(() => window.agentComment)).toMatchObject({ ok: true, result: { path: "top.sp.comment.rnl" } });
    expect(readFileSync(top, "utf8")).toBe(original);
    expect(readFileSync(sidecar, "utf8")).toContain('text="Agent review"');
  } finally {
    first.resolve();
    second.resolve();
  }
});

test("a temporary network interruption leaves the draft available for retry in the same session", async ({ page }) => {
  const file = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(file, "utf8");
  await open(page);
  await page.evaluate(async () => {
    const { setText, textOf } = await import("./edits.js");
    setText("top.sp", textOf("top.sp").replace("R1 a b 1k", "R1 a b 2k"));
    await (await import("./open.js")).applyEdits();
  });
  let attempts = 0;
  await page.route("**/api/save", route => ++attempts === 1 ? route.abort("failed") : route.continue());
  await page.keyboard.press("Control+s");
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("The local viewer server is unreachable. Keep this tab open to retry or copy unsaved changes. If the server restarted, open its new URL.");
  expect(readFileSync(file, "utf8")).toBe(original);
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toContain("top.sp");
  // Hold the native close event past the real retry keystroke. A button
  // closing the dialog must have released both focus and the modal guard.
  await dialog.evaluate(el => {
    const hold = event => event.stopImmediatePropagation();
    el.addEventListener("close", hold, true);
    window.releaseClose = () => {
      el.removeEventListener("close", hold, true);
      el.dispatchEvent(new Event("close"));
    };
  });
  await dialog.getByRole("button", { name: "Close" }).click();
  await page.keyboard.press("Control+s");
  await page.evaluate(() => window.releaseClose());
  await expect.poll(() => readFileSync(file, "utf8")).toContain("R1 a b 2k");
  expect(attempts).toBe(2);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
});

test("preview comments keep applied edits and the original Save conflict check", async ({ page }) => {
  const file = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(file, "utf8");
  await open(page);
  await page.evaluate(async () => {
    const { setText, textOf } = await import("./edits.js");
    setText("top.sp", textOf("top.sp").replace("R1 a b 1k", "R1 a b 2k"));
    await (await import("./open.js")).applyEdits();
  });
  await page.keyboard.press("F9");
  await page.waitForFunction(() => !document.body.classList.contains("solving"));
  await expect(page.locator("#preview-badge")).toBeVisible();
  await page.evaluate(() => window.viewer.command("panel-hide"));
  await page.evaluate(() => window.viewer.command("comment-selection"));
  const composer = page.locator("#comment-float .composer");
  await composer.getByRole("button", { name: "Skip" }).click();
  await expect(composer.locator(".comment-target-label")).toHaveText("Into top.sp (unsaved)");
  const words = composer.getByRole("textbox", { name: "Add a comment…" });
  await words.fill("Keep the layout");
  await words.press("Control+Enter");
  await expect.poll(async () => (await document(page)).files[0].text).toContain("Keep the layout");
  await expect(page.locator("#preview-badge")).toBeVisible();
  expect(readFileSync(file, "utf8")).toBe(original);
  expect(existsSync(file + ".comment.rnl")).toBe(false);
  const draft = () => page.evaluate(async () => (await import("./edits.js")).dirty());
  const [edit] = await draft();
  expect(edit.read).toBe(original);
  expect(edit.text).toContain("R1 a b 2k");
  expect(edit.text).toContain("Keep the layout");
  const external = original.replace("R1 a b 1k", "R1 a b 3k");
  writeFileSync(file, external);
  await page.evaluate(() => window.viewer.command("save"));
  await page.getByRole("dialog", { name: "File Changed on Disk" }).getByRole("button", { name: "Cancel" }).click();
  expect(readFileSync(file, "utf8")).toBe(external);
  expect(await draft()).toEqual([edit]);
  await expect(page.locator("#preview-badge")).toBeVisible();
});

test("preview comments never silently redirect a selected sidecar or save an outdated solve", async ({ page }) => {
  await open(page);
  const file = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(file, "utf8");
  await page.waitForFunction(async () => (await import("./comment-files.js")).canChooseCommentTarget());
  const choose = page.evaluate(async () => (await import("./comment-files.js")).chooseCommentTarget());
  const dialog = page.getByRole("dialog", { name: "Where New Comments Go" });
  await dialog.getByRole("button", { name: "Choose" }).click();
  expect((await choose).kind).toBe("comment-file");
  await page.keyboard.press("F9");
  await expect(page.locator("#preview-badge")).toBeVisible();
  const post = () => page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "Only in preview" }, person: true,
  }));
  const first = post();
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(await first).toBeNull();
  expect(await page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  const second = post();
  await dialog.getByRole("button", { name: "Continue" }).click();
  expect((await second).path).toBe("top.sp");
  const save = page.evaluate(async () => (await import("./solve.js")).saveSolved());
  const warning = page.getByRole("dialog", { name: "Save Solved Copy" });
  await expect(warning).toContainText("omit recent comments");
  await warning.getByRole("button", { name: "Close" }).click();
  await save;
  await page.locator("#preview-close").click();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget().kind)).toBe("comment-file");
  expect(readFileSync(file, "utf8")).toBe(original);
  expect(existsSync(file + ".comment.rnl")).toBe(false);
});

test("preview comments in an open sidecar stay there until explicitly saved", async ({ page }) => {
  const file = join(work, "proj", "sim", "other.sp");
  const sidecar = file + ".comment.rnl";
  const original = '* Review\n.include "other.sp"\n* @RNL(type="comment", id="c1", text="Review") {}\n';
  writeFileSync(sidecar, original);
  server.kill();
  ({ child: server, base, address } = await start(sidecar));
  await open(page);
  await page.keyboard.press("F9");
  await expect(page.locator("#preview-badge")).toBeVisible();
  const path = "other.sp.comment.rnl";
  const reply = await page.evaluate(async file => (await import("./comment-files.js")).writeComment({
    op: { op: "reply", to: "c1", text: "Acknowledged" }, file,
  }), path);
  expect(reply.path).toBe(path);
  await expect(page.locator("#preview-badge")).toBeVisible();
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [path], unapplied: [] });
  expect(readFileSync(sidecar, "utf8")).toBe(original);
  await page.locator("#preview-close").click();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect.poll(async () => (await document(page)).files[0].text).toContain("Acknowledged");
  await page.keyboard.press("Control+s");
  await expect.poll(() => readFileSync(sidecar, "utf8")).toContain("Acknowledged");
  expect(readFileSync(file, "utf8")).toBe("* Another\nR9 x 0 9k\n.end\n");
});

test("cancelling the unsaved-changes prompt leaves no new comment file on disk", async ({ page }) => {
  await open(page);
  const sidecar = join(work, "proj", "sim", "top.sp.comment.rnl");
  expect(await page.evaluate(async () => {
    const { setText, textOf } = await import("./edits.js");
    const { applyEdits } = await import("./open.js");
    setText("top.sp", textOf("top.sp").replace("R1 a b 1k", "R1 a b 2k"));
    return applyEdits();
  })).toBe(true);
  const pending = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", text: "About the applied change" }, person: true,
  }));
  await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  const confirm = page.getByRole("dialog", { name: "Changes Not Saved" });
  await expect(confirm).toBeVisible();
  expect(existsSync(sidecar)).toBe(false);
  await confirm.getByRole("button", { name: "Cancel" }).click();
  expect(await pending).toBeNull();
  expect(existsSync(sidecar)).toBe(false);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["top.sp"], unapplied: [] });
});

for (const variant of ["single Spectre subcircuit", "multiple subcircuits", "top and a descended subcircuit"]) {
  test(`writing a comment file keeps the subcircuit drawing: ${variant}`, async ({ page }) => {
    const spectre = variant === "single Spectre subcircuit";
    const name = spectre ? "review.scs" : "review.sp";
    const file = join(work, "proj", "sim", name);
    const sidecar = `${file}.comment.rnl`;
    const block = (child) => `.subckt ${child} a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n`;
    const text = spectre
      ? 'simulator lang=spectre\nsubckt stage (a b)\nR1 (a b) resistor r=1k\n// @RNL { #R1 @PLACE(0, 0) }\nends stage\n'
      : '* review\n' + block("other") + block("stage")
        + (variant.startsWith("top") ? 'X1 a 0 stage\n* @RNL { #X1 @PLACE(0, 0) }\n' : '') + '.end\n';
    writeFileSync(file, text);
    server.kill();
    ({ child: server, base, address } = await start(file));
    await open(page);
    await page.evaluate(async (fromTop) => {
      const { viewer } = window;
      const { descend, enterRoot } = await import("./subcircuits.js");
      if (fromTop) await descend(viewer.doc.objects.findIndex((o) => o.name === "X1"));
      else await enterRoot(viewer.doc.levels.findIndex((level) => level.title === "stage"));
    }, variant.startsWith("top"));
    await expect(page.locator("#level-name")).toHaveText("stage");
    await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget())).toMatchObject({
      kind: "comment-file", exists: false,
    });
    const result = await page.evaluate(async () => (await import("./comment-files.js")).writeComment({
      op: { op: "add-comment", text: "Review this stage" },
      person: false,
    }));
    expect(result.path).toBe(`${name}.comment.rnl`);
    await expect(page.locator("#level-name")).toHaveText("stage");
    await expect(page.locator("#up-name")).toHaveText(`${name}.comment.rnl`);
    await expect(page.locator("#comment-bar")).toContainText(`Comments on ${name}.`);
    expect(await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].comments.map((c) => c.text))).toContain("Review this stage");
    await expect(page.getByRole("dialog", { name: "Where New Comments Go" })).toBeHidden();
    expect(readFileSync(sidecar, "utf8")).toMatch(/scope="stage".*text="Review this stage"/);
    expect(readFileSync(file, "utf8")).toBe(text);
  });
}

test("a comment in a read-only netlist is saved as a new file without changing the original", async ({ page }) => {
  const dir = join(work, "proj", "sim");
  const original = join(dir, "top.sp"), copy = join(dir, "top-copy.sp");
  const before = readFileSync(original, "utf8"), mode = statSync(original).mode;
  chmodSync(original, 0o444);
  try {
    await open(page);
    await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget()?.kind)).toBe("comment-file");
    const target = page.evaluate(async () => (await import("./comment-files.js")).chooseCommentTarget());
    const choose = page.getByRole("dialog", { name: "Where New Comments Go" });
    await choose.getByRole("option", { name: "This netlist, top.sp" }).click();
    await choose.getByRole("button", { name: "Choose" }).click();
    expect(await target).toMatchObject({ kind: "netlist" });
    const change = page.evaluate(async () => (await import("./comment-files.js")).writeComment({
      op: { op: "add-comment", text: "Local read-only copy" }, person: true,
    }));
    await page.getByRole("dialog", { name: "Save Comment Copy" }).getByRole("button", { name: "Save As" }).click();
    const save = page.getByRole("dialog", { name: "Save As" });
    await save.getByRole("option", { name: "Save in this folder" }).click();
    await save.getByRole("button", { name: "Save" }).click();
    await expect(save.getByRole("textbox")).toHaveValue("top-copy.sp");
    await save.getByRole("button", { name: "Save" }).click();
    expect((await change).path).toMatch(/\/top-copy\.sp$/);
    expect(readFileSync(original, "utf8")).toBe(before);
    expect(readFileSync(copy, "utf8")).toContain('text="Local read-only copy"');
  } finally {
    chmodSync(original, mode);
  }
});

test("the comment files of the netlist shown are those of its folder that include it, as the program reads them on disk", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  writeFileSync(join(sim, "top.sp.comment.rnl"), "* comments\n.include top.sp\n");
  writeFileSync(join(sim, "top.sp.agent.comment.rnl"), "* comments\n.include other.sp\n");
  writeFileSync(join(sim, "other.sp.comment.rnl"), "* comments\n.include other.sp\n");
  await open(page);
  const found = () => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());
  await expect.poll(async () => (await found()).files.map((f) => [f.name, f.label])).toEqual([["top.sp.comment.rnl", null]]);
  const result = await found();
  expect(result.role).toBe("netlist");
  expect(result.netlist.name).toBe("top.sp");
  expect(result.files[0].path).toBe(`${result.netlist.path.slice(0, result.netlist.path.lastIndexOf("/"))}/top.sp.comment.rnl`);
  // the bar above the drawing opens it from disk, and leads back to the netlist
  const bar = page.locator("#comment-bar");
  await bar.getByRole("button", { name: "Open Comment File" }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc?.files[0].name)).toBe("top.sp.comment.rnl");
  await expect(bar).toContainText("Comments on top.sp.");
  await bar.getByRole("button", { name: "Open top.sp" }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc?.files[0].name)).toBe("top.sp");
});

test("an agent's new comment file is announced and its later reply is read automatically", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const file = join(sim, "top.sp.comment.rnl");
  server.kill();
  ({ child: server, base, address } = await start("--reload-on-change", join(sim, "top.sp")));
  await open(page);
  const found = () => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());
  await expect.poll(found).toMatchObject({ role: "netlist", files: [] });
  const bar = page.locator("#comment-bar");
  await expect(bar).toBeHidden();
  await page.evaluate(() => { window.beforeCommentFile = window.viewer.doc; });
  const original = ['* comments', '.include "top.sp"', '* @RNL(type="comment", id="c1", anchor="#R1", text="Check R1") {}', ''].join('\n');
  writeFileSync(file, original);
  await expect(bar.getByRole("button", { name: "Open Comment File" })).toBeVisible({ timeout: 10000 });
  expect(await page.evaluate(() => window.viewer.doc === window.beforeCommentFile)).toBe(true);
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await bar.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "comment-file-arrived.png") });
  }
  await bar.getByRole("button", { name: "Open Comment File" }).click();
  const comments = () => page.evaluate(() => (window.viewer.doc?.levels[0].comments ?? []).map(({ id, reply, text }) => [id, reply, text]));
  await expect.poll(comments).toEqual([["c1", null, "Check R1"]]);
  writeFileSync(file, original + '* @RNL(type="comment", id="c2", reply="c1", by="agent", text="R1 is correct") {}\n');
  await expect.poll(comments, { timeout: 10000 }).toEqual([["c1", null, "Check R1"], ["c2", "c1", "R1 is correct"]]);
});

test("an agent's reply to a comment file opened by a link is read automatically", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const target = join(sim, "review.sp"), link = join(sim, "top.sp.comment.rnl");
  const original = '* comments\n.include "top.sp"\n* @RNL(type="comment", id="c1", text="Check R1") {}\n';
  writeFileSync(target, original);
  try { symlinkSync(target, link, "file"); }
  catch (error) {
    test.skip(["EPERM", "EACCES", "ENOSYS"].includes(error.code), "The test cannot create a file link on this system");
    throw error;
  }
  server.kill();
  ({ child: server, base, address } = await start("--reload-on-change", join(sim, "top.sp")));
  await open(page);
  await page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
  const comments = () => page.evaluate(() => (window.viewer.doc?.levels[0].comments ?? []).map(({ id, reply }) => [id, reply]));
  await expect.poll(comments).toEqual([["c1", null]]);
  writeFileSync(target, original + '* @RNL(type="comment", id="c2", reply="c1", text="R1 is correct") {}\n');
  await expect.poll(comments, { timeout: 10000 }).toEqual([["c1", null], ["c2", "c1"]]);
});

test("each local viewer tab watches the folder of its own netlist for comment files", async ({ page, context }) => {
  const models = join(work, "proj", "models");
  const other = join(models, "other.sp");
  writeFileSync(other, "* Another netlist\nR1 a 0 1k\n.end\n");
  await open(page);
  const opened = context.waitForEvent("page");
  await page.evaluate(() => { void window.viewer.command("new-window"); });
  const second = await opened;
  await second.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  const full = process.platform === "win32" ? `/${other.replaceAll("\\", "/")}` : other;
  await second.evaluate(async (path) => {
    const { currentSource, openSource } = await import("./open.js");
    const { shell } = await import("./shell.js");
    await openSource(shell.sourceForPath(currentSource(), path), false);
  }, full);
  const found = (tab) => tab.evaluate(async () => (await import("./comment-files.js")).commentFiles());
  await expect.poll(() => found(page)).toMatchObject({ netlist: { name: "top.sp" }, files: [] });
  await expect.poll(() => found(second)).toMatchObject({ netlist: { name: "other.sp" }, files: [] });
  writeFileSync(join(work, "proj", "sim", "top.sp.comment.rnl"), '* comments\n.include "top.sp"\n');
  writeFileSync(join(models, "other.sp.comment.rnl"), '* comments\n.include "other.sp"\n');
  await expect(page.locator("#comment-bar")).toContainText("top.sp.comment.rnl has comments on this file.", { timeout: 10000 });
  await expect(second.locator("#comment-bar")).toContainText("other.sp.comment.rnl has comments on this file.", { timeout: 10000 });
});

test("a refused comment-folder re-registration still lets the local viewer reload a changed file", async ({ page }) => {
  const file = join(work, "proj", "sim", "top.sp");
  server.kill();
  ({ child: server, base, address } = await start("--reload-on-change", file));
  let retireWatch = false;
  let refusals = 0;
  await page.route("**/api/watch-folders", (route) => {
    if (!retireWatch) return route.continue();
    refusals++;
    return route.fulfill({ status: 403, json: { error: "the folder can no longer be watched" } });
  });
  await page.route("**/api/changes?*", async (route) => {
    if (!retireWatch) return route.continue();
    const response = await route.fetch();
    const changes = await response.json();
    await route.fulfill({ response, json: { ...changes, watchingCommentFolder: false } });
  });
  await open(page);
  const found = () => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());
  await expect.poll(found).toMatchObject({ role: "netlist" });
  retireWatch = true;
  writeFileSync(file, readFileSync(file, "utf8").replace("R2 b 0 1k\n", "R2 b 0 1k\nR3 b 0 2k\n"));
  await expect.poll(() => refusals).toBeGreaterThan(0);
  await expect.poll(() => page.evaluate(() => window.viewer.doc?.objects.some((o) => o.name.toLowerCase() === "r3")),
    { timeout: 10000 }).toBe(true);
  await expect(page.locator("#note")).toHaveText("top.sp changed on disk, and was read again.");
});

test("a stalled comment-folder re-registration lets the local viewer reload and keeps one request in flight", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const file = join(sim, "top.sp");
  server.kill();
  ({ child: server, base, address } = await start("--reload-on-change", file));
  let retired = false;
  let registrations = 0;
  let pollsWhilePending = 0;
  let resume;
  const pending = new Promise((resolve) => { resume = resolve; });
  await page.route("**/api/watch-folders", async (route) => {
    if (retired && route.request().postDataJSON().folder) {
      registrations++;
      await pending;
    }
    await route.continue();
  });
  await page.route("**/api/changes?*", async (route) => {
    if (!retired) return route.continue();
    if (registrations) pollsWhilePending++;
    const response = await route.fetch();
    const changes = await response.json();
    await route.fulfill({ response, json: { ...changes, watchingCommentFolder: false, commentFilesChanged: false } });
  });
  try {
    await open(page);
    const found = () => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());
    await expect.poll(found).toMatchObject({ role: "netlist", files: [] });
    retired = true;
    writeFileSync(file, readFileSync(file, "utf8").replace("R2 b 0 1k\n", "R2 b 0 1k\nR3 b 0 2k\n"));
    await expect.poll(() => registrations).toBe(1);
    await expect.poll(() => page.evaluate(() => window.viewer.doc?.objects.some((o) => o.name.toLowerCase() === "r3")),
      { timeout: 10000 }).toBe(true);
    await expect.poll(() => pollsWhilePending).toBeGreaterThanOrEqual(2);
    expect(registrations).toBe(1);
    writeFileSync(join(sim, "top.sp.comment.rnl"), '* comments\n.include "top.sp"\n');
    retired = false;
    resume();
    await expect(page.getByRole("button", { name: "Open Comment File" })).toBeVisible({ timeout: 10000 });
  } finally {
    resume();
  }
});

test("the local viewer retries a comment watch that failed when the netlist opened", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  let refused = false;
  let registered = false;
  await page.route("**/api/watch-folders", async (route) => {
    if (!refused && route.request().postDataJSON().folder) {
      refused = true;
      return route.fulfill({ status: 403, json: { error: "the folder cannot be watched yet" } });
    }
    const response = await route.fetch();
    if (route.request().postDataJSON().folder) registered = response.ok();
    await route.fulfill({ response });
  });
  await open(page);
  await expect.poll(() => refused).toBe(true);
  await expect.poll(() => registered).toBe(true);
  writeFileSync(join(sim, "top.sp.comment.rnl"), '* comments\n.include "top.sp"\n');
  await expect(page.getByRole("button", { name: "Open Comment File" })).toBeVisible({ timeout: 10000 });
});

async function newTab(page) {
  const popup = page.waitForEvent("popup");
  await page.evaluate(() => { void window.viewer.command("new-window"); });
  const tab = await popup;
  await tab.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  return tab;
}

test("two windows save their own solved previews even after a later solve in the other window", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const input = join(sim, "one.sp");
  writeFileSync(input, "* First circuit\nR1 x 0 1k\n.end\n");
  server.kill();
  ({ child: server, base, address } = await start(input));
  await open(page);
  const other = await newTab(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await expect(page.locator("#preview-badge")).toBeVisible();
  expect(await other.evaluate((path) => window.rnlViewer.run("open", { path }), pagePath(join(sim, "other.sp"))))
    .toMatchObject({ ok: true, used: true });
  await other.evaluate(() => window.viewer.command("solve"));
  await expect(other.locator("#preview-badge")).toBeVisible();
  const out = join(sim, "copy.sp");
  await page.evaluate((path) => window.rnlViewer.run("solve-save", { path }), pagePath(out));
  await expect.poll(() => existsSync(out)).toBe(true);
  expect(readFileSync(out, "utf8")).toContain("R1 x 0 1k");
  expect(readFileSync(out, "utf8")).not.toContain("R9 x 0 9k");
});

test("a solve blocks an agent open and preview reload solves the current disk files", async ({ page }) => {
  await open(page);
  const sim = join(work, "proj", "sim");
  const top = join(sim, "top.sp");
  const original = readFileSync(top, "utf8");
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const solve = shell.solve.bind(shell);
    shell.solve = async (...args) => {
      shell.solve = solve;
      await new Promise((resolve) => { window.resumeSolve = resolve; });
      return solve(...args);
    };
  });
  await page.keyboard.press("F9");
  await page.waitForFunction(() => !!window.resumeSolve);
  expect(await page.evaluate((path) => window.rnlViewer.run("open", { path }), pagePath(join(sim, "other.sp"))))
    .toMatchObject({ ok: false, reason: "busy" });
  await page.evaluate(() => window.resumeSolve());
  await expect(page.locator("#preview-badge")).toBeVisible();
  writeFileSync(top, original.replace("R1 a b 1k", "R1 a b 9k"));
  await page.keyboard.press("F5");
  await page.waitForFunction(() => window.rnlViewer.state().solve.preview && window.viewer.doc.files[0].text.includes("R1 a b 9k"));
  expect((await document(page)).path).toMatch(/top\.sp$/);
});

test("Solve runs in the program and shows its preview", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  await expect(page.locator("#preview-badge")).toBeVisible();
});

test("Apply Solve Result keeps a virtual preview out of Save until applied and preserves exact file text", async ({ page }) => {
  const path = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(path, "utf8").replace(".include ../../outside.inc\n", "")
    .replace("* A top level\n", "* A top level\r\n" + "* padding\n".repeat(300));
  writeFileSync(path, original);
  await open(page);
  await page.keyboard.press("F9");
  await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
  await page.locator("#tab-netlist").click();
  const preview = (await document(page)).files[0].text;
  expect(preview).toContain('@RNL(type="generated"');
  const source = page.locator("#source");
  const marked = source.locator(".file:not([hidden]) .solve-preview-line");
  await source.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect(marked.first()).toBeVisible();
  expect(await marked.allTextContents()).toEqual(expect.arrayContaining([expect.stringContaining('type="generated"')]));
  await expect(marked.filter({ hasText: 'type="header"' })).toHaveCount(0);
  await expect(marked.filter({ hasText: "@ALIGN" })).toHaveCount(0);
  await source.evaluate(el => { el.scrollTop = 0; });
  await expect(marked).toHaveCount(0);
  await source.evaluate(el => { el.scrollTop = el.scrollHeight; });
  await expect(marked.first()).toBeVisible();
  if (process.env.RNL_REVIEW_DIR) {
    await page.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "solve-preview.png") });
    await page.emulateMedia({ colorScheme: "dark" });
    await page.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "solve-preview-dark.png") });
  }
  await page.keyboard.press("Control+s");
  await expect(page.locator("#note")).toHaveText("No changes to save.");
  expect(readFileSync(path, "utf8")).toBe(original);
  await page.locator("#preview-apply").click();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "true");
  await expect(source.locator(".ln.rnl-line").filter({ hasText: 'type="generated"' })).toBeInViewport();
  await expect(marked).toHaveCount(0);
  expect(readFileSync(path, "utf8")).toBe(original);
  if (process.env.RNL_REVIEW_DIR) await page.screenshot({ path: join(process.env.RNL_REVIEW_DIR, "solve-applied.png") });
  await page.keyboard.press("Control+s");
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "false");
  expect(readFileSync(path, "utf8")).toBe(preview);
});

test("Apply Solve Result refuses later typing, and closing a preview keeps the draft", async ({ page }) => {
  const path = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(path, "utf8");
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source textarea:visible");
  const draft = original.replace("1k", "7k");
  await area.fill(draft);
  await page.locator("#preview-apply").click();
  const dialog = page.locator("dialog.dialog");
  await expect(dialog).toContainText("Check your edits and solve again");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await page.locator("#preview-close").click();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect(area).toHaveValue(draft);
  expect(readFileSync(path, "utf8")).toBe(original);
});

test("Apply Solve Result checks disk both before applying and when saving", async ({ page }) => {
  const path = join(work, "proj", "sim", "top.sp");
  const original = readFileSync(path, "utf8");
  const external = original.replace("1k", "3k");
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
  writeFileSync(path, external);
  await page.locator("#preview-apply").click();
  const dialog = page.locator("dialog.dialog");
  await expect(dialog).toContainText("changed or could not be verified");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(page.locator("#preview-close")).toBeVisible();
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "false");
  writeFileSync(path, original);
  await page.locator("#preview-apply").click();
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "true");
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  writeFileSync(path, external);
  await page.keyboard.press("Control+s");
  await expect(dialog).toContainText("File Changed on Disk");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  expect(readFileSync(path, "utf8")).toBe(external);
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "true");
});

test("Apply Solve Result includes every solved file and retains earlier edits", async ({ page }) => {
  const dir = join(work, "proj", "sim");
  const top = join(dir, "top.sp"), extra = join(dir, "extra.inc");
  const input = readFileSync(top, "utf8").replace("R1 a b", "X1 a b cell\nR1 a b");
  const subckt = "* Included\r\n.subckt cell a b\r\nR3 a b 2k\r\n.ends\r\n";
  writeFileSync(top, input);
  writeFileSync(extra, subckt);
  await open(page);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source textarea:visible");
  await area.fill((await area.inputValue()).replace("1k", "5k"));
  await page.evaluate(() => window.viewer.command("solve-all"));
  await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
  const files = (await document(page)).files;
  const expected = name => files.find(file => file.path === name).text;
  expect(expected("top.sp")).toContain("5k");
  for (const name of ["top.sp", "extra.inc"]) expect(expected(name)).toContain('type="generated"');
  await page.locator("#tab-netlist").click();
  await page.evaluate(async f => (await import("./text.js")).showFile(f), files.findIndex(file => file.path === "extra.inc"));
  await expect(page.locator("#source .file:not([hidden]) .solve-preview-line").first()).toBeVisible();
  await page.locator("#preview-apply").click();
  await expect(page.locator("#preview-badge")).toBeHidden();
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  expect(readFileSync(top, "utf8")).toBe(input);
  expect(readFileSync(extra, "utf8")).toBe(subckt);
  await page.evaluate(() => window.viewer.command("save"));
  await expect(page.locator("#netlist-file")).toHaveAttribute("data-unsaved", "false");
  expect(readFileSync(top, "utf8")).toBe(expected("top.sp"));
  expect(readFileSync(extra, "utf8")).toBe(expected("extra.inc"));
});

test("Solve tells the page the events of the solve before its result, and solves the circuit shown by its title", async ({ page }) => {
  // (what the page is told is read from a copy of its answer: the page reads the answer itself, and it is gone from the protocol)
  await page.addInitScript(() => {
    const fetched = window.fetch;
    window.fetch = async (input, init) => {
      const response = await fetched(input, init);
      if (String(input).endsWith("/rnl-solver/solve")) {
        window.__solve = { request: JSON.parse(init.body), type: response.headers.get("Content-Type"), text: response.clone().text() };
      }
      return response;
    };
  });
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  const solve = await page.evaluate(async () => ({ ...window.__solve, text: await window.__solve.text }));
  expect(solve.type).toMatch(/^application\/x-ndjson/);
  const lines = solve.text.trim().split(/\r?\n/).map((line) => JSON.parse(line));
  expect(lines[0].event).toBe("run");
  expect(lines.some((l) => l.event === "level-done")).toBe(true);
  expect(lines.at(-1).result.document.levels.length).toBeGreaterThan(0);
  // the request names the circuit shown, which the program solves alone
  expect(solve.request.stream).toBe(true);
  expect(typeof solve.request.level).toBe("string");
  expect(lines[0].levels).toBe(1);
});

test("Solve > Settings draws its dialog from the program's table of the solver's settings, and the program checks them", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("solve-settings"));
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("Solver Settings");
  await expect(dialog.locator("fieldset")).not.toHaveCount(0);
  await expect(dialog.getByLabel("limit", { exact: true }).locator("option")).toHaveText(["time", "work", "seed"]);
  await expect(dialog.getByLabel("layout", { exact: true })).toHaveCount(0);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  // the program's own check says which setting it refuses, and does not call a check that found errors a failure
  const checked = await page.evaluate(async () => {
    const response = await fetch("rnl-solver/check", { method: "POST", headers: { "Content-Type": "application/json", "X-RNL": "1" }, body: JSON.stringify({ config: "grid=0" }) });
    return { status: response.status, json: await response.json() };
  });
  expect(checked.status).toBe(200);
  expect(checked.json.ok).toBe(false);
  expect(checked.json.levels[0].errors[0].key).toBe("grid");
});

test("the chooser lists the machine's files, goes up and in, and opens the one chosen", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("open"));
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("Open Netlist");
  await expect(dialog).toContainText("sim");
  // the folder shown, its files and the way up; not the browser's own chooser, as on the desktop: the files are the machine's
  const options = dialog.locator(".dialog-option");
  await expect(options.filter({ hasText: "other.sp" })).toHaveCount(1);
  await expect(options.filter({ hasText: "Parent folder" })).toHaveCount(1);
  await expect(options.filter({ hasText: "From the computer of the browser" })).toHaveCount(0);
  // up, and down into models
  await options.filter({ hasText: "Parent folder" }).click();
  await dialog.getByRole("button", { name: "Open" }).click();
  await expect(options.filter({ hasText: "models/" })).toHaveCount(1);
  await options.filter({ hasText: "models/" }).dblclick();
  await expect(options.filter({ hasText: "m.inc" })).toHaveCount(1);
  await options.filter({ hasText: "Parent folder" }).click();
  await dialog.getByRole("button", { name: "Open" }).click();
  await options.filter({ hasText: "sim/" }).dblclick();
  await options.filter({ hasText: "other.sp" }).dblclick();
  await page.waitForFunction(() => window.viewer.doc?.path.endsWith("other.sp"));
  expect((await document(page)).path.replaceAll("\\", "/")).toMatch(/proj\/sim\/other\.sp$/);
});

test("in a window as narrow as an agent's browser panel, the chooser fits, with nothing past its sides", async ({ page }) => {
  await page.setViewportSize({ width: 380, height: 800 });
  await open(page);
  await page.evaluate(() => { void window.viewer.command("open"); });
  const dialog = page.locator("dialog.dialog[open]");
  await expect(dialog.locator(".dialog-option").filter({ hasText: "other.sp" })).toHaveCount(1);
  const box = await dialog.boundingBox();
  expect(box.x).toBeGreaterThanOrEqual(0);
  expect(box.x + box.width).toBeLessThanOrEqual(380);
  expect(box.y + box.height).toBeLessThanOrEqual(800);
  // each row of the list, and each button, within the dialog
  for (const part of await dialog.locator(".dialog-option, .dialog-buttons button").all()) {
    const b = await part.boundingBox();
    expect(b.x).toBeGreaterThanOrEqual(box.x - 1);
    expect(b.x + b.width).toBeLessThanOrEqual(box.x + box.width + 1);
  }
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(380);
});

test("Add Folder to PATH (with Sub-folders) chooses a folder of the machine, whose files the Library lists and opens, and no other folder is listed", async ({ page }) => {
  mkdirSync(join(work, "lib", "cells"), { recursive: true });
  mkdirSync(join(work, "lib", ".hidden"), { recursive: true });
  writeFileSync(join(work, "lib", "amp.sp"), "* An amplifier\nR5 in out 5k\n.end\n");
  writeFileSync(join(work, "lib", "cells", "inv.inc"), "* An inverter\n");
  writeFileSync(join(work, "lib", ".hidden", "secret.inc"), "* hidden\n");
  writeFileSync(join(work, "lib", "notes.txt"), "not a netlist\n");
  await open(page);
  const lib = join(work, "lib").replaceAll("\\", "/");
  const pagePath = (p) => (process.platform === "win32" ? `/${p}` : p);
  const listed = (dir, subfolders) => page.evaluate(async ({ dir, subfolders }) => {
    const response = await fetch(`api/path?${new URLSearchParams({ dir, ...(subfolders ? { subfolders: "1" } : {}) })}`, { headers: { "X-RNL": "1" } });
    return response.status;
  }, { dir, subfolders });
  // before it is PATH, the program lists it to no one
  expect(await listed(pagePath(lib), false)).toBe(403);
  // the chooser starts in the folder of the netlist: up twice, into lib, and that folder chosen
  await page.evaluate(() => window.viewer.command("add-path-subfolders"));
  const dialog = page.locator("dialog.dialog");
  const options = dialog.locator(".dialog-option");
  await expect(dialog.locator(".dialog-title")).toHaveText("Choose Folder");
  for (let i = 0; i < 2; i++) {
    await options.filter({ hasText: "Parent folder" }).click();
    await dialog.getByRole("button", { name: "Choose" }).click();
  }
  await options.filter({ hasText: "lib/" }).dblclick();
  await options.filter({ hasText: "Choose this folder" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => JSON.parse(readFileSync(join(work, "settings.json"), "utf8"))["search-paths-subfolders"]).toEqual([pagePath(lib)]);
  expect(JSON.parse(readFileSync(join(work, "settings.json"), "utf8"))["search-paths"]).toEqual([pagePath(lib)]);
  // the Library lists its netlists, those of its sub-folders too, nothing hidden and nothing else
  await page.locator("#tab-files").click();
  const group = page.locator(`.lib-group[data-group=${JSON.stringify(`path:${pagePath(lib)}`)}]`);
  await expect(group.locator(".lib-deep")).toHaveText("with sub-folders");
  // (showing the Library scans PATH again: its rows are made again when that ends)
  await expect(page.locator("#library-groups")).not.toHaveAttribute("aria-busy", "true");
  await group.locator(".lib-toggle").click();
  await expect(group.locator(".pool-open")).toHaveText(["amp.sp", "cells/inv.inc"]);
  // a file of it opens, read from the machine
  await group.locator(".pool-open", { hasText: "amp.sp" }).click();
  await page.waitForFunction(() => window.viewer.doc?.path.endsWith("amp.sp"));
  expect((await document(page)).files[0].text).toContain("R5 in out 5k");
  // the program lists that folder, and no other: not the one above it, not one below it, not the same written otherwise
  expect(await listed(pagePath(lib), true)).toBe(200);
  expect(await listed(pagePath(join(work, "proj").replaceAll("\\", "/")), false)).toBe(403);
  expect(await listed(pagePath(work.replaceAll("\\", "/")), false)).toBe(403);
  expect(await listed(`${pagePath(lib)}/cells`, false)).toBe(403);
  expect(await listed(`${pagePath(lib)}/../proj`, false)).toBe(403);
  // and it is still PATH after the program is started again
  server.kill();
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "top.sp")));
  await open(page);
  await page.locator("#tab-files").click();
  await expect(group.locator(".lib-deep")).toHaveText("with sub-folders");
  await expect(page.locator("#library-groups")).not.toHaveAttribute("aria-busy", "true");
  await group.locator(".lib-toggle").click();
  await expect(group.locator(".pool-open")).toHaveText(["amp.sp", "cells/inv.inc"]);
});

/**
 * A library read in place (apps/web/README.md, format 2) in the folder `name` of the test's folder: a test bench whose
 * instance is bound to a comparator's definition, and a folder beside them that the manifest does not name. `units` adds
 * units to the manifest.
 */
function writeLibrary(name, units = {}) {
  const lib = join(work, name);
  const put = (rel, text) => {
    mkdirSync(dirname(join(lib, rel)), { recursive: true });
    writeFileSync(join(lib, rel), text);
  };
  put("benches/tb/tb.sp", "* A test bench\nX1 in out dut\nR1 out 0 1k\n.end\n");
  put("units/cmp/cmp.sp", "* A comparator\n.subckt comp a b\nR1 a b 1k\n.ends\n");
  put("notes/secret.txt", "not named by the manifest\n");
  put("library.json", JSON.stringify({ format: 2, entries: ["tb"], units: {
    tb: { dir: "benches/tb", entry: "tb.sp", uses: { dut: "cmp" } },
    cmp: { dir: "units/cmp", entry: "cmp.sp", definitions: ["comp"] },
    ...units,
  } }));
  return lib;
}

/** A path of the machine as the page names it. */
const pagePath = (path) => (process.platform === "win32" ? `/${path.replaceAll("\\", "/")}` : path);
/** The status the program answers the page's read of the file at `path` with. */
const served = (page, path) => page.evaluate(async (path) => (await fetch(`f${path.split("/").map(encodeURIComponent).join("/")}`, { cache: "no-store" })).status, pagePath(path));
/** Wait until the page shows the entry whose path ends with `end` and has done loading it: a command given while it loads is not taken. */
async function shows(page, end) {
  await page.waitForFunction((end) => window.viewer.doc?.path.endsWith(end), end);
  await expect.poll(() => page.evaluate(async () => (await import("./open.js")).isLoading())).toBe(false);
}
/** The instances of the Document shown that are bound to another unit: their names, and the definitions and entries bound to. */
const boundOf = (page) => page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.children).filter((c) => c.bound).map((c) => [c.instance, c.bound.definition, c.bound.entry]));

// An open failure is caught by the Viewer, so it does not raise a browser pageerror.
// Wait through the previous document and busy state, but report a settled failure immediately.
async function expectLibraryFile(page, end, stage, options = {}) {
  await page.waitForFunction(({ end, stage }) => {
    if (!window.viewer || document.body.classList.contains("busy")) return false;
    const doc = window.viewer.doc;
    if (doc) return doc.path.endsWith(end);
    const empty = document.querySelector("#empty:not([hidden])");
    const error = document.querySelector("#problems-body .diag.error .name.plain");
    if (empty && error) throw new Error(`${stage} (${end}): ${empty.textContent} - ${error.textContent}`);
    return false;
  }, { end, stage }, options);
  await expect.poll(() => page.evaluate(async () => (await import("./open.js")).isLoading())).toBe(false);
}

async function openBench(page, mode) {
  await page.goto(address);
  await expectLibraryFile(page, "benches/tb/tb.sp", `Open manifest, ${mode}`, { timeout: 90000 });
  const bound = await boundOf(page);
  expect(bound.map(([instance, definition]) => [instance, definition])).toEqual([["X1", "comp"]]);
  expect(bound[0][2]).toMatch(/lib\/units\/cmp\/cmp\.sp$/);
  expect(await page.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
}

async function expectComparator(page, stage, options) {
  await expectLibraryFile(page, "units/cmp/cmp.sp", stage, options);
  const doc = await document(page);
  expect(doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message)).toEqual([]);
  expect(doc.objects.some((o) => o.kind === "instance" && o.name === "R1")).toBe(true);
}

async function descendToComparator(page, mode) {
  // entering the bound instance opens the comparator's unit, read from the machine
  await page.evaluate(async () => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === "instance" && x.name === "X1");
    (await import("./selection.js")).select(o);
    window.viewer.command("descend");
  });
  await expectComparator(page, `Descend X1 to comp, ${mode}`);
}

test("a library's manifest named on the command line opens its entry unit, bound to the other, and only the folders it names are served", async ({ page }) => {
  const lib = writeLibrary("lib");
  server.kill();
  ({ child: server, base, address } = await start(join(lib, "library.json")));
  await openBench(page, "default");
  // the program serves the folders the manifest names, not the manifest's own, one it does not name, nor any above them
  expect(await served(page, join(lib, "units", "cmp", "cmp.sp"))).toBe(200);
  expect(await served(page, join(lib, "library.json"))).toBe(403);
  expect(await served(page, join(lib, "notes", "secret.txt"))).toBe(403);
  expect(await served(page, join(work, "outside.inc"))).toBe(403);
  await descendToComparator(page, "default");
});

test("a format 2 comparator opens directly with and without the standard package and through X1 with it off", async ({ page }) => {
  const lib = writeLibrary("lib");
  server.kill();
  ({ child: server, base, address } = await start(join(lib, "units", "cmp", "cmp.sp")));
  await page.goto(address);
  await expectComparator(page, "Direct open, default", { timeout: 90000 });
  await page.locator("#tab-netlist").click();
  const standard = page.locator("#include-std");
  await expect(standard).toBeChecked();
  await standard.click();
  await expect(standard).not.toBeChecked();
  await page.reload();
  await expectComparator(page, "Direct open, standard package off", { timeout: 90000 });
  await expect(standard).not.toBeChecked();

  server.kill();
  ({ child: server, base, address } = await start(join(lib, "library.json")));
  await openBench(page, "standard package off");
  await expect(standard).not.toBeChecked();
  await descendToComparator(page, "standard package off");
});

test("a unit keeps its bindings and package folders through a first comment and the comment bar", async ({ page }) => {
  const lib = writeLibrary("lib");
  const manifest = join(lib, "library.json");
  const top = join(lib, "benches/tb/tb.sp");
  const original = '* Bench\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="bench-style", version="1.0") }\nX1 in out dut\n.end\n';
  writeFileSync(top, original);
  mkdirSync(join(lib, "styles"));
  writeFileSync(join(lib, "styles/bench.rnl"), '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="bench-style", version="1.0") }\n@RNL { $bench = @DEFINE-STYLE(linewidth=1) {} }\n');
  writeFileSync(manifest, JSON.stringify({ ...JSON.parse(readFileSync(manifest, "utf8")), packageDirs: ["styles"] }));
  server.kill();
  ({ child: server, base, address } = await start(manifest));
  await open(page);
  const check = async (file) => {
    await shows(page, file);
    expect((await document(page)).diagnostics.filter((d) => d.severity === "error")).toEqual([]);
    expect(await boundOf(page)).toEqual([["X1", "comp", expect.stringMatching(/units\/cmp\/cmp\.sp$/)]]);
  };
  await check("tb.sp");
  await page.evaluate(async () => (await import("./comment-files.js")).writeComment({
    op: { op: "add-comment", anchor: "#X1", text: "Check the comparator" },
  }));
  expect(readFileSync(top, "utf8")).toBe(original);
  expect(readFileSync(top + ".comment.rnl", "utf8")).toContain("Check the comparator");
  await check("tb.sp.comment.rnl");
  await page.locator("#comment-bar .comment-bar-open").click();
  await check("tb.sp");
  await page.evaluate(() => window.viewer.command("toggle-open-comment-files"));
  await check("tb.sp.comment.rnl");
});

test("File > Open and Open Library Folder open a library chosen on the machine; a manifest naming a hidden folder is refused, and says why", async ({ page }) => {
  const lib = writeLibrary("lib");
  const preferred = ["rnl.lib.json", "demo.rnl.lib.json", "rnl-library.json", "UPPER.RNL.LIB.JSON"];
  const others = ["config.json", "foo.lib.json", "notrnl.lib.json", "copy.rnl-library.json", "demo.rnl.lib.json.json"];
  for (const name of [...preferred, ...others]) writeFileSync(join(lib, name), "{}");
  const other = writeLibrary("lib2");
  mkdirSync(join(work, "bad"), { recursive: true });
  writeFileSync(join(work, "bad", "bad.json"), JSON.stringify({ format: 2, entries: ["x"], units: { x: { dir: "units/.private", entry: "x.sp" } } }));
  await open(page);
  const dialog = page.locator("dialog.dialog");
  const options = dialog.locator(".dialog-option");
  const up = async (action) => {
    await options.filter({ hasText: "Parent folder" }).click();
    await dialog.getByRole("button", { name: action }).click();
  };
  // File > Open: from the netlist's folder up twice, into lib, its manifest
  await page.evaluate(() => window.viewer.command("open"));
  await up("Open");
  await up("Open");
  await options.filter({ hasText: "lib/" }).dblclick();
  for (const name of preferred) await expect(dialog.getByText(name, { exact: true })).toBeVisible();
  for (const name of [...others, "library.json"]) await expect(dialog.getByText(name, { exact: true })).toHaveCount(0);
  await dialog.getByText("All files", { exact: true }).dblclick();
  await dialog.getByText("library.json", { exact: true }).dblclick();
  await shows(page, "lib/benches/tb/tb.sp");
  expect((await boundOf(page)).map(([instance]) => instance)).toEqual(["X1"]);
  expect(await served(page, join(lib, "units", "cmp", "cmp.sp"))).toBe(200);
  expect(await served(page, join(lib, "library.json"))).toBe(403);
  // File > Open Library Folder: lib2 chosen, its manifest found among its own JSON files, and nothing else of it served
  // (not awaited: the command ends when the library is open)
  await page.evaluate(() => { void window.viewer.command("open-library"); });
  await expect(dialog.locator(".dialog-title")).toHaveText("Open Library Folder");
  await up("Open");
  await options.filter({ hasText: "lib2/" }).dblclick();
  await options.filter({ hasText: "Choose this folder" }).click();
  await dialog.getByRole("button", { name: "Open" }).click();
  await shows(page, "lib2/benches/tb/tb.sp");
  expect(await served(page, join(other, "units", "cmp", "cmp.sp"))).toBe(200);
  expect(await served(page, join(other, "library.json"))).toBe(403);
  expect(await served(page, join(other, "notes", "secret.txt"))).toBe(403);
  // a manifest that names a hidden folder: the program refuses it, the page says why, and the document shown stays
  await page.evaluate(() => window.viewer.command("open"));
  await up("Open");
  await options.filter({ hasText: "bad/" }).dblclick();
  await dialog.getByText("All files", { exact: true }).dblclick();
  await options.filter({ hasText: "bad.json" }).dblclick();
  await expect(dialog).toContainText("Could not open the library");
  await expect(dialog).toContainText("units/.private");
  expect((await document(page)).path).toMatch(/lib2\/benches\/tb\/tb\.sp$/);
  expect(await served(page, join(work, "bad", "bad.json"))).toBe(403);
});

test("Use Outdated Layouts shows a layout solved for an earlier circuit, which the netlist alone does not, and is not kept", async ({ page }) => {
  const file = join(work, "proj", "sim", "outdated.sp");
  writeFileSync(file, "* outdated\nR1 a b 1k\nR2 b 0 1k\n* @RNL(type=\"generated\", priority=\"high\", circuit=\"0000000000000000\") {\n*   #R1 @PLACE(4, 0)\n* }\n.end\n");
  server.kill();
  ({ child: server, base, address } = await start(file));
  await open(page);
  await shows(page, "outdated.sp");
  const state = () => page.evaluate(() => ({
    unplaced: window.viewer.doc.levels[0].unplaced.filter(u => u.kind === "instance").map(u => u.name.toLowerCase()),
    usages: window.viewer.doc.levels[0].unplaced.filter(u => u.kind === "usage").map(u => u.symbol).sort(),
    outdated: window.viewer.doc.diagnostics.filter((d) => d.name === "generated-circuit-changed").length,
  }));
  // The standard package supplies these independently of the outdated placement for R1.
  const usages = ["$GROUND_SYMBOL", "$NET_LABEL_SYMBOL", "$NET_LABEL_SYMBOL", "$NET_LABEL_SYMBOL"];
  expect(await state()).toEqual({ unplaced: ["r1", "r2"], usages, outdated: 1 });
  await page.evaluate(() => window.viewer.command("toggle-outdated-layouts"));
  await expect.poll(state).toEqual({ unplaced: ["r2"], usages, outdated: 0 });
  await shows(page, "outdated.sp");
  // held for the window alone: the settings file has nothing of it
  const settings = existsSync(join(work, "settings.json")) ? readFileSync(join(work, "settings.json"), "utf8") : "{}";
  expect(Object.keys(JSON.parse(settings)).filter((k) => /outdated|circuit/i.test(k))).toEqual([]);
});

test("--reload-on-change reads the netlist shown again at once when it changes on disk, keeping the selection, and is not kept", async ({ page, viewer }) => {
  const file = join(work, "proj", "sim", "top.sp");
  server.kill();
  ({ child: server, base, address } = await start("--reload-on-change", file));
  await open(page);
  expect(await page.evaluate(() => window.viewer.checked("toggle-reload-changed"))).toBe(true);
  await viewer.click("R2");
  await viewer.selected("instance R2 in top.sp");
  // another program (an agent, say) writes the file: the page reads it again by itself
  writeFileSync(file, readFileSync(file, "utf8").replace("R2 b 0 1k\n", "R2 b 0 1k\nR3 b 0 2k\n"));
  await page.waitForFunction(() => window.viewer.doc?.objects.some((o) => o.name.toLowerCase() === "r3"), null, { timeout: 30000 });
  await expect(page.locator("#note")).toHaveText("top.sp changed on disk, and was read again.");
  await viewer.selected("instance R2 in top.sp");
  // for this run alone: the settings file has nothing of it
  const settings = existsSync(join(work, "settings.json")) ? readFileSync(join(work, "settings.json"), "utf8") : "{}";
  expect(JSON.parse(settings)["reload-changed"]).toBeUndefined();
});

test("the settings are kept in a file of the user's own, and survive the program", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("toggle-currents"));
  await expect.poll(() => (existsSync(join(work, "settings.json")) ? JSON.parse(readFileSync(join(work, "settings.json"), "utf8"))["currents-shown"] : null)).toBe(true);
  server.kill();
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "top.sp")));
  await open(page);
  expect(await page.evaluate(() => window.viewer.checked("toggle-currents"))).toBe(true);
});

test("a positional Format 3 manifest grants no enclosing folder before or after opening", async ({ request }) => {
  server.kill();
  const path = join(work, "design.data");
  const text = JSON.stringify({ format: 3, files: { "entry.sp": {} }, entries: ["entry.sp"] });
  writeFileSync(path, text);
  writeFileSync(join(work, "entry.sp"), "* entry\n.end\n");
  ({ child: server, base, address } = await start(path));
  const headers = await sessionHeaders(request);
  const read = (name) => request.get(base + "/f" + pagePath(join(work, name)), { headers });
  expect((await read("outside.inc")).status()).toBe(403);
  expect((await read("entry.sp")).status()).toBe(403);
  const result = await request.post(base + "/api/library", { headers, data: { path: pagePath(path) } });
  expect(await result.json()).toEqual({ library: { text, packages: [] }, allowed: [] });
  expect((await read("entry.sp")).status()).toBe(200);
  expect((await read("outside.inc")).status()).toBe(403);
});

async function sessionHeaders(request) {
  const startResponse = await request.get(address, { maxRedirects: 0 });
  expect(startResponse.status()).toBe(302);
  const key = new URL(startResponse.headers().location, base).hash.slice(3);
  return { "X-RNL-Key": key, "X-RNL": "1" };
}

test("repeated --manifest grants only named files and network consent is separate", async ({ request }) => {
  server.kill();
  const paths = ["first", "second"].map((name) => {
    const path = join(work, name + ".json");
    writeFileSync(join(work, name + ".sp"), "* board\nR1 a 0 1k\n.end\n");
    writeFileSync(path, JSON.stringify({ format: 3, files: { [name + ".sp"]: {} } }));
    return path;
  });
  ({ child: server, base, address } = await start("--manifest", paths[0], "--manifest", paths[1]));
  const headers = await sessionHeaders(request);
  const session = await (await request.get(base + "/api/session", { headers })).json();
  expect(session.capabilities.network).toBe(true);
  expect(session.initial).toEqual([]);
  for (const name of ["first.json", "first.sp", "second.json", "second.sp"]) {
    expect((await request.get(base + "/f" + pagePath(join(work, name)), { headers })).status()).toBe(200);
  }
  expect((await request.get(base + "/f" + pagePath(join(work, "outside.inc")), { headers })).status()).toBe(403);
  const result = await request.post(base + "/api/network/fetch", {
    headers, data: { url: "https://example.org/design.json", purpose: "manifest" },
  });
  expect(await result.json()).toMatchObject({ ok: false, kind: "network-denied", origin: "https://example.org" });
  const foreign = await request.post(base + "/api/network/grant", {
    headers: { ...headers, Origin: "http://127.0.0.1:1" }, data: { scope: "always" },
  });
  expect(foreign.status()).toBe(403);
});

test("a page of another origin cannot read or change anything, though it knows the key it is not given", async ({ page, request }) => {
  await open(page);
  const key = await page.evaluate(() => sessionStorage.getItem("rnl-local-key"));
  const header = { "X-RNL-Key": key, "Content-Type": "application/json" };
  const body = JSON.stringify({ key: "x", value: 1 });
  // a cookie, or a wrong key, is nothing: what a page of another local port has is a cookie at most
  expect((await request.get(`${base}/api/session`, { headers: { Cookie: `rnl_session=${key}` } })).status()).toBe(403);
  expect((await request.get(`${base}/api/session`, { headers: { "X-RNL-Key": "0".repeat(64) } })).status()).toBe(403);
  // the files are served with the key too, and not without it
  const file = `${base}/f${join(work, "proj", "sim", "other.sp").replaceAll("\\", "/").replace(/^([^/])/, "/$1")}`;
  expect((await request.get(file)).status()).toBe(403);
  expect((await request.get(file, { headers: { "X-RNL-Key": key } })).status()).toBe(200);
  // no X-RNL header: a change is refused though the key is right
  expect((await request.put(`${base}/api/settings`, { headers: header, data: body })).status()).toBe(403);
  // the header, but another origin
  expect((await request.put(`${base}/api/settings`, { headers: { ...header, "X-RNL": "1", Origin: "http://127.0.0.1:1" }, data: body })).status()).toBe(403);
  expect((await request.put(`${base}/api/settings`, { headers: { ...header, "X-RNL": "1" }, data: body })).status()).toBe(200);
});

test("a request is refused from its head, without waiting for the body it announces", async ({ request }) => {
  // 400 MB announced, none sent: refused at once, as nothing of the user's is served to one with no key
  const net = await import("node:net");
  const port = Number(new URL(base).port);
  const answer = await new Promise((ok, fail) => {
    const socket = net.connect(port, "127.0.0.1", () => {
      socket.write(`POST /api/save HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nX-RNL: 1\r\nContent-Type: application/json\r\nContent-Length: 400000000\r\n\r\n`);
    });
    let text = "";
    socket.on("data", (chunk) => {
      text += chunk;
      if (text.includes("\r\n\r\n")) {
        socket.destroy();
        ok(text.split("\r\n")[0]);
      }
    });
    socket.on("error", fail);
    setTimeout(() => fail(new Error("no answer: the program waited for the body")), 5000);
  });
  expect(answer).toContain("403");
  // and the program goes on serving
  expect((await request.get(`${base}/`, { maxRedirects: 0 })).status()).toBe(302);
});

test("Save As asks before it replaces a file, and nothing is written until the user says", async ({ page }) => {
  await open(page);
  const other = join(work, "proj", "sim", "other.sp");
  const before = readFileSync(other, "utf8");
  const dialog = page.locator("dialog.dialog");
  const saveAs = async () => {
    await page.evaluate(() => window.viewer.command("save-as"));
    await dialog.locator(".dialog-option", { hasText: "Save in this folder" }).click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await dialog.locator("input").fill("other.sp");
    await dialog.getByRole("button", { name: "Save" }).click();
  };
  await saveAs();
  await expect(dialog).toContainText("other.sp exists already");
  expect(readFileSync(other, "utf8")).toBe(before);
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await expect(dialog).toHaveCount(0);
  expect(readFileSync(other, "utf8")).toBe(before);
  // again, and this time the user says to replace it
  await saveAs();
  await dialog.getByRole("button", { name: "Replace" }).click();
  await expect.poll(() => readFileSync(other, "utf8")).toContain("A top level");
});

test("the page is the desktop viewer: none of the web's own commands, and a file dropped is not opened", async ({ page }) => {
  await open(page);
  const offered = (id) => page.locator(`#menubar .menu-item[data-id="${id}"]`);
  for (const id of ["open-url", "load-manifest", "download-manifest", "include-library", "desktop-viewer"]) await expect(offered(id)).toHaveCount(0);
  for (const id of ["save", "save-as", "save-project", "add-path-subfolders"]) await expect(offered(id)).not.toHaveCount(0);
  await expect(page.locator("#include-library")).toBeHidden();
  const before = (await document(page)).path;
  // a browser gives a dropped file without its path: the page says so, and the document shown stays
  const files = await page.evaluateHandle(() => {
    const data = new DataTransfer();
    data.items.add(new File(["* dropped\nR1 a 0 1k\n.end\n"], "dropped.sp"));
    return data;
  });
  await page.dispatchEvent("body", "drop", { dataTransfer: files });
  await expect(page.locator("dialog.dialog")).toContainText("A browser does not tell the page where a dropped file is.");
  expect((await document(page)).path).toBe(before);
});

test("New Window retains the bindings of a library entry", async ({ page }) => {
  const lib = writeLibrary("lib");
  server.kill();
  ({ child: server, base, address } = await start(join(lib, "library.json")));
  await open(page);
  const tab = await newTab(page);
  expect(await boundOf(tab)).toHaveLength(1);
  expect(await boundOf(tab)).toEqual(await boundOf(page));
});

test("New Window keeps the original conflict baseline and Shift-open never transfers an unrelated draft", async ({ page }) => {
  const top = join(work, "proj", "sim", "top.sp");
  const other = join(work, "proj", "models", "top.sp");
  const original = readFileSync(top, "utf8");
  const second = "* Second circuit\nR2 a 0 2k\n.end\n";
  writeFileSync(other, second);
  await open(page);
  expect(await page.evaluate((path) => window.rnlViewer.run("include-file", { path }), pagePath(other))).toMatchObject({ ok: true });
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.evaluate(async (text) => {
    (await import("./edits.js")).setText("top.sp", text);
    await (await import("./open.js")).applyEdits();
  }, original.replace("1k", "7k"));
  const changed = original.replace("1k", "4k");
  writeFileSync(top, changed);
  const tab = await newTab(page);
  await expect.poll(() => tab.evaluate(() => window.viewer.edits.unsaved)).toEqual(["top.sp"]);
  await tab.evaluate(() => { void window.viewer.command("save"); });
  const conflict = tab.getByRole("dialog", { name: "File Changed on Disk" });
  await conflict.getByRole("button", { name: "Cancel" }).click();
  expect(readFileSync(top, "utf8")).toBe(changed);
  await page.locator("#tab-files").click();
  const popup = page.waitForEvent("popup");
  await page.locator(`.pool-row[data-path="${pagePath(other)}"] .pool-open`).click({ modifiers: ["Shift"] });
  const unrelated = await popup;
  await unrelated.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  await unrelated.evaluate(() => window.viewer.command("save"));
  expect((await document(unrelated)).files[0].text).toBe(second);
  expect(readFileSync(other, "utf8")).toBe(second);
});

test("New Window restores newly added include drafts and their conflict baselines", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  const extra = join(sim, "extra.inc");
  const modelsOne = join(work, "proj", "models", "one.sp");
  const modelsExtra = join(work, "proj", "models", "extra.inc");
  const originalOne = "* top\nR1 x 0 1k\n.end\n";
  const draftedOne = "* top\n.include extra.inc\nR1 x 0 1k\n.end\n";
  const draftedExtra = "* inc draft\nR21 y 0 21k\n";
  const externalExtra = "* externally changed\nR31 y 0 31k\n";
  const otherOne = "* models top\n.include extra.inc\nR8 x 0 8k\n.end\n";
  const otherExtra = "* models extra\nR88 y 0 88k\n";
  writeFileSync(one, originalOne);
  writeFileSync(modelsOne, otherOne);
  writeFileSync(modelsExtra, otherExtra);
  server.kill();
  ({ child: server, base, address } = await start(one));
  await open(page);
  expect(await page.evaluate((path) => window.rnlViewer.run("include-file", { path }), pagePath(modelsOne))).toMatchObject({ ok: true });
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  const apply = (target, name, text) => target.evaluate(async ([file, value]) => {
    if (!(await import("./edits.js")).setText(file, value)) throw new Error(`missing buffer: ${file}`);
    return (await import("./open.js")).applyEdits();
  }, [name, text]);
  expect(await apply(page, "one.sp", draftedOne)).toBe(true);
  expect(await apply(page, "extra.inc", draftedExtra)).toBe(true);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "extra.inc"], unapplied: [] });

  // Case A: external edit on the newly included file must trigger conflict and keep both drafts + disk intact on Cancel.
  writeFileSync(extra, externalExtra);
  const conflictTab = await newTab(page);
  expect(await conflictTab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "extra.inc"], unapplied: [] });
  expect((await document(conflictTab)).files.find((f) => f.path === "extra.inc")?.text).toBe(draftedExtra);
  await conflictTab.evaluate(() => { void window.viewer.command("save"); });
  const conflict = conflictTab.getByRole("dialog", { name: "File Changed on Disk" });
  await expect(conflict).toContainText("extra.inc");
  await conflict.getByRole("button", { name: "Cancel" }).click();
  expect(readFileSync(one, "utf8")).toBe(originalOne);
  expect(readFileSync(extra, "utf8")).toBe(externalExtra);
  expect(await conflictTab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "extra.inc"], unapplied: [] });
  expect((await document(conflictTab)).files.find((f) => f.path === "extra.inc")?.text).toBe(draftedExtra);
  await conflictTab.close();

  // Shift-open a different directory's same-named entry and include: neither draft may leak across directories.
  await page.locator("#tab-files").click();
  const shiftPopup = page.waitForEvent("popup");
  await page.locator(`.pool-row[data-path="${pagePath(modelsOne)}"] .pool-open`).click({ modifiers: ["Shift"] });
  const unrelated = await shiftPopup;
  await unrelated.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  expect(await unrelated.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
  expect((await document(unrelated)).files.find((f) => f.path === "one.sp")?.text).toBe(otherOne);
  expect((await document(unrelated)).files.find((f) => f.path === "extra.inc")?.text).toBe(otherExtra);
  await unrelated.close();

  // Case B: without an external edit, New Window saves both the parent and newly added include draft.
  writeFileSync(extra, "* beside\n");
  const cleanTab = await newTab(page);
  expect(await cleanTab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "extra.inc"], unapplied: [] });
  expect((await document(cleanTab)).files.find((f) => f.path === "extra.inc")?.text).toBe(draftedExtra);
  expect(await cleanTab.evaluate(() => window.rnlViewer.run("save"))).toMatchObject({ ok: true });
  const header = '* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4")}';
  expect(readFileSync(one, "utf8")).toBe(draftedOne.replace(".include", header + "\n.include"));
  expect(readFileSync(extra, "utf8")).toBe(draftedExtra);
  expect(await cleanTab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: [], unapplied: [] });
});

test("New Window restores multi-level newly added include chains and subcircuit views inside them", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  const aInc = join(sim, "a.inc");
  const bInc = join(sim, "b.inc");
  const originalOne = "* top\nR1 x 0 1k\n.end\n";
  const originalA = "* a original\n";
  const originalB = ".subckt leaf p n\nR2 p n 2k\n.ends\n";
  const draftedOne = "* top\n.include a.inc\nX1 x 0 leaf\nR1 x 0 1k\n.end\n";
  const draftedA = "* a draft\n.include b.inc\n";
  const draftedB = ".subckt leaf p n\nR2 p n 22k\n.ends\n";
  const externalB = ".subckt leaf p n\nR2 p n 33k\n.ends\n";
  writeFileSync(one, originalOne);
  writeFileSync(aInc, originalA);
  writeFileSync(bInc, originalB);
  server.kill();
  ({ child: server, base, address } = await start(one));
  await open(page);
  const apply = (name, text) => page.evaluate(async ([file, value]) => {
    if (!(await import("./edits.js")).setText(file, value)) throw new Error(`missing buffer: ${file}`);
    return (await import("./open.js")).applyEdits();
  }, [name, text]);
  expect(await apply("one.sp", draftedOne)).toBe(true);
  expect(await apply("a.inc", draftedA)).toBe(true);
  expect(await apply("b.inc", draftedB)).toBe(true);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "a.inc", "b.inc"], unapplied: [] });

  // Open the subcircuit defined inside the newly added multi-level include in a New Window (per-file view = b.inc).
  writeFileSync(bInc, externalB);
  const popup = page.waitForEvent("popup");
  await page.evaluate(async () => {
    const inst = window.viewer.doc.objects.findIndex((o) => o.kind === "instance" && o.name === "X1");
    if (inst < 0) throw new Error("missing X1 instance");
    const { descend } = await import("./subcircuits.js");
    void descend(inst, { newWindow: true });
  });
  const tab = await popup;
  await tab.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  expect((await document(tab)).file).toBe("b.inc");
  expect(await tab.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe("leaf");
  expect(await tab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "a.inc", "b.inc"], unapplied: [] });
  expect((await document(tab)).files.find((f) => f.path === "b.inc")?.text).toBe(draftedB);
  await tab.evaluate(() => { void window.viewer.command("save"); });
  const conflict = tab.getByRole("dialog", { name: "File Changed on Disk" });
  await expect(conflict).toContainText("b.inc");
  await conflict.getByRole("button", { name: "Cancel" }).click();
  expect(readFileSync(one, "utf8")).toBe(originalOne);
  expect(readFileSync(aInc, "utf8")).toBe(originalA);
  expect(readFileSync(bInc, "utf8")).toBe(externalB);
  expect(await tab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp", "a.inc", "b.inc"], unapplied: [] });
});

test("New Window warns when a transferred include draft cannot be restored", async ({ page }) => {
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  const gone = join(sim, "gone.inc");
  writeFileSync(one, "* top\nR1 x 0 1k\n.end\n");
  writeFileSync(gone, "* gone original\n");
  server.kill();
  ({ child: server, base, address } = await start(one));
  await open(page);
  const apply = (name, text) => page.evaluate(async ([file, value]) => {
    if (!(await import("./edits.js")).setText(file, value)) throw new Error(`missing buffer: ${file}`);
    return (await import("./open.js")).applyEdits();
  }, [name, text]);
  expect(await apply("one.sp", "* top\n.include gone.inc\nR1 x 0 1k\n.end\n")).toBe(true);
  expect(await apply("gone.inc", "* gone draft\nR7 y 0 7k\n")).toBe(true);
  rmSync(gone);
  const tab = await newTab(page);
  const warning = tab.getByRole("dialog", { name: "New Window" });
  await expect(warning).toContainText("gone.inc");
  await warning.getByRole("button", { name: "Close" }).click();
  expect(await tab.evaluate(() => window.viewer.edits)).toEqual({ unsaved: ["one.sp"], unapplied: [] });
});

test("New Window opens the file of the machine in a new tab, with the changes applied and not saved", async ({ page, context }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  await area.fill(`${await area.inputValue()}* applied here\n`);
  await page.locator("#apply-edits").click();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  const opened = context.waitForEvent("page");
  await page.evaluate(() => { void window.viewer.command("new-window"); });
  const other = await opened;
  await other.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy") && window.viewer.edits.unsaved.length > 0, null, { timeout: 90000 });
  expect((await document(other)).path).toBe((await document(page)).path);
  expect(await other.evaluate(() => window.viewer.edits)).toEqual(await page.evaluate(() => window.viewer.edits));
  expect(await other.evaluate(() => window.viewer.doc.files[0].text)).toContain("* applied here");
  // the file on disk is as it was: nothing was saved
  expect(readFileSync(join(work, "proj", "sim", "top.sp"), "utf8")).not.toContain("* applied here");
});

test("PATH is searched as the desktop searches it: folder by folder, a bare include in each folder itself, not in its version folders", async ({ page }) => {
  server.kill();
  // the first PATH folder has part.inc only in a version folder; the second has it itself
  mkdirSync(join(work, "pa", "1.0"), { recursive: true });
  mkdirSync(join(work, "pb"), { recursive: true });
  writeFileSync(join(work, "pa", "1.0", "part.inc"), "* in a version folder\nR1 a 0 1k\n");
  writeFileSync(join(work, "pb", "part.inc"), "* in the folder\nR2 a 0 2k\n");
  writeFileSync(join(work, "proj", "sim", "uses.sp"), "* uses\n.include part.inc\n.end\n");
  const pagePath = (p) => (process.platform === "win32" ? `/${p.replaceAll("\\", "/")}` : p);
  writeFileSync(join(work, "settings.json"), JSON.stringify({ "search-paths": [pagePath(join(work, "pa")), pagePath(join(work, "pb"))] }));
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "uses.sp")));
  await open(page);
  // (the netlist is read again once PATH is listed)
  await page.locator("#tab-files").click();
  await expect(page.locator("#library-groups")).not.toHaveAttribute("aria-busy", "true");
  await page.waitForFunction(() => window.viewer.doc?.files.length > 1 && !document.body.classList.contains("busy"));
  const read = (await document(page)).files.map((f) => f.path);
  expect(read.some((p) => p.endsWith("pb/part.inc"))).toBe(true);
  expect(read.some((p) => p.endsWith("1.0/part.inc"))).toBe(false);
});

async function saveProjectZip(page, name) {
  // the command waits for the dialog of what the archive holds, which is answered as the desktop's is
  await page.evaluate(() => { void window.viewer.command("save-project"); });
  const dialog = page.locator("dialog.dialog");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  // then where: the chooser of the machine's files, in the folder of the netlist; the program writes the archive there
  await dialog.locator(".dialog-option", { hasText: "Save in this folder" }).click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.locator("input").fill(name);
  await dialog.getByRole("button", { name: "Save" }).click();
  const archive = join(work, "proj", "sim", name);
  await expect.poll(() => existsSync(archive)).toBe(true);
  return archive;
}

test("Save Project preserves pool bytes and uses both applied and pending edits", async ({ page }) => {
  const dir = join(work, "proj", "sim");
  const shared = join(work, "proj", "models", "shared.inc");
  const extra = join(work, "proj", "models", "extra-latin.inc");
  const cell = (value) => "\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b " + value + "\r\n.ends\r\n";
  const latin = Buffer.from("* caf\xe9\r\n", "latin1");
  writeFileSync(shared, cell("13k"));
  writeFileSync(extra, latin);
  writeFileSync(join(dir, "main.sp"), '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n');
  server.kill();
  ({ child: server, base, address } = await start(join(dir, "other.sp")));
  await open(page);
  const run = async (id, file) => {
    expect(await page.evaluate(([id, path]) => window.rnlViewer.run(id, { path }), [id, pagePath(file)])).toMatchObject({ ok: true });
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
  };
  await run("include-file", shared);
  await run("include-file", extra);
  const check = async (name, value) => {
    const archive = await saveProjectZip(page, name);
    const members = await page.evaluate(async (bytes) => {
      const zip = (await import("./zip.js")).readZip(new Uint8Array(bytes));
      const manifest = JSON.parse(new TextDecoder().decode(await zip.get("rnl-project.json").read()));
      const result = {};
      for (const file of manifest.files) result[file.path] = [...await zip.get(file.member ?? file.path).read()];
      return result;
    }, [...readFileSync(archive)]);
    expect(members["models/shared.inc"]).toEqual([...Buffer.from(cell(value))]);
    expect(members["models/extra-latin.inc"]).toEqual([...latin]);
  };
  await check("optional.zip", "13k");
  await run("open", join(dir, "main.sp"));
  await check("required.zip", "13k");
  for (const value of ["14k", "15k"]) {
    await page.evaluate(async (value) => {
      const file = window.viewer.doc.files.find((f) => f.path.endsWith("/shared.inc"));
      const edits = await import("./edits.js");
      if (!edits.setText(file.path, file.text.replace(/\d+k/, value))) throw new Error("Missing editor buffer");
      if (value === "14k") await (await import("./open.js")).applyEdits();
    }, value);
    await check(value + ".zip", value);
  }
  expect(readFileSync(shared)).toEqual(Buffer.from(cell("13k")));
  expect(readFileSync(extra)).toEqual(latin);

  // A previously readable optional file must not be replaced by its cached text after access is lost.
  await page.route("**/extra-latin.inc", (route) => route.fulfill({ status: 403, json: { error: "Access denied" } }));
  await page.evaluate(() => { void window.viewer.command("save-project"); });
  const dialog = page.locator("dialog.dialog");
  await dialog.getByRole("button", { name: "Save", exact: true }).click();
  await expect(dialog.locator(".project-conflict")).toContainText("extra-latin.inc");
  await dialog.getByRole("button", { name: "Cancel" }).click();
});

test("Save Project holds the files of a PATH folder, read from the machine", async ({ page }) => {
  server.kill();
  mkdirSync(join(work, "lib"), { recursive: true });
  writeFileSync(join(work, "lib", "amp.sp"), "* An amplifier\nR5 in out 5k\n.end\n");
  const lib = join(work, "lib").replaceAll("\\", "/");
  const pagePath = (p) => (process.platform === "win32" ? `/${p}` : p);
  writeFileSync(join(work, "settings.json"), JSON.stringify({ "search-paths": [pagePath(lib)] }));
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "top.sp")));
  await open(page);
  await page.locator("#tab-files").click();
  await expect(page.locator("#library-groups")).not.toHaveAttribute("aria-busy", "true");
  const archive = await saveProjectZip(page, "saved.zip");
  const zip = readFileSync(archive, "latin1");
  expect(zip.startsWith("PK")).toBe(true);
  expect(zip).toContain("PATH/1-lib/amp.sp");
  expect(zip).toContain("R5 in out 5k");
});

test("Export Image writes the image where the user says, as the desktop does", async ({ page }) => {
  await open(page);
  await page.evaluate(() => { void window.viewer.command("export-svg"); });
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("Export Image");
  await dialog.locator(".dialog-option", { hasText: "Save in this folder" }).click();
  await dialog.getByRole("button", { name: "Save" }).click();
  await dialog.locator("input").fill("drawn.svg");
  await dialog.getByRole("button", { name: "Save" }).click();
  const image = join(work, "proj", "sim", "drawn.svg");
  await expect.poll(() => existsSync(image)).toBe(true);
  expect(readFileSync(image, "utf8")).toContain("<svg");
});

test("Export Image of a solve's preview draws the files the solve wrote, as the desktop does", async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  for (const [command, name] of [["export-svg", "solved.svg"], ["export-png", "solved.png"]]) {
    await page.evaluate((id) => { void window.viewer.command(id); }, command);
    const dialog = page.locator("dialog.dialog");
    // the chooser, not a message that the document was not loaded in this page
    await expect(dialog.locator(".dialog-title")).toHaveText("Export Image");
    await dialog.locator(".dialog-option", { hasText: "Save in this folder" }).click();
    await dialog.getByRole("button", { name: "Save" }).click();
    await dialog.locator("input").fill(name);
    await dialog.getByRole("button", { name: "Save" }).click();
    const image = join(work, "proj", "sim", name);
    await expect.poll(() => existsSync(image)).toBe(true);
    await expect(dialog).toHaveCount(0);
    // the program writes the file before the page has its answer, and the page exports nothing else until then: the
    // next export waits for the page to say this one is done
    await expect(page.locator("#note")).toHaveText(new RegExp(`^Exported .*${name.replace(".", "\\.")}\\.$`));
  }
  expect(readFileSync(join(work, "proj", "sim", "solved.svg"), "utf8")).toContain("<svg");
  expect(readFileSync(join(work, "proj", "sim", "solved.png")).subarray(1, 4).toString()).toBe("PNG");
});

test("the standard package preference reaches Local solves independently of Auto Include", async ({ page }) => {
  const file = join(work, "proj", "sim", "other.sp");
  const original = readFileSync(file, "utf8");
  server.kill();
  ({ child: server, base, address } = await start(file));
  await open(page);
  const requests = [];
  page.on("request", r => {
    if (new URL(r.url()).pathname === "/rnl-solver/solve") requests.push(r.postDataJSON().include_std);
  });
  const standard = page.locator("#include-std");
  const auto = page.locator("#auto-include");
  await page.locator("#tab-netlist").click();
  await expect(standard).toBeChecked();
  await expect(auto).toBeChecked();
  const solve = async (enabled) => {
    await page.keyboard.press("F9");
    await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
    expect(requests.at(-1)).toBe(enabled);
    expect((await document(page)).files[0].text.includes("@USE-PACKAGE")).toBe(enabled);
    expect(readFileSync(file, "utf8")).toBe(original);
    await page.locator("#preview-close").click();
    await expect(page.locator("#preview-badge")).toBeHidden();
    await page.waitForFunction(() => !document.body.classList.contains("busy"));
    await page.locator("#tab-netlist").click();
  };
  await solve(true);
  // The checkbox reflects the previous setting until the rebuild has succeeded.
  await standard.click();
  await expect(standard).not.toBeChecked();
  await page.reload();
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  await page.locator("#tab-netlist").click();
  await expect(standard).not.toBeChecked();
  await expect(auto).toBeChecked();
  await solve(false);
  expect(requests).toEqual([true, false]);
});

test("a child-only Local solve adds the standard reference to the folder copy but not to Apply", async ({ page }) => {
  const dir = join(work, "proj", "sim");
  const entry = join(dir, "main.sp");
  const child = join(dir, "cells.inc");
  const top = "* top\n.include cells.inc\nX1 a b cell\nR9 b 0 1k\n.end\n";
  const sub = "* cells\n.subckt cell p n\nR1 p m 1k\nR2 m n 1k\n.ends\n";
  writeFileSync(entry, top);
  writeFileSync(child, sub);
  mkdirSync(join(dir, "out"));
  server.kill();
  ({ child: server, base, address } = await start(entry));
  await open(page);
  await page.evaluate(async () => {
    const o = window.viewer.doc.objects.findIndex(x => x.kind === "instance" && x.name === "X1");
    await (await import("./subcircuits.js")).descend(o);
  });
  await page.waitForFunction(() => window.viewer.doc?.file === "cells.inc" && !document.body.classList.contains("busy"));
  await page.keyboard.press("F9");
  await expect(page.locator("#preview-apply")).toBeVisible({ timeout: 30000 });
  await expect(page.locator("#canvas")).toContainText("1k");
  await page.evaluate(() => { void window.viewer.command("solve-save"); });
  const dialog = page.locator("dialog.dialog");
  const options = dialog.locator(".dialog-option");
  await options.filter({ hasText: "out/" }).dblclick();
  await options.filter({ hasText: "Choose this folder" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => existsSync(join(dir, "out", "main.sp"))).toBe(true);
  expect(readFileSync(join(dir, "out", "main.sp"), "utf8").match(/@USE-PACKAGE/g)).toHaveLength(1);
  expect(readFileSync(join(dir, "out", "cells.inc"), "utf8")).not.toContain("@USE-PACKAGE");
  await dialog.getByRole("button", { name: "Close" }).click();
  await page.locator("#preview-apply").click();
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual(["cells.inc"]);
  expect(readFileSync(entry, "utf8")).toBe(top);
  expect(readFileSync(child, "utf8")).toBe(sub);
});

test("Save Solved Copy As saves the solve the program kept into a folder the user chooses, as the desktop does", async ({ page }) => {
  mkdirSync(join(work, "proj", "out"));
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  // the netlist reads other files: the copy is a folder, with the files it read beside the one solved
  await page.evaluate(() => { void window.viewer.command("solve-save"); });
  const dialog = page.locator("dialog.dialog");
  const options = dialog.locator(".dialog-option");
  await expect(dialog.locator(".dialog-title")).toHaveText("Save the Solved Files Into a Folder");
  await options.filter({ hasText: "Parent folder" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await options.filter({ hasText: "out/" }).dblclick();
  await options.filter({ hasText: "Choose this folder" }).click();
  await dialog.getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => existsSync(join(work, "proj", "out", "top.sp"))).toBe(true);
  expect(readFileSync(join(work, "proj", "out", "top.sp"), "utf8")).toContain("A top level");
  await expect.poll(() => existsSync(join(work, "proj", "out", "extra.inc"))).toBe(true);
  // the files read are as they were
  expect(readFileSync(join(work, "proj", "sim", "extra.inc"), "utf8")).toBe("* beside\n");
});

test("the public packages bundled beside the program are found by name, listed in the Library and said in Help, as the desktop's", async ({ page }) => {
  server.kill();
  const root = join(work, "public-packages");
  mkdirSync(join(root, "acme", "1.0"), { recursive: true });
  writeFileSync(join(root, "acme", "1.0", "acme.rnl"),
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0") }\n@RNL { $acme = @DEFINE-STYLE(linewidth=1) {} }\n');
  writeFileSync(join(root, "public-packages.json"), JSON.stringify({ packages: [{ name: "acme", version: "1.0", kind: "extension" }] }));
  writeFileSync(join(work, "proj", "sim", "uses.sp"),
    '* uses\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); @USE-PACKAGE(name="acme", version="1.0") }\nR1 a 0 1k\n.end\n');
  // (a package that bundles them has the folder beside the program; the program is given this one, as the desktop's tests give theirs)
  process.env.RNL_PUBLIC_PACKAGES = root;
  try {
    ({ child: server, base, address } = await start(join(work, "proj", "sim", "uses.sp")));
  } finally {
    delete process.env.RNL_PUBLIC_PACKAGES;
  }
  await open(page);
  expect((await document(page)).diagnostics.some((d) => d.message.includes("acme 1.0 cannot be found"))).toBe(false);
  await page.locator("#tab-files").click();
  await expect(page.locator('.lib-group[data-group="public"]')).toHaveCount(1);
  await page.evaluate(() => { void window.viewer.command("public-packages"); });
  await expect(page.locator("dialog.dialog")).toContainText("This build bundles acme 1.0.");
});

test("the program alone bundles no public package: Help says so, and a package not found is hinted at as on the desktop", async ({ page }) => {
  server.kill();
  writeFileSync(join(work, "proj", "sim", "uses.sp"),
    '* uses\n* @RNL(type="header") { @USE-PACKAGE(name="rnl-std-all", version="0.4"); @VERSION("0.4"); @USE-PACKAGE(name="acme", version="1.0") }\nR1 a 0 1k\n.end\n');
  ({ child: server, base, address } = await start(join(work, "proj", "sim", "uses.sp")));
  await open(page);
  expect((await document(page)).diagnostics.some((d) => d.message.includes("acme 1.0 cannot be found"))).toBe(true);
  await expect(page.locator(".package-hint")).toContainText("Look for it in Help › Public Packages.");
  await page.evaluate(() => { void window.viewer.command("public-packages"); });
  await expect(page.locator("dialog.dialog")).toContainText("This build does not bundle the public packages.");
});

test("the format chosen for a file of the machine is kept for the next start", async ({ page }) => {
  await open(page);
  const top = (await document(page)).path;
  await page.evaluate((path) => import("./formats.js").then((f) => f.chooseFormat(path, "spectre")), top);
  await expect.poll(() => JSON.parse(readFileSync(join(work, "settings.json"), "utf8"))["file-formats"] ?? {}).toEqual({ [top]: "spectre" });
});

test("an agent gives a path in place of the chooser: one below the folders allowed, and a file there is replaced only when it says", async ({ page }) => {
  await open(page);
  // (each answer with its step: one that fails says which, and the whole answer, its reason and message with it)
  const run = async (step, id, args, want) => {
    const answer = await page.evaluate(([id, args]) => window.rnlViewer.run(id, args), [id, args]);
    expect({ step, ...answer }, step).toMatchObject({ step, ...want });
  };
  const at = (...parts) => pagePath(join(work, ...parts));
  // the folder of the netlist is allowed: a file beside it opens, read from the machine, with no chooser
  await run("open beside", "open", { path: at("proj", "sim", "other.sp") }, { ok: true, used: true });
  await page.waitForFunction(() => window.viewer.doc?.path.endsWith("other.sp"));
  // a file outside the folders allowed is refused, and asking allows nothing
  await run("open outside", "open", { path: at("outside.inc") }, { ok: false, reason: "refused" });
  await run("include the folder above", "include-folder", { path: at() }, { ok: false, reason: "refused" });
  expect(await served(page, join(work, "outside.inc"))).toBe(403);
  // Save As writes a new file where the agent says
  await run("save as new", "save-as", { path: at("proj", "sim", "copy.sp") }, { ok: true, used: true });
  expect(readFileSync(join(work, "proj", "sim", "copy.sp"), "utf8")).toContain("R9 x 0 9k");
  // a file that is there is kept, and the agent told, until it says to replace it
  writeFileSync(join(work, "proj", "sim", "taken.sp"), "* taken\n");
  await run("save as taken", "save-as", { path: at("proj", "sim", "taken.sp") }, { ok: false, reason: "exists" });
  expect(readFileSync(join(work, "proj", "sim", "taken.sp"), "utf8")).toBe("* taken\n");
  await run("save as taken, replaced", "save-as", { path: at("proj", "sim", "taken.sp"), overwrite: true }, { ok: true });
  expect(readFileSync(join(work, "proj", "sim", "taken.sp"), "utf8")).toContain("R9 x 0 9k");
  // Export Image writes the image there too
  await run("export the image", "export-svg", { path: at("proj", "sim", "drawing.svg") }, { ok: true, used: true });
  expect(readFileSync(join(work, "proj", "sim", "drawing.svg"), "utf8")).toContain("<svg");
  // and no dialog asked the person anything
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
});

test("--agent-control: an agent with only a shell runs the page's commands through the program, with the token it printed", async ({ page }) => {
  server.kill();
  ({ child: server, base, address } = await start("--agent-control", join(work, "proj", "sim", "top.sp")));
  const printed = /^control: (http:\/\/127\.0\.0\.1:\d+\/control) token=([0-9a-f]{64})$/m.exec(output);
  expect(printed, output).not.toBeNull();
  const [, url, token] = printed;
  const ask = async (body, key = token) => {
    const response = await fetch(url, { method: "POST", headers: { "X-RNL-Control": key, "Content-Type": "application/json" }, body: JSON.stringify(body) });
    return { status: response.status, answer: await response.json() };
  };
  // with no page open, a request is refused at once
  expect(await ask({ list: true })).toMatchObject({ status: 409, answer: { reason: "no-page" } });
  await open(page);
  // (the page asks for requests once it has started)
  await expect.poll(async () => (await ask({ list: true })).status).toBe(200);
  // the session's key is not the token, and the page holds no token
  expect((await ask({ list: true }, "0".repeat(64))).status).toBe(403);
  expect(await page.evaluate(() => JSON.stringify({ ...sessionStorage, ...localStorage }) + document.documentElement.outerHTML)).not.toContain(token);
  // the page's commands, one run with its answer, which the person sees, and the state
  const { answer: list } = await ask({ list: true });
  expect(list.result.find((c) => c.id === "toggle-usages")).toMatchObject({ agent: "run" });
  expect(await ask({ command: "toggle-usages" })).toEqual({ status: 200, answer: { ok: true, result: null } });
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(true);
  await expect(page.locator("#note")).toHaveText("An agent ran Show Usages.");
  expect((await ask({ state: true })).answer).toMatchObject({ ok: true, result: { file: { name: "top.sp" } } });
  // a path, by the page's own rules: refused outside the folders allowed
  expect((await ask({ command: "open", args: { path: pagePath(join(work, "outside.inc")) } })).answer).toMatchObject({ ok: false, reason: "refused" });
  // the program's own client: the token in the environment, the answer as JSON, and whether it was done in its status
  const client = (...args) => spawnSync(exe, ["--control", url, ...args], { env: { ...process.env, RNL_VIEWER_CONTROL: token }, encoding: "utf8" });
  const shown = client("--state");
  expect(shown.status, shown.stderr).toBe(0);
  expect(JSON.parse(shown.stdout)).toMatchObject({ ok: true, result: { file: { name: "top.sp" } } });
  const off = client("toggle-usages");
  expect(off.status, off.stderr).toBe(0);
  expect(await page.evaluate(() => window.viewer.checked("toggle-usages"))).toBe(false);
  const refused = client("open", "--arg", `path=${pagePath(join(work, "outside.inc"))}`);
  expect(refused.status).toBe(1);
  expect(JSON.parse(refused.stdout)).toMatchObject({ ok: false, reason: "refused" });
  expect(spawnSync(exe, ["--control", url, "--state"], { env: { ...process.env, RNL_VIEWER_CONTROL: "" }, encoding: "utf8" }).status).toBe(2);
});

async function startTabControl() {
  server.kill();
  ({ child: server, base, address } = await start("--agent-control", join(work, "proj", "sim", "top.sp")));
  const printed = /^control: (http:\/\/127\.0\.0\.1:\d+\/control) token=([0-9a-f]{64})$/m.exec(output);
  expect(printed, output).not.toBeNull();
  const [, url, token] = printed;
  return async (body) => {
    const response = await fetch(url, { method: "POST", headers: { "X-RNL-Control": token, "Content-Type": "application/json" },
      body: JSON.stringify(body), signal: AbortSignal.timeout(10000) });
    return response.json();
  };
}

const tabId = (tab) => tab.evaluate(() => sessionStorage.getItem("rnl-control-page"));
const controlPoll = (request) => request.url().startsWith(`${base}/api/control/next?page=`);

test("--agent-control: a slow Web Lock request on reload does not change the primary id", async ({ page }) => {
  const ask = await startTabControl();
  await open(page);
  test.skip(!(await page.evaluate(() => !!navigator.locks)), "The browser cannot claim a Web Lock");
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
  const primary = await tabId(page);
  // Delay the first request past the old 150 ms deadline, without another tab holding the lock.
  await page.addInitScript(() => {
    const request = navigator.locks.request.bind(navigator.locks);
    navigator.locks.request = async (...args) => {
      navigator.locks.request = request;
      await new Promise((resolve) => setTimeout(resolve, 300));
      return request(...args);
    };
  });
  const reconnected = page.waitForRequest(controlPoll);
  await page.reload();
  expect(new URL((await reconnected).url()).searchParams.get("page")).toBe(primary);
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
});

test("--agent-control: New Window gets its own tab id and the primary keeps the command queue", async ({ page, context }) => {
  const ask = await startTabControl();
  await open(page);
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
  const primary = await tabId(page);
  expect(primary).toMatch(/^[0-9a-f]{32}$/);

  const opened = page.waitForEvent("popup");
  const secondaryPoll = context.waitForEvent("request", { predicate: (request) => controlPoll(request) && request.frame().page() !== page });
  await page.evaluate(() => { void window.viewer.command("new-window"); });
  const other = await opened;
  const otherId = new URL((await secondaryPoll).url()).searchParams.get("page");
  expect(otherId).toMatch(/^[0-9a-f]{32}$/);
  expect(otherId).not.toBe(primary);
  expect(await other.evaluate((path) => window.rnlViewer.run("open", { path }), pagePath(join(work, "proj", "sim", "other.sp"))))
    .toMatchObject({ ok: true, used: true });

  expect(await ask({ state: true })).toMatchObject({ ok: true, result: { file: { name: "top.sp" } } });
  expect(await ask({ command: "toggle-minimal" })).toMatchObject({ ok: true });
  expect(await page.evaluate(() => window.rnlViewer.state().minimal)).toBe(true);
  expect(await other.evaluate(() => window.rnlViewer.state().minimal)).toBe(false);

  const reconnected = page.waitForRequest(controlPoll);
  await page.reload();
  expect(new URL((await reconnected).url()).searchParams.get("page")).toBe(primary);
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
});

test("--agent-control: a duplicated tab gets its own control id and the primary keeps its id through F5", async ({ page, context }) => {
  const ask = await startTabControl();
  await open(page);
  test.skip(!(await page.evaluate(() => !!navigator.locks)), "The browser cannot claim a Web Lock");
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
  const primary = await tabId(page);
  expect(primary).toMatch(/^[0-9a-f]{32}$/);

  const copy = await context.newPage();
  const errors = [];
  copy.on("pageerror", (error) => errors.push(error.message));
  const storage = await page.evaluate(() => Object.entries(sessionStorage));
  // A browser duplicate copies the session storage and opens the same URL without a Viewer handoff.
  await copy.addInitScript(({ origin, entries }) => {
    if (location.origin === origin) for (const [key, value] of entries) sessionStorage.setItem(key, value);
  }, { origin: base, entries: storage });
  const copiedPoll = copy.waitForRequest(controlPoll);
  await copy.goto(page.url());
  const copiedId = new URL((await copiedPoll).url()).searchParams.get("page");
  expect(copiedId).toMatch(/^[0-9a-f]{32}$/);
  expect(copiedId).not.toBe(primary);
  expect(await tabId(copy)).toBe(copiedId);
  expect(await copy.evaluate(() => window.rnlViewer.run("toggle-minimal"))).toMatchObject({ ok: true });

  for (let i = 0; i < 3; i++) {
    expect(await ask({ state: true })).toMatchObject({ ok: true, result: { minimal: false } });
  }
  expect(await ask({ command: "toggle-minimal" })).toMatchObject({ ok: true });
  expect(await page.evaluate(() => window.rnlViewer.state().minimal)).toBe(true);
  expect(await copy.evaluate(() => window.rnlViewer.state().minimal)).toBe(true);
  expect(errors).toEqual([]);
  await copy.close();

  const reconnected = page.waitForRequest(controlPoll);
  await page.reload();
  expect(new URL((await reconnected).url()).searchParams.get("page")).toBe(primary);
  await expect.poll(async () => (await ask({ state: true })).result?.file?.name).toBe("top.sp");
});

const visibleSourceText = (page) =>
  page.locator("#source .file:not([hidden]) .ln .code").evaluateAll((nodes) => nodes.map((n) => n.textContent ?? "").join("\n"));

test("Solve preview keeps included read-only text visible, .include locates in context without exiting preview, and source trail returns with drafts intact", async ({ page, context, viewer }) => {
  server.kill();
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  const extra = join(sim, "extra.inc");
  writeFileSync(
    one,
    [
      "* one",
      "R1 x 0 1k",
      "* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }",
      ".end",
      "",
    ].join("\n"),
  );
  writeFileSync(extra, "R22 y 0 21k\n");
  ({ child: server, base, address } = await start(one));
  await open(page);

  // Add .include extra.inc as an applied unsaved draft in one.sp.
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  await area.fill((await area.inputValue()).replace("R1 x 0 1k\n", ".include extra.inc\nR1 x 0 1k\n"));
  await page.locator("#apply-edits").click();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));

  // Solve into preview, switch to Netlist, and click R22 on the canvas.
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  await page.locator("#tab-netlist").click();
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("#canvas > svg")).toContainText("R1");
  await expect(page.locator("#canvas > svg")).toContainText("R22");

  await viewer.click("R22");
  await expect(page.locator("#netlist-file")).toHaveText(/extra\.inc$/);
  // Verify visible read-only DOM text (not editor textarea or in-memory buffer).
  expect(await visibleSourceText(page)).toContain("R22 y 0 21k");
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("#level-name")).toHaveText("one.sp");
  await expect(page.locator("#canvas > svg")).toContainText("R1");
  await expect(page.locator("#canvas > svg")).toContainText("R22");
  await expect(page.locator("#source-context")).toBeVisible();
  await expect(page.locator("#source-context button.source-crumb")).toHaveText([/one\.sp$/]);
  await expect(page.locator("#source-context .source-crumb.current")).toHaveText("extra.inc");

  // Edit extra.inc as a second unsaved draft and re-solve via "Solve Again -> Yes".
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const extraArea = page.locator("#source .editor:not([hidden]) textarea").first();
  await extraArea.fill("R22 y 0 25k\n");
  await page.locator("#apply-edits").click();
  const solveAgain = page.locator("dialog.dialog");
  await expect(solveAgain.locator(".dialog-title")).toHaveText("Solve Again");
  await solveAgain.getByRole("button", { name: "Yes", exact: true }).click();
  await page.waitForFunction(
    () => document.body.classList.contains("preview")
      && !document.body.classList.contains("solving")
      && !document.body.classList.contains("busy")
      && window.viewer?.doc?.files?.some((f) => f.path === "extra.inc" && f.text.includes("R22 y 0 25k")),
    null,
    { timeout: 120000 },
  );
  await page.locator("#tab-netlist").click();
  await expect(page.locator("#netlist-file")).toHaveText(/extra\.inc$/);
  expect(await visibleSourceText(page)).toContain("R22 y 0 25k");

  // Click parent crumb to return to one.sp, still in Solve preview.
  await page.locator("#source-context button.source-crumb").first().click();
  await expect(page.locator("#netlist-file")).toHaveText(/one\.sp$/);
  await expect(page.locator("#source-context")).toBeHidden();
  await expect(page.locator("#preview-badge")).toBeVisible();

  // Ordinary click on .include link locates extra.inc inside the current context without exiting preview or prompting.
  const link = page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "extra.inc" });
  await link.click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  await expect(page.locator("#preview-badge")).toBeVisible();
  await expect(page.locator("#level-name")).toHaveText("one.sp");
  expect(await page.evaluate(() => window.viewer.doc.file)).toBe("one.sp");
  await expect(page.locator("#canvas > svg")).toContainText("R1");
  await expect(page.locator("#canvas > svg")).toContainText("R22");
  await expect(page.locator("#netlist-file")).toHaveText(/extra\.inc$/);
  expect(await visibleSourceText(page)).toContain("R22 y 0 25k");
  await expect(page.locator("#source-context")).toBeVisible();

  // Return to one.sp and verify Shift+click still opens a new window.
  await page.locator("#source-context button.source-crumb").first().click();
  await expect(page.locator("#netlist-file")).toHaveText(/one\.sp$/);
  const popup = context.waitForEvent("page");
  await link.click({ modifiers: ["Shift"] });
  const other = await popup;
  try {
    await other.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"), null, { timeout: 90000 });
    expect(await other.evaluate(() => window.viewer.doc.file)).toBe("extra.inc");
    await expect(page.locator("#netlist-file")).toHaveText(/one\.sp$/);
    await expect(page.locator("#preview-badge")).toBeVisible();
  } finally {
    await other.close();
  }

  // Close Preview and verify drafts & external disk conflict baseline remain intact.
  await page.locator("#preview-close").click();
  await page.waitForFunction(() => !document.body.classList.contains("preview") && !document.body.classList.contains("busy"));
  expect((await page.evaluate(() => window.viewer.edits)).unsaved.sort()).toEqual(["extra.inc", "one.sp"]);
  writeFileSync(extra, "R22 y 0 99k\n");
  await page.evaluate(() => { void window.viewer.command("save"); });
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("File Changed on Disk");
  await page.locator("dialog.dialog").getByRole("button", { name: "Cancel" }).click();
});

test("Solve preview preserves genuinely empty includes, distinguishes same-name includes across folders, and tracks multi-level source trails", async ({ page, viewer }) => {
  server.kill();
  const sim = join(work, "proj", "sim");
  const models = join(work, "proj", "models");
  const one = join(sim, "one.sp");
  writeFileSync(join(sim, "a.inc"), "* intermediate\n.include extra.inc\n");
  writeFileSync(join(sim, "extra.inc"), "Rsim n1 0 3k\n");
  writeFileSync(join(models, "extra.inc"), "Rmod n2 0 4k\n");
  writeFileSync(join(sim, "empty.inc"), "");
  writeFileSync(
    one,
    [
      "* multi",
      ".include a.inc",
      ".include ../models/extra.inc",
      ".include empty.inc",
      "R1 x 0 1k",
      "* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }",
      ".end",
      "",
    ].join("\n"),
  );
  ({ child: server, base, address } = await start(one));
  await open(page);
  await page.evaluate(() => window.viewer.command("solve"));
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  await page.locator("#tab-netlist").click();

  // Multi-level click chain: one.sp -> a.inc -> extra.inc (sim/extra.inc).
  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: /^a\.inc$/ }).click();
  expect(await visibleSourceText(page)).toContain(".include extra.inc");
  await expect(page.locator("#source-context .source-crumb")).toHaveCount(2);

  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "extra.inc" }).click();
  expect(await visibleSourceText(page)).toContain("Rsim n1 0 3k");
  expect(await visibleSourceText(page)).not.toContain("Rmod");
  await expect(page.locator("#source-context button.source-crumb")).toHaveText([/one\.sp$/, "a.inc"]);
  await expect(page.locator("#source-context .source-crumb.current")).toHaveText("sim/extra.inc");

  // Step back one hop to a.inc, then back to one.sp.
  await page.locator("#source-context button.source-crumb").nth(1).click();
  await expect(page.locator("#netlist-file")).toHaveText(/a\.inc$/);
  await expect(page.locator("#source-context button.source-crumb")).toHaveText([/one\.sp$/]);
  await page.locator("#source-context button.source-crumb").first().click();
  await expect(page.locator("#source-context")).toBeHidden();

  // Same-name include in ../models/extra.inc gets its own text and disambiguated label.
  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "../models/extra.inc" }).click();
  expect(await visibleSourceText(page)).toContain("Rmod n2 0 4k");
  expect(await visibleSourceText(page)).not.toContain("Rsim");
  await expect(page.locator("#source-context .source-crumb.current")).toHaveText("models/extra.inc");

  // Genuinely empty include stays empty (not misclassified as missing or filled from another file).
  await page.locator("#source-context button.source-crumb").first().click();
  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "empty.inc" }).click();
  await expect(page.locator("#netlist-file")).toHaveText(/empty\.inc$/);
  expect(await visibleSourceText(page)).toBe("");
  expect(await page.evaluate(() => window.viewer.doc.files.find((f) => f.path === "empty.inc")?.text)).toBe("");

  // Clicking Rsim and Rmod on canvas jumps to the exact file with the right include trail.
  await viewer.click("Rsim");
  expect(await visibleSourceText(page)).toContain("Rsim n1 0 3k");
  await expect(page.locator("#source-context button.source-crumb")).toHaveText([/one\.sp$/, "a.inc"]);
  await viewer.click("Rmod");
  expect(await visibleSourceText(page)).toContain("Rmod n2 0 4k");
  await expect(page.locator("#source-context button.source-crumb")).toHaveText([/one\.sp$/]);
  await expect(page.locator("#source-context .source-crumb.current")).toHaveText("models/extra.inc");
});

test("Library explicit open still protects unsaved drafts while in-netlist .include stays in context and subcircuit Ctrl+E stays independent", async ({ page }) => {
  server.kill();
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  writeFileSync(join(sim, "sub.inc"), "* cell lib\n.subckt cell a b\nRc a b 5k\n.ends\n");
  writeFileSync(
    one,
    [
      "* parent",
      ".include sub.inc",
      "X1 x 0 cell",
      "R1 x 0 1k",
      "* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }",
      ".end",
      "",
    ].join("\n"),
  );
  ({ child: server, base, address } = await start(one));
  await open(page);

  // Create an applied unsaved draft in one.sp.
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const area = page.locator("#source .editor:not([hidden]) textarea").first();
  await area.fill(`${await area.inputValue()}* draft note\n`);
  await page.locator("#apply-edits").click();
  await page.waitForFunction(() => !document.body.classList.contains("busy"));

  // Ordinary .include click stays in one.sp context with no prompt and does not hijack Ctrl+E.
  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "sub.inc" }).click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  await expect(page.locator("#netlist-file")).toHaveText(/sub\.inc$/);
  expect(await visibleSourceText(page)).toContain(".subckt cell a b");
  await expect(page.locator("#up")).toBeHidden();
  await expect(page.locator("#source-context")).toBeVisible();
  await page.keyboard.press("Control+e");
  await expect(page.locator("#netlist-file")).toHaveText(/sub\.inc$/);
  await expect(page.locator("#source-context")).toBeVisible();

  // Explicit Library open of sub.inc still triggers Changes Not Saved protection.
  await page.locator("#tab-files").click();
  await page.locator('.lib-group[data-group="files"] .pool-include').getByRole("button", { name: "Open sub.inc", exact: true }).click();
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("Changes Not Saved");
  await page.locator("dialog.dialog").getByRole("button", { name: "Cancel" }).click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  expect((await page.evaluate(() => window.viewer.edits)).unsaved).toEqual(["one.sp"]);

  // Return to Netlist, click back to one.sp via source trail, save the draft, and verify subcircuit descent + Ctrl+E stays separate.
  await page.locator("#tab-netlist").click();
  await page.locator("#source-context button.source-crumb").first().click();
  await expect(page.locator("#netlist-file")).toHaveText(/one\.sp$/);
  await expect(page.locator("#source-context")).toBeHidden();
  await page.evaluate(() => window.viewer.command("save"));
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await page.evaluate(async () => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === "instance" && x.name === "X1");
    await (await import("./subcircuits.js")).descend(o);
  });
  await page.waitForFunction(() => !document.body.classList.contains("busy") && window.viewer.doc?.levels[0]?.title === "cell");
  await expect(page.locator("#up")).toBeVisible();
  // When viewing subcircuit cell's own defining file, the include trail stays hidden.
  await expect(page.locator("#source-context")).toBeHidden();
  await page.keyboard.press("Control+e");
  await page.waitForFunction(() => !document.body.classList.contains("busy") && window.viewer.doc?.file === "one.sp");
  await expect(page.locator("#level-name")).toHaveText("one.sp");
});

test("Discard Changes button and Ctrl+Shift+Backspace revert unapplied edits while keeping applied drafts, Solve preview, and disk-conflict baseline", async ({ page, viewer }) => {
  server.kill();
  const sim = join(work, "proj", "sim");
  const one = join(sim, "one.sp");
  const extra = join(sim, "extra.inc");
  writeFileSync(
    one,
    [
      "* one",
      ".include extra.inc",
      "R1 x 0 1k",
      "* @RNL(type=\"header\") { @USE-PACKAGE(name=\"rnl-std-all\", version=\"0.4\"); @VERSION(\"0.4\") }",
      ".end",
      "",
    ].join("\n"),
  );
  writeFileSync(extra, "R22 y 0 21k\n");
  ({ child: server, base, address } = await start(one));
  await open(page);

  // Create applied unsaved drafts in both one.sp and extra.inc.
  await page.keyboard.press("Control+q");
  const oneArea = page.locator("#source .editor:not([hidden]) textarea").first();
  await expect(oneArea).toBeVisible();
  await expect(page.locator("#discard-edits")).toBeVisible();
  await oneArea.fill((await oneArea.inputValue()).replace("R1 x 0 1k", "R1 x 0 11k"));
  await page.keyboard.press("Control+Enter");
  await page.waitForFunction(() => !document.body.classList.contains("busy"));

  await page.locator("#source .file:not([hidden]) .include-link").filter({ hasText: "extra.inc" }).click();
  await expect(page.locator("#netlist-file")).toHaveText(/extra\.inc$/);
  await page.keyboard.press("Control+q");
  const extraArea = page.locator("#source .editor:not([hidden]) textarea").first();
  await extraArea.fill("R22 y 0 25k\n");
  await page.keyboard.press("Control+Enter");
  await page.waitForFunction(() => !document.body.classList.contains("busy"));
  await page.locator("#source-context button.source-crumb").first().click();
  await expect(page.locator("#netlist-file")).toHaveText(/one\.sp$/);

  // Enter Solve preview so both resistors are drawn on canvas with applied unsaved drafts.
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"), null, { timeout: 120000 });
  await page.locator("#tab-netlist").click();

  // Enter edit mode without changes: clicking Discard Changes exits immediately without prompt and keeps Solve preview.
  await page.keyboard.press("Control+q");
  await expect(page.locator("#discard-edits")).toBeVisible();
  await page.locator("#discard-edits").click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  await expect(page.locator("#source .editor")).toHaveCount(0);
  await expect(page.locator("#preview-badge")).toBeVisible();

  // Re-enter edit mode, edit both one.sp and extra.inc, cancel via Escape, then discard via Ctrl+Shift+Backspace.
  await page.keyboard.press("Control+q");
  const editOne = page.locator("#source .editor:not([hidden]) textarea").first();
  await editOne.fill((await editOne.inputValue()).replace("R1 x 0 11k", "R1 x 0 999k"));
  await viewer.click("R22");
  await expect(page.locator("#netlist-file")).toHaveText(/extra\.inc$/);
  const editExtra = page.locator("#source .editor:not([hidden]) textarea").first();
  await editExtra.fill("R22 y 0 888k\n");

  await page.locator("#discard-edits").click();
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("Discard Changes");
  await page.keyboard.press("Escape");
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  expect(await editExtra.inputValue()).toBe("R22 y 0 888k\n");

  await editExtra.focus();
  await page.keyboard.press("Control+Shift+Backspace");
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("Discard Changes");
  await page.locator("dialog.dialog").getByRole("button", { name: "Discard Changes", exact: true }).click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  await expect(page.locator("#source .editor")).toHaveCount(0);
  await expect(page.locator("#preview-badge")).toBeVisible();

  // Both files keep their previously applied unsaved drafts (never reset to disk 1k/21k or left at 999k/888k).
  expect(await visibleSourceText(page)).toContain("R22 y 0 25k");
  expect(await visibleSourceText(page)).not.toContain("888k");
  await page.locator("#source-context button.source-crumb").first().click();
  expect(await visibleSourceText(page)).toContain("R1 x 0 11k");
  expect(await visibleSourceText(page)).not.toContain("999k");
  expect(await page.evaluate(() => ({ unsaved: window.viewer.edits.unsaved.slice().sort(), unapplied: window.viewer.edits.unapplied }))).toEqual({
    unsaved: ["extra.inc", "one.sp"],
    unapplied: [],
  });

  // External disk change still triggers File Changed on Disk conflict protection, and Cancel leaves applied drafts intact.
  writeFileSync(extra, "R22 y 0 77k\n");
  await page.keyboard.press("Control+s");
  await expect(page.locator("dialog.dialog .dialog-title")).toHaveText("File Changed on Disk");
  await page.locator("dialog.dialog").getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(page.locator("dialog.dialog")).toHaveCount(0);
  expect(readFileSync(extra, "utf8")).toBe("R22 y 0 77k\n");
  expect((await page.evaluate(() => window.viewer.edits)).unsaved.sort()).toEqual(["extra.inc", "one.sp"]);
});
