// Regression tests for project ZIP file selection and workspace isolation:
// same-named format-2 libraries in either order, child-file views, unedited raw bytes vs edits,
// explicitly included non-conflicting dependencies, and unresolvable conflict errors.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { libraryFiles, prepareProjectFiles, selectProjectItems } from "../viewer-ui/library-files.js";
import { projectSelection } from "../viewer-ui/project-review.js";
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

test("P1-A: both <pool>/ and /<pool>/ document files keep real pool items, original pool order, BOM/CRLF bytes, and required/requires metadata", async () => {
  const bomShared = Buffer.from("\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  for (const [entryPath, docPoolPath, sharedPath] of [
    ["/main.sp", "<pool>/pkg/shared.inc", "/pkg/shared.inc"],
    ["/main.sp", "<pool>/shared.inc", "/shared.inc"],
    ["/sub/main.sp", "/<pool>/pkg/shared.inc", "/pkg/shared.inc"],
  ]) {
    const pkgItem = {
      path: sharedPath,
      name: sharedPath.slice(1),
      read: () => new Blob([bomShared]),
      source: { path: sharedPath, name: sharedPath.slice(1), files: new Map([[sharedPath, () => new Blob([bomShared])]]), fromPool: true },
    };
    const keepItem = {
      path: "/keep.inc",
      name: "keep.inc",
      read: () => new Blob(["* spare\n"]),
      source: { path: "/keep.inc", name: "keep.inc", files: new Map([["/keep.inc", () => new Blob(["* spare\n"])]]), fromPool: true },
    };
    const mainText = '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';
    const mainFiles = new Map([[entryPath, () => new Blob([mainText])]]);
    const mainSource = { path: entryPath, name: entryPath.slice(1), files: mainFiles };
    const mainItem = { path: entryPath, name: entryPath.slice(1), opened: true, read: () => mainFiles.get(entryPath)(), source: mainSource };
    const doc = {
      path: entryPath,
      files: [
        { path: "main.sp", text: mainText },
        { path: docPoolPath, text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
      ],
    };

    const prepared = prepareProjectFiles({ items: [pkgItem, keepItem, mainItem], temporary: null }, mainSource, doc, () => null);
    // Original pool order preserved (pkg/shared.inc and keep.inc stay before main.sp).
    assert.deepEqual(prepared.items.map((i) => i.path), [sharedPath, "/keep.inc", entryPath]);

    const sharedFile = prepared.files.find((f) => f.path === sharedPath);
    const keepFile = prepared.files.find((f) => f.path === "/keep.inc");
    const mainFile = prepared.files.find((f) => f.path === entryPath);
    assert.equal(sharedFile.required, true);
    assert.equal(keepFile.required, false);
    assert.equal(mainFile.required, true);
    assert.deepEqual(mainFile.requires, [sharedPath]);

    const out = await unzip(await libraryZip(prepared.files));
    assert.deepEqual(rawBytes(out, sharedPath.slice(1)), bomShared);
    assert.equal(text(out, "keep.inc"), "* spare\n");
  }
});

test("P1-B: owned/borrowed/paired/orphan sidecars never attach to same-named B, while A and unrelated pairs stay complete with requires", async () => {
  const mapA = new Map([
    ["/main.sp", () => new Blob(["* A 1k\n.include \"off.inc\"\nR1 a 0 1k\n.end\n"])],
    ["/off.inc", () => new Blob(["* A branch 7k\n"])],
  ]);
  const srcA = { path: "/main.sp", name: "main.sp", files: mapA };
  const bomSideA = Buffer.from("\ufeff* A review\r\n.include \"main.sp\"\r\n");
  const sideSourceA = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: new Map([["/main.sp.comment.rnl", () => new Blob([bomSideA])]]), fromPool: true };
  const sideOwnedByA = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", owner: srcA, read: () => new Blob([bomSideA]), source: sideSourceA };

  const mapB = new Map([["/main.sp", () => new Blob(["* B 99k\nR1 a 0 99k\n.end\n"])]]);
  const srcB = { path: "/main.sp", name: "main.sp", files: mapB };
  const itemB = { path: "/main.sp", name: "main.sp", opened: true, read: () => mapB.get("/main.sp")(), source: srcB };
  const docB = { path: "/main.sp", files: [{ path: "main.sp", text: "* B 99k\nR1 a 0 99k\n.end\n" }] };

  // 1. Borrowed / paired sidecar owned by A is excluded from B's ZIP; explicit non-conflicting dep stays.
  const dep = { path: "/dep.inc", name: "dep.inc", read: () => new Blob(["* dep\n"]), source: { path: "/dep.inc", name: "dep.inc", files: new Map([["/dep.inc", () => new Blob(["* dep\n"])]]), fromPool: true } };
  const forB = prepareProjectFiles({ items: [sideOwnedByA, dep, itemB], temporary: null }, srcB, docB, () => null);
  assert.deepEqual(forB.items.map((i) => i.path), ["/dep.inc", "/main.sp"]);
  assert.equal(forB.files.some((f) => f.path === "/main.sp.comment.rnl"), false);
  assert.equal(forB.files.some((f) => f.path === "/off.inc"), false);

  // 2. Popup-restored opened A companion (off.inc + sidecar in mapA) is excluded as a whole group from B.
  const restoredAOff = { path: "/off.inc", name: "off.inc", opened: true, read: () => mapA.get("/off.inc")(), source: { path: "/off.inc", name: "off.inc", files: mapA } };
  const restoredASide = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", opened: true, read: () => new Blob([bomSideA]), source: { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: mapA } };
  const forBPopup = prepareProjectFiles({ items: [restoredAOff, restoredASide, itemB], temporary: null }, srcB, docB, () => null);
  assert.deepEqual(forBPopup.items.map((i) => i.path), ["/main.sp"]);
  assert.deepEqual(forBPopup.files.map((f) => f.path), ["/main.sp"]);

  // 3. Orphan opened sidecar targeting /main.sp is excluded from B.
  const orphanSide = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", opened: true, read: () => new Blob([bomSideA]), source: { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: new Map([["/main.sp.comment.rnl", () => new Blob([bomSideA])]]) } };
  const forBOrphan = prepareProjectFiles({ items: [orphanSide, itemB], temporary: null }, srcB, docB, () => null);
  assert.deepEqual(forBOrphan.files.map((f) => f.path), ["/main.sp"]);

  // 4. Exporting while viewing A's paired sidecar directly (with sourceOwner = srcA) exports A + off.inc + sidecar raw bytes and excludes B.
  const docSideA = {
    path: "/main.sp.comment.rnl",
    files: [
      { path: "main.sp.comment.rnl", text: "* A review\r\n.include \"main.sp\"\r\n" },
      { path: "main.sp", text: "* A 1k\n.include \"off.inc\"\nR1 a 0 1k\n.end\n" },
      { path: "off.inc", text: "* A branch 7k\n" },
    ],
  };
  const forSideA = prepareProjectFiles({ items: [sideOwnedByA, itemB], temporary: null, sourceOwner: srcA }, sideSourceA, docSideA, () => null);
  const outSideA = await unzip(await libraryZip(forSideA.files));
  assert.deepEqual(rawBytes(outSideA, "main.sp.comment.rnl"), bomSideA);
  assert.match(text(outSideA, "main.sp"), /\* A 1k/);
  assert.equal(text(outSideA, "off.inc"), "* A branch 7k\n");

  // 5. Unrelated non-conflicting pair (other.sp + other.sp.comment.rnl) + clipboard stay optional (`required: false`) with `requires`.
  const mapOther = new Map([
    ["/other.sp", () => new Blob(["* other 5k\n"])],
    ["/other.sp.comment.rnl", () => new Blob(["* other review\n.include \"other.sp\"\n"])],
  ]);
  const srcOther = { path: "/other.sp", name: "other.sp", files: mapOther };
  const itemOther = { path: "/other.sp", name: "other.sp", opened: true, read: () => mapOther.get("/other.sp")(), source: srcOther };
  const itemOtherSide = { path: "/other.sp.comment.rnl", name: "other.sp.comment.rnl", opened: true, owner: srcOther, read: () => mapOther.get("/other.sp.comment.rnl")(), source: { path: "/other.sp.comment.rnl", name: "other.sp.comment.rnl", files: mapOther } };
  const clipboard = { name: "clipboard.sp", text: "* pasted\n", temporary: true };
  const withExtras = prepareProjectFiles({ items: [itemOther, itemOtherSide, itemB], temporary: clipboard }, srcB, docB, () => null);
  const fOther = withExtras.files.find((f) => f.path === "/other.sp");
  const fOtherSide = withExtras.files.find((f) => f.path === "/other.sp.comment.rnl");
  const fClip = withExtras.files.find((f) => f.path === "<temporary>/clipboard.sp");
  assert.equal(fOther.required, false);
  assert.equal(fOtherSide.required, false);
  assert.deepEqual(fOtherSide.requires, ["/other.sp"]);
  assert.equal(fClip.required, false);
});

