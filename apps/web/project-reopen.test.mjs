import assert from "node:assert/strict";
import { test } from "node:test";
import { projectReading, verifyReading } from "../viewer-ui/project-review.js";

// Both possible destinations are in the archive and even in the reading.
// Comparing membership or just the entry's immediate includes cannot tell them apart.
function outline() {
  const files = ["main.sp", "branch.inc", "models/a.inc", "a.inc"].map((path, index) => ({
    path, text_hash: String(index), format: "spice", includes: [], levels: [index],
  }));
  files[0].includes = [{ line: 2, file: 1 }, { line: 3, file: 3 }];
  files[1].includes = [{ line: 7, file: 2 }];
  const levels = files.map((_, file) => ({ file, calls: [] }));
  levels[1].calls = [{ master: "cell", level: 2 }];
  return { files, levels, diagnostics: [{ severity: "error" }] };
}

const read = data => projectReading(data, f => f.path);

test("a namesake can take over only with the same text, format and downstream resolutions", () => {
  const original = outline(), copy = outline();
  copy.files[1].path = "extra/branch.inc";
  const before = read(original);
  verifyReading(before, read(copy));
  copy.files[1].format = "spectre";
  assert.throws(() => verifyReading(before, read(copy)), /use extra\/branch.inc instead of branch.inc/);
  copy.files[1].format = "spice";
  copy.files[1].includes[0].file = 3;
  assert.throws(() => verifyReading(before, read(copy)), /use extra\/branch.inc instead of branch.inc/);
});

test("a project compares nested includes and Auto Include bindings even with identical membership", () => {
  const before = read(outline());
  const nested = outline();
  nested.files[1].includes[0].file = 3;
  assert.throws(() => verifyReading(before, read(nested)), /use a.inc instead of models\/a.inc/);
  const auto = outline();
  auto.levels[1].calls[0].level = 3;
  assert.throws(() => verifyReading(before, read(auto)), /use a.inc instead of models\/a.inc/);
});

test("a project accepts existing diagnostics and relocated sources, but not changed text, formats or missing links", () => {
  const data = outline();
  const before = read(data);
  const relocated = outline();
  relocated.files[2].path = "/<pool>/project/models/a.inc";
  verifyReading(before, projectReading(relocated, f => f.path.replace("/<pool>/project/", "")));
  for (const patch of [{ text_hash: "other" }, { format: "spectre" }]) {
    const changed = outline();
    Object.assign(changed.files[2], patch);
    assert.throws(() => verifyReading(before, read(changed)), /models\/a.inc/);
  }
  data.files[1].includes = [];
  assert.throws(() => verifyReading(before, read(data)), /models\/a.inc/);
});
