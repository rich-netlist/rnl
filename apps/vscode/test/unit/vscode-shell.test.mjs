import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import * as edits from "../../../viewer-ui/edits.js";
import { setDoc } from "../../../viewer-ui/state.js";
import { ViewerDocument } from "../../src/document.mjs";
import { AgentPage } from "../../src/agent-page.mjs";
import { SavePreparation } from "../../src/save-preparation.mjs";
import { Host } from "../../src/host.mjs";
import { pagePath } from "../../src/paths.mjs";
import { Roots } from "../../src/roots.mjs";
import { Watcher } from "../../src/changes.mjs";

async function loadShell(t, name, modules, postMessage) {
  const url = new URL(`../../../viewer-ui/shells/vscode.js?${name}`, import.meta.url).href;
  const sources = {
    "./machine.js": 'export async function machineShell({ api }) { return { fileChanges: () => api("api/changes") }; }',
    "./web.js": "export const useHostDrop = () => {};",
    "../dialog.js": "export const modal = () => false;",
    ...modules,
  };
  const hooks = registerHooks({
    resolve(specifier, context, next) {
      if (context.parentURL === url && Object.hasOwn(sources, specifier)) {
        return { url: "data:text/javascript," + encodeURIComponent(sources[specifier]), shortCircuit: true };
      }
      return next(specifier, context);
    },
  });
  t.after(() => {
    hooks.deregister();
    delete globalThis.acquireVsCodeApi;
    delete globalThis.window;
    delete globalThis.document;
  });
  globalThis.window = new EventTarget();
  globalThis.document = new EventTarget();
  globalThis.acquireVsCodeApi = () => ({ postMessage });
  return (await import(url)).default;
}

function reply(id, documentUpdates, documentIdle) {
  queueMicrotask(() => window.dispatchEvent(new MessageEvent("message", {
    data: { rnl: 1, id, value: { documentUpdates, documentIdle } },
  })));
}

async function saveBridge(t, id, include = false) {
  const work = realpathSync.native(mkdtempSync(join(tmpdir(), "rnl-save-ack-")));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  const initial = join(work, "same.sp");
  const copy = join(work, "copy.sp");
  const entry = pagePath(initial);
  const original = "* B1\r\n.end\r\n";
  const saved = "* B2\r\n.end\r\n";
  writeFileSync(initial, original);
  const watcher = new Watcher();
  t.after(() => watcher.dispose());
  const host = new Host({ initial, roots: new Roots(), watcher });
  await host.prepareInitial();
  assert.ok((await host.file(entry)).bytes);
  const doc = new ViewerDocument(null, () => {}, () => {});
  doc.host = host;
  const name = "same.sp";
  const files = [{ path: name, name, text: original }];
  if (include) {
    const part = join(work, "part.inc");
    writeFileSync(part, "* C1\n");
    assert.ok((await host.file(pagePath(part))).bytes);
    files.push({ path: "part.inc", name: "part.inc", text: "* C1\n" });
  }
  edits.resetBuffers({ files });

  // Keep the actual page bridge and host, but choose precisely when the page polls for saves.
  let lastEdits;
  const delivery = {};
  const shell = await loadShell(t, id, {
    "../open.js": "export const isLoading = () => false;",
    "../editor.js": `
      export const savedFromHost = (...args) => globalThis.receiveSave(...args);
      export const prepareSaveFromHost = (...args) => globalThis.prepareFiles(...args);
    `,
  }, (message) => {
    if (delivery.page?.receive(message) || delivery.saves?.receive(message)) return;
    if (message.kind === "edits") {
      lastEdits = structuredClone(message);
      return doc.sync(lastEdits);
    }
    reply(message.id, delivery.batch ?? doc.updates(message.documentVersion), doc.idle);
  });
  t.after(() => {
    edits.resetBuffers(null);
    delete globalThis.receiveSave;
    delete globalThis.prepareFiles;
  });
  const sync = () => shell.syncEdits(entry, edits.dirty());
  const type = (text) => {
    edits.setText(name, text);
    sync();
  };
  globalThis.receiveSave = (source, files) => {
    assert.equal(source, entry);
    edits.markSaved(files, true);
    sync();
  };
  sync();
  return { work, initial, copy, entry, original, saved, host, doc, name, shell, sync, type, delivery, last: () => lastEdits };
}

function prepareThroughPage(t, { shell, doc, delivery }, prepare) {
  globalThis.prepareFiles = prepare;
  delivery.page = new AgentPage({ postMessage(message) {
    if (delivery.hold && message.kind === "prepare-save") {
      delivery.hold.resolve(message);
      return true;
    }
    window.dispatchEvent(new MessageEvent("message", { data: structuredClone(message) }));
    return true;
  } });
  t.after(() => delivery.page.dispose());
  delivery.saves = new SavePreparation(delivery.page, (text) => text);
  doc.prepareSave = delivery.saves.prepare.bind(delivery.saves);
  shell.onAgentControl(() => {});
}

