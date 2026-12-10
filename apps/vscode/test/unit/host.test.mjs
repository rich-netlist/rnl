// The host's rules and answers, without VS Code: the folders the page may read (roots.mjs, the local program's rules), the
// paths as the page names them, the changes on disk, the settings, the page a webview is given, and the routes.
//
//   node --test apps/vscode/test/unit/

import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { after, before, test } from "node:test";

import { Roots, below, hidden } from "../../src/roots.mjs";
import { machinePath, pagePath } from "../../src/paths.mjs";
import { Watcher } from "../../src/changes.mjs";
import { Settings } from "../../src/settings.mjs";
import { contentPolicy, pageHtml } from "../../src/page.mjs";
import { Host, bundledInfo } from "../../src/host.mjs";

let work;
before(() => {
  // (as the file system resolves it, as the host names the folders it keeps)
  work = realpathSync.native(mkdtempSync(join(tmpdir(), "rnl-vscode-unit-")));
  for (const [path, text] of Object.entries({
    "proj/sim/top.sp": "* top\n.include ../models/m.inc\nR1 a 0 1k\n.end\n",
    "proj/sim/.secret/key.inc": "* hidden\n",
    "proj/models/m.inc": "* a model\n",
    "outside.inc": "* far away\n",
  })) {
    mkdirSync(join(work, path, ".."), { recursive: true });
    writeFileSync(join(work, path), text);
  }
});
after(() => rmSync(work, { recursive: true, force: true }));

test("paths are named as the local program names them", () => {
  assert.equal(pagePath("C:\\a\\b.sp", "win32"), "/C:/a/b.sp");
  assert.equal(machinePath("/C:/a/b.sp", "win32"), "C:\\a\\b.sp");
  assert.equal(pagePath("/home/u/b.sp", "linux"), "/home/u/b.sp");
  assert.equal(machinePath("/home/u/b.sp", "linux"), "/home/u/b.sp");
});

test("a hidden part is one whose name starts with a dot; below is part by part", () => {
  assert.ok(hidden("/home/u/.ssh/id", "linux"));
  assert.ok(!hidden("/home/u/proj/top.sp", "linux"));
  assert.ok(hidden("C:\\Users\\u\\.git\\x", "win32"));
  assert.ok(below("/a/b/c", "/a/b", "linux") && below("/a/b", "/a/b", "linux"));
  assert.ok(!below("/a/bc", "/a/b", "linux"));
  assert.ok(below("C:\\a\\b", "C:\\", "win32"));
});

test("a file opened allows its folder and the one above, nothing hidden, nothing outside", async () => {
  const roots = new Roots();
  const top = await roots.openFile(join(work, "proj", "sim", "top.sp"));
  assert.equal(top, join(work, "proj", "sim", "top.sp"));
  assert.deepEqual(roots.list(), [join(work, "proj")]);
  assert.equal(await roots.check(join(work, "proj", "models", "m.inc"), true), join(work, "proj", "models", "m.inc"));
  await assert.rejects(roots.check(join(work, "outside.inc"), true), /not in a folder the viewer may read/);
  await assert.rejects(roots.check(join(work, "proj", "sim", ".secret", "key.inc"), true), /hidden/);
  await assert.rejects(roots.openFile(join(work, "proj", "sim", ".secret", "key.inc")), /hidden/);
  await assert.rejects(roots.check("relative.sp", true), /not absolute/);
  // a folder of the workspace, which the user opened, is allowed whole
  await roots.allow(work);
  assert.deepEqual(roots.list(), [work]);
  assert.equal(await roots.check(join(work, "outside.inc"), true), join(work, "outside.inc"));
});

test("a change on disk is seen once, and a write of the viewer is not one", async () => {
  const file = join(work, "watched.sp");
  writeFileSync(file, "one");
  const watcher = new Watcher();
  await watcher.watch(file);
  await watcher.poll();
  assert.deepEqual(watcher.since(0), { version: 0, changed: [] });
  writeFileSync(file, "another text");
  await watcher.poll();
  assert.deepEqual(watcher.since(0), { version: 1, changed: [file] });
  assert.deepEqual(watcher.since(1).changed, []);
  writeFileSync(file, "the viewer's text");
  await watcher.wrote(file);
  await watcher.poll();
  assert.deepEqual(watcher.since(1), { version: 1, changed: [] });
  rmSync(file);
  await watcher.poll();
  assert.equal(watcher.since(1).version, 2);
});

test("settings are kept in their file, each written into what the file holds then", async () => {
  const file = join(work, "storage", "settings.json");
  const one = await Settings.open(file);
  assert.deepEqual(one.values(), {});
  await one.set("grid-shown", true);
  const two = await Settings.open(file);
  await two.set("usages-shown", false);
  await one.set("grid-shown", false);
  assert.deepEqual(JSON.parse(readFileSync(file, "utf8")), { "grid-shown": false, "usages-shown": false });
  writeFileSync(join(work, "bad.json"), "[1]");
  await assert.rejects(Settings.open(join(work, "bad.json")), /not a JSON object/);
});

