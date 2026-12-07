// The manifest reader (js/manifest.js) with a fetch of its own: what it gives a build, its
// checks, and the file each error names. Needs no WebAssembly build.
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import { checkLibrary, checkManifest, LIBRARY_LIMITS, loadManifest, ManifestError, MANIFEST_LIMITS, readManifest, webLink, writeManifest } from "../js/manifest.js";

const BASE = "https://raw.githubusercontent.com/someone/design/0123456789abcdef0123456789abcdef01234567/examples/amp/";
const sha = (text) => createHash("sha256").update(text).digest("hex");
const PACKAGE_URL = "https://rich-netlist.github.io/rnl-packages/eda-style/1.0/eda-style.rnl";
const PACKAGE = "* @RNL(type=\"header\") { @PACKAGE(name=\"eda-style\", version=\"1.0\") }\n";
const FILES = {
  "top.scs": "simulator lang=spectre\ninclude \"cells/amp.scs\"\nX1 (a b) amp\n",
  "cells/amp.scs": "subckt amp (p n)\nends amp\n",
  "lib/pdk.rnl": "* @RNL(type=\"header\") { @PACKAGE(name=\"pdk\", version=\"1.0\") }\n",
  "models/nmos.lib": "* models\n",
};

function manifest(change = {}) {
  return {
    format: 1, id: "amp-demo", title: { en: "Amplifier", zh: "放大器" }, author: "someone",
    source: { repo: "someone/design", commit: "0123456789abcdef0123456789abcdef01234567",
      url: "https://github.com/someone/design/tree/0123456789abcdef0123456789abcdef01234567/examples/amp" },
    license: "MIT", base: BASE, entry: "top.scs", level: "amp",
    files: [
      ...Object.entries(FILES).map(([path, text]) => ({ path, sha256: sha(text), size: Buffer.byteLength(text) })),
      { path: ".packages/eda-style/1.0/eda-style.rnl", sha256: sha(PACKAGE), size: Buffer.byteLength(PACKAGE), url: PACKAGE_URL },
    ],
    pool: ["models/nmos.lib", "lib/pdk.rnl", ".packages/eda-style/1.0/eda-style.rnl"],
    ...change,
  };
}

/** A fetch that serves the manifest at /m.json, the files under BASE and the package; it counts its calls. */
function server(body, override = {}) {
  const calls = [];
  const fetch = async (url) => {
    calls.push(url);
    const text = url === "https://example.test/m.json" ? JSON.stringify(body)
      : url === PACKAGE_URL ? PACKAGE
      : url.startsWith(BASE) ? FILES[url.slice(BASE.length)] : undefined;
    const served = url in override ? override[url] : text;
    if (served == null) return new Response("missing", { status: 404, statusText: "Not Found" });
    return new Response(served);
  };
  return { fetch, calls };
}

test("a manifest gives every file under its id, its pool in order, entry and level", async () => {
  const { fetch, calls } = server(manifest());
  const progress = [];
  const read = await readManifest("https://example.test/m.json", { fetch, onProgress: (done, total) => progress.push([done, total]) });
  assert.equal(read.entry, "/amp-demo/top.scs");
  assert.equal(read.level, "amp");
  assert.deepEqual(read.title, { en: "Amplifier", zh: "放大器" });
  assert.equal(read.files["/amp-demo/cells/amp.scs"], FILES["cells/amp.scs"]);
  assert.equal(read.files["/amp-demo/.packages/eda-style/1.0/eda-style.rnl"], PACKAGE);
  assert.equal(Object.keys(read.files).length, 5);
  assert.deepEqual(read.pool, ["/amp-demo/models/nmos.lib", "/amp-demo/lib/pdk.rnl", "/amp-demo/.packages/eda-style/1.0/eda-style.rnl"]);
  // a file with a url of its own is fetched from there, never from base
  assert.ok(calls.includes(PACKAGE_URL));
  assert.ok(!calls.some((url) => url.startsWith(BASE) && url.includes(".packages")));
  assert.deepEqual(progress[0], [0, 5]);
  assert.deepEqual(progress.at(-1), [5, 5]);
});