for (const saveAs of [false, true]) {
  test(`native ${saveAs ? "Save As" : "Save"} rejects dependency edits between posting and receiving preparation`, async (t) => {
    const bridge = await saveBridge(t, "delayed-" + saveAs, true);
    const { initial, work, copy, original, saved, doc, delivery, type, sync, name } = bridge;
    const part = join(work, "part.inc");
    const later = "* later\n";
    const calls = [];
    prepareThroughPage(t, bridge, (_entry, files) => {
      calls.push(edits.fileText("part.inc"));
      return files;
    });
    type(saved);
    const save = () => saveAs ? doc.saveAs(copy) : doc.save();
    t.after(() => setDoc(null));
    for (const action of ["input", "undo", "apply", "rebuild"]) {
      delivery.hold = Promise.withResolvers();
      const writing = save();
      const message = await delivery.hold.promise;
      assert.deepEqual(message.files.map(f => f.path), [name]);
      if (action === "rebuild") setDoc({}); // Same entry and dirty text, new dependency reading.
      else edits.setText("part.inc", later);
      sync();
      if (action === "apply") edits.adoptBuffers({ files: [{ path: "part.inc", text: later }] });
      if (action === "undo") {
        edits.setText("part.inc", "* C1\n");
        sync();
      }
      window.dispatchEvent(new MessageEvent("message", { data: structuredClone(message) }));
      await assert.rejects(writing, /try saving again/);
      assert.deepEqual(calls, []);
      assert.equal(doc.version, 0);
      assert.equal(readFileSync(initial, "utf8"), original);
      assert.equal(readFileSync(part, "utf8"), "* C1\n");
      assert.throws(() => readFileSync(copy), { code: "ENOENT" });
      assert.deepEqual(doc.snapshot.files, edits.dirty());
      assert.equal(edits.fileText(name), saved);
      assert.equal(edits.fileText("part.inc"), action === "input" || action === "apply" ? later : "* C1\n");
      edits.setText("part.inc", "* C1\n");
      sync();
    }
    delivery.hold = null;
    await save();
    assert.deepEqual(calls, ["* C1\n"]);
    assert.equal(readFileSync(saveAs ? copy : initial, "utf8"), saved);
  });
}

test("native saves prepare only at write time and acknowledge the exact input and output", async (t) => {
  const bridge = await saveBridge(t, "prepare", true);
  const { initial, work, copy, entry, original, saved, doc, shell, sync, type, name } = bridge;
  const written = "* dependency\r\n" + saved;
  const calls = [];
  prepareThroughPage(t, bridge, async (source, files, { saveAs }) => {
    calls.push({ source, files, saveAs });
    return files.map((file) => file.path === name ? { ...file, before: file.text, text: written } : file);
  });
  await doc.save();
  assert.equal(calls.length, 0);
  edits.setText("part.inc", "* C2\n");
  sync();
  await doc.save();
  assert.equal(readFileSync(join(work, "part.inc"), "utf8"), "* C2\n");
  assert.equal(readFileSync(initial, "utf8"), original);
  await shell.fileChanges(0);
  type(saved);
  assert.equal(calls.length, 1);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), written);
  assert.equal(readFileSync(initial, "utf8"), original);
  assert.equal(doc.snapshot.files[0].text, saved);
  assert.equal(doc.version, 1);
  await doc.save();
  assert.equal(readFileSync(initial, "utf8"), written);
  assert.deepEqual(calls.map((call) => call.saveAs), [false, true, false]);
  assert.ok(calls.every((call) => call.source === entry));
  assert.deepEqual(doc.snapshot.files, []);
  doc.sync({ entry, files: calls[2].files, version: 1 });
  assert.deepEqual(doc.snapshot.files, [], "the original draft is not a new change");
  const [update] = doc.updates(1);
  assert.deepEqual(update.saved, [{ ...calls[2].files[0], before: saved, text: written }]);
  type("* later\n");
  await shell.fileChanges(0);
  assert.equal(doc.snapshot.files[0].read, written.replaceAll("\r\n", "\n"));
  assert.equal(edits.textOf(name), "* later\n");
});