test("required and requires lock only entry, active dependencies, and format-2 library integrity files", async () => {
  // 1. Same folder: entry + active include are required; sibling unused file, sibling comment file, and clipboard stay optional.
  const folder = new Map([
    ["/amp/main.sp", () => new Blob(["* amp\n.include \"bias.inc\"\nR1 a 0 1k\n.end\n"])],
    ["/amp/bias.inc", () => new Blob(["* bias\n"])],
    ["/amp/scratch.sp", () => new Blob(["* scratch\n"])],
    ["/amp/main.sp.comment.rnl", () => new Blob(["* notes\n.include \"main.sp\"\n"])],
  ]);
  const ampSource = { path: "/amp/main.sp", name: "main.sp", files: folder };
  const ampDoc = {
    path: "/amp/main.sp",
    files: [
      { path: "main.sp", text: "* amp\n.include \"bias.inc\"\nR1 a 0 1k\n.end\n" },
      { path: "bias.inc", text: "* bias\n" },
    ],
  };
  const clip = { name: "clipboard.sp", text: "* clip\n", temporary: true };
  const folderPrepared = prepareProjectFiles({
    items: [
      { path: "/amp/main.sp", name: "main.sp", opened: true, source: ampSource },
      { path: "/amp/scratch.sp", name: "scratch.sp", opened: true, source: { path: "/amp/scratch.sp", name: "scratch.sp", files: folder } },
    ],
    temporary: clip,
  }, ampSource, ampDoc, () => null);
  const byPath = new Map(folderPrepared.files.map((f) => [f.path, f]));
  assert.equal(byPath.get("/amp/main.sp").required, true);
  assert.deepEqual(byPath.get("/amp/main.sp").requires, ["/amp/bias.inc"]);
  assert.equal(byPath.get("/amp/bias.inc").required, true);
  assert.equal(byPath.get("/amp/scratch.sp").required, false);
  assert.equal(byPath.get("/amp/main.sp.comment.rnl").required, false);
  assert.deepEqual(byPath.get("/amp/main.sp.comment.rnl").requires, ["/amp/main.sp"]);
  assert.equal(byPath.get("<temporary>/clipboard.sp").required, false);

  // 2. Clipboard IS required when it is the current entry itself.
  const clipDoc = { path: "clipboard.sp", files: [{ path: "clipboard.sp", text: "* clip\n" }] };
  const clipPrepared = prepareProjectFiles({ items: [], temporary: clip }, clip, clipDoc, () => null);
  assert.equal(clipPrepared.files.find((f) => f.path === "<temporary>/clipboard.sp").required, true);

  // 3. Format-2 library: manifest, transitive bound units/symbols, and library packages are required; unused units/files stay optional.
  const libMap = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/pkgs/std.rnl", () => new Blob(["* pkg\n"])],
    ["/lib/top/main.sp", () => new Blob(["* top\nX1 a 0 mid\n.end\n"])],
    ["/lib/mid/mid.sp", () => new Blob(["* mid\n.subckt mid a b\nX2 a b leaf\n.ends\n"])],
    ["/lib/leaf/leaf.sp", () => new Blob(["* leaf\n.subckt leaf a b\nR1 a b 1k\n.ends\n"])],
    ["/lib/leaf/leaf.sym.rnl", () => new Blob(["* sym\n"])],
    ["/lib/extra/unused.sp", () => new Blob(["* unused\n"])],
  ]);
  const lib = libraryOf({
    format: 2,
    entries: ["top"],
    packageDirs: ["pkgs"],
    units: {
      top: { dir: "top", entry: "main.sp", uses: { mid: "mid" } },
      mid: { dir: "mid", entry: "mid.sp", definitions: ["mid"], uses: { leaf: "leaf" } },
      leaf: { dir: "leaf", entry: "leaf.sp", definitions: ["leaf"], symbol: "leaf/leaf.sym.rnl" },
      unused: { dir: "extra", entry: "unused.sp" },
    },
  }, "/lib", (p) => ({ path: p, name: p.split("/").pop(), files: libMap }), "rnl-library.json");
  const topSource = unitSource(lib, "top");
  const topDoc = { path: "/lib/top/main.sp", files: [{ path: "main.sp", text: "* top\nX1 a 0 mid\n.end\n" }] };
  const libPrepared = prepareProjectFiles({
    items: [{ path: topSource.path, name: topSource.name, opened: true, source: topSource }],
    temporary: null,
  }, topSource, topDoc, () => null);
  const libByPath = new Map(libPrepared.files.map((f) => [f.path, f]));
  assert.equal(libByPath.get("/lib/top/main.sp").required, true);
  assert.equal(libByPath.get("/lib/rnl-library.json").required, true);
  assert.equal(libByPath.get("/lib/pkgs/std.rnl").required, true);
  assert.equal(libByPath.get("/lib/mid/mid.sp").required, true);
  assert.equal(libByPath.get("/lib/leaf/leaf.sp").required, true);
  assert.equal(libByPath.get("/lib/leaf/leaf.sym.rnl").required, true);
  assert.equal(libByPath.get("/lib/extra/unused.sp").required, false);
  assert.deepEqual(libByPath.get("/lib/top/main.sp").requires.sort(), [
    "/lib/leaf/leaf.sp",
    "/lib/leaf/leaf.sym.rnl",
    "/lib/mid/mid.sp",
  ]);

  // 4. <bundled> packages in doc.files are never listed in requires; standalone optional comment files still export cleanly;
  //    a required comment file whose sourceOwner is missing throws rather than silently dropping the dependency.
  const docWithBundled = {
    path: "/amp/main.sp",
    files: [
      { path: "main.sp", text: "* amp\n.include \"bias.inc\"\nR1 a 0 1k\n.end\n" },
      { path: "bias.inc", text: "* bias\n" },
      { path: "<bundled>/std/analog.rnl", text: "* std\n" },
    ],
  };
  const orphanOpt = {
    path: "/lone.sp.comment.rnl",
    name: "lone.sp.comment.rnl",
    opened: true,
    read: () => new Blob(["* orphan\n.include \"lone.sp\"\n"]),
    source: { path: "/lone.sp.comment.rnl", name: "lone.sp.comment.rnl", files: new Map([["/lone.sp.comment.rnl", () => new Blob(["* orphan\n.include \"lone.sp\"\n"])]]) },
  };
  const bundledPrepared = prepareProjectFiles({
    items: [
      { path: "/amp/main.sp", name: "main.sp", opened: true, source: ampSource },
      orphanOpt,
    ],
    temporary: null,
  }, ampSource, docWithBundled, () => null);
  const bundledMap = new Map(bundledPrepared.files.map((f) => [f.path, f]));
  assert.deepEqual(bundledMap.get("/amp/main.sp").requires, ["/amp/bias.inc"]);
  assert.equal(bundledMap.get("/lone.sp.comment.rnl").required, false);
  assert.equal(bundledMap.get("/lone.sp.comment.rnl").requires, undefined);

  const missingOwner = { path: "/gone.sp", name: "gone.sp" };
  const activeSide = {
    path: "/gone.sp.comment.rnl",
    name: "gone.sp.comment.rnl",
    files: new Map([["/gone.sp.comment.rnl", () => new Blob(["* review\n.include \"gone.sp\"\n"])]]),
  };
  assert.throws(
    () => prepareProjectFiles({ items: [{ path: "/gone.sp.comment.rnl", name: "gone.sp.comment.rnl", opened: true, source: activeSide, owner: missingOwner }], temporary: null, sourceOwner: missingOwner }, activeSide, null, () => null),
    /Missing project dependency \/gone\.sp\./,
  );
});

