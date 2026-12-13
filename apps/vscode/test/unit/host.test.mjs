// The host's rules and answers, without VS Code: the folders the page may read (roots.mjs, the local program's rules), the
// paths as the page names them, the changes on disk, the settings, the page a webview is given, and the routes.
//
//   node --test apps/vscode/test/unit/

import assert from "node:assert/strict";
import { existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { after, before, test } from "node:test";

import { Roots, below, hidden } from "../../src/roots.mjs";
import { machinePath, pagePath } from "../../src/paths.mjs";
import { Watcher } from "../../src/changes.mjs";
import { Settings } from "../../src/settings.mjs";
import { contentPolicy, pageHtml } from "../../src/page.mjs";
import { Host, bundledInfo } from "../../src/host.mjs";
import { loadCore } from "../../../../bindings/runtime-wasm/js/core.js";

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

test("a library opened by content cannot be overwritten as a netlist", async (t) => {
  const dir = join(work, "custom-library");
  mkdirSync(join(dir, "sim"), { recursive: true });
  const initial = join(dir, "custom.json");
  const text = JSON.stringify({ format: 2, entries: ["cell"], units: { cell: { dir: "sim", entry: "cell.sp" } } });
  writeFileSync(initial, text);
  const watcher = new Watcher();
  t.after(() => watcher.dispose());
  const host = new Host({ initial, roots: new Roots(), watcher, choose: async () => initial });
  await host.prepareInitial();
  const entry = pagePath(initial);
  assert.equal((await host.api("api/library", "POST", { path: entry })).library.text, text);
  assert.ok((await host.file(entry)).bytes);
  await assert.rejects(host.save(entry, [{ path: entry, name: "custom.json", text: "* edit", read: text }]), /library manifest/);
  await host.select({ dialog: "save" });
  await assert.rejects(host.saveAs({ to: entry, text: "* edit", overwrite: true }), /library manifest/);
  assert.equal(readFileSync(initial, "utf8"), text);
});

test("a dropped JSON library can use only folders already granted", async (t) => {
  const dir = join(work, "drop-library");
  mkdirSync(join(dir, "sim"), { recursive: true });
  const initial = join(dir, "sim", "top.sp");
  writeFileSync(initial, "* top\n");
  const watcher = new Watcher();
  t.after(() => watcher.dispose());
  const roots = new Roots();
  await roots.allow(dir);
  const host = new Host({ initial, roots, watcher });
  await host.prepareInitial();
  const file = join(dir, "rnl.lib.json");
  const drop = async (folder) => {
    writeFileSync(file, JSON.stringify({ format: 2, units: { top: { dir: folder, entry: "top.sp" } } }));
    const { value } = await host.answer({ kind: "drop", list: pathToFileURL(file).href });
    assert.equal(value, pagePath(file));
    return host.api("api/library", "POST", { path: value });
  };
  assert.ok((await drop("sim")).library);
  await assert.rejects(drop("../proj"), /Open File/);
  assert.equal(roots.covers(join(work, "proj")), false);
});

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

test("the standard package switch survives reopening independently of Auto Include", async () => {
  const file = join(work, "preferences", "settings.json");
  const open = async () => new Host({ roots: new Roots(), settings: await Settings.open(file) });
  const host = await open();
  assert.deepEqual((await host.api("api/settings", "GET")).values, {});
  assert.equal(existsSync(file), false);
  await host.api("api/settings", "PUT", { key: "auto-include", value: true });
  await host.api("api/settings", "PUT", { key: "include-std", value: false });
  const reopened = await open();
  assert.deepEqual(reopened.settingsValues(), { "auto-include": true, "include-std": false });
  await reopened.api("api/settings", "PUT", { key: "include-std", value: true });
  assert.deepEqual((await open()).settingsValues(), { "auto-include": true, "include-std": true });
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
  assert.match((await host.answer({ kind: "api", route: "api/save", method: "POST", body: {} })).error, /requires a list/);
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

test("Save checks the files read and preserves their encoding; Save As needs the chosen destination", async () => {
  const initial = join(work, "proj", "sim", "encoded.sp");
  const to = join(work, "copy.sp");
  const original = Buffer.from("* café\r\n.end\r\n", "latin1");
  writeFileSync(initial, original);
  const roots = new Roots();
  const host = new Host({
    initial, roots, watcher: new Watcher(), settings: await Settings.open(join(work, "edit-settings.json")),
    choose: async () => to,
  });
  await host.prepareInitial();
  const entry = pagePath(initial);
  const changed = { path: "encoded.sp", name: "encoded.sp", read: "* café\n.end\n", text: "* été\r\n.end\r\n" };
  await assert.rejects(host.save(entry, [changed]), /was not read/);
  assert.ok((await host.file(entry)).bytes);
  await assert.rejects(host.save(entry, [{ ...changed, text: "* 雪" }]), /Latin-1/);
  assert.deepEqual(readFileSync(initial), original);
  writeFileSync(initial, Buffer.from("* changé\n.end\n", "latin1"));
  assert.deepEqual(await host.save(entry, [changed]), { changed: ["encoded.sp"], written: [] });
  assert.deepEqual(await host.save(entry, [changed], true), { changed: [], written: ["encoded.sp"] });
  assert.deepEqual(readFileSync(initial), Buffer.from(changed.text, "latin1"));

  const copy = { source: entry, to: pagePath(to), text: "* été\n" };
  await assert.rejects(host.saveAs(copy), /choose the destination/);
  assert.deepEqual(await host.select({ dialog: "save" }), { path: pagePath(to) });
  writeFileSync(to, "* existing\n");
  assert.deepEqual(await host.saveAs(copy), { exists: pagePath(to) });
  assert.deepEqual(await host.saveAs({ ...copy, overwrite: true }), { path: pagePath(to) });
  assert.deepEqual(readFileSync(to), Buffer.from(copy.text, "latin1"));
  await assert.rejects(host.saveAs(copy), /choose the destination/);
});

test("an explicitly opened workspace below a hidden prefix keeps its files accessible", async () => {
  const workspace = join(work, ".checkout", "worktree");
  const initial = join(workspace, "top.sp");
  mkdirSync(workspace, { recursive: true });
  writeFileSync(initial, "* top\n.end\n");
  writeFileSync(join(workspace, ".hidden.sp"), "* hidden\n");
  const roots = new Roots();
  await roots.allow(workspace);
  const host = new Host({ initial, roots, watcher: new Watcher(), settings: await Settings.open(join(work, "hidden-workspace-settings.json")) });
  await host.prepareInitial();
  assert.ok((await host.file(pagePath(initial))).bytes);
  assert.equal((await host.file(pagePath(join(workspace, ".hidden.sp")))).status, 403);
  const check = (file, kind) => host.api("api/agent-path", "POST", { path: pagePath(file), kind });
  assert.deepEqual(await check(initial, "file"), { path: pagePath(initial) });
  assert.deepEqual(await check(workspace, "folder"), { path: pagePath(workspace) });
  const output = join(workspace, "output.sp");
  assert.deepEqual(await check(output, "write"), { path: pagePath(output) });
  await assert.rejects(check(join(workspace, ".hidden.sp"), "file"), /visible/);
  await assert.rejects(check(join(workspace, ".new.sp"), "write"), /visible/);
  symlinkSync(work, join(workspace, "outside"), "junction");
  await assert.rejects(check(join(workspace, "outside", "outside.inc"), "file"), /not in a folder/);
  assert.deepEqual(roots.list(), [workspace]);
});

test("agent paths use existing grants and agent outputs require explicit overwrite", async () => {
  const dir = join(work, "agent-paths");
  const sub = join(dir, "sub");
  const hidden = join(dir, ".hidden.sp");
  const top = join(dir, "top.sp");
  const to = join(sub, "out.sp");
  mkdirSync(sub, { recursive: true });
  writeFileSync(top, "* top\n.end\n");
  writeFileSync(hidden, "* hidden\n");
  writeFileSync(to, "* existing\n");
  symlinkSync(sub, join(dir, "alias"), "junction");
  symlinkSync(work, join(dir, "outside"), "junction");
  const roots = new Roots();
  await roots.allow(dir);
  const settings = await Settings.open(join(dir, "settings.json"));
  const host = new Host({ initial: top, roots, settings, watcher: new Watcher() });
  const check = (file, kind) => host.api("api/agent-path", "POST", { path: pagePath(file), kind });
  assert.deepEqual(await check(top, "file"), { path: pagePath(top) });
  assert.deepEqual(await check(sub, "folder"), { path: pagePath(sub) });
  assert.deepEqual(await check(to, "write"), { path: pagePath(to) });
  await assert.rejects(check(hidden, "file"), /visible/);
  await assert.rejects(check(join(work, "outside.inc"), "file"), /already read/);
  await assert.rejects(check(join(dir, "outside", "outside.inc"), "file"), /not in a folder/);
  await assert.rejects(check(join(dir, "alias", "out.sp"), "write"), /cannot write through a link/);
  await assert.rejects(check(join(dir, "alias"), "write"), /cannot write through a link/);

  const output = { to: pagePath(to), text: "* replaced\n", encoding: "utf8", overwrite: true };
  await host.selectAgent({ path: output.to, dialog: "save" });
  assert.deepEqual(await host.saveAs(output), { exists: output.to });
  assert.equal(readFileSync(to, "utf8"), "* existing\n");
  await host.selectAgent({ path: output.to, dialog: "save", overwrite: true });
  assert.deepEqual(await host.saveAs(output), { path: output.to });
  assert.equal(readFileSync(to, "utf8"), output.text);
  await host.api("api/open", "POST", { path: output.to });
  await host.keepSetting("search-paths", [pagePath(sub)]);
  assert.deepEqual(host.settingsValues()["search-paths"], [pagePath(sub)]);
  const newHost = new Host({ roots: new Roots(), settings });
  assert.deepEqual(newHost.settingsValues()["search-paths"], []);
  assert.deepEqual(roots.list(), [dir]);
});

test("saving PATH keeps workspace configuration out of the global Viewer settings", async () => {
  const dir = join(work, "path-settings");
  const configured = join(dir, "configured");
  const manual = join(dir, "manual");
  const agent = join(dir, "agent");
  for (const folder of [configured, manual, agent]) mkdirSync(folder, { recursive: true });
  const roots = new Roots();
  await roots.allow(dir);
  const settingsFile = join(dir, "settings.json");
  const settings = await Settings.open(settingsFile);
  const host = new Host({ roots, settings, configuredPaths: [configured], choose: async () => manual });
  await host.select({ dialog: "folder" });
  await host.keepSetting("search-paths", [configured, manual, agent].map((folder) => pagePath(folder)));
  assert.deepEqual(JSON.parse(readFileSync(settingsFile, "utf8")), {
    "search-paths": [pagePath(manual), pagePath(agent)],
    "vscode-path-grants": [pagePath(manual)],
  });
  assert.deepEqual(host.settingsValues()["search-paths"], [configured, manual, agent].map((folder) => pagePath(folder)));
  const reopened = new Host({ roots, settings: await Settings.open(settingsFile) });
  assert.deepEqual(reopened.settingsValues()["search-paths"], [pagePath(manual), pagePath(agent)]);
});

test("binary output needs a chosen file and a current replacement confirmation", async () => {
  const to = join(work, "export.svg");
  const at = (p, overwrite = false) => `api/write?${new URLSearchParams({ to: pagePath(p), overwrite: overwrite ? "1" : "0" })}`;
  const host = new Host({ roots: new Roots(), watcher: new Watcher(), choose: async () => to });
  const bytes = new TextEncoder().encode("<svg/>").buffer;
  const write = (route) => host.answer({ kind: "api", method: "POST", route, bytes });
  assert.match((await write(at(to))).error, /choose the destination/);
  writeFileSync(to, "previous image");
  await host.select({ dialog: "save" });
  assert.match((await write(at(join(work, "elsewhere.svg")))).error, /choose the destination/);
  assert.match((await write(at(to, true))).error, /review the existing file/);
  assert.deepEqual(await write(at(to)), { value: { exists: pagePath(to) } });
  writeFileSync(to, "changed by another editor");
  assert.match((await write(at(to, true))).error, /changed while saving/);
  assert.equal(readFileSync(to, "utf8"), "changed by another editor");
  assert.deepEqual(await write(at(to)), { value: { exists: pagePath(to) } });
  assert.deepEqual(await write(at(to, true)), { value: { path: pagePath(to) } });
  assert.equal(readFileSync(to, "utf8"), "<svg/>");
  assert.match((await write(at(to))).error, /choose the destination/);
});

test("project extraction checks its folder, members, and previously unseen conflicts", async () => {
  const root = join(work, "extraction");
  const outside = join(work, "unrelated");
  mkdirSync(root);
  mkdirSync(outside);
  symlinkSync(outside, join(root, "link"), process.platform === "win32" ? "junction" : "dir");
  const host = new Host({ roots: new Roots(), watcher: new Watcher(), choose: async () => root });
  const folder = { dir: pagePath(root) };
  const post = (route, body, bytes) => host.api(route, "POST", body, bytes);
  const bytes = new TextEncoder().encode("project payload").buffer;
  await assert.rejects(post("api/project-folder", folder), /choose the folder/);
  const start = async () => {
    await host.select({ dialog: "folder", purpose: "open-project" });
    return (await post("api/project-folder", folder)).project;
  };
  const plan = (project, paths) => post("api/project-existing", { project, paths });
  const extract = (project, name, overwrite = false) =>
    post(`api/project-file?${new URLSearchParams({ project, path: name, overwrite: overwrite ? "1" : "0" })}`, null, bytes);
  const first = await start();
  for (const name of ["../escape.sp", ".hidden.sp", "a//b.sp", "x:stream", "link/escape.sp"]) {
    await assert.rejects(plan(first, ["valid.sp", name]), /relative output path|regular output folder/);
    assert.equal(existsSync(join(root, "valid.sp")), false);
  }
  await assert.rejects(plan(first, ["x/y.sp", "x"]), /conflicts with another path/);
  assert.deepEqual(await plan(first, ["late.sp"]), { existing: [] });
  writeFileSync(join(root, "late.sp"), "created elsewhere");
  await assert.rejects(extract(first, "late.sp", true), /EEXIST/);
  assert.equal(readFileSync(join(root, "late.sp"), "utf8"), "created elsewhere");

  let project = await start();
  assert.deepEqual(await plan(project, ["late.sp", "model/m.inc"]), { existing: ["late.sp"] });
  await assert.rejects(extract(project, "late.sp"), /not approved/);
  project = await start();
  await plan(project, ["late.sp", "model/m.inc"]);
  await assert.rejects(extract(first, "late.sp", true), /choose the folder/);
  await extract(project, "late.sp", true);
  assert.equal((await host.file(pagePath(join(root, "late.sp")))).status, 403);
  await extract(project, "model/m.inc");
  assert.deepEqual((await host.file(pagePath(join(root, "model", "m.inc")))).bytes, bytes);
  await assert.rejects(extract(project, "model/m.inc"), /choose the folder/);
});

test("a solved copy preserves the source encoding and refuses the original and its hard links", async () => {
  const root = join(work, "single-solve");
  mkdirSync(root);
  const input = join(root, "input.sp");
  const alias = join(root, "alias.sp");
  const output = join(root, "solved.sp");
  const original = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from("* initial\r\n")]);
  writeFileSync(input, original);
  linkSync(input, alias);
  const roots = new Roots();
  await roots.allow(root);
  let picked;
  const host = new Host({ roots, watcher: new Watcher(), choose: async () => picked });
  await host.file(pagePath(input));
  const copy = { oneFile: true, entry: pagePath(input), files: [{ path: pagePath(input), written: true, text: "* solved\r\n" }] };
  const save = (to, encoding) => host.saveSolved({ to: pagePath(to), copy, encoding });
  await assert.rejects(save(output, "preserve"), /choose the destination/);
  for (picked of [input, alias]) {
    await host.select({ dialog: "save", purpose: "save-solved" });
    await assert.rejects(save(picked, "preserve"), /never saved over a file that was read/);
    assert.deepEqual(readFileSync(picked), original);
  }
  picked = output;
  await host.select({ dialog: "save" });
  await assert.rejects(save(output, "preserve"), /choose the destination/);
  await host.select({ dialog: "save", purpose: "save-solved" });
  assert.deepEqual(await save(output, "preserve"), { to: pagePath(output), written: 1, copied: 0 });
  assert.deepEqual(readFileSync(output), Buffer.concat([original.subarray(0, 3), Buffer.from("* solved\r\n")]));
});

test("a solved copy of a clipboard netlist saves as UTF-8", async () => {
  const to = join(work, "clipboard-solved.sp");
  const entry = "/clipboard.sp";
  const text = "* solved clipboard netlist \u03a9\n.end\n";
  const host = new Host({ roots: new Roots(), watcher: new Watcher(), choose: async () => to });
  await host.select({ dialog: "save", purpose: "save-solved" });
  const copy = { oneFile: true, entry, files: [{ path: entry, written: true, text }] };

  assert.deepEqual(await host.saveSolved({ to: pagePath(to), copy }), { to: pagePath(to), written: 1, copied: 0 });
  assert.equal(readFileSync(to, "utf8"), text);
});

test("a folder copy uses the preview's dependencies and offers to replace the checked destinations together", async () => {
  const source = join(work, "folder-solve");
  const target = join(work, "folder-copy");
  mkdirSync(join(source, "parts"), { recursive: true });
  mkdirSync(join(target, "parts"), { recursive: true });
  const entry = join(source, "main.sp");
  const dependency = join(source, "parts", "model.inc");
  const destination = join(target, "parts", "model.inc");
  const contents = Buffer.from("* caf\xe9\r\n", "latin1");
  writeFileSync(entry, contents);
  writeFileSync(dependency, contents);
  writeFileSync(destination, "previous dependency");
  const roots = new Roots();
  await roots.allow(source);
  let picked = source;
  const host = new Host({ roots, watcher: new Watcher(), choose: async () => picked });
  await host.file(pagePath(entry));
  await host.file(pagePath(dependency));
  const copy = { oneFile: false, entry: pagePath(entry), files: [
    { path: pagePath(entry), written: true, text: "* solved caf\xe9\r\n" },
    { path: pagePath(dependency), written: false, text: contents.toString("latin1") },
    { path: pagePath(join(work, "outside.inc")), written: false, text: "* outside\n" },
  ] };
  await host.select({ dialog: "folder", purpose: "save-solved" });
  await assert.rejects(host.saveSolved({ to: pagePath(source), copy }), /never saved over/);
  picked = target;
  await host.select({ dialog: "folder", purpose: "save-solved" });
  // The preview's text and encoding survive replacement of the input on disk.
  writeFileSync(dependency, "updated source\n");
  const plan = await host.saveSolved({ to: pagePath(target), copy, encoding: "utf8" });
  assert.deepEqual(plan.conflicts, [pagePath(destination)]);
  assert.equal(existsSync(join(target, "main.sp")), false);
  assert.equal(readFileSync(destination, "utf8"), "previous dependency");
  writeFileSync(destination, "changed while the prompt was open");
  await assert.rejects(host.saveSolved({ to: pagePath(target), confirm: plan.confirm }), /changed while saving/);
  assert.equal(existsSync(join(target, "main.sp")), false);
  assert.equal(readFileSync(destination, "utf8"), "changed while the prompt was open");
  await host.select({ dialog: "folder", purpose: "save-solved" });
  const reviewed = await host.saveSolved({ to: pagePath(target), copy, encoding: "utf8" });
  assert.deepEqual(await host.saveSolved({ to: pagePath(target), confirm: reviewed.confirm }), { to: pagePath(target), written: 1, copied: 1 });
  assert.equal(readFileSync(join(target, "main.sp"), "utf8"), "* solved caf\xe9\r\n");
  assert.deepEqual(readFileSync(destination), contents);
  assert.equal(existsSync(join(target, "outside.inc")), false);
  assert.deepEqual(readFileSync(entry), contents);
  assert.equal(readFileSync(dependency, "utf8"), "updated source\n");
});

const wasm = new URL("../../dist/page/core/rnl_runtime_wasm.wasm", import.meta.url);
test("folders and PATH use core listings, and only an explicitly opened library grants its named files",
  { skip: !existsSync(wasm) && "build the extension first" }, async () => {
    const library = join(work, "library");
    const manifest = join(library, "lib.json");
    const pkg = join(library, "packages", "1.2", "cells.rnl");
    const cell = join(library, "units", "cell.sp");
    for (const file of [pkg, cell]) {
      mkdirSync(join(file, ".."), { recursive: true });
      writeFileSync(file, "* fixture\n");
    }
    writeFileSync(join(library, "unlisted.sp"), "* not granted\n");
    writeFileSync(manifest, JSON.stringify({ format: 2, units: { cell: { dir: "units", entry: "cell.sp" } }, packageDirs: ["packages"] }));
    const roots = new Roots();
    const initial = join(work, "proj", "sim", "top.sp");
    const settings = await Settings.open(join(work, "path-settings.json"));
    let selected = library;
    const core = await loadCore(readFileSync(wasm));
    const make = () => new Host({ initial, roots, settings, watcher: new Watcher(), choose: async () => selected, core: () => core });
    let host = make();
    await host.prepareInitial();
    assert.equal((await host.api("api/library", "POST", { path: pagePath(manifest) })).library, null);
    await assert.rejects(host.keepSetting("search-paths", [pagePath(library)]), /choose a folder/);
    await host.select({ dialog: "folder" });
    assert.deepEqual((await host.api("api/library-folder", "POST", { dir: pagePath(library) })).manifests.map((m) => m.path), [pagePath(manifest)]);
    const opened = await host.api("api/library", "POST", { path: pagePath(manifest) });
    assert.deepEqual(opened.library.packages, [pagePath(pkg)]);
    assert.ok((await host.file(pagePath(cell))).bytes);
    assert.equal((await host.file(pagePath(join(library, "unlisted.sp")))).status, 403);
    const included = await host.api("api/folder", "POST", { dir: pagePath(library) });
    assert.ok(included.files.includes(pagePath(cell)));
    selected = join(library, "packages");
    const dir = pagePath(selected);
    await host.select({ dialog: "folder" });
    await host.keepSetting("search-paths", [dir]);
    host = make();
    assert.deepEqual(host.settingsValues()["search-paths"], [dir]);
    const listed = await host.api(`api/path?${new URLSearchParams({ dir })}`, "GET");
    assert.deepEqual(listed.files, [pagePath(pkg)]);
    assert.deepEqual(listed.dirs, [dir]);
  });
