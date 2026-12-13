// Regression tests for project ZIP file selection and workspace isolation:
// same-named format-2 libraries in either order, child-file views, unedited raw bytes vs edits,
// explicitly included non-conflicting dependencies, and unresolvable conflict errors.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { libraryFiles, prepareProjectFiles, selectProjectItems } from "../viewer-ui/library-files.js";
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
