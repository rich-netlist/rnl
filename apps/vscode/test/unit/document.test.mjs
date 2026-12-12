import assert from "node:assert/strict";
import path from "node:path";
import { setTimeout } from "node:timers/promises";
import { test } from "node:test";
import { ViewerDocument } from "../../src/document.mjs";
import { pagePath } from "../../src/paths.mjs";

const entry = "/work/top.sp";
const edit = { path: entry, name: "top.sp", text: "* edit\r\n", read: "* original\n" };

test("a save ending clean does not re-dirty the tab after an overlapping sync", async () => {
  let dirtyNotices = 0;
  const document = new ViewerDocument(null, () => { dirtyNotices++; }, () => {});
  const write = Promise.withResolvers();
  document.host = { save: () => write.promise };
  document.sync({ entry, files: [edit], version: 0 });
  const saved = document.save();
  document.sync({ entry, files: [{ ...edit }], version: 0 });
  const before = dirtyNotices;
  write.resolve({ changed: [] });
  await saved;
  await setTimeout(0);
  assert.deepEqual(document.snapshot.files, []);
  assert.equal(document.updates(0).length, 1, "the page still needs the save acknowledgement");
  assert.equal(dirtyNotices, before);
});

test("a save with newer edits keeps them dirty against the saved disk text", async () => {
  let dirtyNotices = 0;
  const document = new ViewerDocument(null, () => { dirtyNotices++; }, () => {});
  const write = Promise.withResolvers();
  document.host = { save: () => write.promise };
  document.sync({ entry, files: [edit], version: 0 });
  const saved = document.save();
  const later = { ...edit, text: "* later\n" };
  document.sync({ entry, files: [later], version: 0 });
  const before = dirtyNotices;
  write.resolve({ changed: [] });
  await saved;
  await setTimeout(0);
  assert.deepEqual(document.snapshot.files, [{ ...later, read: "* edit\n" }]);
  assert.equal(dirtyNotices, before + 1);
});

test("edits and a new entry before the save acknowledgement reach native Save and Save As", async () => {
  const document = new ViewerDocument(null, () => {}, () => {});
  const writes = [];
  document.host = {
    save: async (_entry, files) => { writes.push(files); return { changed: [] }; },
    saveAs: async (body) => writes.push(body),
  };
  document.sync({ entry, files: [edit], version: 0 });
  await document.save();
  const later = { ...edit, text: "* third\n" };
  document.sync({ entry, files: [later], version: 0 });
  await document.save();
  assert.deepEqual(writes[1], [{ ...later, read: "* edit\n" }]);
  document.sync({ entry, files: [later], version: 0 });
  assert.deepEqual(document.snapshot.files, []);
  document.sync({ entry, files: [edit], version: 0 });
  assert.deepEqual(document.snapshot.files, [{ ...edit, read: later.text }]);
  const other = pagePath(path.resolve("other.sp"));
  document.sync({ entry: other, files: [], version: 0 });
  await document.saveAs(path.resolve("other-copy.sp"));
  assert.equal(writes[2].source, other);
  document.sync({ entry: other, files: [], version: 2 });
  document.sync({ entry, files: [edit], version: 0 });
  assert.equal(document.snapshot.entry, other);
  document.revert();
  document.sync({ entry, files: [edit], version: 2 });
  assert.deepEqual(document.snapshot.files, []);
});

test("memory and built-in edits cannot enter the native save snapshot", async () => {
  const document = new ViewerDocument(null, () => assert.fail("a transient edit marked the tab dirty"), () => {});
  document.host = { save: () => assert.fail("native Save tried to write a transient edit") };
  document.sync({ entry: null, files: [edit], version: 0 });
  document.sync({ entry: "<bundled>/unit.rnl", files: [edit], version: 0 });
  document.sync({ entry, files: [{ ...edit, path: "<bundled>/unit.rnl" }], version: 0 });
  assert.deepEqual(document.snapshot.files, []);
  await document.save();
});

test("a copy-only snapshot saves its own text to a new file without dirtying the native tab", async () => {
  const initial = path.resolve("initial.sp");
  const to = path.resolve("copy.sp");
  const calls = [];
  const document = new ViewerDocument(null, () => assert.fail("a copy-only edit marked the tab dirty"), () => {});
  document.host = {
    initial,
    save: () => assert.fail("native Save tried to write a copy-only edit"),
    saveAs: async (body, destination) => calls.push({ ...body, destination }),
  };
  const readOnly = pagePath(path.resolve("read-only.sp"));
  for (const [entry, text] of [[null, "* clipboard\n"], [null, "* edited clipboard\n"], [readOnly, "* edited read-only\r\n"]]) {
    document.sync({ entry, files: [], copy: { text, editedIncludes: false }, version: 0 });
    await document.save();
    await document.saveAs(to);
    assert.deepEqual(calls.pop(), { source: entry, text, overwrite: true, destination: to });
  }
  await assert.rejects(document.saveAs(path.resolve("read-only.sp")), /Use Save/);

  document.sync({ entry: null, files: [], copy: { text: "* clipboard\n", editedIncludes: true }, version: 0 });
  await assert.rejects(document.saveAs(to), /Save the changes to included files/);
  document.sync({ entry: null, files: [], copy: { text: null, editedIncludes: false }, version: 0 });
  await assert.rejects(document.saveAs(to), /No netlist is available/);
  assert.deepEqual(calls, []);

  document.sync({ entry: pagePath(initial), files: [], version: 0 });
  await document.saveAs(to);
  assert.deepEqual(calls.pop(), { source: pagePath(initial), text: undefined, overwrite: true, destination: to });
});

test("native Save As keeps ordinary disk edits and checks for edited includes", async () => {
  const initial = path.resolve("initial.sp");
  const entry = pagePath(initial);
  const to = path.resolve("copy.sp");
  const calls = [];
  const document = new ViewerDocument(null, () => {}, () => {});
  document.host = { initial, saveAs: async (body, destination) => calls.push({ ...body, destination }) };
  const main = { ...edit, path: "initial.sp" };
  const include = { ...edit, path: "model.inc", name: "model.inc" };
  document.sync({ entry, files: [main, include], version: 0 });
  await assert.rejects(document.saveAs(to), /Save the changes to included files/);
  assert.deepEqual(calls, []);

  document.sync({ entry, files: [main], version: 0 });
  await document.saveAs(to);
  assert.deepEqual(calls, [{ source: entry, text: main.text, overwrite: true, destination: to }]);
});
