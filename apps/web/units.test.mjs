// A library read in place (apps/viewer-ui/units.js): its paths joined as a shell reads them, what a build of a unit
// takes, and the unit an instance bound opens.
import assert from "node:assert/strict";
import { test } from "node:test";
import { boundSource, libraryOf, resolvePath, unitLabel, unitOf, unitSource, withUnit } from "../viewer-ui/units.js";

const MANIFEST = {
  format: 2, entries: ["tb"], leaves: ["nch_lvt"], packageDirs: ["shared/packages"], searchPaths: ["../models"],
  units: {
    tb: { dir: "benches/tb", entry: "tb.sp", uses: { dut: "cmp-a", other: { unit: "cmp-b", definition: "strongarm_comp" } } },
    "cmp-a": { dir: "units/cmp-a", entry: "cmp.sp", definitions: ["strongarm_comp"], symbol: "interfaces/cmp/symbol.rnl", label: "fast" },
    "cmp-b": { dir: "../other/units/cmp-b", entry: "cmp.sp", definitions: ["strongarm_comp", "latch"] },
  },
};
const sourceFor = (path) => ({ path, name: path });

test("paths are joined as one, `..` taken away and kept above the root", () => {
  assert.equal(resolvePath("/lib", "units/a/../b/./x.sp"), "/lib/units/b/x.sp");
  assert.equal(resolvePath("D:/work/lib", "../other/u"), "D:/work/other/u");
  assert.equal(resolvePath("/lib", "../../x"), "/../x");
  assert.equal(resolvePath("lib", "a"), "lib/a");
});

test("a unit's build takes its bindings by the entries of the units it uses, the leaves, and the library's folders first", () => {
  const library = libraryOf(MANIFEST, "/w/lib", sourceFor, "library.json");
  assert.equal(library.entryPath("cmp-b"), "/w/other/units/cmp-b/cmp.sp");
  assert.deepEqual(library.request("tb"), {
    bindings: [
      { name: "dut", entry: "/w/lib/units/cmp-a/cmp.sp", definition: "strongarm_comp", symbol: "/w/lib/interfaces/cmp/symbol.rnl" },
      { name: "other", entry: "/w/other/units/cmp-b/cmp.sp", definition: "strongarm_comp" },
    ],
    leaves: ["nch_lvt"], package_dirs: ["/w/lib/shared/packages"], search_paths: ["/w/models"],
  });
  assert.deepEqual(library.boundFiles("tb"), ["/w/lib/units/cmp-a/cmp.sp", "/w/lib/interfaces/cmp/symbol.rnl", "/w/other/units/cmp-b/cmp.sp"]);
  const source = unitSource(library, "tb");
  assert.equal(source.path, "/w/lib/benches/tb/tb.sp");
  const request = withUnit(source, { entry: source.path, package_dirs: ["/<bundled>"], search_paths: [] });
  assert.deepEqual(request.package_dirs, ["/w/lib/shared/packages", "/<bundled>"]);
  assert.equal(request.bindings.length, 2);
  // a source that is no unit's is left as it is
  assert.deepEqual(withUnit({ path: "/x.sp" }, { entry: "/x.sp" }), { entry: "/x.sp" });
});

test("an instance bound opens the unit of its entry, the views of a unit are the unit's, and a shared name is told", () => {
  const library = libraryOf(MANIFEST, "/w/lib", sourceFor);
  const tb = unitSource(library, "tb");
  const opened = boundSource(tb, { entry: "/w/lib/units/cmp-a/cmp.sp", definition: "strongarm_comp" });
  assert.equal(opened.path, "/w/lib/units/cmp-a/cmp.sp");
  assert.equal(unitOf(opened).id, "cmp-a");
  assert.equal(unitOf({ path: "/v", entrySource: opened }).id, "cmp-a");
  assert.equal(boundSource(tb, { entry: "/elsewhere.sp", definition: "x" }), null);
  assert.equal(boundSource({ path: "/x.sp" }, { entry: "/w/lib/units/cmp-a/cmp.sp", definition: "x" }), null);
  // strongarm_comp is defined by two units: the label (or the id) says which; latch by one
  assert.equal(unitLabel(opened, "strongarm_comp"), "fast");
  assert.equal(unitLabel(unitSource(library, "cmp-b"), "strongarm_comp"), "cmp-b");
  assert.equal(unitLabel(unitSource(library, "cmp-b"), "latch"), null);
  assert.equal(unitLabel({ path: "/x.sp" }, "strongarm_comp"), null);
});
