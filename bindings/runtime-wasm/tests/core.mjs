// The JavaScript modules on their own: core.js builds from memory, lists what is missing, throws the
// core's errors and survives a panic or running out of memory; client.js collects the files a
// document needs, decodes them as rnl does, and runs the core in a Worker, here a Node worker thread.
//
//   node bindings/runtime-wasm/tests/core.mjs [DIR]
//
// DIR is what build.mjs wrote, dist/ by default. The tests that stop the core need a module built
// with the test-panic feature, and are skipped without it:
//
//   node bindings/runtime-wasm/build.mjs --features test-panic --out target/wasm-test
//   node bindings/runtime-wasm/tests/core.mjs target/wasm-test

import assert from "node:assert/strict";
import { copyFile, mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { test } from "node:test";
import { checkLibraryRules } from "./library-rules.mjs";
import { fileURLToPath, pathToFileURL } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const dist = pathToFileURL(`${resolve(process.argv[2] ?? resolve(here, "../dist"))}/`);
const { loadCore } = await import(new URL("core.js", dist));
const { collect, collectFile, collectOutline, coreVersion, decodeText, fileResultFormat, startCore } = await import(
  new URL("client.js", dist)
);
const wasm = new URL("rnl_runtime_wasm.wasm", dist);
const char = (...codes) => String.fromCharCode(...codes);

const NETLIST = `* untitled
R1 a 0 1k
C1 a 0 1p
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }
* @RNL {
*   #R1 @PLACE(0, 0);
*   #C1 @PLACE(4, 0)
* }
.end
`;
const untitled = { entry: "untitled-1", files: { "untitled-1": NETLIST } };

const core = await loadCore(wasm);

test("unified manifests validate and merge synchronously with per-input origins", async () => {
  const { parseManifest, validateManifest, mergeManifests, ManifestError } = await import(new URL("manifest-api.js", dist));
  const legacy = await import(new URL("manifest.js", dist));
  assert.equal(ManifestError, legacy.ManifestError);
  const base = { format: 3, entries: ["top.sp"], files: { "top.sp": { format: "spice" } } };
  const options = { origin: "agent", base: "/first" };
  const parsed = parseManifest(core, JSON.stringify(base), options);
  assert.deepEqual(validateManifest(core, base, options), parsed);
  assert.equal(parsed.trust, "local-agent");
  assert.deepEqual(parsed.files["top.sp"].anchored_source, { kind: "local", path: "/first/top.sp" });
  const inputs = [
    { manifest: base, options },
    { manifest: { format: 3, files: { "cell.sp": { definitions: ["cell"] } } },
      options: { origin: "remote", base: "https://example.org/models/lib.json" } },
    { manifest: { format: 3, pool: ["cell.sp"], config: { autoInclude: true } } },
  ];
  const result = mergeManifests(core, inputs);
  assert.deepEqual(result.files["top.sp"], parsed.files["top.sp"]);
  assert.equal(result.files["cell.sp"].trust, "remote");
  assert.equal(result.files["cell.sp"].anchored_source.url, "https://example.org/models/cell.sp");
  assert.deepEqual(result.pool, ["cell.sp"]);
  assert.equal(result.config.auto_include, true);
  assert.throws(() => mergeManifests(core, [...inputs, { manifest: { format: 3, entries: ["missing.sp"] } }]), ManifestError);
  assert.deepEqual(mergeManifests(core, inputs), result);
  assert.throws(() => mergeManifests(core, []), ManifestError);
  assert.throws(() => parseManifest(core, "{"), ManifestError);
  assert.throws(() => parseManifest(core, base, { origin: "remote", base: "/local" }), ManifestError);
  assert.throws(() => parseManifest(core, base, { origin: "unknown" }), ManifestError);
});

test("legacy adapters and inline inputs preserve source identity", async () => {
  const { parseManifest, ManifestError } = await import(new URL("manifest-api.js", dist));
  const archive = { origin: "archive", archiveId: 3 };
  const file = { path: "main.sp", sha256: "0".repeat(64), size: 0 };
  const project = { format: 1, entry: "main.sp", files: [file] };
  const read = parseManifest(core, project, archive);
  assert.equal(read.compat.mode, "format1");
  assert.deepEqual(read.files["main.sp"].anchored_source, { kind: "archive", member: "main.sp", archive_id: 3 });
  assert.throws(() => parseManifest(core, { ...project, files: [{ path: "main.sp" }] }, archive),
    (e) => e instanceof ManifestError && e.file === "main.sp");
  const units = { tb: { dir: "test", entry: "tb.sp" } };
  const library = parseManifest(core, { format: 2, entries: ["tb"], units });
  assert.equal(library.compat.mode, "format2");
  assert.deepEqual(library.compat.entry_unit_ids, ["tb"]);
  for (const [origin, trust] of [["panel", "panel-snapshot"], ["embed", "embed-inline"]]) {
    const inline = parseManifest(core, { format: 3, files: { "a.sp": { text: "* a" } } }, { origin });
    assert.equal(inline.files["a.sp"].trust, trust);
    assert.equal(inline.files["a.sp"].anchored_source.kind, "inline");
    assert.throws(() => parseManifest(core, { format: 3, files: { "a.sp": {} } }, { origin }), ManifestError);
  }
});

test("package registration applies to cached file requests in memory and in a Worker", async () => {
  const entry = "/w/t.sp";
  const pkg = "/outside/acme.rnl";
  const files = {
    [entry]: '* t\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="acme", version="1.0") }\nR1 a 0 1k\n',
    [pkg]: '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0") }\n@RNL {}\n',
  };
  const request = { entry, files, file: "t.sp", formats: { [pkg]: "rnl" }, cache: true };
  const worker = startCore();
  try {
    for (const api of [core, worker]) {
      for (const [registered_packages, available] of [[undefined, true], [[], false], [[pkg], true]]) {
        const document = await api.buildFile({ ...request, registered_packages });
        assert.equal(document.diagnostics.every((d) => d.severity !== "error"), available);
      }
    }
  } finally {
    worker.terminate();
  }
});

test("a retained library index follows changed rules without retaining temporary edits", () => {
  checkLibraryRules((request) => core.build({ ...request, cache: true }), core.library);
});

test("workspace edits use leaves and bindings on the first read and on reread", () => {
  const entry = "/w/top.sp";
  const device = "/pool/device.sp";
  const amp = "/pool/amp.sp";
  const files = {
    [entry]: "* top\nX1 n 0 device\nX2 n 0 amp\n.end\n",
    [amp]: "* amp\n.subckt amp p n\nR1 p n 1k\n.ends\n",
    [device]: "* device\n.subckt device p n\nR2 p n 1k\n.ends\n",
  };
  const request = { entry, files, pool: [device, amp], auto_include: true };
  const add = { edit_comments: { op: "add-comment", text: "Check" }, stamp: { seed: 3, seconds: 1796812285 } };
  // Only a device actually included in the document can reserve a comment ID.
  const { id } = core.editComments({ ...request, ...add });
  files[device] = files[device].replace(".ends", '* @RNL(type="comment", id="' + id + '", text="Existing") {}\n.ends');
  assert.notEqual(core.editComments({ ...request, ...add }).id, id);
  for (const context of [
    { leaves: ["device"] },
    { bindings: [{ name: "device", definition: "device", entry: device }] },
  ]) {
    const replace_records = { level: "amp", records: "@RNL { #R1 @PLACE(1, 0) }" };
    const done = core.replaceRecords({ ...request, ...context, replace_records });
    assert.equal(done.path, amp);
    assert.match(done.text, /#R1 @PLACE/);
    assert.equal(core.editComments({ ...request, ...context, ...add }).id, id);
  }
});

test("build contexts keep include rules and catalog hints separate from package queries", () => {
  const entry = "/w/top.sp";
  const files = {
    [entry]: "* top\n.lib parts.sp tt\nX1 n 0 cell\n.end\n",
    "/lib/parts.sp": "* parts\nR1 n 0 1k\n",
    "/lib/cell.sp": "* cell\n.subckt cell n g\nR2 n g 2k\n.ends cell\n",
  };
  const request = {
    entry, files, auto_include: true, cache: true,
    include_redirects: { [entry]: { "parts.sp": { kind: "direct", to: "/lib/parts.sp", section: null } } },
    scope_paths: [{ path: "/lib", for: ["autoInclude"] }],
    catalog: { "/lib/cell.sp": ["cell"] },
  };
  const doc = core.build(request);
  assert.deepEqual(doc.diagnostics.filter((d) => d.severity === "error"), []);
  assert.ok(doc.levels.some((l) => l.title === "cell"));
  assert.ok(doc.files.some((f) => f.path === "/lib/parts.sp"));
  assert.ok(core.catalog({ catalog: {} }).packages.length > 0);
  const primary = { entry: "/lib/cell.sp", definition: "cell" };
  const other = { entry: "/lib/alt.sp", definition: "cell", label: "Alternative" };
  const scoped = core.buildFile({
    ...request, file: "top.sp",
    bindings: [{ name: "cell", from: entry, ...primary, candidates: [primary, other] }],
  });
  assert.equal(scoped.children[0].bound_candidates[1].label, other.label);
  assert.ok(!scoped.missing.includes(other.entry));
});
/** Whether the module panics on request: built with the test-panic feature. */
const panics = (() => {
  try {
    core.build({ ...untitled, panic: "probe" });
    return false;
  } catch {
    return true;
  }
})();

test("an untitled text is built from memory", () => {
  const d = core.build(untitled);
  assert.equal(d.path, "untitled-1");
  assert.equal(d.dialect, "spice");
  assert.equal(d.files[0].text, NETLIST);
  assert.equal(d.levels.length, 1);
  assert.equal(d.levels[0].empty, false);
  assert.equal(d.levels[0].hits.filter((h) => h.kind === "box").length, 2);
  assert.deepEqual(d.missing, []);
});

test("the module can be given by URL, as a response, as bytes or compiled", async () => {
  const bytes = await readFile(wasm);
  const response = new Response(bytes, { headers: { "content-type": "application/wasm" } });
  const buffer = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  const forms = [wasm, wasm.href, response, new Response(bytes), bytes, buffer, await WebAssembly.compile(bytes)];
  for (const form of forms) assert.equal((await loadCore(form)).build(untitled).path, "untitled-1");
  await assert.rejects(loadCore(new Response("", { status: 404 })), /could not be loaded/);
});

test("a missing include is listed in Document.missing", () => {
  const top = `* top\n.include "lib/parts.inc"\nX1 a b part\n.end\n`;
  const d = core.build({ entry: "/w/top.sp", files: { "/w/top.sp": top } });
  assert.deepEqual(d.missing, ["/w/lib/parts.inc"]);
  assert.ok(d.diagnostics.some((x) => x.severity === "error" && x.message.includes("lib/parts.inc cannot be found")));
});

test("an error is thrown with the core's message", () => {
  assert.throws(() => core.build({ entry: "b.sp", files: { "a.sp": NETLIST } }), { message: "cannot read b.sp" });
  assert.throws(() => core.build({ files: {} }), /^Error: the request is not valid: missing field `entry`/);
  // and the core still answers
  assert.equal(core.build(untitled).path, "untitled-1");
});

test("a request with a file larger than the core reads is refused before it is sent", () => {
  const big = "*".repeat(256 * 1024 * 1024 + 1);
  const request = { entry: "/w/top.sp", files: { "/w/top.sp": NETLIST, "/w/big.inc": big } };
  assert.throws(() => core.build(request), {
    message: "cannot read /w/big.inc: it is larger than 256 MiB, a limit of this implementation (1.6)",
  });
  assert.equal(core.build(untitled).path, "untitled-1");
});

test("a lone surrogate becomes U+FFFD, as TextEncoder makes it", () => {
  const [high, low, replacement, backslash] = [char(0xd800), char(0xdc00), char(0xfffd), char(0x5c)];
  const d = core.build({ entry: `/w/${low}.sp`, files: { [`/w/${low}.sp`]: `* ${high}\n.end\n` } });
  assert.equal(d.path, `/w/${replacement}.sp`);
  assert.equal(d.files[0].text, `* ${replacement}\n.end\n`);
  // a backslash before ud800 is text, and a pair of surrogates is a character
  const kept = `* ${backslash}ud800 ${backslash}${backslash}ud800 ${high}${low}\n.end\n`;
  assert.equal(core.build({ entry: "a.sp", files: { "a.sp": kept } }).files[0].text, kept);
});

test("a file of 0.3 is not read, and the error says how to convert it", () => {
  const text = '* t\nR1 a b 1k\n* @RNL(type="header") { @VERSION("0.3") }\n* @RNL { #R1 @PLACE(3x, 4) }\n.end\n';
  const d = core.build({ entry: "t.sp", files: { "t.sp": text } });
  const errors = d.diagnostics.filter((x) => x.severity === "error");
  assert.equal(errors.length, 1);
  assert.equal(errors[0].line, 3);
  assert.match(errors[0].message, /^unsupported version 0\.3: .*`rnl upgrade` writes the file in 0\.4$/);
});

test("the same request gives the same Document every time", async () => {
  const path = resolve(here, "../../../tests/conformance/cases-0.4/from-0.2/16-ties.sp");
  const request = { entry: "/w/16-ties.sp", files: { "/w/16-ties.sp": await readFile(path, "utf8") } };
  const first = core.build(request);
  for (let k = 0; k < 6; k++) assert.deepEqual(core.build(request), first);
  assert.deepEqual(
    first.diagnostics.map(({ severity, file, line, col, message }) => [severity, file, line, col, message]),
    [["error", "16-ties.sp", 32, 21, "$ABCZ cannot be found, did you mean $ABCV? (6.6)"]],
  );
});

test("a panic is thrown with its message, and a new instance answers", { skip: !panics && "no test-panic feature" }, () => {
  const Instance = WebAssembly.Instance;
  let made = 0;
  WebAssembly.Instance = function (...args) {
    made++;
    return new Instance(...args);
  };
  try {
    assert.throws(() => core.build({ ...untitled, panic: "boom" }), (e) => {
      assert.match(e.message, /^The core stopped: panicked at .*lib\.rs:\d+:\d+:\nboom$/);
      assert.ok(e.cause instanceof WebAssembly.RuntimeError);
      return true;
    });
    assert.equal(made, 1);
    assert.equal(core.build(untitled).path, "untitled-1");
    assert.equal(made, 1);
  } finally {
    WebAssembly.Instance = Instance;
  }
});

test("running out of memory is thrown as such, and a new instance answers", { skip: !panics && "no test-panic feature" }, () => {
  assert.throws(() => core.build({ ...untitled, out_of_memory: true }), (e) => {
    assert.match(e.message, /^The core stopped: it ran out of memory, with \d+ MB in use, when it asked for 1073741824 bytes more$/);
    assert.ok(e.cause instanceof WebAssembly.RuntimeError);
    return true;
  });
  assert.equal(core.build(untitled).path, "untitled-1");
});

test("collect reads what is missing until nothing new can be read", async () => {
  const disk = new Map([
    ["/w/top.sp", `* top\n.include "a.inc"\nX1 p q a\n.end\n`],
    ["/w/a.inc", `* a\n.include "b.inc"\n.include "none.inc"\n.subckt a p q\nX1 p q b\n.ends\n`],
    ["/w/b.inc", `* b\n.subckt b p q\nR1 p q 1k\n.ends\n`],
  ]);
  const asked = [];
  const read = async (path) => (asked.push(path), disk.get(path) ?? null);
  let builds = 0;
  const counted = { build: (request) => (builds++, core.build(request)) };

  const { document, files } = await collect(counted, { entry: "/w/top.sp" }, read);
  assert.deepEqual(Object.keys(files), ["/w/top.sp", "/w/a.inc", "/w/b.inc"]);
  assert.deepEqual(document.missing, ["/w/none.inc"]);
  assert.deepEqual(document.files.map((f) => f.path), ["top.sp", "a.inc", "b.inc"]);
  assert.deepEqual(asked.sort(), ["/w/a.inc", "/w/b.inc", "/w/none.inc", "/w/top.sp"]);
  assert.equal(builds, 3);

  // the files known so far are not read again
  asked.length = 0;
  const again = await collect(core, { entry: "/w/top.sp", files }, read);
  assert.deepEqual(asked, ["/w/none.inc"]);
  assert.deepEqual(again.document, document);

  await assert.rejects(collect(core, { entry: "/w/none.sp" }, read), { message: "cannot read /w/none.sp" });
});

test("collectOutline reads what is missing as collect does, and interprets nothing", async () => {
  const disk = new Map([
    ["/w/top.sp", `* top\n.include "a.inc"\nX1 p q a\n.end\n`],
    ["/w/a.inc", `* a\n.include "b.inc"\n.include "none.inc"\n.subckt a p q\nX1 p q b\n.ends\n`],
    ["/w/b.inc", `* b\n.subckt b p q\nR1 p q 1k\n.ends\n`],
  ]);
  const read = async (path) => disk.get(path) ?? null;
  const { outline, files } = await collectOutline(core, { entry: "/w/top.sp" }, read);
  assert.deepEqual(Object.keys(files), ["/w/top.sp", "/w/a.inc", "/w/b.inc"]);
  assert.deepEqual(outline.missing, ["/w/none.inc"]);
  assert.deepEqual(outline.files.map((f) => f.path), ["top.sp", "a.inc", "b.inc"]);
  const titles = outline.levels.map((l) => l.title);
  assert.deepEqual([...titles].sort(), ["a", "a.inc", "b", "b.inc", "top.sp"]);
  assert.deepEqual(outline.roots, []);
  const a = outline.levels[titles.indexOf("a")];
  assert.deepEqual(a.calls, [{ master: "b", level: titles.indexOf("b"), count: 1, instances: ["X1"], lines: [5] }]);
  // the files of a build: the Document's files and levels are those of the outline
  const { document } = await collect(core, { entry: "/w/top.sp", files }, read);
  assert.deepEqual(document.files.map((f) => f.path), outline.files.map((f) => f.path));
  assert.deepEqual(core.respond({ entry: "/w/top.sp", files, outline: true }), { outline });
});

test("collectFile reads what is missing as collect does, and reads one file in the context of the entry", async () => {
  const disk = new Map([
    ["/w/top.sp", `* top\n.include "a.inc"\nX1 p q a\n.end\n`],
    ["/w/a.inc", `* a\n.include "b.inc"\n.subckt a p q\nX1 p q b\n.ends\n`],
    ["/w/b.inc", `* b\n.subckt b p q\nR1 p q 1k\n.ends\n`],
  ]);
  const read = async (path) => disk.get(path) ?? null;
  const { result, files } = await collectFile(core, { entry: "/w/top.sp", file: "a.inc" }, read);
  assert.deepEqual(Object.keys(files), ["/w/top.sp", "/w/a.inc", "/w/b.inc"]);
  assert.equal(result.file, "a.inc");
  assert.deepEqual(result.levels.map((l) => l.title), ["a"]);
  assert.deepEqual(result.files.map((f) => f.text === ""), [true, false, true]);
  assert.deepEqual(result.children, [{ master: "b", host: result.levels[0].children[0].host, file: "b.inc", title: "b" }]);
  assert.deepEqual(
    result.inputs.files.filter((i) => i.role !== "package").map((i) => [i.role, i.path]),
    [["body", "a.inc"], ["context", "top.sp"], ["symbol", "b.inc"]],
  );
  const symbols = core.symbols({ entry: "/w/top.sp", files, symbols: "b.inc" });
  assert.deepEqual(symbols.subckts.map((s) => [s.title, s.ports, s.symbol]), [["b", ["p", "q"], null]]);
  assert.equal(result.inputs.files.find((i) => i.path === "b.inc").narrow, symbols.hash);
  // what keys a reading is known without the module
  assert.deepEqual([result.inputs.core, result.inputs.format], [coreVersion, fileResultFormat]);
  assert.match(coreVersion, /^\d+\.\d+\.\d+ \(\w+\)$/);
  // the same in the Worker
  const worker = startCore();
  try {
    assert.deepEqual(await worker.buildFile({ entry: "/w/top.sp", files, file: "a.inc" }), result);
    assert.deepEqual(await worker.symbols({ entry: "/w/top.sp", files, symbols: "b.inc" }), symbols);
  } finally {
    worker.terminate();
  }
});

test("the Worker keeps the texts of the files it was given, and is sent only those it does not hold", async () => {
  // a Worker that records what the client posts, over a worker thread
  const { Worker: NodeWorker } = await import("node:worker_threads");
  const posted = [];
  class Recording {
    constructor(url) {
      this.worker = new NodeWorker(url);
    }
    addEventListener(type, handler) {
      if (type === "message") this.worker.on("message", (data) => handler({ data }));
      else this.worker.on("error", handler);
    }
    postMessage(message) {
      posted.push(message);
      this.worker.postMessage(message);
    }
    terminate() {
      return this.worker.terminate();
    }
  }
  const before = globalThis.Worker;
  globalThis.Worker = Recording;
  let worker;
  try {
    worker = startCore();
  } finally {
    if (before === undefined) delete globalThis.Worker;
    else globalThis.Worker = before;
  }
  const pad = "* a long comment of a file that does not change\n".repeat(400);
  const top = '* top\n.include "a.inc"\n.include "b.inc"\nX1 n1 0 ca\nX2 n1 0 cb\n.end\n';
  const a = `* a\n${pad}.subckt ca p q\nR1 p q 1k\n.ends\n`;
  const b = "* b\n.subckt cb p q\nC1 p q 1p\n.ends\n";
  const entry = "/w/top.sp";
  const requests = [
    { entry, files: { [entry]: top, "/w/a.inc": a, "/w/b.inc": b } },
    // the same files: no text is sent again
    { entry, files: { [entry]: top, "/w/a.inc": a, "/w/b.inc": b } },
    // one changed, with a lone surrogate, and one no longer there, which is missing
    { entry, files: { [entry]: top, "/w/b.inc": `${b}* ${char(0xd800)}\n` } },
    // and back, the files in another order
    { entry, files: { "/w/b.inc": b, "/w/a.inc": a, [entry]: top } },
  ];
  try {
    for (const request of requests) {
      assert.deepEqual(await worker.build(request), core.build(request));
      assert.deepEqual(await worker.outline(request), core.outline({ ...request, outline: true }));
    }
    // texts sent: all three; none; the one changed; the one sent again, a; none for the outlines that follow each
    const sent = posted.map((m) => Object.keys(JSON.parse(m.request).files ?? {}));
    assert.deepEqual(sent, [[entry, "/w/a.inc", "/w/b.inc"], [], [], [], ["/w/b.inc"], [], ["/w/b.inc", "/w/a.inc"], []]);
    assert.ok(posted.slice(1).every((m, k) => k === 5 || !m.request.includes(pad)));
    assert.deepEqual(posted.map((m) => m.paths), requests.flatMap((r) => [Object.keys(r.files), Object.keys(r.files)]));
    // a request without files is sent as it was
    assert.deepEqual(await worker.bundled(), core.respond({ bundled: true }).bundled);
    assert.equal(posted.at(-1).paths, undefined);
  } finally {
    worker.terminate();
  }
});

test("a request to the Worker is the request as it was when it was made, its nested parts too", async () => {
  const worker = startCore();
  try {
    const entry = "/w/t.sp";
    const text = "* t\nR1 a 0 1k\n.end\n";
    const formats = { [entry]: "spice" };
    const expected = core.outline({ entry, files: { [entry]: text }, formats, outline: true });
    // changed once the call was made, before the Worker started
    const answer = worker.outline({ entry, files: { [entry]: text }, formats });
    formats[entry] = "spectre";
    assert.deepEqual(await answer, expected);
  } finally {
    worker.terminate();
  }
});

test("a path with a lone surrogate is read in the Worker as the core reads it", async () => {
  const worker = startCore();
  try {
    const entry = `/w/input-${char(0xd800)}.sp`;
    const request = { entry, files: { [entry]: NETLIST } };
    assert.deepEqual(await worker.outline(request), core.outline({ ...request, outline: true }));
    assert.deepEqual(await worker.build(request), core.build(request));
    // and again, with the text the Worker holds
    assert.deepEqual(await worker.build(request), core.build(request));
  } finally {
    worker.terminate();
  }
});

test("the core runs in a Worker", async () => {
  const worker = startCore();
  try {
    const entries = ["/a/one.sp", "/b/two.sp", "/c/three.sp"];
    const built = await Promise.all(entries.map((entry) => worker.build({ entry, files: { [entry]: NETLIST } })));
    assert.deepEqual(built.map((d) => d.path), entries);
    assert.deepEqual(built[0].levels, core.build({ entry: "/a/one.sp", files: { "/a/one.sp": NETLIST } }).levels);
    await assert.rejects(worker.build({ entry: "b.sp", files: {} }), { message: "cannot read b.sp" });
    if (panics) {
      await assert.rejects(worker.build({ ...untitled, panic: "boom" }), /^Error: The core stopped: panicked at/);
    }
    const { document } = await collect(worker, { entry: "/w/top.sp" }, async (path) => (path === "/w/top.sp" ? NETLIST : null));
    assert.equal(document.path, "/w/top.sp");
    // the request is sent as JSON text, so what loadCore's build takes the Worker takes
    const proxy = { ...untitled, files: new Proxy(untitled.files, {}) };
    assert.deepEqual(await worker.build(proxy), core.build(proxy));
    assert.equal((await worker.build({ ...untitled, done: () => {} })).path, "untitled-1");
    await assert.rejects(worker.build({ ...untitled, size: 1n }), TypeError);
    assert.equal((await worker.build(untitled)).path, "untitled-1");
  } finally {
    worker.terminate();
  }
  await assert.rejects(worker.build(untitled), { message: "The core was stopped." });
});

test("sets and arrays nest as deep as the limit, through the core and through the Worker, and no deeper", async () => {
  // rnl_runtime::syntax::NESTING_LIMIT, the same on every shell (1.6)
  const limit = 100;
  const request = (body) => ({
    entry: "/w/deep.sp",
    files: { "/w/deep.sp": `* deep\n* @RNL(type="header") { @VERSION("0.4") }\nR1 a 0 1k\n* @RNL { ${body} }\n.end\n` },
  });
  const set = (d) => request("%s = " + "{ ".repeat(d) + "#R1" + " }".repeat(d));
  const array = (d) => request("$D = @DEFINE(roles=" + "[".repeat(d) + '"a"' + "]".repeat(d) + ") {}");
  const deep = (document) => document.diagnostics.filter((d) => d.name === "nesting-too-deep").map((d) => [d.severity, d.line]);
  const worker = startCore();
  try {
    for (const nested of [set, array]) {
      assert.deepEqual(deep(core.build(nested(limit))), []);
      assert.deepEqual(deep(core.build(nested(limit + 1))), [["error", 4]]);
      assert.deepEqual(deep(await worker.build(nested(limit))), []);
      assert.deepEqual(deep(await worker.build(nested(limit + 1))), [["error", 4]]);
    }
  } finally {
    worker.terminate();
  }
});

const RC = "\n.subckt rc VSS\nR1 in VSS 1k\n.ends rc\n";
const rcWrite = (ops) => ({ write: { dialect: "spice", netlist: RC, author: "test", ops }, svg: false });
const placeR1 = { level: "subckt:rc", op: "set", object: "#R1", at: [2, 0] };

test("a write gives the netlist written and its Document", () => {
  const { text, document } = core.write(rcWrite([placeR1]));
  assert.equal(
    text,
    '\n* @RNL(type="header") { @VERSION("0.4")}\n.subckt rc VSS\nR1 in VSS 1k\n* @RNL(author="test") {\n*   #R1 @PLACE(2, 0)\n* }\n.ends rc\n',
  );
  assert.equal(document.path, "/rnl-edit/netlist.sp");
  assert.equal(document.files[0].text, text);
  assert.deepEqual(document.diagnostics.filter((d) => d.severity === "error"), []);
  // an op that cannot be written is the error; a build and a write each want their own answer
  assert.throws(() => core.write(rcWrite([{ ...placeR1, level: "subckt:none" }])), { message: "op 0 (set): the netlist has no subcircuit none" });
  assert.throws(() => core.build(rcWrite([placeR1])), /the request is not a build/);
  assert.throws(() => core.write(untitled), /the request is not a write/);
  assert.ok("written" in core.respond(rcWrite([placeR1])));
});

test("0.4 writes retain named, bus and unbound pins, exact wire ends and fixed text", async () => {
  const request = {
    write: {
      language_version: "0.4", dialect: "spice", author: "test",
      netlist: "* pin identities\nR1 a b 1k\nR2 a b 2k\n",
      ops: [
        { op: "define-symbol", level: "file", name: "$S", pins: [
          { terminals: [1], names: ["p", "alias"], at: [-1, 0] },
          { terminals: [1], names: ["bus"], bus: true, at: [1, 0] },
          { terminals: [], names: ["free"], at: [0, 1] },
        ], prims: [{ shape: "circle", points: [[0, 0]], params: { radius: 1 } }] },
        { op: "set", level: "file", object: "#R1", symbol: "$S", at: [0, 0] },
        { op: "set", level: "file", object: "#R2", symbol: "$S", at: [8, 0] },
        { op: "add-wire", level: "file", nets: [], via: [
          { owner: "#R1", pin: 2, reference: "#R1::free" },
          { owner: "#R2", pin: 2, reference: "#R2::free" },
        ] },
        { op: "add-text", level: "file", attach: "#R1", markup: "R", key: "name", fix_rotate: true, at: [0, 2] },
      ],
    },
    std: false,
  };
  const done = core.write(request);
  assert.match(done.text, /@VERSION\("0\.4"\)/);
  assert.deepEqual(done.document.diagnostics.filter(d => d.severity === "error"), []);
  const entry = done.document.path;
  const snapshot = core.snapshot({ entry, files: { [entry]: done.text }, std: false, parts: { model: true } });
  const model = snapshot.levels[0].model;
  const pins = model.objects.find(object => object.id === "#R1").pins;
  assert.deepEqual(pins.map(pin => pin.names), [["p", "alias"], ["bus"], ["free"]]);
  assert.deepEqual(pins.map(pin => pin.bus), [false, true, false]);
  assert.deepEqual(pins[2].terminals, []);
  assert.deepEqual(model.wires[0].nets, []);
  assert.deepEqual(model.wires[0].via, request.write.ops[3].via);
  assert.ok(model.texts.some(text => text.fix_rotate === true));
  const worker = startCore();
  try {
    assert.deepEqual(await worker.write(request), done);
  } finally {
    worker.terminate();
  }
});

test("real 0.4 write refusals keep diagnostic fields through the Worker", async () => {
  const request = {
    write: {
      language_version: "0.4", dialect: "spice", author: "test",
      netlist: "* errors\nR1 a b 1k\n", ops: [{ op: "set", level: "file", object: "#R1" }],
    },
    std: false,
  };
  const diagnostic = error => {
    assert.equal(error.code, "RNL8619");
    assert.equal(error.diagnosticName, "edit-set-nothing");
    // An op-shape refusal has no RNL source location, but retains the diagnostic array.
    assert.deepEqual(error.diagnostics, []);
    return true;
  };
  assert.throws(() => core.write(request), diagnostic);
  const worker = startCore();
  try {
    await assert.rejects(worker.write(request), diagnostic);
    // a write that names no version is written in 0.4, and refused the same way
    const unversioned = { ...request, write: { ...request.write, language_version: undefined } };
    await assert.rejects(worker.write(unversioned), diagnostic);
  } finally {
    worker.terminate();
  }
});

const TOP = '* top\n* @RNL(type="header") { @VERSION("0.4")}\n.include "amp.inc"\nX1 a b amp\n.end\n';
const AMP = ".subckt amp in out\r\nR1 in out 1k\r\n* @RNL { #R1 @PLACE(0, 0) }\r\n.ends amp\r\n";
const replace = (level, records) => ({
  replace_records: { level, records },
  entry: "/w/top.sp",
  files: { "/w/top.sp": TOP, "/w/amp.inc": AMP },
});
const given = '@RNL(author="ac") { #R1 @PLACE(2, 2) }\n';

test("replaceRecords gives the file of a level with its records replaced, through the core and through the Worker", async () => {
  const done = core.replaceRecords(replace("amp", given));
  const redirected = core.replaceRecords({
    ...replace("amp", given),
    files: { "/w/top.sp": TOP, "/lib/real.inc": AMP },
    include_redirects: { "/w/top.sp": { "amp.inc": { kind: "direct", to: "/lib/real.inc" } } },
  });
  assert.deepEqual(redirected, { ...done, path: "/lib/real.inc" });
  // the included file, in its line endings, with the one record of the level replaced
  assert.deepEqual(done, {
    path: "/w/amp.inc",
    text: '.subckt amp in out\r\nR1 in out 1k\r\n* @RNL(author="ac") { #R1 @PLACE(2, 2) }\r\n.ends amp\r\n',
    removed: 1,
    added: 1,
  });
  // read back, the netlist has no error; the file level of the entry is a level too, and its file comes back
  const back = core.build({ entry: "/w/top.sp", files: { "/w/top.sp": TOP, "/w/amp.inc": done.text } });
  assert.deepEqual(back.diagnostics.filter((d) => d.severity === "error"), []);
  assert.equal(core.replaceRecords(replace("top.sp", "@RNL { #X1 @PLACE(0, 0) }")).path, "/w/top.sp");
  // a refusal is an Error that begins with its kind; a build and a replace each want their own answer
  assert.throws(() => core.replaceRecords(replace("none", "@RNL {}")), /^Error: RNL8403 writeback-replace-level-not-found: no level is titled none/);
  assert.throws(() => core.replaceRecords(replace("amp", "@RNL { #R9 @PLACE(0, 0) }")), /^Error: RNL8410 writeback-replace-records-unread: the records given do not read/);
  assert.throws(() => core.replaceRecords(untitled), /the request is not a replace-records request/);
  assert.throws(() => core.build(replace("amp", given)), /the request is not a build without parts/);
  assert.ok("replaced" in core.respond(replace("amp", given)));
  const worker = startCore();
  try {
    assert.deepEqual(await worker.replaceRecords(replace("amp", given)), done);
    await assert.rejects(worker.replaceRecords(replace("none", "@RNL {}")), /^Error: RNL8403 writeback-replace-level-not-found/);
  } finally {
    worker.terminate();
  }
});

const REVIEWED = '* amp\n* @RNL(type="header") { @VERSION("0.4") }\nM1 d g 0 0 nmos\n* @RNL { #M1 @PLACE(0, 0) }\n.end\n';
// 2026-12-09T10:31:25Z, written to the minute
const commenting = (review, op, seed) => ({
  edit_comments: op,
  stamp: { seconds: 1796812285, seed },
  entry: "/w/review.sp",
  files: { "/w/amp.sp": REVIEWED, "/w/review.sp": review },
});

test("editComments writes one change into a comment file, through the core and through the Worker", async () => {
  const review = core.commentFile("amp.sp", "spice");
  assert.equal(review, '* comments for amp.sp\n.include "amp.sp"\n* @RNL(type="header") { @VERSION("0.4")}\n');
  const add = { op: "add-comment", anchor: "#M1", text: "Why 4u?", by: "reviewer" };
  const done = core.editComments(commenting(review, add, 1));
  assert.equal(done.path, "/w/review.sp");
  assert.match(done.id, /^[0-9a-z]{6}$/);
  assert.equal(
    done.text,
    `${review}* @RNL(type="comment", anchor="#M1", id="${done.id}", by="reviewer", time="2026-12-09T10:31Z", text="Why 4u?") {}\n`,
  );
  // read back, the comment is on its anchor in the netlist the comment file includes
  const back = core.build({ entry: "/w/review.sp", files: { "/w/amp.sp": REVIEWED, "/w/review.sp": done.text } });
  const comments = back.levels.flatMap((l) => l.comments);
  assert.deepEqual(comments.map((c) => [c.id, c.anchor, c.text, c.resolved]), [[done.id, "#M1", "Why 4u?", false]]);
  // a refusal throws an Error that begins with its kind and carries it; a build and a change each want their own answer
  const missing = commenting(done.text, { op: "delete-comment", id: "zzzzzz" }, 2);
  const notFound = (e) =>
    e.code === "RNL8412" &&
    e.diagnosticName === "writeback-comment-not-found" &&
    e.message.startsWith("RNL8412 writeback-comment-not-found: no comment record has the id zzzzzz");
  assert.throws(() => core.editComments(missing), notFound);
  assert.throws(() => core.commentFile("amp.sp", "verilog"), (e) => e.code === "RNL8602");
  // marks in the coordinates of the level are made offsets from where the anchor is drawn, M1 at
  // (0, 0) here; an anchor with no position is refused
  const inScene = { op: "add-comment", anchor: "#M1", text: "here", marks: ["@LINE {(1, 2) (3, 4)}"], marks_at: "scene" };
  assert.match(core.editComments(commenting(review, inScene, 3)).text, /@LINE \{\(1, 2\) \(3, 4\)\}/);
  const nowhere = { ...inScene, anchor: "#X9" };
  assert.throws(() => core.editComments(commenting(review, nowhere, 3)), (e) => e.code === "RNL8419");
  assert.throws(() => core.editComments(untitled), /the request is not a comment change/);
  assert.throws(() => core.build(commenting(review, add, 1)), /the request is not a build without parts/);
  const worker = startCore();
  try {
    assert.deepEqual(await worker.editComments(commenting(review, add, 1)), done);
    assert.equal(await worker.commentFile("amp.sp", "spice"), review);
    await assert.rejects(worker.editComments(missing), notFound);
  } finally {
    worker.terminate();
  }
});

test("parts ask for a snapshot, through the core and through the Worker", async () => {
  const request = { ...untitled, parts: { drawing: false, host: true, model: true } };
  const s = core.snapshot(request);
  assert.equal(s.schema, "rnl-snapshot/1");
  assert.equal(s.drawing, undefined);
  assert.deepEqual(s.levels[0].host.instances.map((i) => i.id), ["#R1", "#C1"]);
  const instances = s.levels[0].model.objects.filter((o) => o.kind === "instance");
  assert.deepEqual(instances.map((o) => [o.id, o.at.value]), [["#R1", [0, 0]], ["#C1", [4, 0]]]);
  // the standard package's ground stubs for the unwired pins on 0, by where its rule is written
  assert.ok(s.levels[0].model.objects.some((o) => o.definition === "$GROUND_STUB" && o.id.startsWith("@")));
  assert.throws(() => core.build(request), /the request is not a build without parts/);
  assert.throws(() => core.snapshot(untitled), /the request is not a build with parts/);
  const worker = startCore();
  try {
    assert.deepEqual(await worker.snapshot(request), s);
  } finally {
    worker.terminate();
  }
});

test("snapshot usages separate written parameters from defaults and report effective priority", async () => {
  const entry = "/w/usage.sp";
  const source = `* package metadata
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="limits", version="1.2") {
*   $LIMIT = @DEFINE(roles=["part"], parameters=[["max", 5], ["strict", true], "unit"]) {}
* } }
R1 a b 1k
* @RNL { %u = #R1 @AS(max=3) $LIMIT; %u @PRIORITY("disabled") }
.end
`;
  const request = { entry, files: { [entry]: source }, parts: { host: true, model: true } };
  const worker = startCore();
  try {
    const snapshot = core.snapshot(request);
    assert.deepEqual(await worker.snapshot(request), snapshot);
    const objects = snapshot.levels[0].model.objects;
    const u = objects.find(o => o.id === "%u");
    assert.equal(u.state, "disabled");
    assert.deepEqual(u.definition_package, { name: "limits", version: "1.2" });
    assert.deepEqual(u.params, { max: 3 });
    assert.deepEqual(u.effective_params, { max: 3, strict: true });
    const part = objects.find(o => o.id === "#R1");
    assert.equal(part.usages.find(e => e.id === "%u").state, "disabled");
    for (const key of ["state", "definition_package", "effective_params"]) assert.equal(key in part, false);
    const unversioned = source.replace(', version="1.2"', "");
    const next = core.snapshot({ ...request, files: { [entry]: unversioned } });
    assert.deepEqual(next.levels[0].model.objects.find(o => o.id === "%u").definition_package,
      { name: "limits", version: "" });
  } finally {
    worker.terminate();
  }
});

test("the drawings of the objects without a position are kept for a request, through the core and through the Worker", async () => {
  const text = "* some left\n.model nmos nmos\nR1 a b 1k\nC1 b 0 1p\nM1 d g s 0 nmos\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
  const request = { entry: "/w/a.sp", files: { "/w/a.sp": text }, primitives: true };
  const carried = core.build(request);
  const listed = carried.levels[0].unplaced;
  assert.ok(listed.length >= 2 && listed.every((u) => u.svg && u.primitives));
  const asked = (items, names) => ({ drawings: { level: 0, items, names } });
  const names = listed.map((u) => u.name);
  const all = listed.map((_, k) => k);
  // nothing is kept by a build that does not ask for it
  assert.throws(() => core.drawings(asked(all, names)), /lazy_unplaced/);
  // the Document without the drawings of the objects, and those on request, are the Document with them
  const lazy = core.build({ ...request, lazy_unplaced: true });
  assert.ok(lazy.levels[0].unplaced.every((u) => u.svg === undefined && u.primitives === undefined));
  assert.deepEqual(lazy.levels[0].unplaced.map((u, k) => ({ ...u, svg: listed[k].svg, primitives: listed[k].primitives })), listed);
  const drawn = core.drawings(asked(all, names));
  assert.deepEqual(drawn, listed.map((u) => ({ svg: u.svg, primitives: u.primitives })));
  assert.deepEqual(core.drawings(asked([1, 0])), [drawn[1], drawn[0]]);
  // what is not there, or is of another build, is refused with the core's message
  assert.throws(() => core.drawings(asked([99], [])), /99/);
  assert.throws(() => core.drawings(asked([0], ["R9"])), { message: /built again/ });
  assert.throws(() => core.build(asked(all, names)), /the request is not a build without parts/);
  assert.ok("drawings" in core.respond(asked(all, names)));
  const worker = startCore();
  try {
    await assert.rejects(worker.drawings(asked(all, names)), /lazy_unplaced/);
    const built = await worker.build({ ...request, lazy_unplaced: true });
    assert.deepEqual(built, lazy);
    assert.deepEqual(await worker.drawings(asked(all, names)), drawn);
    await assert.rejects(worker.drawings(asked([0], ["R9"])), { message: /built again/ });
  } finally {
    worker.terminate();
  }
});

test("the Worker writes, and gives every request the packages its build brings", async () => {
  const plain = startCore();
  try {
    assert.equal((await plain.write(rcWrite([placeR1]))).text, core.write(rcWrite([placeR1])).text);
    await assert.rejects(plain.write(rcWrite([{ ...placeR1, op: "turn" }])), { message: 'op 0: unknown op "turn"' });
  } finally {
    plain.terminate();
  }
  // a copy of the build that brings one package
  const to = await mkdtemp(join(tmpdir(), "rnl-core-"));
  try {
    for (const name of ["core.js", "worker.js", "rnl_runtime_wasm.wasm", "package.json"]) await copyFile(new URL(name, dist), join(to, name));
    // a body record, or a package of a header alone is an alias package
    const acme = '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0")}\n@RNL {}\n';
    const files = JSON.stringify({ "/rnl-bundled/packages/acme.rnl": acme });
    await writeFile(join(to, "packages.js"), `export const files = ${files};\nexport const packageDirs = ["/rnl-bundled/packages"];\n`);
    const header = '* t\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="acme", version="1.0")}\nR1 a 0 1k\n';
    const request = { entry: "/w/t.sp", files: { "/w/t.sp": header } };
    const errors = (d) => d.diagnostics.filter((x) => x.severity === "error").map((x) => x.message);
    assert.notDeepEqual(errors(core.build(request)), []);
    const worker = startCore({ worker: pathToFileURL(join(to, "worker.js")) });
    try {
      assert.deepEqual(errors(await worker.build(request)), []);
      // a package file of the build named by path: the outline does not miss it, as the build does not
      const named = header.replace('version="1.0")', 'version="1.0", path="/rnl-bundled/packages/acme.rnl")');
      const byPath = { entry: "/w/t.sp", files: { "/w/t.sp": named } };
      assert.deepEqual((await worker.outline(byPath)).missing, []);
      assert.deepEqual((await worker.buildFile({ ...byPath, file: "t.sp" })).missing, []);
      const use = { level: "subckt:rc", op: "use-package", name: "acme", version: "1.0" };
      assert.deepEqual(errors((await worker.write(rcWrite([use, placeR1]))).document), []);
    } finally {
      worker.terminate();
    }
  } finally {
    await rm(to, { recursive: true, force: true });
  }
});

test("a catalog request lists the packages, through the core and through the Worker", async () => {
  const c = core.catalog({ catalog: {} });
  assert.deepEqual(Object.keys(c), ["packages", "symbols", "definitions", "sets"]);
  const resistor = c.symbols.find((s) => s.symbol === "$RESISTOR");
  assert.deepEqual([resistor.package, resistor.version, resistor.file], ["rnl-std-basic", "0.4", "rnl-std-basic.rnl"]);
  assert.deepEqual(resistor.pins, [
    { terminal: "p", at: [0, 2], direction: "up" },
    { terminal: "n", at: [0, -2], direction: "down" },
  ]);
  assert.deepEqual(resistor.box, [-1, -2, 1, 2]);
  assert.deepEqual(resistor.labels.map((l) => l.key), ["name", "value"]);
  // in 0.4 a rule of the package draws $GROUND with $GROUND_SYMBOL; neither names the other
  assert.equal(c.symbols.find((s) => s.symbol === "$GROUND_SYMBOL").package, "rnl-std-basic");
  assert.deepEqual(c.definitions.find((d) => d.definition === "$GROUND").roles, [["p", "net"]]);
  // only the standard series 0.4 is bundled
  const versions = (catalog, name) => catalog.packages.filter((p) => p.name === name).map((p) => p.version);
  assert.deepEqual(versions(c, "rnl-std"), []);
  assert.deepEqual(versions(c, "rnl-std-all"), ["0.4"]);
  // every version: still rnl-std-all of 0.4 alone
  const all = core.catalog({ catalog: { all_versions: true } });
  const series = [...new Set(all.packages.filter((p) => p.series).map((p) => p.version))].sort();
  assert.deepEqual(series, ["0.4"]);
  assert.deepEqual(versions(all, "rnl-std-all"), ["0.4"]);
  // a request's own package, by name
  const acme = '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="1.0")}\n@RNL { $ACME = @DEFINE-SYMBOL { (0, 0) @PIN(terminal=1, direction="up") } }\n';
  const own = { catalog: { packages: ["acme"] }, files: { "/p/acme.rnl": acme }, package_dirs: ["/p"] };
  assert.deepEqual(core.catalog(own).symbols.map((s) => [s.symbol, s.package, s.box]), [["$ACME", "acme", [0, 0, 0, 0]]]);
  // a catalog request and a build each want their own answer
  assert.throws(() => core.build({ catalog: {} }), /the request is not a build without parts/);
  assert.throws(() => core.catalog(untitled), /the request is not a catalog request/);
  assert.ok("catalog" in core.respond({ catalog: {} }));
  // in a Node worker thread, as loadCore gives it
  const worker = startCore();
  try {
    assert.deepEqual(await worker.catalog({ catalog: {} }), c);
    assert.deepEqual(await worker.catalog(own), core.catalog(own));
    await assert.rejects(worker.catalog({ catalog: { all_versions: "yes" } }), /^Error: the request is not valid: /);
  } finally {
    worker.terminate();
  }
});

test("a formats request lists the formats and detects files, through the core and through the Worker", async () => {
  // a package file by its suffix, or by its first record, a header with PACKAGE at the start of a line
  const pkg = '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="p", version="1.0")}\n';
  const detect = { "/w/a.inc": "* a\n", "/w/b.lib": "simulator lang=spectre\n", "/w/m.va": "module m;\nendmodule\n", "/w/p.rnl": "", "/w/p.pkg": pkg };
  const request = { formats: { detect } };
  const f = core.formats(request);
  assert.deepEqual(f.list.map((x) => [x.name, x.title, x.fallback]), [["spice", "SPICE", true], ["spectre", "Spectre", false], ["rnl", "RNL package", false], ["text", "Text", false]]);
  assert.deepEqual(f.detected, { "/w/a.inc": "spice", "/w/b.lib": "spectre", "/w/m.va": "text", "/w/p.rnl": "rnl", "/w/p.pkg": "rnl" });
  // a build that sets a file's format is a build, not a formats request
  const files = {
    "/w/top.sp": '* top\n.include "cells.scs"\nX1 a 0 amp\n.end\n',
    "/w/cells.scs": "simulator lang=spectre\nsubckt amp (p n)\nR1 (p n) resistor r=1k\nends amp\n",
  };
  const d = core.build({ entry: "/w/top.sp", files, formats: { "/w/cells.scs": "spice" } });
  assert.deepEqual(d.files.map((x) => [x.format, x.default_format]), [["spice", "spice"], ["spice", "spectre"]]);
  assert.deepEqual(d.formats, f.list);
  assert.throws(() => core.formats(untitled), /the request is not a formats request/);
  const worker = startCore();
  try {
    assert.deepEqual(await worker.formats(request), f);
  } finally {
    worker.terminate();
  }
});

test("the formats give the suffixes a frontend lists, and a bundled request the packages it lists as built in", async () => {
  const list = core.formats({ formats: {} }).list;
  const by = Object.fromEntries(list.map((f) => [f.name, f]));
  assert.deepEqual(by.spice.entries, ["sp", "spi", "spice", "cir", "ckt", "net", "netlist"]);
  assert.deepEqual(by.spice.listed, [...by.spice.entries, "inc", "lib"]);
  assert.deepEqual([by.spectre.listed, by.spectre.entries], [["scs"], ["scs"]]);
  assert.deepEqual([by.rnl.listed, by.text.listed, by.text.entries], [["rnl"], ["va", "vams"], []]);
  const bundled = core.bundled();
  const paths = Object.keys(bundled);
  assert.ok(paths.length > 0 && paths.every((p) => p.startsWith("<bundled>/") && p.endsWith(".rnl")), paths.join(", "));
  assert.ok(paths.every((p) => /@PACKAGE\(/.test(bundled[p])));
  const worker = startCore();
  try {
    assert.deepEqual(await worker.bundled(), bundled);
  } finally {
    worker.terminate();
  }
});

test("a folders request lists the files of folders a browser gives as every viewer lists a folder included", async () => {
  // the folder included is each path's first part; a file alone is kept when listed; nothing hidden, by the core's suffixes
  const paths = ["/lib/top.sp", "/lib/notes.txt", "/lib/.git/x.sp", "/lib/sub/parts.RNL", "/alone.va", "/alone.txt"];
  const listed = { files: ["/alone.va", "/lib/sub/parts.RNL", "/lib/top.sp"], truncated: [], limit: 2000 };
  assert.deepEqual(core.folders(paths), listed);
  // more files than a folder included brings in: the first ones met, and said
  // each folder has a limit of its own: big is listed in part, and said by name; small is listed whole
  const many = [...Array.from({ length: 2001 }, (_, i) => `big/f${String(i).padStart(4, "0")}.sp`), "small/a.sp"];
  const big = core.folders(many);
  assert.equal(big.files.length, 2001);
  assert.deepEqual(big.truncated, ["big"]);
  assert.equal(big.files.includes("big/f2000.sp"), false);
  assert.equal(big.files.includes("small/a.sp"), true);
  const worker = startCore();
  try {
    assert.deepEqual(await worker.folders(paths), listed);
  } finally {
    worker.terminate();
  }
});

test("a PATH-listing request lists a PATH folder from the paths a host gives as every viewer lists one", async () => {
  // a version folder is read with its parent, not searched; nothing hidden; a path a viewer never lists is left out
  const paths = ["top.rnl", "notes.txt", "0.3/", "0.3/cell.RNL", "0.3/deep/", "0.3/deep/x.sp", "sub/", "sub/x.sp"];
  const odd = [".git/", ".git/x.sp", "/abs.sp", "../up.sp", "a//b.sp"];
  const flat = { dirs: ["/C:/lib"], files: ["/C:/lib/0.3/cell.RNL", "/C:/lib/top.rnl"], truncated: false };
  assert.deepEqual(core.pathListing("/C:/lib", [...paths, ...odd]), flat);
  const deep = {
    dirs: ["/C:/lib", "/C:/lib/sub"],
    files: ["/C:/lib/0.3/cell.RNL", "/C:/lib/sub/x.sp", "/C:/lib/top.rnl"],
    truncated: false,
  };
  assert.deepEqual(core.pathListing("/C:/lib", paths, true), deep);
  // more sub-folders than a PATH folder brings in: the first ones met, and said
  const many = Array.from({ length: 505 }, (_, i) => `d${String(i).padStart(4, "0")}/`);
  const big = core.pathListing("/lib", many, true);
  assert.equal(big.dirs.length, 501);
  assert.equal(big.truncated, true);
  assert.throws(() => core.pathListing("/lib", "x.sp"), /the request is not valid/);
  const worker = startCore();
  try {
    assert.deepEqual(await worker.pathListing("/C:/lib", paths, true), deep);
  } finally {
    worker.terminate();
  }
});

test("decodeText reads bytes as rnl reads a file", () => {
  const encoded = (text) => new TextEncoder().encode(text);
  // UTF-8, without a byte order mark at the start
  assert.equal(decodeText(encoded(`${char(0xfeff)}* ${char(0xb5)}\n`)), `* ${char(0xb5)}\n`);
  assert.equal(decodeText(encoded(`* ${char(0xfeff)}\n`).buffer), `* ${char(0xfeff)}\n`);
  // not UTF-8: Latin-1, each byte the character of that code, also from 0x80 to 0x9f
  const bytes = new Uint8Array([0x0a, 0x2a, 0x20, 0xb5, 0xb0, 0x80, 0x9f, 0x0a]);
  assert.equal(decodeText(bytes.subarray(1)), `* ${char(0xb5, 0xb0, 0x80, 0x9f)}\n`);
  assert.equal(decodeText(bytes.buffer), `\n* ${char(0xb5, 0xb0, 0x80, 0x9f)}\n`);
  assert.equal(decodeText(new Uint8Array(70000).fill(0xe9)), char(0xe9).repeat(70000));
});

const canvasPath = "/library/analog-canvas-extensions.rnl";
const { publicPackageText, publicPackagesAvailable } = await import("../../../scripts/packages.mjs");
const hasPublicPackages = publicPackagesAvailable(["analog-canvas-extensions"]);
const canvasText = hasPublicPackages ? publicPackageText("analog-canvas-extensions", "0.7") : "";
const canvasNetlist = `* optional canvas
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="analog-canvas-extensions", version="0.7") }
R1 a 0 1k
* @RNL { #R1 @SET-SYMBOL $CANVAS_VCVS_CIRCLE; #R1 @PLACE(0, 0) }
.end
`;
const canvasRequest = { entry: "/canvas.sp", files: { "/canvas.sp": canvasNetlist, [canvasPath]: canvasText } };
test("the downloaded Canvas package is not built-in or searched merely because it is in files", { skip: !hasPublicPackages }, () => {
  const doc = core.build(canvasRequest);
  assert.ok(doc.diagnostics.some(d => d.severity === "error" && d.message.includes("package analog-canvas-extensions 0.7 cannot be found")));
  assert.ok(core.catalog({ catalog: {} }).packages.every(p => p.name.startsWith("rnl-std") || p.name === "alias-zh"));
});
test("the downloaded Canvas package resolves when explicitly placed in the pool", { skip: !hasPublicPackages }, () => {
  const doc = core.build({ ...canvasRequest, pool: [canvasPath] });
  assert.deepEqual(doc.diagnostics.filter(d => d.severity === "error"), []);
  assert.ok(doc.levels[0].svg.length > 0);
});

test("cold buildFile with include_std on a subcircuit unit and deep language constructs succeed through the core and Worker", async () => {
  const tb = "* A test bench\nX1 in out dut\nR1 out 0 1k\n.end\n";
  const cmp = "* A comparator\n.subckt comp a b\nR1 a b 1k\n.ends\n";
  const tbPath = "/lib/benches/tb/tb.sp";
  const cmpPath = "/lib/units/cmp/cmp.sp";
  const files = { [`/<pool>${tbPath}`]: tb, [cmpPath]: cmp };
  const common = {
    entry: cmpPath,
    files,
    pool: [`/<pool>${tbPath}`],
    package_dirs: [],
    search_paths: [],
    svg: true,
    primitives: false,
    flylines: true,
    lazy_unplaced: true,
    include_std: true,
    auto_include: true,
    library_prefix: "/<pool>",
    formats: {},
    library_edits: {},
    bindings: [],
    leaves: [],
    cache: true,
  };
  const worker = startCore();
  try {
    await worker.build({ entry: "/ready.sp", files: { "/ready.sp": "* Ready\n.end\n" }, svg: false });
    await worker.library({ library: { reload: true, refresh: [] }, pool: [tbPath], files: { [tbPath]: tb }, formats: {} });
    const out = await worker.outline({ ...common, outline: true, hints: true });
    assert.deepEqual(out.missing, []);
    const built = await worker.buildFile({ ...common, file: "cmp.sp", hints: false, spans: false, texts: false });
    assert.deepEqual(built.diagnostics.filter((d) => d.severity === "error"), []);
    assert.equal(built.levels.length, 2);
    assert.equal(built.levels[1].title, "comp");
    const mkDeep = (body) =>
      `* deep\n* @RNL(type="header") { @VERSION("0.4") }\nR1 a 0 1k\n* @RNL { (0,0) @TEXT("before"); ${body}; (3,0) @TEXT("after") }\n.end\n`;
    const cases = [
      mkDeep(`%s = ${"{ ".repeat(100)}#R1${" }".repeat(100)}`),
      mkDeep(`${Array.from({ length: 63 }, (_, k) => `%a${k} = %a${k + 1}`).join("; ")}; %a63 = #R1; %a0 @PLACE(0, 0)`),
      mkDeep(`${Array.from({ length: 62 }, (_, k) => `$D${k} = @DEFINE(roles=["x"]) { ?x @AS $D${k + 1} }`).join("; ")}; $D62 = @DEFINE(roles=["x"]) { ?x @PLACE(0, 0) }; #R1 @AS $D0`),
    ];
    for (const src of cases) {
      const doc = await worker.build({ entry: "/deep.sp", files: { "/deep.sp": src }, std: false, include_std: false, svg: false });
      assert.deepEqual(doc.diagnostics.filter((d) => d.severity === "error"), []);
    }
  } finally {
    worker.terminate();
  }
});

test("review context resolves numbered and named standard pins through the core and Worker", async () => {
  const worker = startCore();
  const entry = "/w/pins.sp";
  const source = `* circuit
* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="rnl-std-all", version="0.4") }
R1 a b 1k
* @RNL { #R1 @PLACE(10,20) }
* @RNL(type="comment", id="number", anchor="#R1:1", text="pin") {}
* @RNL(type="comment", id="named1", anchor="#R1::p", text="pin") {}
* @RNL(type="comment", id="lower1", anchor="#r1::p", text="pin") {}
.end
`;
  try {
    for (const api of [core, worker]) {
      const [level] = await api.commentSummary({ entry, files: { [entry]: source } }, { with_context: true });
      assert.equal(level.comments.length, 3);
      for (const row of level.comments) {
        const [pin] = row.context.objects;
        assert.equal(pin.ref, row.anchor);
        assert.equal(pin.kind, "pin");
        assert.deepEqual(pin.at, [10, 22]);
        assert.equal(pin.source.text, "R1 a b 1k");
      }
    }
  } finally {
    worker.terminate();
  }
});

test("review bundles keep compact defaults and validate options through the core and Worker", async () => {
  const worker = startCore();
  const entry = "/w/review.sp";
  const source = `* review
R1 a b 1k
* @RNL { #R1 @PLACE(10,20) }
* @RNL(type="comment", id="sample", anchor="#R1") { @LINE {(0,0) (4,2)} }
.end
`;
  const input = { entry, files: { [entry]: source } };
  const all = { id: "sample", with_context: true, with_marks: true };
  try {
    for (const api of [core, worker]) {
      const compact = await api.commentSummary(input);
      const [plain] = compact;
      assert.ok(!("revision" in plain || "marks" in plain.comments[0] || "context" in plain.comments[0]));
      assert.deepEqual(await api.commentSummary(input, { with_context: false, with_marks: false }), compact);
      const [level] = await api.commentSummary(input, all);
      assert.deepEqual(level, core.commentSummary(input, all)[0]);
      assert.match(level.revision.document_sha256, /^[a-f0-9]{64}$/);
      assert.deepEqual(level.revision.comment_files, ["review.sp"]);
      assert.ok(!("text" in level.revision.sources[0]));
      const [row] = level.comments;
      assert.deepEqual(row.marks[0].scene_points, [[10, 20], [14, 22]]);
      assert.equal(row.marks[0].statement, "@LINE { (0, 0) (4, 2) }");
      const instance = row.context.objects.find((o) => o.ref === "#R1");
      assert.deepEqual(instance.at, [10, 20]);
      assert.equal(instance.source.text, "R1 a b 1k");
      for (const invalid of [{ with_marks: 1 }, { with_context: "false" }, { with_context: null }, { with_mark: true }]) {
        await assert.rejects(async () => api.commentSummary(input, invalid), /not valid/);
      }
      await assert.rejects(async () => api.commentSvg(input, { with_marks: true }), /not valid/);
    }
  } finally {
    worker.terminate();
  }
});

test("comment exports and rejected pictures preserve deferred drawings and file spans", async () => {
  const worker = startCore();
  const entry = "/w/top.sp";
  const source = { entry, files: { [entry]: "* top\nR1 a b 1k\n.end\n" }, primitives: true, lazy_unplaced: true };
  const other = { ...source, files: { [entry]: "* top\nC2 a b 2p\n.end\n" }, cache: true, forget: true };
  const asked = { drawings: { level: 0, items: [0], names: ["R1"] } };
  try {
    for (const api of [core, worker]) {
      await api.build(source);
      const drawn = await api.drawings(asked);
      assert.ok(drawn[0].primitives);
      const pending = { ...source, file: "top.sp", cache: true, spans: false };
      await api.buildFile(pending);
      for (const file of [undefined, "top.sp"]) {
        const input = { ...other, file, spans: false };
        await api.commentSvg(input, { status: "all" });
        for (const comments of [{ crop: "context" }, { paper: "invalid" }]) {
          await assert.rejects(async () => api.commentSvg(input, comments), /crop|paper/);
          await assert.rejects(async () => api.build({ ...input, comments }), /crop|paper/);
        }
        assert.deepEqual(await api.drawings(asked), drawn);
      }
      const request = { ...source, rest_of: "top.sp" };
      const rest = api === core ? core.respond(request).rest : await worker.restOf(request);
      assert.ok(rest.spans.length > 0);
    }
  } finally {
    worker.terminate();
  }
});

test("build and single-file export layer thread badges between usage and current overlays", async () => {
  const worker = startCore();
  const entry = "/w/top.sp";
  const source = `* top
.include cell.inc
* @RNL(type="comment", scope="cell", id="answer", reply="parent", status="resolved", text="Done") {}
.end
`;
  const cell = `.subckt cell a b
R1 a b 1k
* @RNL { #R1 @PLACE(0,0); #R1:1 @CURRENT("in") }
* @RNL(type="comment", id="parent", layer="red", anchor="#R1") { (0,0) @CIRCLE(radius=0.5) }
* @RNL(type="comment", id="sketch", layer="bias-check") { @LINE {(-3,-2) (4,2)} }
.ends cell
`;
  const overlays = { usages: "all", currents: true };
  const request = { entry, files: { [entry]: source, "/w/cell.inc": cell }, overlays };
  const comments = { level: "cell", status: "resolved", dark: true, paper: "#18181c", recolor_base: false };
  try {
    for (const api of [core, worker]) {
      for (const file of [undefined, "cell.inc"]) {
        const input = { ...request, file, cache: true, lazy_unplaced: !!file };
        const build = (opts) => file ? api.buildFile(opts) : api.build(opts);
        const level = (doc) => doc.levels.find((l) => l.title === "cell");
        const base = level(await build(input)).svg;
        const svg = level(await build({ ...input, comments })).svg;
        const [image] = await api.commentSvg(input, comments);
        assert.equal(image.svg, svg);
        assert.equal((await api.commentSvg({ ...input, comments }))[0].svg, svg);
        assert.equal((await api.commentSvg({ ...input, comments: { typo: true } }, comments))[0].svg, svg);
        assert.ok(svg.indexOf("usage-overlays") >= 0);
        assert.ok(svg.indexOf("usage-overlays") < svg.indexOf("comment-marks"));
        assert.ok(svg.indexOf("comment-marks") < svg.indexOf("current-overlays"));
        assert.match(svg, /class="comment-badge resolved" data-thread="parent"/);
        assert.match(svg, /stroke="#18181c"/);
        assert.match(svg, /fill="#ff6b7f"/);
        assert.match(svg, />2<\/text>/);
        assert.doesNotMatch(svg, /data-comment="sketch"/);
        const hidden = { ...comments, status: "open", hidden_layers: ["default"] };
        assert.equal(level(await build({ ...input, comments: hidden })).svg, base);
        assert.equal((await api.commentSvg(input, hidden))[0].svg, base);
        assert.equal(level(await build(input)).svg, base);
        const crop = { ...comments, id: "sketch", status: "all", crop: "context" };
        assert.equal(level(await build({ ...input, comments: crop })).svg, (await api.commentSvg(input, crop))[0].svg);
        for (const invalid of [{ id: "missing" }, { crop: "context" }, { status: "other" }, { paper: "red" }, { typo: true }]) {
          await assert.rejects(async () => build({ ...input, comments: invalid }));
          await assert.rejects(async () => api.commentSvg(input, invalid));
        }
      }
    }
  } finally {
    worker.terminate();
  }
});

test("a layer and its strokes are updated together and inspected on demand", async () => {
  const worker = startCore();
  try {
    for (const api of [core, worker]) {
      const source = await api.commentFile("amp.sp", "spice");
      const add = { op: "add-comment", layer: "red", anchor: "#M1", marks: ["@LINE {(0,0) (1,1)}", "@LINE {(2,3) (4,5)}"] };
      const { id, text } = await api.editComments(commenting(source, add, 1));
      assert.ok(!text.includes("text="));
      const op = { op: "update-comment", id, layer: "blue", text: "Routing", marks: ["@LINE {(-2,0) (2,0)}"] };
      const result = await api.editComments(commenting(text, op, 2));
      const { entry, files } = commenting(result.text, op, 2);
      const input = { entry, files, svg: false };
      const [c] = (await api.build(input)).levels[0].comments;
      assert.equal(c.id, id);
      assert.equal(c.layer, "blue");
      assert.equal(c.text, "Routing");
      assert.ok(c.modified);
      assert.deepEqual(c.bounds, [-2, 0, 2, 0]);
      const [level] = await api.commentSummary(input, { id });
      const [summary] = level.comments;
      assert.equal(summary.thread, 1);
      assert.equal(summary.point_count, 2);
      assert.equal(summary.length, 4);
      assert.equal(summary.explicit_anchor.ref, "#M1");
      assert.ok(!("marks" in summary));
      const [image] = await api.commentSvg(input, { id, crop: "context", dark: true });
      assert.match(image.svg, /data-layer="blue"/);
      assert.match(image.svg, /#3bc9db/);
      assert.match(image.svg, /class="comment-badge"[^>]*><path [^>]+stroke="#17191d"/);
      assert.deepEqual(await api.commentSummary(input, { layer: "red" }), []);
      await assert.rejects(async () => api.commentSvg(input, { id: "missing", crop: "context" }), /no comment matches/);
    }
  } finally {
    worker.terminate();
  }
});

test("long flat strokes are bounded in a Worker with standard packages enabled", async () => {
  const worker = startCore();
  try {
    for (const n of [4096, 4097]) {
      const mark = "@LINE {" + "(1,2) ".repeat(n) + "}";
      const op = { op: "add-comment", marks: [mark], layer: "green", marks_at: "scene" };
      const req = { ...commenting(core.commentFile("amp.sp", "spice"), op, 4), include_std: true };
      if (n > 4096) {
        await assert.rejects(worker.editComments(req), /4096/);
      } else {
        const { text, id } = await worker.editComments(req);
        const { files, entry } = commenting(text, op, 4);
        const rows = await worker.commentSummary({ files, entry, include_std: true }, { id });
        assert.equal(rows[0].comments[0].point_count, n);
      }
    }
  } finally {
    worker.terminate();
  }
});

test("incomplete projections warn against replacing the comment body", async () => {
  const short = "@LINE {(1,2) (3,4)}";
  const long = "@LINE {" + "(1,2) ".repeat(4097) + "}";
  const entry = "/w/ink.sp";
  const files = {
    [entry]: [
      "* ink", "R1 a b 1k",
      `* @RNL(type="comment", id="long", text="A") { ${long}; ${short} }`,
      `* @RNL(type="comment", id="bad", text="B") { @FOO {}; ${short} }`,
      '* @RNL(type="comment", id="param", text="C") { @LINE(arrow="bad") {(1,2) (3,4)} }',
      `* @RNL(type="comment", id="ok", text="D") { ${short} }`,
      ".end", "",
    ].join("\n"),
  };
  const worker = startCore();
  try {
    for (const api of [core, worker]) {
      const request = { entry, files, svg: false };
      const doc = await api.build(request);
      const file = await api.buildFile({ ...request, file: "ink.sp", cache: true });
      const rows = await api.commentSummary(request);
      for (const list of [doc.levels[0].comments, file.levels[0].comments, rows[0].comments]) {
        assert.deepEqual(list.map(c => c.id), ["long", "bad", "param", "ok"]);
        assert.deepEqual(list.map(c => c.incomplete), [true, true, true, undefined]);
        assert.ok(!("incomplete" in list[3]));
        assert.deepEqual(list.map(c => c.mark_count ?? c.marks.length), [1, 1, 1, 1]);
      }
    }
  } finally {
    worker.terminate();
  }
});

test("header edits preserve incomplete strokes and still reject a new error", async () => {
  const body = "{ @LINE {" + "(1,2) ".repeat(4097) + "}; @LINE {(7,8) (9,10)} }\n";
  const source = core.commentFile("amp.sp", "spice") + '* @RNL(type="comment", id="ink", text="A") ' + body;
  const worker = startCore();
  try {
    for (const api of [core, worker]) {
      let text = source;
      for (const op of [
        { op: "set-status", status: "resolved" },
        { op: "edit-text", text: "a longer note ".repeat(20) },
        { op: "update-comment", layer: "orange", text: "B" },
        { op: "set-status", status: "open" },
      ]) {
        const result = await api.editComments(commenting(text, { ...op, id: "ink" }, 1));
        assert.equal(result.id, "ink");
        assert.ok(result.text.endsWith(body));
        text = result.text;
      }
      assert.match(text, /layer="orange"/);
      assert.doesNotMatch(text, /status=/);
      const bad = { op: "update-comment", id: "ink", layer: "orange " };
      await assert.rejects(async () => api.editComments(commenting(text, bad, 1)), e => e.code === "RNL8417");
    }
  } finally {
    worker.terminate();
  }
});

test("an existing point overrun in a subcircuit leaves a different level editable", () => {
  const line = "@LINE {" + "(1,2) ".repeat(4096) + "}";
  const full = ('* @RNL(type="comment") { ' + Array(8).fill(line).join("; ") + " }\n").repeat(8);
  const entry = "/w/large.sp";
  const source = '* large\nR1 a b 1k\n* @RNL(type="comment", id="top", text="A") {}\n' +
    '.subckt cell a b\nR2 a b 1k\n* @RNL(type="comment", id="inner", text="B") {}\n' +
    full + '* @RNL(type="comment") { @LINE {(0,0) (1,1)} }\n.ends\n.end\n';
  const request = id => ({
    entry, files: { [entry]: source }, stamp: { seconds: 1796812285, seed: 1 },
    edit_comments: { op: "update-comment", id, marks: ["@LINE {(2,3) (4,5)}"] },
  });
  const result = core.editComments(request("top"));
  assert.match(result.text, /@LINE \{\(2,3\) \(4,5\)\}/);
  assert.equal(result.text.slice(result.text.indexOf(".subckt")), source.slice(source.indexOf(".subckt")));
  assert.throws(() => core.editComments(request("inner")), e => e.code === "RNL8417");
});
