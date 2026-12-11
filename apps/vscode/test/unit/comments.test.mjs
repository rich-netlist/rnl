import assert from "node:assert/strict";
import { existsSync, promises as fs } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { test } from "node:test";
import { loadCore } from "../../../../bindings/runtime-wasm/js/core.js";
import { Watcher } from "../../src/changes.mjs";
import { Host } from "../../src/host.mjs";
import { pagePath } from "../../src/paths.mjs";
import { MAX_FILE, Roots } from "../../src/roots.mjs";

const netlist = "* top\nR1 a 0 1k\n.end\n";
const comment = (include) => `* comments\n.include "${include}"\n`;
const wasm = new URL("../../dist/page/core/rnl_runtime_wasm.wasm", import.meta.url);

async function fixture(t, options) {
  const work = await fs.realpath(await fs.mkdtemp(path.join(tmpdir(), "rnl-vscode-comments-")));
  t.after(() => fs.rm(work, { recursive: true, force: true }));
  const dir = path.join(work, "project");
  await fs.mkdir(dir);
  const file = (name) => path.join(dir, name);
  const initial = file("top.sp");
  await fs.writeFile(initial, netlist);
  const roots = new Roots();
  await roots.allow(dir);
  const watcher = options?.watcher ?? new Watcher();
  t.after(() => watcher.dispose());
  let runtime;
  const host = new Host({ roots, watcher, ...options, core: () => runtime ??= fs.readFile(wasm).then(loadCore) });
  const post = (route, body) => host.api(`api/${route}`, "POST", body);
  const get = (route, query) => host.api(`api/${route}?${new URLSearchParams(query)}`, "GET");
  return { work, dir, file, initial, host, post, get };
}

test("comment names are visible, authorized and bounded, and confirmation checks the include", async (t) => {
  const { work, dir, file, initial, post, get } = await fixture(t);
  const matching = "top.sp.COMMENT.RNL";
  const other = "top.sp.other.comment.rnl";
  const oversized = "top.sp.large.comment.rnl";
  await fs.writeFile(file(matching), comment("./top.sp"));
  await fs.writeFile(file(other), comment("other.sp"));
  await fs.writeFile(file("other.sp"), netlist);
  await fs.writeFile(file(".hidden.comment.rnl"), comment("top.sp"));
  await fs.mkdir(file("folder.comment.rnl"));
  await fs.writeFile(file(oversized), "");
  await fs.truncate(file(oversized), MAX_FILE + 1);
  const listed = await get("comment-names", { dir: pagePath(dir) });
  assert.deepEqual(listed, { names: [matching, other], caseless: ["win32", "darwin"].includes(process.platform) });
  await assert.rejects(get("comment-names", { dir: pagePath(work) }), /folder .* already read/);
  const confirm = (name) => post("comment-file", { candidate: pagePath(file(name)), source: pagePath(initial), format: "spice" });
  assert.deepEqual(await confirm(oversized), { confirmed: false });
  assert.deepEqual(await confirm("absent.comment.rnl"), { confirmed: false });
  if (!existsSync(wasm)) {
    t.diagnostic("build the VS Code page first to check include confirmation with the core");
    return;
  }
  assert.deepEqual(await confirm(matching), { confirmed: true });
  assert.deepEqual(await confirm(other), { confirmed: false });
  await fs.mkdir(file("nested"));
  await fs.writeFile(file("nested/top.sp"), netlist);
  await fs.writeFile(file(other), comment("nested/top.sp"));
  assert.deepEqual(await confirm(other), { confirmed: false });
});

test("creating a comment file requires a visible name and an allowed folder, and never clobbers", async (t) => {
  const { work, file, post } = await fixture(t);
  const text = comment("top.sp");
  const create = (at, value = text) => post("create", { path: pagePath(at), text: value });
  const sidecar = file("top.sp.COMMENT.RNL");
  assert.deepEqual(await create(sidecar), { path: pagePath(sidecar) });
  await assert.rejects(create(sidecar, "clobber"), { code: "EEXIST" });
  await assert.rejects(create(file("not-a-comment.sp")), /ending in \.comment\.rnl/);
  await assert.rejects(create(file(".hidden.comment.rnl")), /visible name/);
  await assert.rejects(create(path.join(work, "outside.comment.rnl")), /folder .* already read/);
  await assert.rejects(create(file("invalid.comment.rnl"), {}), /comment text/);
  assert.equal(await fs.readFile(sidecar, "utf8"), text);
});