test("a source's address is kept only when it is an https one, as webLink says", async () => {
  for (const url of ["javascript:alert(1)", "data:text/html,x", "http://example.org/x", "not an address"]) {
    assert.equal(webLink(url), null, url);
    const source = { repo: "someone/design", commit: "0123456789abcdef0123456789abcdef01234567", url };
    const read = await readManifest("https://example.test/m.json", { fetch: server(manifest({ source })).fetch });
    assert.deepEqual(read.source, { repo: source.repo, commit: source.commit });
  }
  assert.equal(webLink("https://example.org/x"), "https://example.org/x");
  const read = await readManifest("https://example.test/m.json", { fetch: server(manifest()).fetch });
  assert.equal(read.source.url, manifest().source.url);
});

test("a file whose bytes do not match its SHA-256 or size stops the reading and is named", async () => {
  const { fetch } = server(manifest(), { [`${BASE}cells/amp.scs`]: "subckt amp (p n)\nends amp\n*changed\n" });
  await assert.rejects(readManifest("https://example.test/m.json", { fetch }), (error) =>
    error instanceof ManifestError && error.file === "cells/amp.scs" && /bytes|SHA-256/.test(error.message));
  const tampered = manifest();
  tampered.files[1] = { ...tampered.files[1], sha256: "0".repeat(64) };
  await assert.rejects(readManifest("https://example.test/m.json", { fetch: server(tampered).fetch }),
    (error) => error.file === "cells/amp.scs" && /SHA-256/.test(error.message));
});

test("missing files, a missing manifest and a package that does not match are told", async () => {
  await assert.rejects(readManifest("https://example.test/m.json", { fetch: server(manifest(), { [`${BASE}models/nmos.lib`]: null }).fetch }),
    (error) => error.file === "models/nmos.lib" && /could not be fetched: 404/.test(error.message));
  await assert.rejects(readManifest("https://example.test/none.json", { fetch: server(manifest()).fetch }), /manifest could not be fetched: 404/);
  // the first file that fails stops the rest: nothing more is fetched after it
  const failing = server(manifest(), { [`${BASE}top.scs`]: null });
  await assert.rejects(readManifest("https://example.test/m.json", { fetch: failing.fetch, concurrency: 1 }), (error) => error.file === "top.scs");
  assert.equal(failing.calls.length, 2);
  // the caller's signal stops it too, with its reason
  const stopping = new AbortController();
  const slow = { fetch: async (url, options) => url.endsWith("m.json") ? server(manifest()).fetch(url)
    : new Promise((_, reject) => options.signal.addEventListener("abort", () => reject(options.signal.reason))) };
  const reading = readManifest("https://example.test/m.json", { ...slow, signal: stopping.signal });
  setTimeout(() => stopping.abort(new Error("stopped")), 10);
  await assert.rejects(reading, /stopped/);
  await assert.rejects(readManifest("https://example.test/m.json", { fetch: server(manifest(), { [PACKAGE_URL]: "tampered" }).fetch }),
    (error) => error.file === ".packages/eda-style/1.0/eda-style.rnl");
});