test("P1-A unified pool resolution: popup /<pool> snapshots, cross-library format-2 deps, poolSourceFor disambiguation, and ambiguity blocking", async () => {
  const bomShared = Buffer.from("\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  const bomSharedB = Buffer.from("\ufeff* cellB\r\n.subckt leaf a b\r\nR2 a b 77k\r\n.ends\r\n");
  const mainText = '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';

  // 1. New Window snapshot where entry.files holds a `/<pool>/pkg/shared.inc` key must NOT drop the real pool row.
  const pkgFiles = new Map([["/pkg/shared.inc", () => new Blob([bomShared])]]);
  const pkgSource = { path: "/pkg/shared.inc", name: "pkg/shared.inc", files: pkgFiles, fromPool: true };
  const pkgItem = { path: "/pkg/shared.inc", name: "pkg/shared.inc", read: () => new Blob([bomShared]), source: pkgSource };
  const popMainFiles = new Map([
    ["/main.sp", () => new Blob([mainText])],
    ["/<pool>/pkg/shared.inc", () => new Blob(["* decoded without bom\n"])],
  ]);
  const popMainSource = { path: "/main.sp", name: "main.sp", files: popMainFiles };
  const popMainItem = { path: "/main.sp", name: "main.sp", opened: true, read: () => popMainFiles.get("/main.sp")(), source: popMainSource };
  const popDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainText },
      { path: "<pool>/pkg/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const popPrepared = prepareProjectFiles({ items: [pkgItem, popMainItem], temporary: null }, popMainSource, popDoc, () => null);
  assert.deepEqual(popPrepared.pool, ["/pkg/shared.inc", "/main.sp"]);
  assert.deepEqual(popPrepared.items.map((i) => i.path), ["/pkg/shared.inc", "/main.sp"]);
  const popSharedFile = popPrepared.files.find((f) => f.path === "/pkg/shared.inc");
  assert.equal(popSharedFile.required, true);
  assert.equal(popSharedFile.source, pkgSource);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(popPrepared.files)), "pkg/shared.inc"), bomShared);

  // 2. Cross-format-2-library unit used via `<pool>/library/block/shared.inc`: pulls ONLY that single file
  //    with raw BOM/CRLF bytes and pool membership, leaving the format-2 manifest & unrelated units isolated.
  const lib1Map = new Map([
    ["/library/rnl-library.json", () => new Blob(["{}"])],
    ["/library/block/shared.inc", () => new Blob([bomShared])],
    ["/library/other/unused.sp", () => new Blob(["* unused\n"])],
  ]);
  const lib1 = libraryOf({
    format: 2,
    entries: ["mod"],
    units: {
      mod: { dir: "block", entry: "shared.inc", definitions: ["leaf"] },
      unused: { dir: "other", entry: "unused.sp" },
    },
  }, "/library", (p) => ({ path: p, name: p.slice(1), files: lib1Map }), "rnl-library.json");
  const modSource = unitSource(lib1, "mod");
  const modItem = makePoolItem(modSource);
  const plainFiles = new Map([["/main.sp", () => new Blob([mainText])]]);
  const plainSource = { path: "/main.sp", name: "main.sp", files: plainFiles };
  const plainItem = makePoolItem(plainSource);
  const libPoolDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainText },
      { path: "<pool>/library/block/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const libPoolPrepared = prepareProjectFiles({ items: [modItem, plainItem], temporary: null }, plainSource, libPoolDoc, () => null);
  assert.deepEqual(libPoolPrepared.pool, ["/library/block/shared.inc", "/main.sp"]);
  assert.deepEqual(libPoolPrepared.files.map((f) => f.path).sort(), ["/library/block/shared.inc", "/main.sp"]);
  assert.equal(libPoolPrepared.files.find((f) => f.path === "/library/block/shared.inc").source, modSource);
  assert.equal(libPoolPrepared.files.find((f) => f.path === "/library/block/shared.inc").required, true);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(libPoolPrepared.files)), "library/block/shared.inc"), bomShared);

  // 3. Two competing format-2 libraries at `/library/block/shared.inc`:
  //    - Without `poolSourceFor`, blocks ambiguous export;
  //    - With `snapshot.poolSourceFor(path)` returning the actual build provider, selects that exact reader cleanly.
  const lib2Map = new Map([
    ["/library/rnl-library.json", () => new Blob(["{}"])],
    ["/library/block/shared.inc", () => new Blob([bomSharedB])],
  ]);
  const lib2 = libraryOf({
    format: 2,
    entries: ["mod"],
    units: { mod: { dir: "block", entry: "shared.inc", definitions: ["leaf"] } },
  }, "/library", (p) => ({ path: p, name: p.slice(1), files: lib2Map }), "rnl-library.json");
  const mod2Source = unitSource(lib2, "mod");
  const mod2Item = makePoolItem(mod2Source);
  assert.throws(
    () => prepareProjectFiles({ items: [modItem, mod2Item, plainItem], temporary: null }, plainSource, libPoolDoc, () => null),
    /Conflicting library files at \/library\/block\/shared\.inc\./,
  );
  const disambiguated = prepareProjectFiles(
    { items: [modItem, mod2Item, plainItem], temporary: null, poolSourceFor: (p) => (p === "/library/block/shared.inc" ? mod2Source : null) },
    plainSource,
    libPoolDoc,
    () => null,
  );
  assert.deepEqual(disambiguated.pool, ["/library/block/shared.inc", "/main.sp"]);
  assert.equal(disambiguated.files.find((f) => f.path === "/library/block/shared.inc").source, mod2Source);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(disambiguated.files)), "library/block/shared.inc"), bomSharedB);

  // 4. Evicted/external pool source returned by `poolSourceFor` still enters `pool` and `items` before entry.
  const extFiles = new Map([["/ext/dep.inc", () => new Blob([bomShared])]]);
  const extSource = { path: "/ext/dep.inc", name: "ext/dep.inc", files: extFiles };
  const extDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainText },
      { path: "<pool>/ext/dep.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const extPrepared = prepareProjectFiles(
    { items: [plainItem], temporary: null, poolSourceFor: (p) => (p === "/ext/dep.inc" ? extSource : null) },
    plainSource,
    extDoc,
    () => null,
  );
  assert.deepEqual(extPrepared.pool, ["/ext/dep.inc", "/main.sp"]);
  assert.equal(extPrepared.files.find((f) => f.path === "/ext/dep.inc").source, extSource);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(extPrepared.files)), "ext/dep.inc"), bomShared);
});

