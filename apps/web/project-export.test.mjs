// Regression tests for project ZIP file selection and workspace isolation:
// same-named format-2 libraries in either order, child-file views, unedited raw bytes vs edits,
// explicitly included non-conflicting dependencies, and unresolvable conflict errors.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { libraryFiles, selectProjectItems } from "../viewer-ui/library-files.js";
import { libraryOf, unitSource } from "../viewer-ui/units.js";
import { fileView } from "../viewer-ui/visit-source.js";
import { libraryZip } from "../viewer-ui/zip.js";

function unzip(blob) {
  return blob.arrayBuffer().then((bytes) => JSON.parse(execFileSync("python", ["-c",
    "import sys,io,zipfile,json,base64; z=zipfile.ZipFile(io.BytesIO(sys.stdin.buffer.read())); assert z.testzip() is None; print(json.dumps({n:base64.b64encode(z.read(n)).decode() for n in z.namelist()}))"],
  { input: Buffer.from(bytes), maxBuffer: 16 << 20 }).toString()));
}
const rawBytes = (files, name) => Buffer.from(files[name], "base64");
const text = (files, name) => rawBytes(files, name).toString("utf8");

const LIB_MANIFEST = {
  format: 2,
  entries: ["tb"],
  units: {
    tb: { dir: "tb", entry: "main.sp", uses: { fast: "a", slow: "b" } },
    a: { dir: "a", entry: "cell.sp", definitions: ["cell"] },
    b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
  },
};

function makeWebLibrary(fileEntries) {
  const map = new Map(Object.entries(fileEntries).map(([p, value]) => {
    const buf = value instanceof Uint8Array ? value : Buffer.from(value, "utf8");
    return [p, () => new Blob([buf])];
  }));
  const sourceFor = (path) => ({ path, name: path.slice(1), files: map });
  return libraryOf(LIB_MANIFEST, "/library", sourceFor, "library/rnl-library.json");
}

function makePoolItem(source, opened = true) {
  return {
    path: source.path,
    name: source.name,
    source,
    opened,
    read: () => source.files.get(source.path)(),
  };
}

test("same-named libraries A and B export only the current library in either insertion order, keeping raw bytes", async () => {
  const bomCellA = Buffer.concat([Buffer.from([0xef, 0xbb, 0xbf]), Buffer.from("* A-two\r\n.subckt cell a b\r\nRB a b 2k\r\n.ends\r\n")]);
  const mainA = Buffer.from("* A-test\r\nX1 a 0 fast\r\nX2 b 0 slow\r\n.end\r\n");
  const libA = makeWebLibrary({
    "/library/rnl-library.json": JSON.stringify(LIB_MANIFEST),
    "/library/tb/main.sp": mainA,
    "/library/a/cell.sp": "* A-one\n.subckt cell a b\nRA a b 1k\n.ends\n",
    "/library/b/cell.sp": bomCellA,
    "/library/only-a.inc": "* only A\r\n",
  });
  const libB = makeWebLibrary({
    "/library/rnl-library.json": JSON.stringify(LIB_MANIFEST),
    "/library/tb/main.sp": "* B-test\nX1 a 0 fast\nX2 b 0 slow\n.end\n",
    "/library/a/cell.sp": "* B-one\n.subckt cell a b\nRA a b 11k\n.ends\n",
    "/library/b/cell.sp": "* B-two\n.subckt cell a b\nRB a b 99k\n.ends\n",
    "/library/only-b.inc": "* only B\n",
  });

  const aTb = unitSource(libA, "tb");
  const aB = unitSource(libA, "b");
  const bTb = unitSource(libB, "tb");
  const bB = unitSource(libB, "b");
  const explicitDep = {
    path: "/library/third-party/pkg.rnl",
    name: "pkg.rnl",
    source: { path: "/library/third-party/pkg.rnl", name: "pkg.rnl" },
    read: () => new Blob(["* explicit package\n"]),
  };

  const docA = { path: "/library/b/cell.sp", files: [{ path: "cell.sp", text: "* A-two\n.subckt cell a b\nRB a b 2k\n.ends\n" }] };
  const docB = { path: "/library/b/cell.sp", files: [{ path: "cell.sp", text: "* B-two\n.subckt cell a b\nRB a b 99k\n.ends\n" }] };

  const orders = [
    [makePoolItem(aTb), makePoolItem(aB), makePoolItem(bTb), makePoolItem(bB), explicitDep],
    [makePoolItem(bTb), makePoolItem(bB), makePoolItem(aTb), makePoolItem(aB), explicitDep],
  ];

  for (const items of orders) {
    // Export while current source is A's unit b (unedited).
    const outA = await unzip(await libraryZip(libraryFiles({ items, temporary: null }, aB, docA, () => null)));
    assert.deepEqual(rawBytes(outA, "library/b/cell.sp"), bomCellA);
    assert.deepEqual(rawBytes(outA, "library/tb/main.sp"), mainA);
    assert.equal(text(outA, "library/only-a.inc"), "* only A\r\n");
    assert.equal(Object.hasOwn(outA, "library/only-b.inc"), false);
    assert.equal(text(outA, "library/third-party/pkg.rnl"), "* explicit package\n");

    // Export while current source is B's unit b (unedited).
    const outB = await unzip(await libraryZip(libraryFiles({ items, temporary: null }, bB, docB, () => null)));
    assert.equal(text(outB, "library/b/cell.sp"), "* B-two\n.subckt cell a b\nRB a b 99k\n.ends\n");
    assert.equal(text(outB, "library/tb/main.sp"), "* B-test\nX1 a 0 fast\nX2 b 0 slow\n.end\n");
    assert.equal(text(outB, "library/only-b.inc"), "* only B\n");
    assert.equal(Object.hasOwn(outB, "library/only-a.inc"), false);
    assert.equal(text(outB, "library/third-party/pkg.rnl"), "* explicit package\n");
  }
});

