// Run the same requests through a retained build index and the solver's fresh index.
import assert from "node:assert/strict";

export function checkLibraryRules(build, register) {
  const entry = "/w/top.sp";
  const root = "/index/lib.sp";
  const cell = "* cell\n.subckt amp p n\nR1 p n 1k\n.ends\n";
  const files = {
    [entry]: "* top\nX1 n 0 amp\n.end\n",
    [root]: "* library\n.include part.inc\n",
    "/a.sp": cell,
    "/b.sp": cell,
  };
  for (const to of ["/a.sp", "/b.sp", "/a.sp"]) {
    const doc = build({
      entry, files, pool: [root], auto_include: true, std: false,
      include_redirects: { [root]: { "part.inc": { kind: "direct", to } } },
    });
    assert.deepEqual(doc.files.map((f) => f.path), ["top.sp", to]);
  }

  // The first build after a standalone library update already contains unsaved text.
  // Repeat without a rule change, then change rules again while editing.
  const path = "/pool/amp.sp";
  const other = "/pool/other.sp";
  const pool = [path, other];
  const original = { [path]: cell, [other]: cell.replace("amp", "other") };
  if (register) assert.deepEqual(register({ library: { reload: true }, pool, files: original }), []);
  for (const search_paths of [[], [], ["/models"]]) {
    for (const name of ["amp2", "amp"]) {
      const library_edits = name === "amp" ? {} : { [path]: cell.replace("amp", name) };
      const top = "* top\nX1 n 0 " + name + "\nX2 p 0 other\n.end\n";
      const doc = build({
        entry, pool, auto_include: true, std: false, search_paths, library_edits,
        files: { ...original, ...library_edits, [entry]: top },
      });
      const titles = doc.levels.map((level) => level.title);
      assert.ok(titles.includes(name), "expected " + name + " in " + titles);
      assert.ok(titles.includes("other"));
    }
  }
}