test("P1-B unified whole-archive sidecar ownership: third-entry export excludes A's mismatched sidecars, blocks required mismatch, and preserves valid pairs with file.source", async () => {
  const mapA = new Map([
    ["/main.sp", () => new Blob(["* A 1k\nR1 a 0 1k\n.end\n"])],
    ["/off.inc", () => new Blob(["* A off 7k\n"])],
    ["/main.sp.comment.rnl", () => new Blob(["* A review\n.include \"main.sp\"\n"])],
  ]);
  const srcA = { path: "/main.sp", name: "main.sp", files: mapA };
  const sideRowA = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: new Map([["/main.sp.comment.rnl", () => new Blob(["* A borrow\n.include \"main.sp\"\n"])]]), fromPool: true };
  const itemSideBorrowedA = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", owner: srcA, read: () => new Blob(["* A borrow\n.include \"main.sp\"\n"]), source: sideRowA };
  const itemSideCreatedSameWinA = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", opened: true, read: () => mapA.get("/main.sp.comment.rnl")(), source: { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: mapA } };

  const mapB = new Map([
    ["/main.sp", () => new Blob(["* B 99k\nR1 a 0 99k\n.end\n"])],
    ["/off.inc", () => new Blob(["* B off 98k\n"])],
  ]);
  const srcB = { path: "/main.sp", name: "main.sp", files: mapB };
  const itemB = { path: "/main.sp", name: "main.sp", opened: true, read: () => mapB.get("/main.sp")(), source: srcB };

  const mapC = new Map([["/third.sp", () => new Blob(["* third\n.include \"main.sp\"\n.end\n"])]]);
  const srcC = { path: "/third.sp", name: "third.sp", files: mapC };
  const itemC = { path: "/third.sp", name: "third.sp", opened: true, read: () => mapC.get("/third.sp")(), source: srcC };
  const docCDep = {
    path: "/third.sp",
    files: [
      { path: "third.sp", text: "* third\n.include \"main.sp\"\n.end\n" },
      { path: "<pool>/main.sp", text: "* B 99k\nR1 a 0 99k\n.end\n" },
    ],
  };
  const docCPlain = { path: "/third.sp", files: [{ path: "third.sp", text: "* third\nR3 b 0 3k\n.end\n" }] };

  // 1. thirdBorrowDep: third.sp depends on B/main.sp; A's borrowed sidecar is excluded, B is kept as required.
  const thirdBorrow = prepareProjectFiles(
    { items: [itemSideBorrowedA, itemB, itemC], temporary: null, poolSourceFor: (p) => (p === "/main.sp" ? srcB : null) },
    srcC,
    docCDep,
    () => null,
  );
  assert.deepEqual(thirdBorrow.files.map((f) => f.path).sort(), ["/main.sp", "/off.inc", "/third.sp"]);
  assert.equal(thirdBorrow.files.find((f) => f.path === "/main.sp").required, true);
  assert.equal(thirdBorrow.files.find((f) => f.path === "/main.sp").source, srcB);

  // 2. thirdPair / thirdPopup (explicit owner A) & thirdCreated (same-window mapA, owner === null):
  //    third.sp has no include of main.sp; B is optional extra, A's sidecar is excluded, and B's off.inc is untouched.
  for (const sideItem of [itemSideBorrowedA, itemSideCreatedSameWinA]) {
    const res = prepareProjectFiles({ items: [itemB, sideItem, itemC], temporary: null }, srcC, docCPlain, () => null);
    assert.deepEqual(res.files.map((f) => f.path).sort(), ["/main.sp", "/off.inc", "/third.sp"]);
    assert.equal(res.files.find((f) => f.path === "/main.sp").required, false);
    assert.equal(await (await res.files.find((f) => f.path === "/off.inc").read()).text(), "* B off 98k\n");
  }

  // 3. Orphan opened sidecar (zipMissing under third.sp) must not silently bind to B/main.sp.
  const orphanSide = {
    path: "/main.sp.comment.rnl",
    name: "main.sp.comment.rnl",
    opened: true,
    read: () => new Blob(["* orphan\n.include \"main.sp\"\n"]),
    source: { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: new Map([["/main.sp.comment.rnl", () => new Blob(["* orphan\n.include \"main.sp\"\n"])]]) },
  };
  const thirdOrphan = prepareProjectFiles({ items: [orphanSide, itemB, itemC], temporary: null }, srcC, docCPlain, () => null);
  assert.equal(thirdOrphan.files.some((f) => f.path === "/main.sp.comment.rnl"), false);

  // 4. Required comment ownership conflict: third.sp explicitly includes BOTH B/main.sp and A's sidecar -> throws!
  const docCConflict = {
    path: "/third.sp",
    files: [
      { path: "third.sp", text: "* third\n.include \"main.sp\"\n.include \"main.sp.comment.rnl\"\n.end\n" },
      { path: "<pool>/main.sp", text: "* B 99k\nR1 a 0 99k\n.end\n" },
      { path: "<pool>/main.sp.comment.rnl", text: "* A borrow\n.include \"main.sp\"\n" },
    ],
  };
  assert.throws(
    () => prepareProjectFiles({ items: [itemSideBorrowedA, itemB, itemC], temporary: null }, srcC, docCConflict, () => null),
    /Conflicting comment file ownership at \/main\.sp\.comment\.rnl\./,
  );

  // 5. Valid borrowed sidecar (`fmtZipExtra`: sidecar owned by srcB, exporting under third.sp) is KEPT
  //    with `requires: ["/main.sp"]` and `file.source === sideRowB` so formats.js can resolve `formatSource`.
  const sideRowB = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", files: new Map([["/main.sp.comment.rnl", () => new Blob(["* B loan\n.include \"main.sp\"\n"])]]), fromPool: true };
  const itemSideBorrowedB = { path: "/main.sp.comment.rnl", name: "main.sp.comment.rnl", owner: srcB, read: () => new Blob(["* B loan\n.include \"main.sp\"\n"]), source: sideRowB };
  const validExtra = prepareProjectFiles({ items: [itemSideBorrowedB, itemB, itemC], temporary: null }, srcC, docCPlain, () => null);
  const fSideB = validExtra.files.find((f) => f.path === "/main.sp.comment.rnl");
  assert.ok(fSideB);
  assert.equal(fSideB.required, false);
  assert.equal(fSideB.source, sideRowB);
  assert.deepEqual(fSideB.requires, ["/main.sp"]);
  assert.equal(validExtra.files.find((f) => f.path === "/main.sp").source, srcB);

  // 6. Temporary clipboard source without `.text` (collection-backed after popup) stays single `<temporary>/`
  //    entry without duplicating `/clipboard.sp`, while a real `/clipboard.sp` file in `items` stays untouched.
  const clipSource = {
    name: "clipboard.sp",
    path: "/clipboard.sp",
    temporary: true,
    files: new Map([["/clipboard.sp", () => new Blob(["* CLIP-PRIVATE\n"])]]),
  };
  const realClipboardItem = {
    path: "/clipboard.sp",
    name: "clipboard.sp",
    opened: true,
    read: () => new Blob(["* real user file\n"]),
    source: { path: "/clipboard.sp", name: "clipboard.sp", files: new Map([["/clipboard.sp", () => new Blob(["* real user file\n"])]]) },
  };
  const clipRes = prepareProjectFiles({ items: [itemC], temporary: clipSource }, clipSource, { path: "/clipboard.sp", files: [{ path: "clipboard.sp", text: "* CLIP-PRIVATE\n" }] }, () => null);
  assert.deepEqual(clipRes.files.map((f) => f.path).sort(), ["/third.sp", "<temporary>/clipboard.sp"]);
  assert.equal(clipRes.files.find((f) => f.path === "<temporary>/clipboard.sp").source, clipSource);
  const clipAfterSwitch = prepareProjectFiles({ items: [realClipboardItem, itemC], temporary: clipSource }, srcC, docCPlain, () => null);
  assert.equal(await (await clipAfterSwitch.files.find((f) => f.path === "<temporary>/clipboard.sp").read()).text(), "* CLIP-PRIVATE\n");
  assert.equal(await (await clipAfterSwitch.files.find((f) => f.path === "/clipboard.sp").read()).text(), "* real user file\n");
});

