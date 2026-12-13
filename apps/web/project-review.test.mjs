import assert from "node:assert/strict";
import { test } from "node:test";
import { projectSelection } from "../viewer-ui/project-review.js";

function project() {
  const entries = [
    { name: "top.sp", requires: ["common.inc"] },
    { name: "common.inc" },
    { name: "shown.inc" },
    { name: "PATH/1-models/p.rnl", required: true },
    { name: "PATH/2-other/q.rnl" },
    { name: "amp.sp", member: "amp (2).sp", requires: ["common.inc"] },
    { name: "amp.sp.comment.rnl", requires: ["amp.sp"] },
  ];
  return {
    entries, entry: "top.sp", file: "shown.inc", level: "cell",
    pool: entries.map(e => e.name).reverse(),
    formats: { "amp.sp": "spice", "shown.inc": "spectre" },
    paths: [{ path: "PATH/1-models" }, { path: "PATH/2-other" }],
  };
}

test("project selection protects the entry, viewed file and dependencies and preserves pool order", () => {
  const contents = project();
  const s = projectSelection(contents);
  assert.deepEqual(s.snapshot(), contents);
  s.choose(contents.pool, false);
  const output = s.snapshot();
  assert.deepEqual(output.pool, ["PATH/1-models/p.rnl", "shown.inc", "common.inc", "top.sp"]);
  assert.deepEqual(output.entries, contents.entries.slice(0, 4));
  assert.deepEqual(output.formats, { "shown.inc": "spectre" });
  assert.deepEqual(output.paths, [contents.paths[0]]);
  assert.equal(output.level, "cell");
  assert.equal(output.file, "shown.inc");
  assert.deepEqual(contents, project());
  assert.deepEqual(projectSelection(contents).snapshot(), contents);
});

test("an optional comment file needs its netlist, but the netlist can be shared alone", () => {
  const contents = project();
  const s = projectSelection(contents);
  const sidecar = "amp.sp.comment.rnl";
  s.choose([sidecar], false);
  assert.ok(s.selected.has("amp.sp"));
  s.choose([sidecar], true);
  s.choose(["amp.sp"], false);
  assert.ok(!s.selected.has(sidecar));
  s.choose([sidecar], true);
  assert.deepEqual(s.snapshot(), contents);
  assert.equal(s.snapshot().entries[5].member, "amp (2).sp");
});

test("optional dependencies propagate transitively even when the graph has a cycle", () => {
  const contents = project();
  contents.entries[4].requires = ["amp.sp.comment.rnl"];
  contents.entries[5].requires.push(contents.entries[4].name);
  const s = projectSelection(contents);
  s.choose(["amp.sp"], false);
  assert.equal(s.selected.size, 4);
  s.choose(["amp.sp"], true);
  assert.deepEqual(s.snapshot(), contents);
});

test("a missing entry or dependency stops export before opening the picker", () => {
  const contents = project();
  assert.throws(() => projectSelection({ ...contents, entry: "absent.sp" }), /absent\.sp/);
  contents.entries[5].requires.push("missing.inc");
  assert.throws(() => projectSelection(contents), /missing\.inc/);
  const s = projectSelection(project());
  s.selected.delete("amp.sp");
  assert.throws(() => s.snapshot(), /amp\.sp/);
});