test("a rejected, stale or misdirected preparation cannot write or acknowledge a save", async (t) => {
  const bridge = await saveBridge(t, "refuse");
  const { initial, original, doc, type, saved, delivery } = bridge;
  type(saved);
  prepareThroughPage(t, bridge, async () => { throw new Error("cannot prepare"); });
  await assert.rejects(doc.save(), /cannot prepare/);
  globalThis.prepareFiles = (_entry, files) => [{ ...files[0], path: "elsewhere.sp" }];
  await assert.rejects(doc.save(), /could not prepare/);
  globalThis.prepareFiles = (_entry, files) => [{ ...files[0], read: "wrong" }];
  await assert.rejects(doc.save(), /could not prepare/);
  globalThis.prepareFiles = (_entry, files) => [{ ...files[0], before: "* not this draft", text: "* bad" }];
  await assert.rejects(doc.save(), /could not prepare/);
  globalThis.prepareFiles = () => new Promise(() => {});
  let cancel;
  const pending = doc.save(null, { onCancellationRequested(fn) { cancel = fn; } });
  cancel();
  await assert.rejects(pending, /cancelled/);
  const writing = doc.save();
  delivery.page.dispose();
  await assert.rejects(writing, /could not prepare/);
  assert.equal(readFileSync(initial, "utf8"), original);
  assert.equal(doc.version, 0);
  assert.equal(doc.snapshot.files[0].text, saved);
});

test("a prepared header does not replace the conflict baseline or a later draft", async (t) => {
  const bridge = await saveBridge(t, "prepare-conflict");
  const { initial, original, doc, type, saved } = bridge;
  const started = Promise.withResolvers(), release = Promise.withResolvers();
  prepareThroughPage(t, bridge, async (_entry, [file]) => {
    started.resolve();
    await release.promise;
    return [{ ...file, before: file.text, text: "* dependency\r\n" + file.text }];
  });
  type(saved);
  const writing = doc.save(() => false);
  await started.promise;
  type("* later\n");
  writeFileSync(initial, "* external\n");
  release.resolve();
  await assert.rejects(writing, /cancelled/);
  assert.equal(readFileSync(initial, "utf8"), "* external\n");
  assert.equal(doc.snapshot.files[0].text, "* later\r\n");
  assert.equal(doc.snapshot.files[0].read, original.replaceAll("\r\n", "\n"));
  assert.equal(doc.version, 0);
});

test("a prepared header acknowledged before the next save does not drop a visible undo", async (t) => {
  const bridge = await saveBridge(t, "prepared-undo");
  const { doc, initial, copy, name, shell, type, delivery, saved } = bridge;
  const prefix = "* dependency\r\n";
  prepareThroughPage(t, bridge, async (_entry, files) => files.map((file) =>
    file.text.startsWith(prefix) ? file : { ...file, before: file.text, text: prefix + file.text }));
  const receive = globalThis.receiveSave;
  globalThis.receiveSave = (source, files) => {
    // Model the editor adopting a prepared write only if its draft is still current.
    for (const file of files) if (edits.fileText(file.path) === file.before) edits.setText(file.path, file.text);
    receive(source, files);
  };
  type(saved);
  await doc.save();
  delivery.batch = structuredClone(doc.updates(0));
  const later = "* later\r\n";
  type(later);
  await doc.save();
  type(saved);
  await shell.fileChanges(0);
  assert.equal(edits.fileText(name), prefix + saved);
  assert.equal(readFileSync(initial, "utf8"), prefix + later);
  assert.equal(doc.snapshot.files[0]?.text, prefix + saved);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), prefix + saved);
  await doc.save();
  delivery.batch = undefined;
  await shell.fileChanges(0);
  assert.equal(readFileSync(initial, "utf8"), prefix + saved);
  assert.deepEqual(doc.snapshot.files, []);
});

