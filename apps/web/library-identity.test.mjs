// Regression tests for P1-3 (cross-project same-named library identity) and
// P2-2 (multi-unit shared-entry downstream and recursive bindings).
import assert from "node:assert/strict";
import { test } from "node:test";
import {
  boundSource,
  libraryKey,
  libraryOf,
  manifestPath,
  packUnits,
  restoreUnits,
  unitOf,
  unitSource,
} from "../viewer-ui/units.js";

const BASIC = {
  format: 2,
  entries: ["tb"],
  units: {
    tb: { dir: "tb", entry: "main.sp", uses: { fast: "a", slow: "b" } },
    a: { dir: "a", entry: "cell.sp", definitions: ["cell"] },
    b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
  },
};

const SHARED_ENTRY = {
  format: 2,
  entries: ["tb"],
  units: {
    tb: { dir: "tb", entry: "main.sp", uses: { fast: "a", slow: "b", MixedCase: "a", lowerOnly: "b" } },
    a: { dir: "a", entry: "cell.sp", definitions: ["cell"], label: "unit A", uses: { nested: "nextA" } },
    b: { dir: "a", entry: "cell.sp", definitions: ["cell"], label: "unit B", uses: { nested: "nextB" } },
    nextA: { dir: "leafA", entry: "leaf.sp", definitions: ["leaf"] },
    nextB: { dir: "leafB", entry: "leaf.sp", definitions: ["leaf"] },
  },
};

const RECURSIVE_SHARED_ENTRY = {
  format: 2,
  entries: ["tb"],
  units: {
    tb: { dir: "tb", entry: "main.sp", uses: { top: "a" } },
    a: { dir: "a", entry: "cell.sp", definitions: ["cell"], label: "outer A", uses: { nested: "b" } },
    b: { dir: "a", entry: "cell.sp", definitions: ["cell"], label: "inner B", uses: { nested: "leafB" } },
    leafB: { dir: "leafB", entry: "leaf.sp", definitions: ["leaf"] },
  },
};

const webSourceFor = (files) => (path) => ({ path, name: path.slice(1), files });
const diskSourceFor = (path) => ({ path, name: path });

test("P1-3: two web libraries with the same /library folder name have distinct libraryKey values", () => {
  const filesA = new Map([["/library/tb/main.sp", () => null]]);
  const filesB = new Map([["/library/tb/main.sp", () => null]]);
  const libA = libraryOf(BASIC, "/library", webSourceFor(filesA), "library/rnl-library.json");
  const libB = libraryOf(BASIC, "/library", webSourceFor(filesB), "library/rnl-library.json");

  assert.equal(manifestPath(libA), "/library/rnl-library.json");
  assert.equal(manifestPath(libB), "/library/rnl-library.json");
  assert.notEqual(libraryKey(libA), libraryKey(libB));

  // Two manifests inside the same web folder share a workspace but differ by manifest filename.
  const customA = libraryOf(BASIC, "/library", webSourceFor(filesA), "library/custom.json");
  assert.notEqual(libraryKey(libA), libraryKey(customA));
  // Calling unitSource records the same workspace ID lazily without changing the key.
  const keyBefore = libraryKey(libA);
  const srcA = unitSource(libA, "b");
  assert.equal(libraryKey(libA), keyBefore);
  assert.equal(unitOf(srcA).library, libA);
});

test("P1-3: machine hosts with no in-memory workspace key libraries by normalized disk path", () => {
  const diskA1 = libraryOf(BASIC, "D:\\projA\\library", diskSourceFor, "rnl-library.json");
  const diskA2 = libraryOf(BASIC, "d:/projA/library/", diskSourceFor, "rnl-library.json");
  const diskB = libraryOf(BASIC, "D:\\projB\\library", diskSourceFor, "rnl-library.json");

  assert.equal(manifestPath(diskA1), "D:/projA/library/rnl-library.json");
  assert.equal(libraryKey(diskA1), libraryKey(diskA2));
  assert.notEqual(libraryKey(diskA1), libraryKey(diskB));
});

