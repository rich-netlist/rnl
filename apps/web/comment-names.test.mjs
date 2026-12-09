// The names of comment files (apps/viewer-ui/comment-names.js): which files of a folder may be about a netlist, by
// their names alone, before what they include decides.
import { test } from "node:test";
import assert from "node:assert/strict";
import { MOST, candidates, commentName, isCommentFile, sourcesOf } from "../viewer-ui/comment-names.js";

test("a comment file's name ends in .comment.rnl, in any case", () => {
  for (const name of ["amp.scs.comment.rnl", "amp.scs.agent.comment.rnl", "AMP.SCS.COMMENT.RNL", "amp.comment.rnl", "amp.rnl.comment.rnl"]) {
    assert.equal(isCommentFile(name), true, name);
  }
  for (const name of [".comment.rnl", "amp.comment.rnl.sp", "amp.rnl", "amp.comment", "amp.scs.commentrnl"]) {
    assert.equal(isCommentFile(name), false, name);
  }
});

test("the netlists a comment file may be about: its name without the ending, and without one label more", () => {
  assert.deepEqual(sourcesOf("amp.scs.comment.rnl"), [{ source: "amp.scs", label: null }, { source: "amp", label: "scs" }]);
  assert.deepEqual(sourcesOf("amp.scs.agent.comment.rnl"), [{ source: "amp.scs.agent", label: null }, { source: "amp.scs", label: "agent" }]);
  assert.deepEqual(sourcesOf("amp.scs.a-b_1.comment.rnl"), [{ source: "amp.scs.a-b_1", label: null }, { source: "amp.scs", label: "a-b_1" }]);
  // not a label: a space, nothing between the dots
  assert.deepEqual(sourcesOf("amp.scs.a b.comment.rnl"), [{ source: "amp.scs.a b", label: null }]);
  assert.deepEqual(sourcesOf("amp.scs..comment.rnl"), [{ source: "amp.scs.", label: null }]);
  // a netlist without a suffix, and one whose suffix is .rnl
  assert.deepEqual(sourcesOf("amp.comment.rnl"), [{ source: "amp", label: null }]);
  assert.deepEqual(sourcesOf("amp.rnl.comment.rnl"), [{ source: "amp.rnl", label: null }, { source: "amp", label: "rnl" }]);
  // the ending is taken off once: a comment on the comment file
  assert.equal(sourcesOf("x.comment.rnl.comment.rnl")[0].source, "x.comment.rnl");
  assert.deepEqual(sourcesOf("amp.scs"), []);
  assert.equal(commentName("amp.scs"), "amp.scs.comment.rnl");
  assert.equal(commentName("amp.scs", "agent"), "amp.scs.agent.comment.rnl");
});

test("the candidates of a netlist among the files of its folder: the one without a label first, the source part by the system's case", () => {
  const names = ["amp.scs", "amp.scs.agent", "amp.scs.zed.comment.rnl", "amp.scs.agent.comment.rnl", "amp.scs.comment.rnl",
    "AMP.SCS.comment.rnl", "amp.scs.COMMENT.RNL", "other.scs.comment.rnl", "amp.scs.x y.comment.rnl", "amp.sp.comment.rnl"];
  assert.deepEqual(candidates("amp.scs", names, false), {
    files: [{ name: "amp.scs.COMMENT.RNL", label: null }, { name: "amp.scs.comment.rnl", label: null },
      { name: "amp.scs.agent.comment.rnl", label: "agent" }, { name: "amp.scs.zed.comment.rnl", label: "zed" }],
    more: false,
  });
  // caseless, as on Windows and macOS: the name in capitals is a candidate too
  assert.deepEqual(candidates("amp.scs", names, true).files.map((f) => f.name),
    ["AMP.SCS.comment.rnl", "amp.scs.COMMENT.RNL", "amp.scs.comment.rnl", "amp.scs.agent.comment.rnl", "amp.scs.zed.comment.rnl"]);
  // a labelled name of one netlist is the plain name of another beside it: a candidate for both
  assert.deepEqual(candidates("amp.scs.agent", names, false).files, [{ name: "amp.scs.agent.comment.rnl", label: null }]);
  // a netlist without a suffix, and a .rnl netlist
  assert.deepEqual(candidates("amp", ["amp", "amp.comment.rnl", "amp.x.comment.rnl"], false).files.map((f) => f.name), ["amp.comment.rnl", "amp.x.comment.rnl"]);
  assert.deepEqual(candidates("amp.rnl", ["amp.rnl.comment.rnl"], false).files, [{ name: "amp.rnl.comment.rnl", label: null }]);
});

test("at most 32 candidates are kept, and more is said", () => {
  const names = Array.from({ length: MOST + 1 }, (_, k) => `amp.sp.l${String(k).padStart(2, "0")}.comment.rnl`);
  assert.equal(MOST, 32);
  const { files, more } = candidates("amp.sp", names, false);
  assert.equal(files.length, 32);
  assert.equal(more, true);
  assert.equal(candidates("amp.sp", names.slice(0, MOST), false).more, false);
  // the one without a label is kept, whatever its place among the names
  assert.equal(candidates("amp.sp", [...names, "amp.sp.comment.rnl"], false).files[0].name, "amp.sp.comment.rnl");
});