test("comment folder links stay within the viewer's existing grants", async (t) => {
  const { work, dir, file, host, post, get } = await fixture(t);
  const outside = path.join(work, "outside");
  await fs.mkdir(outside);
  await fs.symlink(outside, file("denied"), "junction");
  await fs.symlink(dir, file("alias"), "junction");
  assert.equal((await host.file(pagePath(file("alias/top.sp")))).path, pagePath(file("top.sp")));
  await assert.rejects(get("comment-names", { dir: pagePath(file("denied")) }), /not in a folder the viewer may read/);
  await assert.rejects(post("create", { path: pagePath(file("denied/top.sp.comment.rnl")), text: comment("top.sp") }), /not in a folder/);
  assert.deepEqual(await fs.readdir(outside), []);
});

test("a read-only comment target offers a new copy without granting overwrite", async (t) => {
  let selected;
  const { file, initial, host, post } = await fixture(t, { choose: async () => selected });
  assert.equal((await host.file(pagePath(initial))).path, pagePath(initial));
  const edit = { path: "top.sp", name: "top.sp", read: netlist, text: "* changed\n", copy_if_read_only: true };
  const mode = (await fs.stat(initial)).mode;
  await fs.chmod(initial, 0o444);
  try {
    assert.deepEqual(await host.save(pagePath(initial), [edit]), { written: [], changed: [], readOnly: true });
    assert.deepEqual(await host.save(pagePath(initial), [{ ...edit, read: "* old\n" }]), { written: [], changed: ["top.sp"] });
    assert.equal(await fs.readFile(initial, "utf8"), netlist);
  } finally {
    await fs.chmod(initial, mode);
  }
  selected = file("top-copy.sp");
  const body = { source: "/clipboard.sp", to: pagePath(selected), text: edit.text, encoding: "utf8", newOnly: true };
  await host.select({ dialog: "save", purpose: "comment-copy" });
  await fs.writeFile(selected, "* already there\n");
  await assert.rejects(post("save-as", { ...body, newOnly: false, overwrite: true }), /choose the destination/);
  assert.deepEqual(await post("save-as", { ...body, overwrite: true }), { exists: pagePath(selected) });
  assert.equal(await fs.readFile(selected, "utf8"), "* already there\n");
  await fs.unlink(selected);
  assert.deepEqual(await post("save-as", body), { path: pagePath(selected) });
  assert.equal(await fs.readFile(selected, "utf8"), edit.text);
});

test("a comment folder reports changes independently of watched files and can be registered again", async (t) => {
  let notify;
  let disposed = 0;
  const watcher = new Watcher((_dir, changed) => {
    notify = changed;
    return { dispose: () => disposed++ };
  });
  const { work, dir, file, initial, host, post, get } = await fixture(t, { watcher });
  const page = "test-page";
  const watch = (folder) => post("watch-folders", { page, folder: folder && pagePath(folder) });
  const changes = (since, forPage = page) => get("changes", { since, page: forPage });
  await host.file(pagePath(initial));
  await assert.rejects(watch(work), /folder .* already read/);
  await watch(dir);
  const { version } = await changes(0);
  assert.equal((await changes(version)).watchingCommentFolder, true);
  assert.equal((await changes(version, "another-page")).watchingCommentFolder, false);
  const sidecar = file("top.sp.comment.rnl");
  await fs.writeFile(sidecar, comment("top.sp"));
  notify(sidecar);
  const seen = await changes(version);
  assert.deepEqual(seen, { version: version + 1, changed: [], commentFilesChanged: true, watchingCommentFolder: true });
  assert.equal((await changes(seen.version)).commentFilesChanged, false);

  const moved = path.join(work, "moved");
  await fs.rename(dir, moved);
  notify(dir);
  const missing = await changes(seen.version);
  assert.deepEqual(missing.changed, [pagePath(initial)]);
  assert.equal(missing.watchingCommentFolder, false);
  assert.equal(disposed, 1);
  await fs.rename(moved, dir);
  await watch(dir);
  assert.equal((await changes(missing.version)).watchingCommentFolder, true);
  await watch(null);
  assert.equal(disposed, 2);
});