test("P2-2: boundSource distinguishes units sharing an entry file by instance master name and case folding", () => {
  const library = libraryOf(SHARED_ENTRY, "/library", webSourceFor(new Map()), "rnl-library.json");
  const tb = unitSource(library, "tb");

  const openedA = boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell", name: "fast" });
  assert.ok(openedA);
  assert.equal(unitOf(openedA).id, "a");
  assert.equal(openedA.path, "/library/a/cell.sp");
  assert.equal(library.request("a").bindings[0].entry, "/library/leafA/leaf.sp");

  const openedB = boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell", name: "slow" });
  assert.ok(openedB);
  assert.equal(unitOf(openedB).id, "b");
  assert.equal(openedB.path, "/library/a/cell.sp");
  assert.equal(library.request("b").bindings[0].entry, "/library/leafB/leaf.sp");

  // Explicit third parameter form and ASCII case-insensitive fallback matching core HostDocument::bound_of.
  assert.equal(unitOf(boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell" }, "mixedcase")).id, "a");
  assert.equal(unitOf(boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell" }, "LOWERONLY")).id, "b");

  // Downstream bindings from unit A vs unit B resolve to leafA vs leafB respectively.
  const leafA = boundSource(openedA, { entry: "/library/leafA/leaf.sp", definition: "leaf", name: "nested" });
  const leafB = boundSource(openedB, { entry: "/library/leafB/leaf.sp", definition: "leaf", name: "nested" });
  assert.equal(unitOf(leafA).id, "nextA");
  assert.equal(unitOf(leafB).id, "nextB");

  // Without master name, an ambiguous shared entry is not misrouted to the last-declared unit.
  assert.equal(boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell" }), null);
  // An unknown master name does not silently fall through to another unit.
  assert.equal(boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell", name: "missing" }), null);
});

test("P2-2: recursive same-path unit bindings resolve each hop from the current unit's own uses", () => {
  const library = libraryOf(RECURSIVE_SHARED_ENTRY, "/library", webSourceFor(new Map()), "rnl-library.json");
  const tb = unitSource(library, "tb");

  const unitA = boundSource(tb, { entry: "/library/a/cell.sp", definition: "cell", name: "top" });
  assert.equal(unitOf(unitA).id, "a");

  const unitB = boundSource(unitA, { entry: "/library/a/cell.sp", definition: "cell", name: "nested" });
  assert.equal(unitOf(unitB).id, "b");
  assert.equal(unitB.path, "/library/a/cell.sp");

  const leaf = boundSource(unitB, { entry: "/library/leafB/leaf.sp", definition: "leaf", name: "nested" });
  assert.equal(unitOf(leaf).id, "leafB");
});

test("packUnits and restoreUnits keep shared-entry units and same-named web libraries distinct", () => {
  const filesA = new Map();
  const filesB = new Map();
  const libA = libraryOf(SHARED_ENTRY, "/library", webSourceFor(filesA), "rnl-library.json");
  const libB = libraryOf(BASIC, "/library", webSourceFor(filesB), "rnl-library.json");

  const srcA1 = unitSource(libA, "a");
  const srcA2 = unitSource(libA, "b");
  const srcB = unitSource(libB, "b");

  const visit = {
    entry: srcA2,
    path: [
      { title: "cell", via: "X1", entry: srcA1 },
      { title: "cell", via: "X2", entry: srcA2 },
    ],
  };
  const pool = [
    { path: srcA1.path, source: srcA1 },
    { path: srcA2.path, source: srcA2 },
    { path: srcB.path, source: srcB },
  ];
  const packed = packUnits(visit, pool);
  assert.equal(packed.libraries.length, 1);
  assert.deepEqual(packed.poolUnits, [{ index: 0, id: "a" }, { index: 0, id: "b" }, null]);

  const restoredFiles = new Map();
  const session = {
    ...packed,
    entry: { path: srcA2.path, name: srcA2.name, files: restoredFiles },
    path: [
      { title: "cell", via: "X1", entry: { path: srcA1.path, name: srcA1.name, files: restoredFiles } },
      { title: "cell", via: "X2", entry: { path: srcA2.path, name: srcA2.name, files: restoredFiles } },
    ],
    pool: pool.map((p) => ({ path: p.path, source: { path: p.path, name: p.path.slice(1) } })),
  };
  restoreUnits(session, (src, path) => ({ path, name: path.slice(1), files: src.files }));
  assert.equal(unitOf(session.path[0].entry).id, "a");
  assert.equal(unitOf(session.path[1].entry).id, "b");
  assert.equal(unitOf(session.pool[0].source).id, "a");
  assert.equal(unitOf(session.pool[1].source).id, "b");
  assert.equal(unitOf(session.pool[2].source), null);
});