test("the checks refuse what a manifest must not hold", () => {
  const refused = (change, pattern) => assert.throws(() => checkManifest(manifest(change)), pattern);
  const file = (path, size = 1) => ({ path, sha256: "a".repeat(64), size });
  refused({ format: 2 }, /update the viewer/);
  refused({ base: "ftp://example.test/design/" }, /base must be the https address of a directory/);
  refused({ base: "https://example.test/design" }, /base must be the https address of a directory/);
  refused({ base: "http://example.test/design/" }, /base must be the https address of a directory/);
  // http only on this computer, as a page in development has
  assert.equal(checkManifest(manifest({ base: "http://localhost:8080/design/" })).base, "http://localhost:8080/design/");
  assert.equal(checkManifest(manifest({ base: "http://127.0.0.1/design/" })).base, "http://127.0.0.1/design/");
  refused({ id: "../x" }, /id must be/);
  refused({ entry: "../top.scs" }, /must be a relative path within the manifest/);
  refused({ entry: "/top.scs" }, /not a relative path/);
  refused({ entry: "missing.scs" }, /not among the manifest's files/);
  refused({ files: [...manifest().files, manifest().files[0]] }, /twice/);
  refused({ files: Array.from({ length: MANIFEST_LIMITS.files + 1 }, (_, i) => file(`f${i}.sp`)) }, /more than 300/);
  refused({ files: [file("top.scs", MANIFEST_LIMITS.fileBytes + 1)] }, /bytes, more than/);
  refused({ files: Array.from({ length: 11 }, (_, i) => file(i ? `f${i}.sp` : "top.scs", MANIFEST_LIMITS.fileBytes)), pool: [] }, /files hold .* bytes, more than/);
  refused({ files: [file("top.scs"), { ...file(".packages/x/1/x.rnl"), url: "file:///x.rnl" }], pool: [] }, /not an https address/);
  refused({ formats: { "missing.scs": "spectre" } }, /not among the manifest's files/);
  refused({ formats: { "top.scs": 3 } }, /not a format's name/);
  refused({ paths: [{ path: "../lib" }] }, /must be a relative path within the manifest/);
  refused({ settings: { autoInclude: "yes" } }, /autoInclude/);
  // without a base, every file needs a url, unless the manifest is in an archive
  const unaddressed = manifest({ base: undefined });
  assert.throws(() => checkManifest(unaddressed), /has no "url" field and the manifest has no "base" URL/);
  assert.equal(checkManifest(unaddressed, { archive: true }).files.length, 5);
  // a caller that holds less gives smaller limits: a web page's project
  assert.throws(() => checkManifest(unaddressed, { archive: true, limits: { projectBytes: 10 } }), /bytes, more than 10\./);
  // an id is not needed: the entry's name is it then
  assert.equal(checkManifest(manifest({ id: undefined, entry: "top.scs" })).id, "top");
  refused({ pool: ["lib/none.rnl"] }, /not among the manifest's files/);
  refused({ pool: ["lib/../top.scs"] }, /must be a relative path within the manifest/);
  refused({ pool: ["lib/pdk.rnl", "lib/pdk.rnl"] }, /pool lists a file twice/);
  // no pool is an empty one
  assert.deepEqual(checkManifest(manifest({ pool: undefined })).pool, []);
});

test("a project's manifest reads its files from the archive, with their formats, paths and settings", async () => {
  const archive = Object.fromEntries(Object.entries(FILES).map(([path, text]) => [path, new TextEncoder().encode(text)]));
  archive[".packages/eda-style/1.0/eda-style.rnl"] = new TextEncoder().encode(PACKAGE);
  const json = manifest({ base: undefined, id: undefined, formats: { "cells/amp.scs": "spectre" }, paths: [{ path: "models", subfolders: true }], settings: { autoInclude: false } });
  const fetches = [];
  const read = await loadManifest(json, { readFile: async (path) => archive[path] ?? null, root: "D:/work/amp/", fetch: async (url) => { fetches.push(url); } });
  assert.equal(fetches.length, 0, "nothing is fetched, not even a file with a url");
  assert.equal(read.entry, "D:/work/amp/top.scs");
  assert.deepEqual(read.formats, { "D:/work/amp/cells/amp.scs": "spectre" });
  assert.deepEqual(read.paths, [{ path: "D:/work/amp/models", subfolders: true }]);
  assert.deepEqual(read.settings, { autoInclude: false });
  assert.deepEqual(read.bytes["D:/work/amp/models/nmos.lib"], archive["models/nmos.lib"]);
  delete archive["lib/pdk.rnl"];
  await assert.rejects(loadManifest(json, { readFile: async (path) => archive[path] ?? null }), (error) => error.file === "lib/pdk.rnl" && /not in the archive/.test(error.message));
});

test("a file whose name in the archive is not its path is read by that name, and keeps its path", async () => {
  const encode = (text) => new TextEncoder().encode(text);
  const top = encode('.include "gain%20.inc"\n.end\n'), gain = encode("R1 a 0 1k\n");
  const written = await writeManifest({ archive: true, entry: "top.sp", files: [
    { path: "top.sp", member: "top.sp", bytes: top },
    { path: "gain%20.inc", member: "gain%2520.inc", bytes: gain },
  ] });
  // a name that is the path is not written again
  assert.deepEqual(written.files.map((file) => [file.path, file.member]), [["top.sp", undefined], ["gain%20.inc", "gain%2520.inc"]]);
  const archive = { "top.sp": top, "gain%2520.inc": gain };
  const read = await loadManifest(written, { readFile: async (name) => archive[name] ?? null, root: "/p/" });
  assert.deepEqual(Object.keys(read.files), ["/p/top.sp", "/p/gain%20.inc"]);
  delete archive["gain%2520.inc"];
  await assert.rejects(loadManifest(written, { readFile: async (name) => archive[name] ?? null }), (error) => error.file === "gain%20.inc" && /gain%2520\.inc is not in the archive/.test(error.message));
  // a name is a relative path, and names one file
  assert.throws(() => checkManifest({ ...written, files: [written.files[0], { ...written.files[1], member: "../gain.inc" }] }, { archive: true }), /must be a relative path/);
  assert.throws(() => checkManifest({ ...written, files: [written.files[0], { ...written.files[1], member: "top.sp" }] }, { archive: true }), /names a file of the archive twice/);
});

test("the files are given in the order of the manifest, whatever order their reads end in", async () => {
  const encode = (text) => new TextEncoder().encode(text);
  const texts = { "top.sp": ".include \"a.inc\"\n.end\n", "a.inc": "R1 a 0 1k\n", "b.inc": "R2 b 0 1k\n", "c.inc": "R3 c 0 1k\n" };
  const written = await writeManifest({ archive: true, entry: "top.sp", files: Object.entries(texts).map(([path, text]) => ({ path, bytes: encode(text) })) });
  const order = Object.keys(texts);
  // each read ends after the reads of the files after it: the last file's first, the first file's last
  const ended = [];
  const readFile = (path) => new Promise((resolve) => setTimeout(() => { ended.push(path); resolve(encode(texts[path])); }, 10 * (order.length - order.indexOf(path))));
  const read = await loadManifest(written, { readFile, root: "/p/" });
  assert.deepEqual(ended, [...order].reverse());
  const paths = order.map((path) => `/p/${path}`);
  assert.deepEqual(Object.keys(read.files), paths);
  assert.deepEqual(Object.keys(read.bytes), paths);
  assert.deepEqual(Object.keys(read.urls), paths);
  // and so with the files fetched: the first answer comes last
  const base = "https://example.test/d/";
  const fetch = (url) => new Promise((resolve) => {
    const path = new URL(url).pathname.slice("/d/".length);
    setTimeout(() => resolve(new Response(encode(texts[path]))), 10 * (order.length - order.indexOf(path)));
  });
  const fetchedRead = await loadManifest({ ...written, base }, { fetch, root: "/p/" });
  assert.deepEqual(Object.keys(fetchedRead.files), paths);
  assert.deepEqual(Object.keys(fetchedRead.urls), paths);
});

test("writeManifest gives a manifest that reads back to the same files", async () => {
  const encode = (text) => new TextEncoder().encode(text);
  const written = await writeManifest({ archive: true, entry: "top.scs", level: "(top)", pool: ["models/nmos.lib"], formats: { "top.scs": "spectre" },
    settings: { autoInclude: true }, files: Object.entries(FILES).map(([path, text]) => ({ path, bytes: encode(text) })) });
  assert.equal(written.format, 1);
  assert.equal(written.files[0].sha256, sha(FILES["top.scs"]));
  assert.equal("paths" in written, false);
  const read = await loadManifest(JSON.parse(JSON.stringify(written)), { readFile: async (path) => encode(FILES[path]) });
  assert.equal(read.files["/top/cells/amp.scs"], FILES["cells/amp.scs"]);
  assert.deepEqual(read.formats, { "/top/top.scs": "spectre" });
  // a manifest of links needs a url for every file
  await assert.rejects(writeManifest({ entry: "top.scs", files: [{ path: "top.scs", bytes: encode("x") }] }), /has no "url" field/);
  const links = await writeManifest({ entry: "top.scs", files: [{ path: "top.scs", bytes: encode("x"), url: "https://example.test/top.scs" }] });
  assert.equal(links.files[0].url, "https://example.test/top.scs");
});

test("the file of the level is kept when it is not the entry, and must be one of the files; a manifest without it means the entry", async () => {
  const encode = (text) => new TextEncoder().encode(text);
  const files = Object.entries(FILES).map(([path, text]) => ({ path, bytes: encode(text) }));
  const written = await writeManifest({ archive: true, entry: "top.scs", level: "amp", file: "cells/amp.scs", files });
  assert.equal(written.file, "cells/amp.scs");
  const read = await loadManifest(JSON.parse(JSON.stringify(written)), { readFile: async (path) => encode(FILES[path]) });
  assert.equal(read.entry, "/top/top.scs");
  assert.equal(read.file, "/top/cells/amp.scs");
  // the entry itself, or none: not written, and read as none
  assert.equal("file" in await writeManifest({ archive: true, entry: "top.scs", level: "amp", file: "top.scs", files }), false);
  const plain = await writeManifest({ archive: true, entry: "top.scs", level: "amp", files });
  assert.equal("file" in plain, false);
  assert.equal(checkManifest(plain, { archive: true }).file, null);
  assert.throws(() => checkManifest({ ...written, file: "cells/other.scs" }, { archive: true }), /The file shown cells\/other.scs is not among the manifest's files/);
});

test("a file is decoded as client.js decodeText decodes it: UTF-8 without a BOM, else Latin-1", async () => {
  const { decodeText } = await import("../js/client.js");
  const samples = [
    [0xef, 0xbb, 0xbf, 0x2a, 0x20, 0x41], // UTF-8 with a BOM
    [0xef, 0xbb, 0xbf, 0xef, 0xbb, 0xbf, 0x41], // a BOM, then U+FEFF as text
    [0xe7, 0x94, 0xb5, 0xe8, 0xb7, 0xaf], // UTF-8: 电路
    [0x2a, 0x20, 0xb5, 0xe7, 0xc2, 0xb7], // GBK / GB18030: * 电路, read as Latin-1
    [0x63, 0x61, 0x66, 0xe9], // Latin-1: café
    [0x41, 0xc3, 0x28, 0x42], // a byte UTF-8 does not allow there
    [0xff, 0xfe, 0x41, 0x00], // a UTF-16 BOM, which is not read as UTF-16
    [],
  ].map((b) => new Uint8Array(b));
  for (const bytes of samples) {
    const json = { format: 1, id: "d", entry: "a.sp", files: [{ path: "a.sp", sha256: sha(bytes), size: bytes.length }] };
    const read = await loadManifest(json, { readFile: async () => bytes });
    assert.equal(read.files["/d/a.sp"], decodeText(bytes));
  }
});

test("display settings are given as proposed, and those of another shape are left out and named", async () => {
  const display = {
    view: { center: [12.5, -4], scale: 2 }, background: "dark", colors: { component: "#2275e2", net: "red" },
    names: false, roles: true, usages: false, currents: true, origins: true, flylines: true,
    "net-labels": true, layout: true, "skeleton-parts": true, "skeleton-wires": false,
    grid: "dots", zoomToFit: true,
  };
  const checked = checkManifest(manifest({ display }));
  assert.deepEqual(checked.display, {
    view: { center: [12.5, -4], scale: 2 }, background: "dark", colors: { component: "#2275e2" },
    names: false, roles: true, usages: false, currents: true, origins: true, flylines: true,
    "net-labels": true, layout: true, "skeleton-parts": true, "skeleton-wires": false,
    grid: "dots", zoomToFit: true,
  });
  // a colour is kept as written; a setting this module does not know is kept, for a newer viewer,
  // and named with those of another shape
  assert.deepEqual(checked.displayIgnored, ["colors.net", "zoomToFit"]);
  const badBooleans = checkManifest(manifest({ display: { flylines: "1", layout: 1, "skeleton-parts": null } }));
  assert.deepEqual(badBooleans.display, {});
  assert.deepEqual(badBooleans.displayIgnored, ["flylines", "layout", "skeleton-parts"]);
  assert.deepEqual(checkManifest(manifest({ display: { view: { fit: true }, background: "sepia" } })).display, { view: { fit: true } });
  assert.deepEqual(checkManifest(manifest()).display, {});
  // a manifest written with them reads them back
  const encode = (text) => new TextEncoder().encode(text);
  const written = await writeManifest({ archive: true, entry: "top.scs",
    display: { background: "light", flylines: true, layout: true, "skeleton-parts": true, "skeleton-wires": true },
    files: Object.entries(FILES).map(([path, text]) => ({ path, bytes: encode(text) })) });
  const read = await loadManifest(written, { readFile: async (path) => encode(FILES[path]) });
  assert.deepEqual(read.display, { background: "light", flylines: true, layout: true, "skeleton-parts": true, "skeleton-wires": true });
});

// ---------------------------------------------------------------- a library read in place (format 2)

/** The README's example library: a test bench and two units that both define strongarm_comp. */
function library(change = {}) {
  return {
    format: 2, title: "Comparators", entries: ["tb"],
    packageDirs: ["shared/packages"], searchPaths: ["shared/models"], leaves: ["nch_lvt", "pch_lvt"],
    units: {
      tb: { dir: "benches/tb", entry: "tb.scs", uses: { dut_fast: "cmp-a", dut_low_power: { unit: "cmp-b", definition: "strongarm_comp" } } },
      "cmp-a": { dir: "units/cmp-a", entry: "cmp.scs", definitions: ["strongarm_comp"], symbol: "interfaces/cmp/symbol.rnl", label: "comparator, fast" },
      "cmp-b": { dir: "units/cmp-b", entry: "cmp.scs", definitions: ["strongarm_comp", "latch"], symbol: "interfaces/cmp/symbol.rnl",
        label: "comparator, low power", uses: { dyn_latch: { unit: "cmp-b-latch", definition: "latch_v2" } } },
      "cmp-b-latch": { dir: "units/latch", entry: "latch.scs", definitions: ["latch_v2"] },
    },
    ...change,
  };
}

/** `units` with one changed or added, the others as library() has them. */
const withUnit = (id, unit) => library({ units: { ...library().units, [id]: unit } });
const refused = (manifest, message, options) => assert.throws(() => checkLibrary(manifest, options), (e) => e instanceof ManifestError && message.test(e.message));

test("a library is read unit by unit: each name bound to (unit, definition), two units defining the same name kept apart", () => {
  const read = checkLibrary(library());
  assert.deepEqual(read.entries, ["tb"]);
  assert.deepEqual(read.units.map((u) => u.id), ["tb", "cmp-a", "cmp-b", "cmp-b-latch"]);
  const tb = read.units[0];
  assert.deepEqual(tb.uses, [
    { name: "dut_fast", unit: "cmp-a", definition: "strongarm_comp" },
    { name: "dut_low_power", unit: "cmp-b", definition: "strongarm_comp" },
  ]);
  assert.deepEqual({ ...read.units[1], uses: undefined }, { id: "cmp-a", dir: "units/cmp-a", entry: "cmp.scs", definitions: ["strongarm_comp"],
    symbol: "interfaces/cmp/symbol.rnl", label: "comparator, fast", uses: undefined });
  assert.equal(read.units[3].symbol, null);
  assert.equal(read.units[3].label, null);
  assert.deepEqual([read.leaves, read.packageDirs, read.searchPaths], [["nch_lvt", "pch_lvt"], ["shared/packages"], ["shared/models"]]);
  // a library is not a manifest of files: the reader of format 1 still refuses it
  assert.throws(() => checkManifest(library()), /format 2, newer than this viewer reads/);
});

test("a binding names a unit and a definition the manifest has, and only a unit of one definition is named alone", () => {
  refused(withUnit("tb", { dir: "b", entry: "tb.scs", uses: { dut: "cmp-c" } }), /"dut" of the unit "tb" is bound to the unit "cmp-c", which the manifest has not/);
  refused(withUnit("tb", { dir: "b", entry: "tb.scs", uses: { dut: "cmp-b" } }), /bound to the unit "cmp-b", which has 2 definitions: name one/);
  refused(withUnit("tb", { dir: "b", entry: "tb.scs", uses: { dut: { unit: "cmp-a", definition: "latch" } } }), /bound to "latch" of the unit "cmp-a", which does not define it/);
  refused(withUnit("tb", { dir: "b", entry: "tb.scs", uses: { dut: { unit: "cmp-a" } } }), /bound to neither a unit's id nor \{ unit, definition \}/);
  refused(withUnit("tb", { dir: "b", entry: "tb.scs", uses: { "": "cmp-a" } }), /binds an empty name/);
  refused(withUnit("cmp-a", { dir: "a", entry: "a.scs", definitions: ["x", "x"] }), /definitions of the unit "cmp-a" names something twice/);
  refused(library({ entries: [] }), /lists no entries/);
  refused(library({ entries: ["nowhere"] }), /entry "nowhere" is not one of the manifest's units/);
  refused(library({ units: {} }), /has no units/);
  refused(library({ units: { "": { dir: "a", entry: "a.scs" } } }), /id must be 1 to 256 characters/);
  refused(library({ format: 1 }), /library is a manifest of format 2, not 1/);
});

test("uses that come back to a unit are refused, the cycle named in order", () => {
  const cyclic = library({
    entries: ["a"],
    units: {
      a: { dir: "a", entry: "a.scs", definitions: ["a"], uses: { b: "b", leaf: "d" } },
      b: { dir: "b", entry: "b.scs", definitions: ["b"], uses: { c: "c" } },
      c: { dir: "c", entry: "c.scs", definitions: ["c"], uses: { back: "a" } },
      d: { dir: "d", entry: "d.scs", definitions: ["d"] },
    },
  });
  refused(cyclic, /come back to a unit: "a" → "b" → "c" → "a"\./);
  refused(library({ entries: ["a"], units: { a: { dir: "a", entry: "a.scs", definitions: ["a"], uses: { self: "a" } } } }), /"a" → "a"\./);
  // a unit used twice, along two paths, is no cycle
  checkLibrary(library({ entries: ["a"], units: { a: { dir: "a", entry: "a.scs", uses: { x: "b", y: "c" } },
    b: { dir: "b", entry: "b.scs", definitions: ["b"], uses: { z: "c" } }, c: { dir: "c", entry: "c.scs", definitions: ["c"] } } }));
});

test("a library's paths are relative, may go up to another library's folders, and name nothing hidden", () => {
  const dir = (path) => withUnit("cmp-b-latch", { dir: path, entry: "latch.scs", definitions: ["latch_v2"] });
  assert.equal(checkLibrary(dir("../other-library/units/latch")).units[3].dir, "../other-library/units/latch");
  for (const path of ["../../.ssh", "units/.git", "/etc", "C:/units", "units\\latch", "units//latch", "units/./latch", "units/../../x", "..", "../..", "", "https://example.test/u"]) {
    assert.throws(() => checkLibrary(dir(path)), ManifestError, path);
  }
  refused(dir("../../.ssh"), /names something hidden, "\.ssh"/);
  refused(dir("units/../../x"), /without empty, '\.' or inner '\.\.' parts/);
  refused(withUnit("cmp-a", { dir: "a", entry: "../escape.scs", definitions: ["strongarm_comp"] }), /entry of the unit "cmp-a" must be a relative path without/);
  refused(withUnit("cmp-a", { dir: "a", entry: ".hidden.scs", definitions: ["strongarm_comp"] }), /names something hidden/);
  refused(withUnit("cmp-a", { dir: "a", entry: "a.scs", definitions: ["strongarm_comp"], symbol: "../.cache/s.rnl" }), /symbol of the unit "cmp-a" names something hidden/);
  refused(library({ packageDirs: ["shared/../../.config"] }), /folder of packages must be a relative path/);
  refused(library({ searchPaths: [".models"] }), /search path names something hidden/);
});

test("a library's limits: units, names bound and the length of an id, each an error that names it", () => {
  refused(library(), /has 4 units, more than 3/, { limits: { units: 3 } });
  refused(library(), /bind 3 names, more than 2/, { limits: { bindings: 2 } });
  refused(withUnit("x".repeat(257), { dir: "x", entry: "x.scs" }), /1 to 256 characters/);
  assert.deepEqual(LIBRARY_LIMITS, { units: 10000, bindings: 100000, idLength: 256 });
});

/** `count` units, each using up to `fan` later ones, every one of them defining the same name "cell". */
function generated(count, fan) {
  const units = {};
  for (let k = 0; k < count; k++) {
    const uses = {};
    for (let j = 1; j <= fan && k + j < count; j++) uses[`x${j}`] = `unit-${k + j}`;
    units[`unit-${k}`] = { dir: `units/unit-${k}`, entry: "cell.scs", definitions: ["cell"], symbol: `interfaces/i${k % 7}/symbol.rnl`, uses };
  }
  return { format: 2, entries: ["unit-0"], units };
}

test("500 units, all defining the same name, and a library at its limits are checked quickly", () => {
  for (const [count, fan, most] of [[500, 3, 200], [10000, 10, 2000]]) {
    const manifest = generated(count, fan);
    const start = performance.now();
    const read = checkLibrary(manifest);
    const took = performance.now() - start;
    assert.equal(read.units.length, count);
    assert.equal(read.units[0].uses[0].unit, "unit-1");
    assert.ok(took < most, `${count} units took ${took.toFixed(1)} ms, more than ${most}`);
    console.log(`# ${count} units, ${read.units.reduce((n, u) => n + u.uses.length, 0)} names bound: ${took.toFixed(1)} ms`);
  }
});
