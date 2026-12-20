// Unit tests for Phase 6A: Format 3 archive preflight verification, Rust archive/embed
// manifest security boundaries, and Viewer API capability contract.

import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";

import { loadCore } from "../../bindings/runtime-wasm/dist/core.js";
import { parseManifest } from "../../bindings/runtime-wasm/dist/manifest-api.js";
import { verifyFormat3Reading } from "../../apps/viewer-ui/project-review.js";
import { API_FEATURES, MAX_OPEN_BYTES } from "../../apps/viewer-ui/viewer-api-contract.js";

const core = await loadCore(fs.readFileSync(new URL("../../bindings/runtime-wasm/dist/rnl_runtime_wasm.wasm", import.meta.url)));

const sha256 = (text) => crypto.createHash("sha256").update(Buffer.from(text, "utf8")).digest("hex");

function sampleOutline({
  sectionLines = [2, 4],
  instances = 1,
  diagnostics = [],
  includeTarget = 1,
  format = "spice",
} = {}) {
  return {
    path: "/mount-1/top.sp",
    files: [
      {
        path: "top.sp",
        format: "spice",
        text_hash: "aaaa1111bbbb2222",
        includes: [{ line: 2, file: includeTarget }],
        levels: [0],
      },
      {
        path: "models.lib",
        format,
        text_hash: "cccc3333dddd4444",
        includes: [],
        levels: [1],
      },
    ],
    levels: [
      { kind: "file", title: "top.sp", file: 0, lines: null, instances: 1, ports: [], calls: [] },
      { kind: "subckt", title: "nmos_mod", file: 1, lines: sectionLines, instances, ports: ["d", "g", "s"], calls: [] },
    ],
    diagnostics,
  };
}