test("fromPool unprefixed dependencies keep raw bytes, original pool order, nested/library/draft deps, while ordinary entries still prefer own siblings", async () => {
  const bomShared = Buffer.from("\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  const bomMore = Buffer.from("\ufeff* intermediate\r\n.include \"shared.inc\"\r\n");
  const bomOwnSibling = Buffer.from("\ufeff* owned 23k\r\n.subckt leaf a b\r\nR2 a b 23k\r\n.ends\r\n");
  const mainExplicit = '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';
  const mainNested = '* Title\n.include "more.inc"\nX1 a 0 leaf\n.end\n';

  const pkgSource = { path: "/pkg/shared.inc", name: "pkg/shared.inc", files: new Map([["/pkg/shared.inc", () => new Blob([bomShared])]]), fromPool: true };
  const pkgItem = { path: "/pkg/shared.inc", name: "pkg/shared.inc", read: () => new Blob([bomShared]), source: pkgSource };
  const moreSource = { path: "/more.inc", name: "more.inc", files: new Map([["/more.inc", () => new Blob([bomMore])]]), fromPool: true };
  const moreItem = { path: "/more.inc", name: "more.inc", read: () => new Blob([bomMore]), source: moreSource };
  const keepSource = { path: "/keep.inc", name: "keep.inc", files: new Map([["/keep.inc", () => new Blob(["* spare\n"])]]), fromPool: true };
  const keepItem = { path: "/keep.inc", name: "keep.inc", read: () => new Blob(["* spare\n"]), source: keepSource };
  const rowMainSource = { path: "/main.sp", name: "main.sp", files: new Map([["/main.sp", () => new Blob([mainExplicit])]]), fromPool: true };
  const rowMainItem = { path: "/main.sp", name: "main.sp", read: () => new Blob([mainExplicit]), source: rowMainSource };

  // 1. rowFull / rowAuto (unprefixed `pkg/shared.inc` under `fromPool: true`), tested both with and without `poolSourceFor`.
  const rowDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainExplicit },
      { path: "pkg/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  for (const poolSourceFor of [(p) => (p === "/pkg/shared.inc" ? pkgSource : null), null]) {
    const res = prepareProjectFiles(
      { items: [pkgItem, rowMainItem, keepItem], temporary: null, poolSourceFor },
      rowMainSource,
      rowDoc,
      () => null,
    );
    assert.deepEqual(res.pool, ["/pkg/shared.inc", "/main.sp", "/keep.inc"]);
    assert.deepEqual(res.items.map((i) => i.path), ["/pkg/shared.inc", "/main.sp", "/keep.inc"]);
    const sharedFile = res.files.find((f) => f.path === "/pkg/shared.inc");
    assert.equal(sharedFile.required, true);
    assert.equal(sharedFile.source, pkgSource);
    assert.equal(res.files.find((f) => f.path === "/keep.inc").required, false);
    assert.deepEqual(res.files.find((f) => f.path === "/main.sp").requires, ["/pkg/shared.inc"]);
    assert.deepEqual(rawBytes(await unzip(await libraryZip(res.files)), "pkg/shared.inc"), bomShared);
  }

  // 2. Nested unprefixed includes under `fromPool` (`main.sp -> more.inc -> pkg/shared.inc`) + unapplied draft edit on `main.sp`.
  const nestedDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainNested },
      { path: "more.inc", text: "* intermediate\r\n.include \"shared.inc\"\r\n" },
      { path: "pkg/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const nestedRes = prepareProjectFiles(
    {
      items: [pkgItem, moreItem, rowMainItem, keepItem],
      temporary: null,
      poolSourceFor: (p) => (p === "/pkg/shared.inc" ? pkgSource : p === "/more.inc" ? moreSource : null),
    },
    rowMainSource,
    nestedDoc,
    (p) => (p === "main.sp" ? mainNested : null),
    { "main.sp": mainNested },
  );
  assert.deepEqual(nestedRes.pool, ["/pkg/shared.inc", "/more.inc", "/main.sp", "/keep.inc"]);
  assert.equal(nestedRes.files.find((f) => f.path === "/pkg/shared.inc").required, true);
  assert.equal(nestedRes.files.find((f) => f.path === "/more.inc").required, true);
  assert.deepEqual(nestedRes.files.find((f) => f.path === "/main.sp").requires, ["/more.inc", "/pkg/shared.inc"]);
  const nestedOut = await unzip(await libraryZip(nestedRes.files));
  assert.deepEqual(rawBytes(nestedOut, "pkg/shared.inc"), bomShared);
  assert.deepEqual(rawBytes(nestedOut, "more.inc"), bomMore);
  assert.equal(text(nestedOut, "main.sp"), mainNested);

  // 3. Cross-format-2-library unit referenced unprefixed from a `fromPool` entry pulls ONLY that single file,
  //    and blocks when two format-2 libraries conflict without `poolSourceFor`.
  const lib1Map = new Map([
    ["/library/rnl-library.json", () => new Blob(["{}"])],
    ["/library/block/shared.inc", () => new Blob([bomShared])],
  ]);
  const lib1 = libraryOf({
    format: 2,
    entries: ["mod"],
    units: { mod: { dir: "block", entry: "shared.inc", definitions: ["leaf"] } },
  }, "/library", (p) => ({ path: p, name: p.slice(1), files: lib1Map }), "rnl-library.json");
  const mod1 = unitSource(lib1, "mod");
  const lib2Map = new Map([
    ["/library/rnl-library.json", () => new Blob(["{}"])],
    ["/library/block/shared.inc", () => new Blob([bomOwnSibling])],
  ]);
  const lib2 = libraryOf({
    format: 2,
    entries: ["mod"],
    units: { mod: { dir: "block", entry: "shared.inc", definitions: ["leaf"] } },
  }, "/library", (p) => ({ path: p, name: p.slice(1), files: lib2Map }), "rnl-library.json");
  const mod2 = unitSource(lib2, "mod");
  const rowLibDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainExplicit },
      { path: "library/block/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const rowLibRes = prepareProjectFiles(
    { items: [makePoolItem(mod1), rowMainItem], temporary: null, poolSourceFor: (p) => (p === "/library/block/shared.inc" ? mod1 : null) },
    rowMainSource,
    rowLibDoc,
    () => null,
  );
  assert.deepEqual(rowLibRes.pool, ["/library/block/shared.inc", "/main.sp"]);
  assert.deepEqual(rowLibRes.files.map((f) => f.path).sort(), ["/library/block/shared.inc", "/main.sp"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(rowLibRes.files)), "library/block/shared.inc"), bomShared);
  assert.throws(
    () => prepareProjectFiles({ items: [makePoolItem(mod1), makePoolItem(mod2), rowMainItem], temporary: null }, rowMainSource, rowLibDoc, () => null),
    /Conflicting library files at \/library\/block\/shared\.inc\./,
  );

  // 4. Control: ordinary non-`fromPool` entry owning sibling `/shared.inc` (23k) STILL wins over pool `/shared.inc` (13k).
  const poolShared = { path: "/shared.inc", name: "shared.inc", files: new Map([["/shared.inc", () => new Blob([bomShared])]]), fromPool: true };
  const poolSharedItem = { path: "/shared.inc", name: "shared.inc", read: () => new Blob([bomShared]), source: poolShared };
  const ownFolder = new Map([
    ["/main.sp", () => new Blob([mainExplicit])],
    ["/shared.inc", () => new Blob([bomOwnSibling])],
  ]);
  const ordinarySource = { path: "/main.sp", name: "main.sp", files: ownFolder };
  const ordinaryDoc = {
    path: "/main.sp",
    files: [
      { path: "main.sp", text: mainExplicit },
      { path: "shared.inc", text: "* owned 23k\r\n.subckt leaf a b\r\nR2 a b 23k\r\n.ends\r\n" },
    ],
  };
  const ordinaryRes = prepareProjectFiles(
    { items: [poolSharedItem, makePoolItem(ordinarySource)], temporary: null, poolSourceFor: () => null },
    ordinarySource,
    ordinaryDoc,
    () => null,
  );
  assert.deepEqual(ordinaryRes.pool, ["/main.sp"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(ordinaryRes.files)), "shared.inc"), bomOwnSibling);

  // 5. Control: reopened project (`fromPool: true`, all files share the same collection) keeps original pool and raw bytes.
  const projAll = new Map([
    ["/proj/pkg/shared.inc", () => new Blob([bomShared])],
    ["/proj/main.sp", () => new Blob([mainExplicit])],
  ]);
  const projShared = { path: "/proj/pkg/shared.inc", name: "proj/pkg/shared.inc", files: projAll, fromPool: true };
  const projMain = { path: "/proj/main.sp", name: "proj/main.sp", files: projAll, fromPool: true };
  const projDoc = {
    path: "/proj/main.sp",
    files: [
      { path: "main.sp", text: mainExplicit },
      { path: "pkg/shared.inc", text: "* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const projRes = prepareProjectFiles(
    {
      items: [makePoolItem(projShared, false), makePoolItem(projMain, false)],
      temporary: null,
      poolSourceFor: (p) => (p === "/proj/pkg/shared.inc" ? projShared : null),
    },
    projMain,
    projDoc,
    () => null,
  );
  assert.deepEqual(projRes.pool, ["/proj/pkg/shared.inc", "/proj/main.sp"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(projRes.files)), "proj/pkg/shared.inc"), bomShared);
});

