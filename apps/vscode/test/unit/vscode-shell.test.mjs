import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { registerHooks } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import * as edits from "../../../viewer-ui/edits.js";
import { ViewerDocument } from "../../src/document.mjs";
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
    "../editor.js": "export const savedFromHost = (...args) => globalThis.receiveSave(...args);",
  }, (message) => {
    if (message.kind === "edits") {
      lastEdits = structuredClone(message);
      return doc.sync(lastEdits);
    }
    reply(message.id, delivery.batch ?? doc.updates(message.documentVersion), doc.idle);
  });
  t.after(() => {
    edits.resetBuffers(null);
    delete globalThis.receiveSave;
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