test("child-file view in library A keeps A's unedited raw bytes or applies edits without bleeding B", async () => {
  const latinSubA = Buffer.from("* caf\xe9 A\r\n.subckt sub a b\r\nRS a b 5k\r\n.ends\r\n", "latin1");
  const libA = makeWebLibrary({
    "/library/rnl-library.json": JSON.stringify(LIB_MANIFEST),
    "/library/tb/main.sp": "* A-top\n.include \"sub.inc\"\nX1 a 0 sub\n.end\n",
    "/library/tb/sub.inc": latinSubA,
    "/library/a/cell.sp": "* A-one\n.subckt cell a b\nRA a b 1k\n.ends\n",
    "/library/b/cell.sp": "* A-two\n.subckt cell a b\nRB a b 2k\n.ends\n",
  });
  const libB = makeWebLibrary({
    "/library/rnl-library.json": JSON.stringify(LIB_MANIFEST),
    "/library/tb/main.sp": "* B-top\n.include \"sub.inc\"\nX1 a 0 sub\n.end\n",
    "/library/tb/sub.inc": "* B-sub\n.subckt sub a b\nRS a b 88k\n.ends\n",
    "/library/a/cell.sp": "* B-one\n.subckt cell a b\nRA a b 11k\n.ends\n",
    "/library/b/cell.sp": "* B-two\n.subckt cell a b\nRB a b 99k\n.ends\n",
  });

  const aTb = unitSource(libA, "tb");
  const aSubView = fileView(aTb, "sub.inc", "main.sp");
  const bTb = unitSource(libB, "tb");
  const items = [makePoolItem(aTb), makePoolItem(bTb)];
  const docA = {
    path: "/library/tb/main.sp",
    file: "sub.inc",
    files: [
      { path: "main.sp", text: "* A-top\n.include \"sub.inc\"\nX1 a 0 sub\n.end\n" },
      { path: "sub.inc", text: latinSubA.toString("latin1") },
    ],
  };

  // Unedited child view keeps A's raw Latin-1 bytes and A's main/b files.
  const rawOut = await unzip(await libraryZip(libraryFiles({ items, temporary: null }, aSubView, docA, () => null)));
  assert.deepEqual(rawBytes(rawOut, "library/tb/sub.inc"), latinSubA);
  assert.equal(text(rawOut, "library/tb/main.sp"), "* A-top\n.include \"sub.inc\"\nX1 a 0 sub\n.end\n");
  assert.equal(text(rawOut, "library/b/cell.sp"), "* A-two\n.subckt cell a b\nRB a b 2k\n.ends\n");

  // Pending edit on child file overrides sub.inc while leaving unedited A files intact.
  const editedSub = "* A-edited\n.subckt sub a b\nRS a b 15k\n.ends\n";
  const editOut = await unzip(await libraryZip(
    libraryFiles({ items, temporary: null }, aSubView, docA, (p) => (p === "sub.inc" ? editedSub : null)),
  ));
  assert.equal(text(editOut, "library/tb/sub.inc"), editedSub);
  assert.equal(text(editOut, "library/tb/main.sp"), "* A-top\n.include \"sub.inc\"\nX1 a 0 sub\n.end\n");
  assert.equal(text(editOut, "library/b/cell.sp"), "* A-two\n.subckt cell a b\nRB a b 2k\n.ends\n");
});

