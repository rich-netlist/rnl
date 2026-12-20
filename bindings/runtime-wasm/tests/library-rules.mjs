// Run the same requests through a retained build index and the solver's fresh index.
import assert from "node:assert/strict";

export function checkLibraryRules(build) {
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
}