test("the page has its base, its policy, its Workers' bundles and the nonce on every script", () => {
  const index = readFileSync(new URL("../../../viewer-ui/index.html", import.meta.url), "utf8").replace(/\r\n/g, "\n");
  const html = pageHtml(index, { base: "https://r.test/page/", cspSource: "https://r.test", nonce: "abc", workers: { core: { module: "m.js", wasm: "w.wasm" } } });
  assert.match(html, /<meta charset="utf-8">\n<meta http-equiv="Content-Security-Policy"/);
  assert.match(html, /<base href="https:\/\/r.test\/page\/">/);
  assert.match(html, /<meta name="rnl-workers" content="\{&quot;core&quot;:\{&quot;module&quot;:&quot;m.js&quot;/);
  const scripts = html.match(/<script[\s>][^>]*/g);
  assert.ok(scripts.length >= 3);
  for (const s of scripts) assert.match(s, /^<script nonce="abc"/);
  assert.ok(html.indexOf("<base") < html.indexOf("<link"), "the base comes before the first address");
  assert.ok(!html.includes("acquireVsCodeApi()"), "no probe outside the tests");
  assert.ok(pageHtml(index, { base: "b/", cspSource: "c", nonce: "n", workers: {}, probe: true }).includes("acquireVsCodeApi()"));
  const policy = contentPolicy("https://r.test", "abc");
  assert.match(policy, /^default-src 'none'; /);
  assert.match(policy, /connect-src https:\/\/r.test blob:/);
  assert.ok(!/https?:\/\/(?!r\.test)/.test(policy), "nothing else is reached");
});

test("the host answers the routes of the program, and reads only what the page may", async () => {
  const roots = new Roots();
  const watcher = new Watcher();
  const initial = await roots.openFile(join(work, "proj", "sim", "top.sp"));
  const host = new Host({ initial, roots, watcher, settings: await Settings.open(join(work, "host-settings.json")), version: "9.9.9", language: "zh-cn" });
  const session = (await host.answer({ kind: "api", route: "api/session" })).value;
  assert.deepEqual(session.initial, [pagePath(initial)]);
  assert.equal(session.language, "zh-cn");
  assert.equal(session.version, "9.9.9");
  const model = (await host.answer({ kind: "file", path: pagePath(join(work, "proj", "models", "m.inc")) })).value;
  assert.equal(Buffer.from(model.bytes).toString(), "* a model\n");
  assert.equal((await host.answer({ kind: "file", path: pagePath(join(work, "outside.inc")) })).value.status, 403);
  assert.equal((await host.answer({ kind: "file", path: pagePath(join(work, "proj", "nothing.inc")) })).value.status, 403);
  assert.deepEqual((await host.answer({ kind: "api", route: "api/settings", method: "PUT", body: { key: "k", value: 1 } })).value, {});
  assert.deepEqual((await host.answer({ kind: "api", route: "api/settings" })).value.values, { k: 1 });
  assert.match((await host.answer({ kind: "api", route: "api/save", method: "POST", body: {} })).error, /does not answer \/api\/save/);
  assert.match((await host.answer({ kind: "nothing" })).error, /does not ask/);
  assert.deepEqual((await host.answer({ kind: "api", route: "api/public-packages" })).value, {});
  // a netlist is no library's manifest: told by its first character, as the program tells it
  const netlist = { kind: "api", route: "api/library", method: "POST", body: { path: pagePath(initial) } };
  assert.deepEqual((await host.answer(netlist)).value, { library: null });
  // a change of a file the page read, told by its path as the page names it
  writeFileSync(join(work, "proj", "models", "m.inc"), "* another model, longer\n");
  const changes = (await host.answer({ kind: "api", route: "api/changes?since=0&unsaved=0" })).value;
  assert.deepEqual(changes, { version: 1, changed: [pagePath(join(work, "proj", "models", "m.inc"))] });
});

test("the public packages bundled are listed by their lock, as the desktop lists them", async () => {
  const root = join(work, "public-packages");
  for (const [path, text] of Object.entries({ "eda-style/0.1/eda-style.rnl": "p", "LICENSES/MIT.txt": "m" })) {
    mkdirSync(join(root, path, ".."), { recursive: true });
    writeFileSync(join(root, path), text);
  }
  writeFileSync(join(root, "public-packages.json"), JSON.stringify({
    catalog: "https://example.test/catalog.json", fetched: "2026-10-27",
    packages: [{ name: "eda-style", version: "0.1", kind: "extension" }, { name: "gone", version: "1.0", kind: "x" }],
    licenses: [{ path: "LICENSES/MIT.txt" }],
  }));
  const info = await bundledInfo(root);
  assert.equal(info.bundled, true);
  assert.deepEqual(info.packages.map((p) => `${p.name} ${p.version}`), ["eda-style 0.1"]);
  assert.deepEqual(info.dirs, [pagePath(join(root, "eda-style"))]);
  assert.deepEqual(await bundledInfo(join(work, "none")), {});
});