test("bound unit readings lock pool, relative, searchPaths, and multi-hop dependencies with raw bytes and reopen-safe pool order", async () => {
  const bom13k = Buffer.from("\ufeff* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  const bom97k = Buffer.from("\ufeff* leaf 97k\r\n.subckt leaf a b\r\nR2 a b 97k\r\n.ends\r\n");
  const latinTip = Buffer.from("* caf\xe9 tip\r\n.subckt tip a b\r\nRT a b 13k\r\n.ends\r\n", "latin1");
  const bom11k = Buffer.from("\ufeff* local 11k\r\n.subckt local_s a b\r\nR1 a b 11k\r\n.ends\r\n");
  const mainText = "* Top\nX2 b 0 cell\n.end\n";
  const cellText = "* Cell\n.include \"shared.inc\"\n.subckt cell a b\nX3 a b leaf\nRB a b 2k\n.ends\n";

  // 1. Dual: visited bound unit reads /<pool>/a/shared.inc while /z/shared.inc is an extra.
  //    a/shared.inc must be locked (required + requires), keep exact raw bytes and original pool order; z stays optional.
  const dualLibFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob([mainText])],
    ["/lib/b/cell.sp", () => new Blob([cellText])],
  ]);
  const dualManifest = {
    format: 2,
    entries: ["tb"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
      b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
    },
  };
  const dualLib = libraryOf(dualManifest, "/lib", (p) => ({ path: p, name: p.slice(1), files: dualLibFiles }), "rnl-library.json");
  const dualTb = unitSource(dualLib, "tb");
  const dualB = unitSource(dualLib, "b");
  const aSharedSrc = { path: "/a/shared.inc", name: "a/shared.inc", files: new Map([["/a/shared.inc", () => new Blob([bom13k])]]), fromPool: true };
  const zSharedSrc = { path: "/z/shared.inc", name: "z/shared.inc", files: new Map([["/z/shared.inc", () => new Blob([bom97k])]]), fromPool: true };
  const aItem = makePoolItem(aSharedSrc, false);
  const zItem = makePoolItem(zSharedSrc, false);
  const dualDoc = { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }] };
  const dualBDoc = {
    path: "/lib/b/cell.sp",
    files: [
      { path: "cell.sp", text: cellText },
      { path: "/<pool>/a/shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const dualRes = prepareProjectFiles(
    {
      items: [aItem, zItem, makePoolItem(dualTb), makePoolItem(dualB)],
      temporary: null,
      unitReadings: [{
        id: "b",
        source: dualB,
        document: dualBDoc,
        poolSourceFor: (p) => (p === "/a/shared.inc" ? aSharedSrc : null),
        edits: new Map(),
      }],
    },
    dualTb,
    dualDoc,
    () => null,
  );
  assert.deepEqual(dualRes.pool, ["/a/shared.inc", "/z/shared.inc", "/lib/tb/main.sp", "/lib/b/cell.sp"]);
  const dualMap = new Map(dualRes.files.map((f) => [f.path, f]));
  assert.equal(dualMap.get("/a/shared.inc").required, true);
  assert.equal(dualMap.get("/a/shared.inc").source, aSharedSrc);
  assert.equal(dualMap.get("/z/shared.inc").required, false);
  assert.deepEqual(dualMap.get("/lib/b/cell.sp").requires, ["/a/shared.inc"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(dualRes.files)), "a/shared.inc"), bom13k);

  // Ambiguous pool providers at /a/shared.inc without poolSourceFor must throw instead of guessing.
  const aDupSrc = { path: "/a/shared.inc", name: "a/shared.inc", files: new Map([["/a/shared.inc", () => new Blob([bom97k])]]), fromPool: true };
  assert.throws(
    () => prepareProjectFiles(
      {
        items: [aItem, makePoolItem(aDupSrc, false), makePoolItem(dualTb), makePoolItem(dualB)],
        temporary: null,
        unitReadings: [{ id: "b", source: dualB, document: dualBDoc, poolSourceFor: () => null, edits: new Map() }],
      },
      dualTb,
      dualDoc,
      () => null,
    ),
    /Conflicting library files at \/a\/shared\.inc\./,
  );

  // 2. Branch & BranchSwap: bound unit's own relative /lib/b/shared.inc is locked, keeps raw bytes,
  //    and is promoted into `pool` after existing items (leaving extra /shared.inc optional).
  const branchFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob([mainText])],
    ["/lib/b/cell.sp", () => new Blob([cellText])],
    ["/lib/b/shared.inc", () => new Blob([bom13k])],
  ]);
  const branchLib = libraryOf(dualManifest, "/lib", (p) => ({ path: p, name: p.slice(1), files: branchFiles }), "rnl-library.json");
  const branchTb = unitSource(branchLib, "tb");
  const branchB = unitSource(branchLib, "b");
  const rootSwapSrc = { path: "/shared.inc", name: "shared.inc", files: new Map([["/shared.inc", () => new Blob([bom97k])]]), fromPool: true };
  const branchBDoc = {
    path: "/lib/b/cell.sp",
    files: [
      { path: "cell.sp", text: cellText },
      { path: "shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
    ],
  };
  const branchRes = prepareProjectFiles(
    {
      items: [makePoolItem(rootSwapSrc, false), makePoolItem(branchTb), makePoolItem(branchB)],
      temporary: null,
      unitReadings: [{ id: "b", source: branchB, document: branchBDoc, poolSourceFor: () => null, edits: new Map() }],
    },
    branchTb,
    dualDoc,
    () => null,
  );
  assert.deepEqual(branchRes.pool, ["/shared.inc", "/lib/tb/main.sp", "/lib/b/cell.sp", "/lib/b/shared.inc"]);
  const branchMap = new Map(branchRes.files.map((f) => [f.path, f]));
  assert.equal(branchMap.get("/lib/b/shared.inc").required, true);
  assert.equal(branchMap.get("/lib/b/shared.inc").source, branchB);
  assert.equal(branchMap.get("/shared.inc").required, false);
  assert.deepEqual(branchMap.get("/lib/b/cell.sp").requires, ["/lib/b/shared.inc"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(branchRes.files)), "lib/b/shared.inc"), bom13k);

  // 3. BranchSearch, BranchSearchSwap, and multi-unit searchPaths priority ordering:
  //    searchPaths hits precede unit-relative siblings (and follow manifest searchPaths order),
  //    while a pool hit in BranchSearchSwap locks the pool item and leaves models/shared.inc optional & out of pool.
  const searchManifest = {
    format: 2,
    entries: ["tb"],
    searchPaths: ["models1", "models2"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { u1: "u1", u2: "u2", unvisited: "unvisited" } },
      u1: { dir: "u1", entry: "u1.sp", definitions: ["u1"] },
      u2: { dir: "u2", entry: "u2.sp", definitions: ["u2"] },
      unvisited: { dir: "unvisited", entry: "u3.sp", definitions: ["u3"] },
    },
  };
  const searchFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob(["* Top\nX1 a 0 u1\nX2 b 0 u2\n.end\n"])],
    ["/lib/u1/u1.sp", () => new Blob(["* u1\n.include \"shared.inc\"\n.include \"m2.inc\"\n.subckt u1 a b\n.ends\n"])],
    ["/lib/u1/shared.inc", () => new Blob([bom11k])],
    ["/lib/u2/u2.sp", () => new Blob(["* u2\n.include \"shared.inc\"\n.subckt u2 a b\n.ends\n"])],
    ["/lib/models1/shared.inc", () => new Blob([bom13k])],
    ["/lib/models2/m2.inc", () => new Blob(["* models2\n"])],
    ["/lib/unvisited/u3.sp", () => new Blob(["* unvisited\n.subckt u3 a b\n.ends\n"])],
  ]);
  const searchLib = libraryOf(searchManifest, "/lib", (p) => ({ path: p, name: p.slice(1), files: searchFiles }), "rnl-library.json");
  const sTb = unitSource(searchLib, "tb");
  const sU1 = unitSource(searchLib, "u1");
  const sU2 = unitSource(searchLib, "u2");
  const searchRes = prepareProjectFiles(
    {
      items: [makePoolItem(sTb), makePoolItem(sU1), makePoolItem(sU2)],
      temporary: null,
      unitReadings: [
        {
          id: "u1",
          source: sU1,
          document: {
            path: "/lib/u1/u1.sp",
            files: [
              { path: "u1.sp", text: "* u1\n.include \"shared.inc\"\n.include \"m2.inc\"\n.subckt u1 a b\n.ends\n" },
              { path: "shared.inc", text: "* local 11k\r\n.subckt local_s a b\r\nR1 a b 11k\r\n.ends\r\n" },
              { path: "../models2/m2.inc", text: "* models2\n" },
            ],
          },
          poolSourceFor: () => null,
          edits: new Map(),
        },
        {
          id: "u2",
          source: sU2,
          document: {
            path: "/lib/u2/u2.sp",
            files: [
              { path: "u2.sp", text: "* u2\n.include \"shared.inc\"\n.subckt u2 a b\n.ends\n" },
              { path: "../models1/shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
            ],
          },
          poolSourceFor: () => null,
          edits: new Map(),
        },
      ],
    },
    sTb,
    { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: "* Top\nX1 a 0 u1\nX2 b 0 u2\n.end\n" }] },
    () => null,
  );
  // Existing visited units stay first, then models1 (searchPaths[0]), models2 (searchPaths[1]),
  // then u1's private relative sibling LAST; unvisited unit u3 is NEVER added to pool.
  assert.deepEqual(searchRes.pool, [
    "/lib/tb/main.sp",
    "/lib/u1/u1.sp",
    "/lib/u2/u2.sp",
    "/lib/models1/shared.inc",
    "/lib/models2/m2.inc",
    "/lib/u1/shared.inc",
  ]);
  const searchMap = new Map(searchRes.files.map((f) => [f.path, f]));
  assert.equal(searchMap.get("/lib/models1/shared.inc").required, true);
  assert.equal(searchMap.get("/lib/models2/m2.inc").required, true);
  assert.equal(searchMap.get("/lib/u1/shared.inc").required, true);
  assert.equal(searchRes.pool.includes("/lib/unvisited/u3.sp"), false);
  const searchZip = await unzip(await libraryZip(searchRes.files));
  assert.deepEqual(rawBytes(searchZip, "lib/models1/shared.inc"), bom13k);
  assert.deepEqual(rawBytes(searchZip, "lib/u1/shared.inc"), bom11k);

  // BranchSearchSwap: when pool /shared.inc won over models1/shared.inc, pool /shared.inc is locked
  // and unused models1/shared.inc stays optional and out of pool.
  const searchSwapRes = prepareProjectFiles(
    {
      items: [makePoolItem(rootSwapSrc, false), makePoolItem(sTb), makePoolItem(sU2)],
      temporary: null,
      unitReadings: [{
        id: "u2",
        source: sU2,
        document: {
          path: "/lib/u2/u2.sp",
          files: [
            { path: "u2.sp", text: "* u2\n.include \"shared.inc\"\n.subckt u2 a b\n.ends\n" },
            { path: "/<pool>/shared.inc", text: "* leaf 97k\r\n.subckt leaf a b\r\nR2 a b 97k\r\n.ends\r\n" },
          ],
        },
        poolSourceFor: (p) => (p === "/shared.inc" ? rootSwapSrc : null),
        edits: new Map(),
      }],
    },
    sTb,
    { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: "* Top\nX2 b 0 u2\n.end\n" }] },
    () => null,
  );
  assert.deepEqual(searchSwapRes.pool, ["/shared.inc", "/lib/tb/main.sp", "/lib/u2/u2.sp"]);
  const swapMap = new Map(searchSwapRes.files.map((f) => [f.path, f]));
  assert.equal(swapMap.get("/shared.inc").required, true);
  assert.equal(swapMap.get("/lib/models1/shared.inc").required, false);

  // 4. Multi-hop chain (X2 -> X3 -> X4): tb -> b -> c -> lib/c/tip.inc + ../common/helper.inc.
  const chainManifest = {
    format: 2,
    entries: ["tb"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
      b: { dir: "b", entry: "cell.sp", definitions: ["cell"], uses: { leaf: "c" } },
      c: { dir: "c", entry: "leaf.sp", definitions: ["leaf"] },
    },
  };
  const chainFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob([mainText])],
    ["/lib/b/cell.sp", () => new Blob(["* b\n.subckt cell a b\nX3 a b leaf\n.ends\n"])],
    ["/lib/c/leaf.sp", () => new Blob(["* c\n.include \"tip.inc\"\n.include \"../common/helper.inc\"\n.subckt leaf a b\nX4 a b tip\n.ends\n"])],
    ["/lib/c/tip.inc", () => new Blob([latinTip])],
    ["/lib/common/helper.inc", () => new Blob(["* helper\n"])],
  ]);
  const chainLib = libraryOf(chainManifest, "/lib", (p) => ({ path: p, name: p.slice(1), files: chainFiles }), "rnl-library.json");
  const cTb = unitSource(chainLib, "tb");
  const cB = unitSource(chainLib, "b");
  const cC = unitSource(chainLib, "c");
  const chainRes = prepareProjectFiles(
    {
      items: [makePoolItem(cTb), makePoolItem(cB), makePoolItem(cC)],
      temporary: null,
      unitReadings: [
        { id: "b", source: cB, document: { path: "/lib/b/cell.sp", files: [{ path: "cell.sp", text: "* b\n.subckt cell a b\nX3 a b leaf\n.ends\n" }] }, poolSourceFor: () => null, edits: new Map() },
        {
          id: "c",
          source: cC,
          document: {
            path: "/lib/c/leaf.sp",
            files: [
              { path: "leaf.sp", text: "* c\n.include \"tip.inc\"\n.include \"../common/helper.inc\"\n.subckt leaf a b\nX4 a b tip\n.ends\n" },
              { path: "tip.inc", text: latinTip.toString("latin1") },
              { path: "../common/helper.inc", text: "* helper\n" },
            ],
          },
          poolSourceFor: () => null,
          edits: new Map(),
        },
      ],
    },
    cTb,
    dualDoc,
    () => null,
  );
  assert.deepEqual(chainRes.pool, ["/lib/tb/main.sp", "/lib/b/cell.sp", "/lib/c/leaf.sp", "/lib/c/tip.inc", "/lib/common/helper.inc"]);
  const chainMap = new Map(chainRes.files.map((f) => [f.path, f]));
  assert.equal(chainMap.get("/lib/c/tip.inc").required, true);
  assert.equal(chainMap.get("/lib/common/helper.inc").required, true);
  assert.deepEqual(chainMap.get("/lib/c/leaf.sp").requires.sort(), ["/lib/c/tip.inc", "/lib/common/helper.inc"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(chainRes.files)), "lib/c/tip.inc"), latinTip);

  // 5. Main entry using searchPaths promotes the searchPaths file AND its transitive relative include to pool.
  const mainSearchFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob(["* Top\n.include \"top.inc\"\n.end\n"])],
    ["/lib/models1/top.inc", () => new Blob(["* top\n.include \"sub/deep.inc\"\n"])],
    ["/lib/models1/sub/deep.inc", () => new Blob([bom13k])],
  ]);
  const mainSearchLib = libraryOf({
    format: 2,
    entries: ["tb"],
    searchPaths: ["models1"],
    units: { tb: { dir: "tb", entry: "main.sp" } },
  }, "/lib", (p) => ({ path: p, name: p.slice(1), files: mainSearchFiles }), "rnl-library.json");
  const msTb = unitSource(mainSearchLib, "tb");
  const msDoc = {
    path: "/lib/tb/main.sp",
    files: [
      { path: "main.sp", text: "* Top\n.include \"top.inc\"\n.end\n", includes: [{ line: 2, file: 1 }] },
      { path: "../models1/top.inc", text: "* top\n.include \"sub/deep.inc\"\n", includes: [{ line: 2, file: 2 }] },
      { path: "../models1/sub/deep.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n", includes: [] },
    ],
  };
  const msRes = prepareProjectFiles({ items: [makePoolItem(msTb)], temporary: null }, msTb, msDoc, () => null);
  assert.deepEqual(msRes.pool, ["/lib/tb/main.sp", "/lib/models1/top.inc", "/lib/models1/sub/deep.inc"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(msRes.files)), "lib/models1/sub/deep.inc"), bom13k);
});

