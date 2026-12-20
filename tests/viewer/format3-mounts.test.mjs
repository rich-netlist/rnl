// Node unit tests for Format 3 Phase 5A library mount store, identities,
// TrustOrigin isolation, session overrides, visual ordering, transactional Dissolve,
// include directive parsing, and subcircuit port-mismatch detection.
// Validates directly against the real Rust rnl-manifest WASM engine (zero mocks).

import { test } from "node:test";
import assert from "node:assert/strict";
import { loadCore } from "../../bindings/runtime-wasm/dist/core.js";
import { parseManifest as wasmParseManifest } from "../../bindings/runtime-wasm/dist/manifest-api.js";
import {
  SESSION_MOUNT_ID,
  allowsGlobalEnvFallback,
  allowsLocalDisk,
  createMountStore,
  executeDissolve,
  extractSubcktPorts,
  hasNumericFileKeys,
  isRemoteTrust,
  logicalFileId,
  physicalKeyOf,
  planDissolve,
  portsDiffer,
  serializeManifestForJson,
  summarizeRules,
} from "../../apps/viewer-ui/library-mounts.js";
import { parseIncludeDirective } from "../../apps/viewer-ui/text-lines.js";

const core = await loadCore(new URL("../../bindings/runtime-wasm/dist/rnl_runtime_wasm.wasm", import.meta.url));
const rustParse = ({ input, origin = "local", base, archiveId }) =>
  wasmParseManifest(core, input, {
    origin,
    ...(base !== undefined ? { base } : {}),
    ...(archiveId !== undefined ? { archiveId } : {}),
  });

test("three orthogonal identities keep duplicate manifest ids isolated across mounts", async () => {
  const store = createMountStore();
  const raw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "analog-lib",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* top\nR1 a 0 1k\n.end\n" },
    },
  });
  const m1 = store.mountLibrary({
    manifest: rustParse({ input: raw, origin: "local", base: "/ws-a" }),
    origin: "local",
    base: "/ws-a",
    name: "a.json",
  });
  const m2 = store.mountLibrary({
    manifest: rustParse({ input: raw, origin: "local", base: "/ws-b" }),
    origin: "local",
    base: "/ws-b",
    name: "b.json",
  });

  assert.notEqual(m1.mountId, m2.mountId);
  assert.notEqual(logicalFileId(m1.mountId, "top.sp").key, logicalFileId(m2.mountId, "top.sp").key);

  const c1 = await store.compileBuildContext(m1.mountId, "top.sp");
  const c2 = await store.compileBuildContext(m2.mountId, "top.sp");
  assert.notEqual(c1.entry, c2.entry);
  assert.equal(c1.trust, "local-user");
  assert.equal(c1.remote, false);
});

test("TrustOrigin isolation blocks local disk and global PATH fallback on remote manifests", async () => {
  const store = createMountStore();
  const remoteJson = JSON.stringify({
    format: 3,
    kind: "library",
    id: "remote-pdk",
    entries: ["top.sp"],
    files: {
      "top.sp": { src: "https://example.test/pdk/top.sp" },
      "models/tt.inc": { src: "https://example.test/pdk/models/tt.inc" },
    },
  });
  const parsed = rustParse({ input: remoteJson, origin: "remote", base: "https://example.test/pdk/manifest.json" });
  assert.equal(parsed.trust, "remote");
  assert.equal(allowsLocalDisk(parsed.trust), false);
  assert.equal(allowsGlobalEnvFallback(parsed.trust), false);
  assert.equal(isRemoteTrust(parsed.trust), true);

  const mount = store.mountLibrary({
    manifest: parsed,
    origin: "remote",
    base: "https://example.test/pdk/manifest.json",
    name: "manifest.json",
  });
  const compiled = await store.compileBuildContext(mount.mountId, "top.sp", {
    globalPaths: [{ dir: "/local/user/path", subfolders: true }],
  });
  assert.equal(compiled.remote, true);
  assert.equal(compiled.allowEnv, false);
  assert.deepEqual(compiled.buildContext.scope_paths ?? [], []);
});

