import assert from "node:assert/strict";
import { test } from "node:test";
import * as edits from "../viewer-ui/edits.js";
import { solutionOf } from "../viewer-ui/solve-preview.js";

const header = '* @RNL(type="header") { @VERSION("0.4") }';
const head = '* @RNL(type="generated") {';
const original = ["* top", header, "R1 a 0 1k", head, "* #R1 @PLACE(1, 1)", "* }", ".end", ""].join("\r\n");
const solved = original.replace("(1, 1)", "(3, 4)");
const file = (path, text) => ({ path, name: path.split("/").pop(), text, records: [[2, 3, 2, 42], [4, 3, 6, 3]] });
const doc = (...files) => ({ path: "D:/net/top.sp", files });

test("only changed record lines in the exact written file are decorated, even when names coincide", () => {
  const top = file("top.sp", original);
  const other = file("sub/top.sp", original);
  edits.resetBuffers(doc(top, other));
  const inputs = edits.solveInputs();
  const preview = doc(top, file(other.path, solved));
  const result = solutionOf(preview, inputs, { "d:\\net\\sub\\top.sp": solved }, ["top.sp"]);
  assert.equal(result.complete, true);
  assert.deepEqual([...result.lines.keys()], [other.path]);
  assert.deepEqual([...result.lines.get(other.path)], [5]);
  assert.equal(solutionOf(preview, inputs, undefined, ["top.sp"]).complete, false);
  assert.equal(solutionOf(preview, inputs, { "D:/net/sub/top.sp": original }, ["top.sp"]).complete, false);
  assert.equal(solutionOf(preview, inputs, { "D:/net/top.sp": original }, ["top.sp"]).output.size, 0);
  assert.deepEqual(edits.dirtyPaths(), []);
});

test("an incomplete rebuild or later typing prevents the entire solution from being applied", () => {
  const a = file("top.sp", original), b = file("child.inc", original);
  edits.resetBuffers(doc(a, b));
  const inputs = edits.solveInputs();
  const output = new Map([[a.path, solved], [b.path, solved]]);
  const first = file(a.path, solved);
  assert.equal(edits.acceptSolution(inputs, output, { ...doc(first, file(b.path, solved)), failed: "incomplete" }), false);
  assert.equal(edits.acceptSolution(inputs, output, doc(first, b)), false);
  assert.deepEqual(edits.dirtyPaths(), []);
  edits.setText(b.path, "pending");
  assert.equal(edits.acceptSolution(inputs, output, doc(first, file(b.path, solved))), false);
  assert.equal(edits.fileText(a.path), original);
  assert.equal(edits.fileText(b.path), "pending");
});

test("large replacements leave unchanged records between solved levels unmarked", () => {
  const old = "* title\n.subckt x a b\n.ends\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
  const added = Array.from({ length: 2100 }, (_, i) => "* line " + i).join("\n");
  const text = old.replace(".ends", added + "\n.ends").replace(".end\n", head + "\n* }\n.end\n");
  edits.resetBuffers(doc(file("top.sp", old)));
  const preview = { ...file("top.sp", text), records: [[3, 1, 2102, 4], [2104, 3, 2104, 26], [2105, 3, 2106, 3]] };
  const result = solutionOf(doc(preview), edits.solveInputs(), { "D:/net/top.sp": text }, ["top.sp"]);
  assert.equal(result.lines.get("top.sp").has(2104), false);
  assert.equal(result.lines.get("top.sp").size, 2102);
});

test("exact solver endings survive Apply, including an earlier edit and another file's pending draft", () => {
  const mixed = original.replaceAll("\r\n", "\n").replace("* top\n", "* top\r\n");
  const pending = file("other.inc", "original\n");
  edits.resetBuffers(doc(file("top.sp", mixed), pending));
  const draft = mixed.replace("1k", "2k");
  edits.setText("top.sp", draft);
  edits.adoptBuffers(doc(file("top.sp", draft), pending));
  edits.setText(pending.path, "pending\n");
  const result = draft.replace("(1, 1)\n", "(3, 4)\r\n");
  assert.equal(edits.acceptSolution(edits.solveInputs(), new Map([["top.sp", result]]), doc(file("top.sp", result), pending)), true);
  assert.equal(edits.fileText("top.sp"), result);
  assert.equal(edits.dirty()[0].read, mixed.replaceAll("\r\n", "\n"));
  assert.deepEqual(edits.changes(true), { "top.sp": result });
  assert.equal(edits.fileText(pending.path), "pending\n");
  assert.deepEqual(edits.unappliedPaths(), [pending.path]);
});
