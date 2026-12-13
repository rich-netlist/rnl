import assert from "node:assert/strict";
import { test } from "node:test";
import { bindingSnapshot, collectUnitReadings, expandBindings, projectReading, verifyReading } from "../viewer-ui/project-review.js";
import { libraryOf } from "../viewer-ui/units.js";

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

function libraryCase() {
  const library = libraryOf({ format: 2, entries: ["tb"], units: {
    tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
    b: { dir: "b", entry: "cell.sp", definitions: ["cell"], uses: { leaf: "c" } },
    c: { dir: "c", entry: "leaf.sp", definitions: ["leaf"] },
  } }, "/lib");
  const paths = ["tb/main.sp", "b/cell.sp", "c/leaf.sp"];
  const unit = { library, id: "tb", names: new Map(paths.map(path => ["/lib/" + path, path])) };
  // Standalone unit readings have no local target for a bound call.
  function graph(from, size) {
    const files = paths.slice(from, from + size).map((path, file) => ({
      path, format: "spice", text_hash: path, includes: [], levels: [file],
    }));
    const levels = files.map((_, file) => {
      const i = from + file;
      const calls = i === 2 ? [] : [{ master: i ? "leaf" : "cell", level: files[file + 1] ? file + 1 : null }];
      return { kind: i ? "subckt" : "file", title: i === 1 ? "cell" : "leaf", lines: [2, 4], file, calls };
    });
    return { files, levels };
  }
  const before = read(graph(0, 1));
  unit.readings = new Map([["b", read(graph(1, 1))], ["c", read(graph(2, 1))]]);
  const check = async (data, pool) => {
    const after = read(data);
    const expanded = await expandBindings(before, after, bindingSnapshot(unit, unit.names, unit.readings), pool);
    verifyReading(expanded, after);
  };
  return { before, check, graph, unit };
}

test("a review keeps the original binding even when the library changes before confirmation", async () => {
  const { unit, before, graph } = libraryCase();
  const captured = bindingSnapshot(unit, unit.names, unit.readings);
  unit.library.units.get("tb").uses[0].unit = "c";
  unit.names.clear();
  const after = read(graph(0, 3));
  verifyReading(await expandBindings(before, after, captured), after);
});

test("binding discovery follows visited calls by unit id, including shared paths, once", async () => {
  const { unit, graph } = libraryCase();
  const { units } = unit.library;
  units.get("c").dir = "b";
  units.get("c").entry = "cell.sp";
  units.get("c").uses.push({ name: "cell", unit: "b", definition: "cell" });
  const visits = [];
  const load = async id => {
    visits.push(id);
    return { id, document: { outline: graph(id === "b" ? 1 : 0, 1) } };
  };
  await collectUnitReadings(unit, graph(0, 1), new Set(), load);
  assert.deepEqual(visits, []);
  await collectUnitReadings(unit, graph(0, 1), new Set(["/lib/b/cell.sp"]), load);
  assert.deepEqual(visits, ["b", "c"]);
});

test("a retry cannot redefine a bound unit's original include by trimming the pool", async () => {
  const { unit, check, graph } = libraryCase();
  const source = graph(1, 2);
  source.files[0].includes.push({ line: 2, file: 1 });
  source.files[1].path = "a/shared.inc";
  source.files[1].text_hash = "13k";
  unit.library.units.get("b").uses = [];
  unit.readings.set("b", read(source));
  const reopened = graph(0, 3);
  reopened.files[1].includes.push({ line: 2, file: 2 });
  reopened.files[2].path = "z/shared.inc";
  reopened.files[2].text_hash = "97k";
  await assert.rejects(check(reopened), /use z\/shared.inc instead of a\/shared.inc/);
  await assert.rejects(check(graph(0, 2)), /a\/shared.inc/);
  reopened.files[2].path = "a/shared.inc";
  reopened.files[2].text_hash = "13k";
  await check(reopened);
});

test("Auto Include compares the candidate definition using its own dialect", async () => {
  for (const format of ["spice", "spectre"]) {
    const { check, graph, unit } = libraryCase();
    const original = graph(1, 1), required = graph(0, 2);
    original.files[0].format = required.files[1].format = format;
    original.levels[0].title = required.levels[1].title = "CELL";
    unit.readings.set("b", read(original));
    const pool = { names: new Set(["b/cell.sp"]), extras: ["wrong.inc"], read: async () => read(required) };
    if (format === "spice") {
      await assert.rejects(check(graph(0, 1), pool), /Check wrong.inc/);
      await check(required, pool);
    } else {
      await assert.rejects(check(required, pool), /b\/cell.sp/);
    }
  }
});

test("a selected extra can make a visited binding ambiguous at any depth", async () => {
  for (const depth of [1, 2]) {
    const { check, graph } = libraryCase();
    const pool = {
      names: new Set(["b/cell.sp", "c/leaf.sp"]),
      extras: ["spare.inc", "wrong.inc", "other.inc"],
      read: async count => read(graph(0, count < 2 ? 3 : depth)),
    };
    await assert.rejects(check(graph(0, depth), pool), depth === 1
      ? /cannot resolve cell from b\/cell.sp\. Check wrong.inc/
      : /cannot resolve leaf from c\/leaf.sp\. Check wrong.inc/);
    await check(graph(0, 3), pool);
  }
});

test("no ambiguity is inferred for missing, unvisited, aliased or disabled bindings", async () => {
  const { check, graph, unit } = libraryCase();
  const missing = graph(0, 1);
  await check(missing);
  const pool = { names: new Set(), extras: ["extra.inc"], read: () => assert.fail("unexpected lookup") };
  await check(missing, pool);
  pool.names.add("b/cell.sp");
  await assert.rejects(check(missing, { ...pool, read: async () => read(missing) }), /b\/cell.sp/);
  unit.library.units.get("tb").uses[0].definition = "other";
  await check(missing, pool);
});

test("visited bindings can reopen as local definitions without mutating the graph on retry", async () => {
  const { before, check, graph } = libraryCase();
  await check(graph(0, 3));
  await check(graph(0, 1));
  assert.equal(before.size, 1);
  assert.equal(before.get("tb/main.sp").links.size, 0);
});

test("an unresolved call without a matching use cannot adopt a new local target", async () => {
  const { before, check, graph } = libraryCase();
  const data = graph(0, 2);
  data.levels[0].calls.push({ master: "unknown", level: 1 });
  before.get("tb/main.sp").calls.set("call:0:unknown", { master: "unknown", target: null });
  await assert.rejects(check(data), /b\/cell.sp/);
});

test("a bound definition must keep its path, definition, format, text and downstream unit", async () => {
  const { check, graph } = libraryCase();
  for (const change of [
    o => { o.files[1].path = "other/cell.sp"; },
    o => { o.levels[1].title = "other"; },
    o => { o.levels[1].lines = [8, 10]; },
    o => { o.files[1].format = "spectre"; },
    o => { o.files[1].text_hash = "changed"; },
    o => { o.files[2].path = "wrong/leaf.sp"; },
    o => { o.files[2].text_hash = "changed"; },
  ]) {
    const data = graph(0, 3);
    change(data);
    await assert.rejects(check(data), /b\/cell.sp|c\/leaf.sp/);
  }
});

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