test("visual file/library reorder and Reset Order never mutate effectiveRulesVersion; numeric keys persist order[]", async () => {
  const store = createMountStore();
  const raw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "ordered-lib",
    entries: ["zeta.sp"],
    files: {
      "zeta.sp": { text: "* z\n.end\n" },
      "alpha.sp": { text: "* a\n.end\n" },
      "0": { text: "* zero\n.end\n" },
      "10": { text: "* ten\n.end\n" },
    },
    order: ["zeta.sp", "10", "alpha.sp", "0"],
  });
  const parsed = rustParse({ input: raw, origin: "local", base: "/lib" });
  const mount = store.mountLibrary({ manifest: parsed, origin: "local", base: "/lib" });

  assert.deepEqual(store.getOrderedFiles(mount.mountId), ["zeta.sp", "10", "alpha.sp", "0"]);
  assert.equal(hasNumericFileKeys(store.getOrderedFiles(mount.mountId)), true);

  const before = await store.compileBuildContext(mount.mountId, "zeta.sp");
  store.reorderFiles(mount.mountId, 0, 3);
  assert.deepEqual(store.getOrderedFiles(mount.mountId), ["10", "alpha.sp", "0", "zeta.sp"]);
  const afterReorder = await store.compileBuildContext(mount.mountId, "zeta.sp");
  assert.equal(afterReorder.rulesVersion, before.rulesVersion, "visual file reorder must not change effectiveRulesVersion");

  // Re-serializing preserves explicit `order` when numeric keys are present.
  const json = serializeManifestForJson(mount.manifest, {
    fileOrder: store.getOrderedFiles(mount.mountId),
    includeOrder: true,
  });
  assert.deepEqual(json.order, ["10", "alpha.sp", "0", "zeta.sp"]);

  // Reset Order modes
  store.resetFileOrder(mount.mountId, "name");
  assert.deepEqual(store.getOrderedFiles(mount.mountId), ["0", "10", "alpha.sp", "zeta.sp"]);
  store.resetFileOrder(mount.mountId, "manifest");
  assert.deepEqual(store.getOrderedFiles(mount.mountId), ["zeta.sp", "10", "alpha.sp", "0"]);
});

test("session overrides are per-(mountId, logicalPath), never mutate manifest, bump rulesVersion, and clear on unmount", async () => {
  const store = createMountStore();
  const raw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "override-lib",
    entries: ["top.sp"],
    files: {
      "top.sp": {
        text: '* top\n.include "m.inc"\nX1 a 0 amp\n.end\n',
        redirects: {
          subckt: {
            amp: [
              { to: "v1.sp", definition: "amp_v1", label: "Version 1" },
              { to: "v2.sp", definition: "amp_v2", label: "Version 2" },
            ],
          },
        },
      },
      "m.inc": { text: "* default 1k\nR1 a 0 1k\n" },
      "alt.inc": { text: "* alt 99k\nR1 a 0 99k\n" },
      "v1.sp": { text: ".subckt amp_v1 in out\nR1 in out 1k\n.ends\n" },
      "v2.sp": { text: ".subckt amp_v2 in out bias\nR1 in out 2k\n.ends\n" },
    },
  });
  const parsed = rustParse({ input: raw, origin: "local", base: "/ovr" });
  const mount = store.mountLibrary({ manifest: parsed, origin: "local", base: "/ovr" });

  const baseCtx = await store.compileBuildContext(mount.mountId, "top.sp");
  assert.equal(baseCtx.buildContext.bindings[0].definition, "amp_v1");
  assert.equal(baseCtx.buildContext.bindings[0].candidates.length, 2);

  // Include redirect override
  store.setIncludeOverride(mount.mountId, "top.sp", "./m.inc", "alt.inc");
  assert.deepEqual(mount.manifest.files["top.sp"].redirects.include ?? {}, {}, "manifest must stay unmutated");

  // Subckt Remember override promotes v2 to primary while preserving all candidates
  store.setSubcktOverride(mount.mountId, "top.sp", "amp", { to: "v2.sp", definition: "amp_v2", label: "Version 2" }, [
    { to: "v1.sp", definition: "amp_v1", label: "Version 1" },
    { to: "v2.sp", definition: "amp_v2", label: "Version 2" },
  ]);

  const overCtx = await store.compileBuildContext(mount.mountId, "top.sp");
  assert.notEqual(overCtx.rulesVersion, baseCtx.rulesVersion);
  const topWs = overCtx.entry;
  assert.equal(overCtx.buildContext.include_redirects[topWs]["m.inc"].to, `/${mount.mountId}/alt.inc`);
  assert.equal(overCtx.buildContext.bindings[0].definition, "amp_v2");
  assert.equal(overCtx.buildContext.bindings[0].candidates.length, 2);
  assert.equal(overCtx.buildContext.bindings[0].candidates[0].definition, "amp_v2");
  assert.equal(overCtx.buildContext.bindings[0].candidates[1].definition, "amp_v1");
  // Underlying manifest still untouched
  assert.equal(mount.manifest.files["top.sp"].redirects.subckt.amp.candidates[0].definition, "amp_v1");

  // Unmount automatically clears overrides for that mountId
  store.unmountLibrary(mount.mountId);
  assert.equal(store.hasOverrides(mount.mountId), false);
  assert.equal(store.getMount(mount.mountId), null);
});

