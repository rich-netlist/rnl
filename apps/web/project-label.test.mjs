import assert from "node:assert/strict";
import { test } from "node:test";
import { prepareProjectFiles, resolveCommentTargets } from "../viewer-ui/library-files.js";

const subject = "/main.sp";
const other = "/main.sp.scs";
const side = other + ".comment.rnl";

for (const target of [subject, other]) {
  for (const order of [[other, subject], [subject, other]]) {
    test("unconfirmed review targets " + target + " with " + order[0] + " first", async () => {
      const files = new Map(order.map(path => [path, () => "* netlist\n"]));
      const bytes = new Blob(["\ufeff* Review\r\n.include \"" + target.slice(1) + "\"\r\n"]);
      let count = 0;
      files.set(side, () => ++count === 1 ? bytes : new Blob(["* later revision\n"]));
      const source = { path: subject, files };
      const snapshot = { items: [], chosenFormat: () => "spice" };
      await resolveCommentTargets({ snapshot, source, texts: new Map() }, async (path, text, format) => {
        assert.equal(path, side);
        assert.equal(format, "spice");
        assert.equal(text, await bytes.text());
        return [target];
      });
      const prepared = prepareProjectFiles(snapshot, source, null);
      const row = prepared.files.find(file => file.path === side);
      assert.deepEqual(row.requires, [target]);
      assert.equal(await row.read(), bytes);
      assert.equal(count, 1);
    });
  }
}

test("the sole name in the pool need not be the actual subject", async () => {
  const source = { path: other, files: new Map([[other, () => "* unrelated\n"], [side, () => '.include "main.sp"\n']]) };
  const snapshot = { items: [], chosenFormat: () => undefined };
  await resolveCommentTargets({ snapshot, source, texts: new Map() }, async () => [subject]);
  const prepared = prepareProjectFiles(snapshot, source, null);
  const row = prepared.files.find(file => file.path === side);
  assert.ok(row);
  assert.equal(row.requires, undefined);
});

test("a confirmed owner takes precedence over a namesake but cannot be replaced by a different reader", async () => {
  const read = () => new Blob(['.include "main.sp"\n']);
  const owner = { path: subject, files: new Map([[subject, () => "* A"], [side, read]]) };
  const source = { path: "/third.sp", files: new Map([["/third.sp", () => "* third"]]) };
  const row = { path: side, files: new Map([[side, read]]) };
  const otherSource = { path: other, files: new Map([[other, () => "* other"]]) };
  const item = source => ({ path: source.path, source, read: source.files.get(source.path) });
  const snapshot = { items: [item(otherSource), item(owner), { ...item(row), owner }] };
  await resolveCommentTargets({ snapshot, source, texts: new Map() }, () => assert.fail("already confirmed"));
  const find = () => prepareProjectFiles(snapshot, source, null).files.find(file => file.path === side);
  assert.deepEqual(find().requires, [subject]);
  snapshot.items[1] = item({ path: subject, files: new Map([[subject, () => "* B"]]) });
  assert.equal(find(), undefined);
});