test("verifyFormat3Reading accepts identical archive reopen and detects section, binding, and diagnostic drift", () => {
  const before = sampleOutline();
  const after = sampleOutline();
  const bindingsBefore = [
    {
      from: "/mount-1/top.sp",
      name: "AMP",
      entry: "/mount-1/amp_v1.sp",
      definition: "amp_v1",
      symbol: "/mount-1/amp.rnl",
      candidates: [
        { entry: "/mount-1/amp_v1.sp", definition: "amp_v1", symbol: "/mount-1/amp.rnl", label: "v1" },
        { entry: "/mount-1/amp_v2.sp", definition: "amp_v2", symbol: null, label: "v2" },
      ],
    },
  ];
  const bindingsAfter = [
    {
      from: "/mount-2/top.sp",
      name: "AMP",
      entry: "/mount-2/amp_v1.sp",
      definition: "amp_v1",
      symbol: "/mount-2/amp.rnl",
      candidates: [
        { entry: "/mount-2/amp_v1.sp", definition: "amp_v1", symbol: "/mount-2/amp.rnl", label: "v1" },
        { entry: "/mount-2/amp_v2.sp", definition: "amp_v2", symbol: null, label: "v2" },
      ],
    },
  ];
  const stripMount = (p) => p.replace(/^\/mount-\d+\//, "");

  assert.doesNotThrow(() => {
    verifyFormat3Reading({
      beforeOutline: before,
      afterOutline: after,
      beforeNameOf: (f) => f.path,
      afterNameOf: (f) => f.path,
      expectedBindings: bindingsBefore,
      actualBindings: bindingsAfter,
      mapBeforePath: stripMount,
      mapAfterPath: stripMount,
    });
  });

  // Drift 1: `.lib` section changed within the exact same file (different level line span).
  const wrongSection = sampleOutline({ sectionLines: [7, 10] });
  assert.throws(() => {
    verifyFormat3Reading({
      beforeOutline: before,
      afterOutline: wrongSection,
      beforeNameOf: (f) => f.path,
      afterNameOf: (f) => f.path,
      expectedBindings: bindingsBefore,
      actualBindings: bindingsAfter,
      mapBeforePath: stripMount,
      mapAfterPath: stripMount,
    });
  }, /could not be verified/);

  // Drift 2: Secondary multi-version binding candidate dropped or altered.
  const droppedCandidate = [
    {
      ...bindingsAfter[0],
      candidates: [bindingsAfter[0].candidates[0]],
    },
  ];
  assert.throws(() => {
    verifyFormat3Reading({
      beforeOutline: before,
      afterOutline: after,
      beforeNameOf: (f) => f.path,
      afterNameOf: (f) => f.path,
      expectedBindings: bindingsBefore,
      actualBindings: droppedCandidate,
      mapBeforePath: stripMount,
      mapAfterPath: stripMount,
    });
  }, /could not be verified/);

  // Drift 3: Reopening introduces a new error diagnostic (e.g. ambiguity or missing section).
  const withNewError = sampleOutline({
    diagnostics: [{ severity: "error", code: "E123", message: "section ff not found" }],
  });
  assert.throws(() => {
    verifyFormat3Reading({
      beforeOutline: before,
      afterOutline: withNewError,
      beforeNameOf: (f) => f.path,
      afterNameOf: (f) => f.path,
      expectedBindings: bindingsBefore,
      actualBindings: bindingsAfter,
      mapBeforePath: stripMount,
      mapAfterPath: stripMount,
    });
  }, /section ff not found/);
});

test("Rust manifest parser validates Format 3 archive members strictly as OfflineArchive and blocks local paths in embed manifests", () => {
  const topText = '* top\n.include "dep.inc"\n.end\n';
  const depText = "* dep\nR1 a 0 1k\n";
  const archiveManifest = parseManifest(core, JSON.stringify({
    format: 3,
    kind: "library",
    id: "offline-kit",
    entries: ["top.sp"],
    leaves: ["nmos_leaf"],
    pool: ["dep.inc"],
    files: {
      "top.sp": {
        member: "top.sp",
        src: "https://example.test/kit/top.sp",
        sha256: sha256(topText),
        size: Buffer.byteLength(topText),
      },
      "dep.inc": {
        member: "dep.inc",
        sha256: sha256(depText),
        size: Buffer.byteLength(depText),
      },
    },
  }), { origin: "archive", archiveId: 42 });

  assert.equal(archiveManifest.trust, "offline-archive");
  assert.equal(archiveManifest.files["top.sp"].anchored_source.kind, "archive");
  assert.equal(archiveManifest.files["top.sp"].anchored_source.archive_id, 42);
  assert.equal(archiveManifest.files["top.sp"].anchored_source.member, "top.sp");
  assert.equal(archiveManifest.files["top.sp"].anchored_source.origin_url, "https://example.test/kit/top.sp");

  // Inline embed manifest accepts `text` and `https://` `src`.
  const embedOk = parseManifest(core, JSON.stringify({
    format: 3,
    kind: "library",
    id: "inline-kit",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: topText },
      "dep.inc": { src: "https://example.test/kit/dep.inc", sha256: sha256(depText), size: Buffer.byteLength(depText) },
    },
  }), { origin: "embed" });
  assert.equal(embedOk.trust, "embed-inline");
  assert.equal(embedOk.files["top.sp"].anchored_source.kind, "inline");
  assert.equal(embedOk.files["dep.inc"].anchored_source.kind, "remote");

  // Inline embed manifest rejects every local, relative, file://, http://, or member path.
  const forbiddenPayloads = [
    { format: 3, files: { "top.sp": { src: "/etc/passwd" } } },
    { format: 3, files: { "top.sp": { src: "../secret.sp" } } },
    { format: 3, files: { "top.sp": { src: "C:/Windows/win.ini" } } },
    { format: 3, files: { "top.sp": { src: "file:///tmp/a.sp" } } },
    { format: 3, files: { "top.sp": { src: "http://example.test/a.sp" } } },
    { format: 3, files: { "top.sp": {} } },
    { format: 3, files: { "top.sp": { member: "top.sp" } } },
    { format: 3, paths: ["../outside"], files: { "top.sp": { text: topText } } },
  ];
  for (const payload of forbiddenPayloads) {
    assert.throws(() => parseManifest(core, JSON.stringify(payload), { origin: "embed" }));
  }
});

test("Viewer API contract advertises manifestObject and retains 64 MiB open limit", () => {
  assert.ok(API_FEATURES.includes("manifest"));
  assert.ok(API_FEATURES.includes("manifestObject"));
  assert.equal(MAX_OPEN_BYTES, 64 * 1024 * 1024);
});
