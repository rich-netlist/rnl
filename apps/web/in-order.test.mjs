// inOrder (apps/viewer-ui/in-order.js): calls to a shell take effect in the order the page made them, the
// last of each key, though the shell answers them in another order.
import assert from "node:assert/strict";
import { test } from "node:test";
import { inOrder } from "../viewer-ui/in-order.js";

/** A shell that answers each call when the test lets it, and records what took effect, in that order. */
function shell() {
  const applied = [], pending = [];
  const send = (args) => new Promise((resolve, reject) => pending.push({ args, done: () => { applied.push(args); resolve(); }, fail: reject }));
  return { applied, pending, send };
}
const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

test("a state set twice in a task ends as the last one, though the first is answered after it would have been", async () => {
  const { applied, pending, send } = shell();
  const set = inOrder(send);
  // the side panel comes back with the Netlist pane unchecked, then the pane chosen checks it
  set("check:panel-netlist", ["panel-netlist", false]);
  set("enabled:panel-hide", ["panel-hide", true]);
  set("check:panel-netlist", ["panel-netlist", true]);
  // only the first is sent until it is answered
  assert.equal(pending.length, 1);
  assert.deepEqual(pending[0].args, ["panel-netlist", false]);
  pending[0].done();
  await settle();
  assert.equal(pending.length, 2);
  pending[1].done();
  await settle();
  assert.equal(pending.length, 3);
  pending[2].done();
  await settle();
  assert.deepEqual(applied, [["panel-netlist", false], ["panel-hide", true], ["panel-netlist", true]]);
});

test("a state still waiting is replaced by a later one of its key, and a failed call does not stop the others", async () => {
  const { applied, pending, send } = shell();
  const set = inOrder(send);
  set("a", 1);
  set("b", 1);
  set("b", 2);
  set("b", 3);
  pending[0].fail(new Error("the app is closing"));
  await settle();
  pending[1].done();
  await settle();
  assert.equal(pending.length, 2, "b was sent once, with its last state");
  assert.deepEqual(applied, [3]);
  // and calls made after the queue ran empty are sent at once
  set("a", 4);
  assert.equal(pending.length, 3);
  pending[2].done();
  await settle();
  assert.deepEqual(applied, [3, 4]);
});
