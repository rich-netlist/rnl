import assert from "node:assert/strict";
import { setTimeout } from "node:timers/promises";
import { test } from "node:test";
import { ViewerDocument } from "../../src/document.mjs";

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

test("memory and built-in edits cannot enter the native save snapshot", async () => {
  const document = new ViewerDocument(null, () => assert.fail("a transient edit marked the tab dirty"), () => {});
  document.host = { save: () => assert.fail("native Save tried to write a transient edit") };
  document.sync({ entry: null, files: [edit], version: 0 });
  document.sync({ entry: "<bundled>/unit.rnl", files: [edit], version: 0 });
  document.sync({ entry, files: [{ ...edit, path: "<bundled>/unit.rnl" }], version: 0 });
  assert.deepEqual(document.snapshot.files, []);
  await document.save();
});