test("Dissolve into Session: 5-step transaction handles collisions (<id>/ prefix), unsaved draft block, trust preservation, and Rust rollback", async () => {
  const store = createMountStore();

  // Seed Session with an existing local `top.sp`
  const sessionInit = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["top.sp"],
      files: {
        "top.sp": { text: "* local session top\nR1 a 0 1k\n.end\n" },
      },
    }),
    origin: "local",
    base: "/session",
  });
  store.mergeIntoSession({ manifest: sessionInit });

  // Mount a REMOTE library that ALSO has `top.sp` + `helper.inc` + `config.display`
  const remoteLib = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "remote-kit",
      entries: ["top.sp"],
      files: {
        "top.sp": { src: "https://example.test/kit/top.sp" },
        "helper.inc": { src: "https://example.test/kit/helper.inc" },
      },
      redirects: {
        include: { "dep.inc": "helper.inc" },
      },
      config: {
        file: "top.sp",
        display: { background: "dark" },
      },
    }),
    origin: "remote",
    base: "https://example.test/kit/manifest.json",
  });
  const mount = store.mountLibrary({
    manifest: remoteLib,
    origin: "remote",
    base: "https://example.test/kit/manifest.json",
  });
  store.setIncludeOverride(mount.mountId, "top.sp", "alt.inc", "helper.inc");

  // Step 1: overwrite blocked when target in Session has unsaved drafts
  const sessionTopPhys = physicalKeyOf(store.getSession().manifest.files["top.sp"], "top.sp");
  const blockedOverwrite = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "overwrite",
    unsavedPhysicalKeys: new Set([sessionTopPhys]),
    validateManifest: rustParse,
  });
  assert.equal(blockedOverwrite.ok, false);
  assert.equal(blockedOverwrite.reason, "unsaved-drafts");
  assert.ok(store.getMount(mount.mountId), "blocked dissolve must leave library mounted");

  // Step 5: forced validation error triggers full rollback (zero mutation)
  const rolledBack = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "prefix",
    validateManifest: async () => { throw new Error("simulated Rust validation failure"); },
  });
  assert.equal(rolledBack.ok, false);
  assert.equal(rolledBack.reason, "validation-failed");
  assert.ok(store.getMount(mount.mountId), "rollback must keep library mounted");
  assert.equal(Object.hasOwn(store.getSession().manifest.files, "remote-kit/top.sp"), false);
  assert.equal(store.hasOverrides(mount.mountId, "top.sp"), true);

  // Successful 5-step Dissolve with default `<id>/` prefix + real Rust validation
  const plan = planDissolve(store, mount.mountId, { conflictStrategy: "prefix" });
  assert.equal(plan.ok, true);
  assert.equal(plan.collisions.length, 1);
  assert.equal(plan.collisions[0].prefixedPath, "remote-kit/top.sp");
  assert.equal(plan.hasUnappliedDisplay, true);

  const commentOwners = new Map([["top.sp.comment.rnl", "top.sp"]]);
  const res = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "prefix",
    validateManifest: rustParse,
    commentOwners,
    activeFile: "top.sp",
    applyDisplay: true,
  });
  assert.equal(res.ok, true);
  assert.equal(res.remappedActiveFile, "remote-kit/top.sp");
  assert.equal(res.remappedCommentOwners.get("top.sp.comment.rnl"), "remote-kit/top.sp");
  assert.equal(res.applyDisplayOnce, true);
  assert.deepEqual(res.display, { background: "dark" });

  // Library unmounted; Session holds original local `top.sp`, prefixed remote `remote-kit/top.sp`, and direct `helper.inc`
  assert.equal(store.getMount(mount.mountId), null);
  const sess = store.getSession().manifest;
  assert.equal(sess.files["top.sp"].trust, "local-user");
  assert.equal(sess.files["remote-kit/top.sp"].trust, "remote", "dissolved remote file must NOT escalate trust");
  assert.equal(sess.files["remote-kit/top.sp"].anchored_source.kind, "remote");
  assert.equal(sess.files["remote-kit/top.sp"].anchored_source.url, "https://example.test/kit/top.sp");
  assert.equal(sess.files["helper.inc"].trust, "remote");
  assert.deepEqual(sess.config.display, {}, "config.display must be discarded from session after dissolve");

  // Remapped session override transferred to SESSION_MOUNT_ID under `remote-kit/top.sp`
  const migratedOvr = store.getFileOverrides(SESSION_MOUNT_ID, "remote-kit/top.sp");
  assert.equal(migratedOvr?.include?.["alt.inc"]?.to, "helper.inc");

  // Compiling dissolved remote file in Session still enforces remote isolation (never pulls global PATH!)
  const dissolvedCtx = await store.compileBuildContext(SESSION_MOUNT_ID, "remote-kit/top.sp", {
    globalPaths: [{ dir: "/local/disk/path", subfolders: true }],
  });
  assert.equal(dissolvedCtx.remote, true);
  assert.equal(dissolvedCtx.allowEnv, false);
  assert.equal(dissolvedCtx.buildContext.scope_paths ?? undefined, undefined);
});