test("current workspace owns conflicting paths over explicit Include while keeping non-conflicting dependencies", async () => {
  const currentMap = new Map([
    ["/main.sp", () => new Blob(["* current\n.include \"shared.inc\"\n.end\n"])],
    ["/shared.inc", () => new Blob(["* owned 23k\n"])],
  ]);
  const currentSource = { path: "/main.sp", name: "main.sp", files: currentMap };
  const incConflict = {
    path: "/shared.inc",
    name: "shared.inc",
    source: { path: "/shared.inc", name: "shared.inc", files: new Map([["/shared.inc", () => new Blob(["* pooled 13k\n"])]]) },
    read: () => new Blob(["* pooled 13k\n"]),
  };
  const incOther = {
    path: "/extra.inc",
    name: "extra.inc",
    source: { path: "/extra.inc", name: "extra.inc", files: new Map([["/extra.inc", () => new Blob(["* extra dep\n"])]]) },
    read: () => new Blob(["* extra dep\n"]),
  };
  const doc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: "* current\n.include \"shared.inc\"\n.end\n" },
      { path: "shared.inc", text: "* owned 23k\n" },
    ],
  };

  const out = await unzip(await libraryZip(
    libraryFiles({ items: [incConflict, incOther, makePoolItem(currentSource)], temporary: null }, currentSource, doc, () => null),
  ));
  assert.equal(text(out, "shared.inc"), "* owned 23k\n");
  assert.equal(text(out, "extra.inc"), "* extra dep\n");
  assert.equal(text(out, "main.sp"), "* current\n.include \"shared.inc\"\n.end\n");
});

test("unresolvable path conflicts throw an error instead of silently exporting the wrong file", () => {
  const current = { path: "/top.sp", name: "top.sp", files: new Map([["/top.sp", () => new Blob(["* top\n"])]]) };
  const dep1 = {
    path: "/shared/dup.inc",
    name: "dup.inc",
    source: { path: "/shared/dup.inc", name: "dup.inc", files: new Map([["/shared/dup.inc", () => new Blob(["* one\n"])]]) },
    read: () => new Blob(["* one\n"]),
  };
  const dep2 = {
    path: "/shared/dup.inc",
    name: "dup.inc",
    source: { path: "/shared/dup.inc", name: "dup.inc", files: new Map([["/shared/dup.inc", () => new Blob(["* two\n"])]]) },
    read: () => new Blob(["* two\n"]),
  };
  assert.throws(
    () => selectProjectItems([makePoolItem(current), dep1, dep2], current, null),
    /Conflicting library files at \/shared\/dup\.inc/,
  );

  // Two distinct document files collapsing onto the same canonical path with different text also fail loudly.
  const conflictingDoc = {
    path: "/top.sp",
    files: [
      { path: "top.sp", text: "* top\n" },
      { path: "dup.inc", text: "* local\n" },
      { path: "<pool>/dup.inc", text: "* pooled\n" },
    ],
  };
  assert.throws(
    () => libraryFiles({ items: [makePoolItem(current)], temporary: null }, current, conflictingDoc, () => null),
    /Conflicting document files at \/dup\.inc/,
  );
});

test("desktop format-2 libraries (workspaceId === null) exclude unrelated libraries while keeping raw disk bytes and explicit deps", async () => {
  const disk = {
    "D:/projA/library/b/cell.sp": Buffer.from("* caf\xe9 A\r\n.subckt cell a b\r\nRB a b 2k\r\n.ends\r\n", "latin1"),
    "D:/projA/library/tb/main.sp": Buffer.from("* A-top\r\nX2 b 0 slow\r\n.end\r\n"),
    "D:/projB/library/b/cell.sp": Buffer.from("* B-cell\n.subckt cell a b\nRB a b 99k\n.ends\n"),
    "D:/shared/extra.inc": Buffer.from("* extra\n"),
  };
  const diskSource = (path) => ({ path, name: path });
  const libA = libraryOf(LIB_MANIFEST, "D:/projA/library", diskSource, "rnl-library.json");
  const libB = libraryOf(LIB_MANIFEST, "D:/projB/library", diskSource, "rnl-library.json");
  const aB = unitSource(libA, "b");
  const aTb = unitSource(libA, "tb");
  const bB = unitSource(libB, "b");
  const items = [
    { path: aTb.path, name: aTb.name, source: aTb, opened: true },
    { path: aB.path, name: aB.name, source: aB, opened: true },
    { path: bB.path, name: bB.name, source: bB, opened: true },
    { path: "D:/shared/extra.inc", name: "D:/shared/extra.inc", source: diskSource("D:/shared/extra.inc") },
  ];
  const docA = { path: aB.path, files: [{ path: "cell.sp", text: disk["D:/projA/library/b/cell.sp"].toString("latin1") }] };
  const readPath = (p) => new Uint8Array(disk[p]);
  const entries = libraryFiles({ items, temporary: null }, aB, docA, () => null, {}, readPath);
  const paths = entries.map((e) => e.path);
  assert.deepEqual(paths.sort(), [
    "D:/projA/library/b/cell.sp",
    "D:/projA/library/tb/main.sp",
    "D:/shared/extra.inc",
  ]);
  assert.deepEqual(Buffer.from(await entries.find((e) => e.path === aB.path).read()), disk["D:/projA/library/b/cell.sp"]);
});