test("bound unit drafts, detached pool edit isolation, cross-reading conflicts, and desktop raw disk bytes", async () => {
  const bom13k = Buffer.from("\ufeff* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  const latinDisk = Buffer.from("* caf\xe9 disk\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n", "latin1");
  const draft15k = "* leaf 15k draft\n.subckt leaf a b\nR2 a b 15k\n.ends\n";
  const manifest = {
    format: 2,
    entries: ["tb"],
    searchPaths: ["models"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
      b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
    },
  };
  const mainText = "* Top\nX2 b 0 cell\n.end\n";
  const cellText = "* Cell\n.include \"shared.inc\"\n.subckt cell a b\nX3 a b leaf\n.ends\n";

  // 1. Draft in reading.edits overrides raw bytes, while detached pool otherEdits cannot clobber verified own file.
  const webFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob([mainText])],
    ["/lib/b/cell.sp", () => new Blob([cellText])],
    ["/lib/b/shared.inc", () => new Blob([bom13k])],
  ]);
  const webLib = libraryOf(manifest, "/lib", (p) => ({ path: p, name: p.slice(1), files: webFiles }), "rnl-library.json");
  const wTb = unitSource(webLib, "tb");
  const wB = unitSource(webLib, "b");
  const draftRes = prepareProjectFiles(
    {
      items: [makePoolItem(wTb), makePoolItem(wB)],
      temporary: null,
      unitReadings: [{
        id: "b",
        source: wB,
        document: { path: "/lib/b/cell.sp", files: [{ path: "cell.sp", text: cellText }, { path: "shared.inc", text: draft15k }] },
        poolSourceFor: () => null,
        edits: new Map([["/lib/b/shared.inc", draft15k]]),
      }],
    },
    wTb,
    { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }] },
    () => null,
    { "<pool>/lib/b/shared.inc": "* stale detached pool edit\n" },
  );
  const draftZip = await unzip(await libraryZip(draftRes.files));
  assert.equal(text(draftZip, "lib/b/shared.inc"), draft15k);

  // Detached pool edit in otherEdits must also NOT clobber an unedited bound-unit own file!
  const uneditedRes = prepareProjectFiles(
    {
      items: [makePoolItem(wTb), makePoolItem(wB)],
      temporary: null,
      unitReadings: [{
        id: "b",
        source: wB,
        document: {
          path: "/lib/b/cell.sp",
          files: [
            { path: "cell.sp", text: cellText },
            { path: "shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
          ],
        },
        poolSourceFor: () => null,
        edits: new Map(),
      }],
    },
    wTb,
    { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }] },
    () => null,
    { "<pool>/lib/b/shared.inc": "* stale detached pool edit\n" },
  );
  assert.deepEqual(rawBytes(await unzip(await libraryZip(uneditedRes.files)), "lib/b/shared.inc"), bom13k);

  // 2. Conflicting document text at same canonical path between main document and a bound unit reading throws.
  assert.throws(
    () => prepareProjectFiles(
      {
        items: [makePoolItem(wTb), makePoolItem(wB)],
        temporary: null,
        unitReadings: [{
          id: "b",
          source: wB,
          document: { path: "/lib/b/cell.sp", files: [{ path: "cell.sp", text: cellText }, { path: "shared.inc", text: "* 13k\n" }] },
          poolSourceFor: () => null,
          edits: new Map(),
        }],
      },
      wTb,
      { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }, { path: "<pool>/lib/b/shared.inc", text: "* 97k\n" }] },
      () => null,
    ),
    /Conflicting document files at \/lib\/b\/shared\.inc\./,
  );

  // 3. Desktop/Machine host (no source.files): unprefixed disk pool dep, searchPaths hit, and unit-relative file
  //    all preserve raw disk bytes via readPath/machineFile and maintain exact pool order.
  const disk = {
    "D:/a/pool.inc": bom13k,
    "D:/z/extra.inc": Buffer.from("* extra\n"),
    "D:/lib/rnl-library.json": Buffer.from(JSON.stringify(manifest)),
    "D:/lib/tb/main.sp": Buffer.from(mainText),
    "D:/lib/b/cell.sp": Buffer.from(cellText),
    "D:/lib/b/local.inc": latinDisk,
    "D:/lib/models/shared.inc": bom13k,
  };
  const diskSrc = (path, machineFile = false) => ({ path, name: path, ...(machineFile ? { machineFile: true } : {}) });
  const diskLib = libraryOf(manifest, "D:/lib", (p) => diskSrc(p), "rnl-library.json");
  const dTb = unitSource(diskLib, "tb");
  const dB = unitSource(diskLib, "b");
  const dPoolA = { path: "D:/a/pool.inc", name: "D:/a/pool.inc", source: diskSrc("D:/a/pool.inc", true), read: () => new Blob([bom13k]) };
  const dPoolZ = { path: "D:/z/extra.inc", name: "D:/z/extra.inc", source: diskSrc("D:/z/extra.inc", true), read: () => new Blob([disk["D:/z/extra.inc"]]) };
  const dRes = prepareProjectFiles(
    {
      items: [
        dPoolA,
        dPoolZ,
        { path: dTb.path, name: dTb.name, source: dTb, opened: true },
        { path: dB.path, name: dB.name, source: dB, opened: true },
      ],
      temporary: null,
      unitReadings: [{
        id: "b",
        source: dB,
        document: {
          path: "D:/lib/b/cell.sp",
          files: [
            { path: "cell.sp", text: cellText },
            { path: "local.inc", text: latinDisk.toString("latin1") },
            { path: "../models/shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
            { path: "D:/a/pool.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
          ],
        },
        poolSourceFor: () => null,
        edits: new Map(),
      }],
    },
    dTb,
    { path: "D:/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }] },
    () => null,
    {},
    (p) => new Uint8Array(disk[p]),
  );
  assert.deepEqual(dRes.pool, [
    "D:/a/pool.inc",
    "D:/z/extra.inc",
    "D:/lib/tb/main.sp",
    "D:/lib/b/cell.sp",
    "D:/lib/models/shared.inc",
    "D:/lib/b/local.inc",
  ]);
  const dMap = new Map(dRes.files.map((f) => [f.path, f]));
  assert.equal(dMap.get("D:/a/pool.inc").required, true);
  assert.equal(dMap.get("D:/z/extra.inc").required, false);
  assert.equal(dMap.get("D:/lib/models/shared.inc").required, true);
  assert.equal(dMap.get("D:/lib/b/local.inc").required, true);
  assert.deepEqual(Buffer.from(await (await dMap.get("D:/a/pool.inc").read()).arrayBuffer()), bom13k);
  assert.deepEqual(Buffer.from(await dMap.get("D:/lib/models/shared.inc").read()), bom13k);
  assert.deepEqual(Buffer.from(await dMap.get("D:/lib/b/local.inc").read()), latinDisk);
});

test("bound unit cross-library single-file pool dep, sidecar ownership, and projectSelection lock enforcement", async () => {
  const bom13k = Buffer.from("\ufeff* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
  const bom97k = Buffer.from("\ufeff* leaf 97k\r\n.subckt leaf a b\r\nR2 a b 97k\r\n.ends\r\n");
  const mainText = "* Top\nX2 b 0 cell\n.end\n";
  const cellText = "* Cell\n.include \"shared.inc\"\n.subckt cell a b\nX3 a b leaf\n.ends\n";

  // 1. Bound unit reading a file from ANOTHER format-2 library pulls ONLY that file (not the other library's files),
  //    and mismatched sidecar owned by a third provider is excluded while valid library sidecar stays linked.
  const otherLibFiles = new Map([
    ["/other/rnl-library.json", () => new Blob(["{}"])],
    ["/other/m/shared.inc", () => new Blob([bom13k])],
    ["/other/m/secret.sp", () => new Blob(["* unrelated other library\n"])],
  ]);
  const otherLib = libraryOf({
    format: 2,
    entries: ["m"],
    units: { m: { dir: "m", entry: "shared.inc", definitions: ["leaf"] } },
  }, "/other", (p) => ({ path: p, name: p.slice(1), files: otherLibFiles }), "rnl-library.json");
  const otherM = unitSource(otherLib, "m");

  const curFiles = new Map([
    ["/lib/rnl-library.json", () => new Blob(["{}"])],
    ["/lib/tb/main.sp", () => new Blob([mainText])],
    ["/lib/b/cell.sp", () => new Blob([cellText])],
    ["/lib/b/cell.sp.comment.rnl", () => new Blob(["* lib review\n.include \"cell.sp\"\n"])],
  ]);
  const curLib = libraryOf({
    format: 2,
    entries: ["tb"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
      b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
    },
  }, "/lib", (p) => ({ path: p, name: p.slice(1), files: curFiles }), "rnl-library.json");
  const curTb = unitSource(curLib, "tb");
  const curB = unitSource(curLib, "b");
  const foreignOwner = { path: "/other/m/shared.inc", name: "other/m/shared.inc", files: new Map([["/other/m/shared.inc", () => new Blob([bom97k])]]) };
  const badSideItem = {
    path: "/other/m/shared.inc.comment.rnl",
    name: "other/m/shared.inc.comment.rnl",
    owner: foreignOwner,
    read: () => new Blob(["* foreign sidecar\n.include \"shared.inc\"\n"]),
    source: { path: "/other/m/shared.inc.comment.rnl", name: "other/m/shared.inc.comment.rnl", files: new Map([["/other/m/shared.inc.comment.rnl", () => new Blob(["* foreign sidecar\n.include \"shared.inc\"\n"])]]), fromPool: true },
  };
  const extraZ = { path: "/z/shared.inc", name: "z/shared.inc", files: new Map([["/z/shared.inc", () => new Blob([bom97k])]]), fromPool: true };

  const res = prepareProjectFiles(
    {
      items: [makePoolItem(otherM), badSideItem, makePoolItem(extraZ, false), makePoolItem(curTb), makePoolItem(curB)],
      temporary: null,
      unitReadings: [{
        id: "b",
        source: curB,
        document: {
          path: "/lib/b/cell.sp",
          files: [
            { path: "cell.sp", text: cellText },
            { path: "/<pool>/other/m/shared.inc", text: "* leaf 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n" },
          ],
        },
        poolSourceFor: (p) => (p === "/other/m/shared.inc" ? otherM : null),
        edits: new Map(),
      }],
    },
    curTb,
    { path: "/lib/tb/main.sp", files: [{ path: "main.sp", text: mainText }] },
    () => null,
  );
  const paths = res.files.map((f) => f.path).sort();
  assert.equal(paths.includes("/other/m/shared.inc"), true);
  assert.equal(paths.includes("/other/m/secret.sp"), false);
  assert.equal(paths.includes("/other/rnl-library.json"), false);
  assert.equal(paths.includes("/other/m/shared.inc.comment.rnl"), false);
  assert.equal(paths.includes("/lib/b/cell.sp.comment.rnl"), true);
  assert.deepEqual(res.files.find((f) => f.path === "/lib/b/cell.sp.comment.rnl").requires, ["/lib/b/cell.sp"]);
  assert.deepEqual(res.pool, ["/other/m/shared.inc", "/z/shared.inc", "/lib/tb/main.sp", "/lib/b/cell.sp"]);
  assert.deepEqual(rawBytes(await unzip(await libraryZip(res.files)), "other/m/shared.inc"), bom13k);

  // 2. Wire prepared metadata into projectSelection: locked bound-unit deps cannot be unchecked,
  //    while optional extra /z/shared.inc and optional sidecar can be excluded cleanly.
  const toName = (p) => p.replace(/^\/+/, "");
  const contents = {
    entry: toName("/lib/tb/main.sp"),
    file: null,
    entries: res.files.map((f) => ({
      name: toName(f.path),
      path: f.path,
      required: f.required,
      ...(f.requires ? { requires: f.requires.map(toName) } : {}),
    })),
    pool: res.pool.map(toName),
    formats: {},
    paths: [],
  };
  const sel = projectSelection(contents);
  assert.equal(sel.required.has("other/m/shared.inc"), true);
  assert.equal(sel.required.has("z/shared.inc"), false);
  assert.equal(sel.required.has("lib/b/cell.sp.comment.rnl"), false);
  sel.choose(["other/m/shared.inc", "z/shared.inc", "lib/b/cell.sp.comment.rnl"], false);
  const snap = sel.snapshot();
  assert.deepEqual(snap.pool, ["other/m/shared.inc", "lib/tb/main.sp", "lib/b/cell.sp"]);
  assert.equal(snap.entries.some((e) => e.name === "other/m/shared.inc"), true);
  assert.equal(snap.entries.some((e) => e.name === "z/shared.inc"), false);
  assert.equal(snap.entries.some((e) => e.name === "lib/b/cell.sp.comment.rnl"), false);
});