test("native Save As sees an undo before the page receives the save acknowledgement", async (t) => {
  const { work, initial, copy, entry, original, saved, host, doc, name, shell, type, last } = await saveBridge(t, "save");
  type(saved);
  type(original);
  assert.deepEqual(doc.snapshot.files, [], "an undo before saving is clean");
  await shell.fileChanges(0);
  shell.syncEdits(entry, [{ name: "part.inc", path: "part.inc", text: "* edit", read: "" }]);
  assert.deepEqual(last().restored, [], "an idle poll releases clean text");
  type(saved);
  await doc.save();
  assert.equal(readFileSync(initial, "utf8"), saved);
  type(original);
  assert.deepEqual(edits.dirty(), []);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), original);
  assert.equal(readFileSync(initial, "utf8"), saved);
  await shell.fileChanges(0);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), original);
  assert.equal(doc.snapshot.files[0].read, "* B2\n.end\n");

  const next = "* B3\r\n.end\r\n";
  type(next);
  const writing = doc.save();
  assert.equal(doc.idle, false);
  type(saved);
  await writing;
  assert.equal(readFileSync(initial, "utf8"), next);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), saved, "the undo arrived during the write");
  await doc.save();
  assert.equal(readFileSync(initial, "utf8"), saved);
  assert.deepEqual(doc.snapshot.files, []);
  await shell.fileChanges(0);
  assert.deepEqual(doc.snapshot.files, [], "both acknowledgements converged");

  type(next);
  await doc.save();
  type(saved);
  const external = "* external\r\n.end\r\n";
  writeFileSync(initial, external);
  await assert.rejects(doc.save(async (changed) => {
    assert.deepEqual(changed, [name]);
    return false;
  }), /cancelled/);
  assert.equal(readFileSync(initial, "utf8"), external);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), saved);
  await shell.fileChanges(0);
  assert.equal(doc.snapshot.files[0].read, "* B3\n.end\n");

  writeFileSync(initial, next);
  await doc.save();
  type(original);
  const second = doc.save();
  type(saved); // Matches the first write, but the second one will replace it.
  await second;
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), saved);
  assert.equal(readFileSync(initial, "utf8"), original);
  await shell.fileChanges(0);
  assert.equal(doc.snapshot.files[0].read, "* B1\n.end\n");

  await doc.save();
  type(original);
  const other = join(work, "other", name);
  mkdirSync(join(work, "other"));
  writeFileSync(other, "* another entry\n");
  await host.roots.allow(work);
  assert.ok((await host.file(pagePath(other))).bytes);
  shell.syncEdits(pagePath(other), []);
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), "* another entry\n");
  shell.syncEdits(null, [], { text: "* clipboard\n", editedIncludes: false });
  await doc.saveAs(copy);
  assert.equal(readFileSync(copy, "utf8"), "* clipboard\n");
  assert.deepEqual(doc.snapshot.files, []);
});

for (const first of ["entry", "include"]) {
  test(`Save As and Save keep an undo between acknowledgements (${first} saved first)`, async (t) => {
    const { work, initial, copy, saved, doc, shell, sync, type, delivery } =
      await saveBridge(t, first, first === "include");
    if (first === "include") {
      edits.setText("part.inc", "* C2\n");
      sync();
    } else type("* first\r\n.end\r\n");
    await doc.save();
    const early = structuredClone(doc.updates(0));
    const undo = readFileSync(initial, "utf8");
    type(saved);
    await doc.save();
    type(undo);
    await doc.saveAs(copy);
    assert.equal(readFileSync(copy, "utf8"), undo);

    delivery.batch = early;
    await shell.fileChanges(0);
    assert.deepEqual(edits.dirty(), []);
    await doc.saveAs(copy);
    const copied = readFileSync(copy, "utf8");
    assert.equal(readFileSync(initial, "utf8"), saved);
    await doc.save();
    assert.deepEqual([copied, readFileSync(initial, "utf8")], [undo, undo]);
    if (first === "include") assert.equal(readFileSync(join(work, "part.inc"), "utf8"), "* C2\n");

    const late = doc.updates(1).slice(0, 1);
    delivery.batch = late;
    await shell.fileChanges(0);
    await doc.saveAs(copy);
    assert.equal(readFileSync(copy, "utf8"), undo);
    delivery.batch = undefined;
    await shell.fileChanges(0);
    assert.deepEqual(edits.dirty(), []);
    assert.deepEqual(doc.snapshot.files, []);
    type("* next\r\n.end\r\n");
    const draft = structuredClone(edits.dirty());
    delivery.batch = late;
    await shell.fileChanges(0);
    assert.deepEqual(edits.dirty(), draft);
    await doc.save();
    assert.equal(readFileSync(initial, "utf8"), draft[0].text);
  });
}

test("revert stays pending if the page becomes busy while loading its handlers", { timeout: 5000 }, async (t) => {
  const mock = {
    loading: false, reverts: 0, imported: Promise.withResolvers(), release: Promise.withResolvers(), versions: [],
  };
  globalThis.revertTest = mock;
  t.after(() => { delete globalThis.revertTest; });
  const shell = await loadShell(t, "revert", {
    "../open.js": "export const isLoading = () => globalThis.revertTest.loading;",
    "../editor.js": `
      const mock = globalThis.revertTest;
      mock.imported.resolve();
      await mock.release.promise;
      export async function revertFromHost() { mock.reverts++; }
    `,
  }, ({ id, documentVersion }) => {
    mock.versions.push(documentVersion);
    reply(id, documentVersion === 0 ? [{ version: 1, revert: true }] : []);
  });
  const first = shell.fileChanges(0);
  await mock.imported.promise;
  mock.loading = true;
  mock.release.resolve();
  await first;
  assert.equal(mock.reverts, 0);

  mock.loading = false;
  await shell.fileChanges(0);
  await shell.fileChanges(0);
  assert.equal(mock.reverts, 1);
  assert.deepEqual(mock.versions, [0, 0, 1]);
});