test("parseIncludeDirective and extractSubcktPorts handle SPICE, Spectre, ahdl_include, and port mismatches", () => {
  const lines = [
    '* test',
    '.include "models/v1.inc"',
    '.lib "pdk.lib" tt',
    'include "spectre.scs" section=ff',
    'ahdl_include "res.va"',
  ];
  assert.deepEqual(parseIncludeDirective(lines, 1), { directive: ".include", target: "models/v1.inc", section: null, line: 2 });
  assert.deepEqual(parseIncludeDirective(lines, 2), { directive: ".lib", target: "pdk.lib", section: "tt", line: 3 });
  assert.deepEqual(parseIncludeDirective(lines, 3), { directive: "include", target: "spectre.scs", section: "ff", line: 4 });
  assert.deepEqual(parseIncludeDirective(lines, 4), { directive: "ahdl_include", target: "res.va", section: null, line: 5 });

  const spiceText = ".subckt amp_alt inp inn out\n+ vdd vss params: rval=1k\nR1 inp out rval\n.ends\n";
  const spectreText = "subckt amp_s (inp inn out)\n  R1 (inp out) resistor r=1k\nends amp_s\n";
  const p1 = extractSubcktPorts(spiceText, "amp_alt");
  const p2 = extractSubcktPorts(spectreText, "amp_s");
  assert.deepEqual(p1, ["inp", "inn", "out", "vdd", "vss"]);
  assert.deepEqual(p2, ["inp", "inn", "out"]);
  assert.equal(portsDiffer(p1, p2), true);
  assert.equal(portsDiffer(["INP", "INN", "OUT"], p2), false);
});

test("summarizeRules counts paths, redirects, config flags, and active session overrides", () => {
  const parsed = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "rules-lib",
      entries: ["top.sp"],
      paths: [{ path: "models", subfolders: true, for: ["include"] }],
      redirects: { include: { "a.inc": "b.inc" } },
      files: {
        "top.sp": { text: "* top\n.end\n" },
        "b.inc": { text: "* b\n" },
      },
      config: { autoInclude: false, display: { grid: "lines" } },
    }),
    origin: "local",
    base: "/rules",
  });
  const store = createMountStore();
  const mount = store.mountLibrary({ manifest: parsed, origin: "local", base: "/rules" });
  store.setIncludeOverride(mount.mountId, "top.sp", "c.inc", "b.inc");
  const summary = summarizeRules(mount.manifest, store.getMountOverrides(mount.mountId));
  assert.equal(summary.pathCount, 1);
  assert.equal(summary.redirectCount, 2);
  assert.equal(summary.hasConfig, true);
  assert.ok(summary.redirects.some((r) => r.sourceKind === "override" && r.match === "c.inc"));
});
