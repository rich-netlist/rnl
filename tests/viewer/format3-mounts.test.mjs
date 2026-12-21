// Node unit tests for Format 3 Phase 5A library mount store, identities,
// TrustOrigin isolation (including mixed Session), single-authority Rust Session merge,
// session overrides, visual ordering, transactional Dissolve (top-level subckt & local baseDir),
// physical-key edit/save unification, include directive parsing, and subcircuit port detection.
// Validates directly against the real Rust rnl-manifest WASM engine (zero mocks).

import { test } from "node:test";
import assert from "node:assert/strict";
import { loadCore } from "../../bindings/runtime-wasm/dist/core.js";
import {
  mergeManifests as wasmMergeManifests,
  parseManifest as wasmParseManifest,
} from "../../bindings/runtime-wasm/dist/manifest-api.js";
import {
  SESSION_MOUNT_ID,
  allowsGlobalEnvFallback,
  allowsLocalDisk,
  createMountStore,
  executeDissolve,
  extractSubcktPorts,
  hasNumericFileKeys,
  isRemoteTrust,
  isTrustCompatible,
  logicalFileId,
  normalizePhysicalPath,
  physicalKeyOf,
  planDissolve,
  portsDiffer,
  serializeManifestForJson,
  summarizeRules,
} from "../../apps/viewer-ui/library-mounts.js";
import {
  adoptBuffers,
  appliedByPhysicalKey,
  changes,
  dirty,
  dirtyByPhysicalKey,
  dirtyPaths,
  dirtyPhysicalKeys,
  isDirty,
  markSaved,
  physicalKeyOfBuffer,
  refreshBuffers,
  resetBuffers,
  restoreBuffers,
  setText,
  snapshotBuffers,
  textOf,
} from "../../apps/viewer-ui/edits.js";
import { isIsolatedSource } from "../../apps/viewer-ui/network.js";
import { ResultCache } from "../../apps/viewer-ui/result-cache.js";
import { parseIncludeDirective } from "../../apps/viewer-ui/text-lines.js";

const core = await loadCore(new URL("../../bindings/runtime-wasm/dist/rnl_runtime_wasm.wasm", import.meta.url));
const rustParse = ({ input, origin = "local", base, archiveId }) =>
  wasmParseManifest(core, input, {
    origin,
    ...(base !== undefined ? { base } : {}),
    ...(archiveId !== undefined ? { archiveId } : {}),
  });
const rustMerge = ({ layers = [] }) => ({
  manifest: wasmMergeManifests(
    core,
    layers.map((l) => ({
      manifest: l.input,
      options: {
        origin: l.origin ?? "local",
        ...(l.base !== undefined ? { base: l.base } : {}),
        ...(l.archiveId !== undefined ? { archiveId: l.archiveId } : {}),
      },
    })),
  ),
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
    rawJson: raw,
    origin: "local",
    base: "/ws-a",
    name: "a.json",
  });
  const m2 = store.mountLibrary({
    manifest: rustParse({ input: raw, origin: "local", base: "/ws-b" }),
    rawJson: raw,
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

test("TrustOrigin isolation blocks local disk, global PATH, and mixed-session cross-trust references", async () => {
  const store = createMountStore();
  // Layer 1: local session file + secret
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["local_top.sp"],
      pool: ["local_secret.inc"],
      paths: [{ path: "local_models", for: ["include"] }],
      redirects: { include: { "m.inc": "local_secret.inc" } },
      files: {
        "local_top.sp": { text: "* local\nR1 a 0 1k\n.end\n" },
        "local_secret.inc": { text: "* secret\nRSEC s 0 77k\n" },
      },
    }),
    origin: "local",
    base: "/local-ws",
    mergeManifests: rustMerge,
  });

  // Layer 2: remote session layer merged into the SAME L1 Session
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      files: {
        "remote_top.sp": { src: "https://example.test/pdk/top.sp" },
        "remote_bias.inc": { src: "https://example.test/pdk/bias.inc" },
      },
    }),
    origin: "remote",
    base: "https://example.test/pdk/manifest.json",
    mergeManifests: rustMerge,
  });

  assert.equal(isTrustCompatible("remote", "local-user"), false);
  assert.equal(isTrustCompatible("local-user", "remote"), false);
  assert.equal(isTrustCompatible("remote", "remote"), true);
  assert.equal(isTrustCompatible("remote", "builtin"), true);

  // Remote entry in mixed Session MUST NOT see local inline texts, local pool, local scope redirects, or global PATH
  const remoteCtx = await store.compileBuildContext(SESSION_MOUNT_ID, "remote_top.sp", {
    globalPaths: [{ dir: "/local/user/path", subfolders: true }],
  });
  assert.equal(remoteCtx.remote, true);
  assert.equal(remoteCtx.allowEnv, false);
  assert.equal(Object.hasOwn(remoteCtx.buildContext.files, "/session/local_top.sp"), false);
  assert.equal(Object.hasOwn(remoteCtx.buildContext.files, "/session/local_secret.inc"), false);
  assert.deepEqual(remoteCtx.buildContext.pool, []);
  assert.deepEqual(remoteCtx.buildContext.scope_paths ?? [], []);
  assert.equal(remoteCtx.buildContext.include_redirects?.[""], undefined);

  // Local entry in mixed Session sees local pool/files, NOT remote files
  const localCtx = await store.compileBuildContext(SESSION_MOUNT_ID, "local_top.sp", {
    globalPaths: [{ dir: "/local/user/path", subfolders: true }],
  });
  assert.equal(localCtx.remote, false);
  assert.equal(Object.hasOwn(localCtx.buildContext.files, "/session/local_secret.inc"), true);
  assert.equal(Object.hasOwn(localCtx.buildContext.files, "/session/remote_top.sp"), false);
  assert.equal(localCtx.buildContext.scope_paths.some((p) => p.path === "/local/user/path"), true);

  // Explicit cross-trust override (remote -> local) MUST be explicitly rejected
  store.setIncludeOverride(SESSION_MOUNT_ID, "remote_top.sp", "steal.inc", "local_secret.inc");
  await assert.rejects(
    () => store.compileBuildContext(SESSION_MOUNT_ID, "remote_top.sp"),
    /Cross-trust reference blocked/i,
  );
  store.clearIncludeOverride(SESSION_MOUNT_ID, "remote_top.sp", "steal.inc");

  // Explicit cross-trust override (local -> remote) MUST also be explicitly rejected
  store.setIncludeOverride(SESSION_MOUNT_ID, "local_top.sp", "bias.inc", "remote_bias.inc");
  await assert.rejects(
    () => store.compileBuildContext(SESSION_MOUNT_ID, "local_top.sp"),
    /Cross-trust reference blocked/i,
  );
  store.clearIncludeOverride(SESSION_MOUNT_ID, "local_top.sp", "bias.inc");
});

test("Session merge delegates to single-authority Rust engine: null deletion, [] clearing, path prepend, and atomic rollback", async () => {
  const store = createMountStore();

  // Base session manifest
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["top.sp", "obsolete.sp"],
      pool: ["helper.inc"],
      paths: ["dir_old"],
      files: {
        "top.sp": {
          label: "Original Top",
          text: "* top\nR1 a 0 1k\n.end\n",
        },
        "helper.inc": { text: "* helper\nR2 a 0 2k\n" },
        "obsolete.sp": { text: "* old\n.end\n" },
      },
      config: { autoInclude: false, includeStd: false },
    }),
    origin: "local",
    base: "/ws",
    mergeManifests: rustMerge,
  });

  // One-shot config applies on first compile and clears on consume
  const firstCtx = await store.compileBuildContext(SESSION_MOUNT_ID, "top.sp", {
    autoIncludeDefault: true,
    includeStdDefault: true,
  });
  assert.equal(firstCtx.buildContext.auto_include, false);
  assert.equal(firstCtx.buildContext.include_std, false);
  store.consumeSessionOneShotConfig();
  const afterConsume = await store.compileBuildContext(SESSION_MOUNT_ID, "top.sp", {
    autoIncludeDefault: false,
    includeStdDefault: false,
  });
  assert.equal(afterConsume.buildContext.auto_include, false, "must inherit user default when omitted");
  assert.equal(afterConsume.buildContext.include_std, false, "must inherit user default when omitted");

  // Set override on obsolete.sp to verify deletion prunes it
  store.setIncludeOverride(SESSION_MOUNT_ID, "obsolete.sp", "x.inc", "helper.inc");

  // Patch 2: delete `obsolete.sp` via null, inherit `top.sp` text while updating label, clear entries with [], prepend paths
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: [],
      paths: ["dir_new"],
      files: {
        "obsolete.sp": null,
        "top.sp": { label: "Patched Top" },
      },
    }),
    origin: "local",
    base: "/ws",
    mergeManifests: rustMerge,
  });

  const sess = store.getSession().manifest;
  assert.equal(Object.hasOwn(sess.files, "obsolete.sp"), false, "null patch must delete file");
  assert.equal(store.hasOverrides(SESSION_MOUNT_ID, "obsolete.sp"), false, "deleted file overrides must be pruned");
  assert.equal(sess.files["top.sp"].label, "Patched Top");
  assert.equal(sess.files["top.sp"].source.text, "* top\nR1 a 0 1k\n.end\n", "unpatched text field must be inherited");
  assert.deepEqual(sess.entries, [], "entries: [] must clear entries");
  assert.equal(sess.paths[0].path, "dir_new", "patch paths must prepend with higher priority");
  assert.equal(sess.paths[1].path, "dir_old");

  // Patch 3 (BAD patch): dangling redirect to missing file -> Rust rejects -> full atomic rollback!
  const revBefore = store.getSession().revision;
  const layersBefore = store.getSession().layers.length;
  await assert.rejects(
    () =>
      store.mergeSessionLayer({
        input: JSON.stringify({
          format: 3,
          kind: "session",
          redirects: { include: { "missing.inc": "does_not_exist.inc" } },
          files: { "helper.inc": null },
        }),
        origin: "local",
        base: "/ws",
        mergeManifests: rustMerge,
      }),
  );
  assert.equal(store.getSession().revision, revBefore, "failed patch must not mutate revision");
  assert.equal(store.getSession().layers.length, layersBefore, "failed patch must not append layer");
  assert.equal(Object.hasOwn(store.getSession().manifest.files, "helper.inc"), true, "failed patch must roll back completely");
});

test("visual file/library reorder and Reset Order never mutate effectiveRulesVersion; numeric keys persist order[]", async () => {
  const store = createMountStore();
  const raw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "ordered-lib",
    name: "Zeta Lib",
    entries: ["zeta.sp"],
    files: {
      "zeta.sp": { text: "* z\n.end\n" },
      "alpha.sp": { text: "* a\n.end\n" },
      "0": { text: "* zero\n.end\n" },
      "10": { text: "* ten\n.end\n" },
    },
    order: ["zeta.sp", "10", "alpha.sp", "0"],
  });
  const m1 = store.mountLibrary({
    manifest: rustParse({ input: raw, origin: "local", base: "/lib" }),
    rawJson: raw,
    origin: "local",
    base: "/lib",
  });
  const m2 = store.mountLibrary({
    manifest: rustParse({
      input: JSON.stringify({ format: 3, kind: "library", id: "a-lib", name: "Alpha Lib", files: { "a.sp": { text: "* a\n.end\n" } } }),
      origin: "local",
      base: "/lib2",
    }),
    origin: "local",
    base: "/lib2",
  });

  assert.deepEqual(store.getOrderedFiles(m1.mountId), ["zeta.sp", "10", "alpha.sp", "0"]);
  assert.equal(hasNumericFileKeys(store.getOrderedFiles(m1.mountId)), true);

  const before = await store.compileBuildContext(m1.mountId, "zeta.sp");
  store.reorderFiles(m1.mountId, 0, 3);
  assert.deepEqual(store.getOrderedFiles(m1.mountId), ["10", "alpha.sp", "0", "zeta.sp"]);
  const afterReorder = await store.compileBuildContext(m1.mountId, "zeta.sp");
  assert.equal(afterReorder.rulesVersion, before.rulesVersion, "visual file reorder must not change effectiveRulesVersion");

  // L2 library Reset Order (By Name vs Mount Order)
  assert.deepEqual(store.getLibraryOrder(), [m1.mountId, m2.mountId]);
  store.resetLibraryOrder("name");
  assert.deepEqual(store.getLibraryOrder(), [m2.mountId, m1.mountId]);
  store.resetLibraryOrder("mount");
  assert.deepEqual(store.getLibraryOrder(), [m1.mountId, m2.mountId]);

  // Re-serializing preserves explicit `order` when numeric keys are present.
  const json = serializeManifestForJson(m1.manifest, {
    fileOrder: store.getOrderedFiles(m1.mountId),
    includeOrder: true,
    manifestBase: m1.base,
    rawBaseDirs: m1.rawBaseDirs,
  });
  assert.deepEqual(json.order, ["10", "alpha.sp", "0", "zeta.sp"]);

  // Reset Order modes
  store.resetFileOrder(m1.mountId, "name");
  assert.deepEqual(store.getOrderedFiles(m1.mountId), ["0", "10", "alpha.sp", "zeta.sp"]);
  store.resetFileOrder(m1.mountId, "manifest");
  assert.deepEqual(store.getOrderedFiles(m1.mountId), ["zeta.sp", "10", "alpha.sp", "0"]);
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
  const mount = store.mountLibrary({ manifest: parsed, rawJson: raw, origin: "local", base: "/ovr" });

  const baseCtx = await store.compileBuildContext(mount.mountId, "top.sp");
  assert.equal(baseCtx.buildContext.bindings[0].definition, "amp_v1");
  assert.equal(baseCtx.buildContext.bindings[0].candidates.length, 2);

  // Include redirect override (with explicit section preservation)
  store.setIncludeOverride(mount.mountId, "top.sp", "./m.inc", "alt.inc", "tt");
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
  assert.equal(overCtx.buildContext.include_redirects[topWs]["m.inc"].section, "tt");
  assert.equal(overCtx.buildContext.bindings[0].definition, "amp_v2");
  assert.equal(overCtx.buildContext.bindings[0].candidates.length, 2);
  assert.equal(overCtx.buildContext.bindings[0].candidates[0].definition, "amp_v2");
  assert.equal(overCtx.buildContext.bindings[0].candidates[1].definition, "amp_v1");
  // Underlying manifest still untouched
  assert.equal(mount.manifest.files["top.sp"].redirects.subckt.amp.candidates[0].definition, "amp_v1");

  // Rollback via restoreSubcktOverride(null) restores manifest default
  store.restoreSubcktOverride(mount.mountId, "top.sp", "amp", null);
  const restoredCtx = await store.compileBuildContext(mount.mountId, "top.sp");
  assert.equal(restoredCtx.buildContext.bindings[0].definition, "amp_v1");

  // Unmount automatically clears overrides for that mountId
  store.unmountLibrary(mount.mountId);
  assert.equal(store.hasOverrides(mount.mountId), false);
  assert.equal(store.getMount(mount.mountId), null);
});

test("Dissolve into Session handles collisions (<id>/ prefix), top-level subckt without self-loop, local baseDir, unsaved block, trust preservation, and Rust rollback", async () => {
  const store = createMountStore();

  // Seed Session with an existing local `top.sp` via Rust mergeSessionLayer
  await store.mergeSessionLayer({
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
    mergeManifests: rustMerge,
  });

  // Mount a REMOTE library with top-level redirects.subckt AND colliding `top.sp` + `config.display`
  const remoteRaw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "remote-kit",
    entries: ["top.sp"],
    files: {
      "top.sp": { src: "https://example.test/kit/top.sp" },
      "helper.inc": { src: "https://example.test/kit/helper.inc" },
      "amp.sp": { src: "https://example.test/kit/amp.sp", definitions: ["amp"] },
    },
    redirects: {
      include: { "dep.inc": "helper.inc" },
      subckt: { amp: "amp.sp" },
    },
    config: {
      file: "top.sp",
      display: { background: "dark" },
    },
  });
  const remoteLib = rustParse({
    input: remoteRaw,
    origin: "remote",
    base: "https://example.test/kit/manifest.json",
  });
  const mount = store.mountLibrary({
    manifest: remoteLib,
    rawJson: remoteRaw,
    origin: "remote",
    base: "https://example.test/kit/manifest.json",
  });
  store.setIncludeOverride(mount.mountId, "top.sp", "alt.inc", "helper.inc");

  // Step 1: overwrite blocked when target in Session has unsaved drafts
  const sessionTopPhys = physicalKeyOf(store.getSession().manifest.files["top.sp"], "top.sp");
  const blockedOverwrite = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "overwrite",
    unsavedPhysicalKeys: new Set([sessionTopPhys]),
    mergeManifests: rustMerge,
  });
  assert.equal(blockedOverwrite.ok, false);
  assert.equal(blockedOverwrite.reason, "unsaved-drafts");
  assert.ok(store.getMount(mount.mountId), "blocked dissolve must leave library mounted");

  // Step 5: forced validation error triggers full rollback (zero mutation)
  const rolledBack = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "prefix",
    mergeManifests: async () => { throw new Error("simulated Rust validation failure"); },
  });
  assert.equal(rolledBack.ok, false);
  assert.equal(rolledBack.reason, "validation-failed");
  assert.ok(store.getMount(mount.mountId), "rollback must keep library mounted");
  assert.equal(Object.hasOwn(store.getSession().manifest.files, "remote-kit/top.sp"), false);
  assert.equal(store.hasOverrides(mount.mountId, "top.sp"), true);

  // Successful 5-step Dissolve via real Rust mergeManifests (zero self-loop on amp.sp!)
  const plan = planDissolve(store, mount.mountId, { conflictStrategy: "prefix" });
  assert.equal(plan.ok, true);
  assert.equal(plan.collisions.length, 1);
  assert.equal(plan.collisions[0].prefixedPath, "remote-kit/top.sp");
  assert.equal(plan.hasUnappliedDisplay, true);

  const commentOwners = new Map([["top.sp.comment.rnl", "top.sp"]]);
  const res = await executeDissolve(store, mount.mountId, {
    conflictStrategy: "prefix",
    mergeManifests: rustMerge,
    commentOwners,
    activeFile: "top.sp",
    applyDisplay: true,
  });
  assert.equal(res.ok, true, res.message);
  assert.equal(res.remappedActiveFile, "remote-kit/top.sp");
  assert.equal(res.remappedCommentOwners.get("top.sp.comment.rnl"), "remote-kit/top.sp");
  assert.equal(res.applyDisplayOnce, true);
  assert.deepEqual(res.display, { background: "dark" });

  // Library unmounted; top-level subckt `amp -> amp.sp` attached to `remote-kit/top.sp` and NOT to `amp.sp` itself!
  assert.equal(store.getMount(mount.mountId), null);
  const sess = store.getSession().manifest;
  assert.equal(sess.files["top.sp"].trust, "local-user");
  assert.equal(sess.files["remote-kit/top.sp"].trust, "remote", "dissolved remote file must NOT escalate trust");
  assert.equal(sess.files["remote-kit/top.sp"].anchored_source.kind, "remote");
  assert.equal(sess.files["remote-kit/top.sp"].anchored_source.url, "https://example.test/kit/top.sp");
  assert.equal(sess.files["remote-kit/top.sp"].redirects.subckt.amp.to, "amp.sp");
  assert.equal(sess.files["amp.sp"].redirects?.subckt?.amp, undefined, "must not attach self-loop subckt onto amp.sp");
  assert.equal(sess.files["helper.inc"].trust, "remote");
  assert.deepEqual(sess.config.display, {}, "config.display must be discarded from session after dissolve");

  // Also dissolve a LOCAL library with local `baseDir: "models"` + top-level `redirects.subckt` + colliding `top.sp`
  const localRaw = JSON.stringify({
    format: 3,
    kind: "library",
    id: "local-kit",
    entries: ["top.sp"],
    redirects: { subckt: { buf: "cells/buf.sp" } },
    files: {
      "top.sp": { baseDir: "models" },
      "cells/buf.sp": { definitions: ["buf"] },
    },
  });
  const localLib = rustParse({ input: localRaw, origin: "local", base: "/proj/pdk" });
  assert.equal(localLib.files["top.sp"].base_dir, "/proj/pdk/models", "precondition: Rust anchors local baseDir");
  const localMount = store.mountLibrary({
    manifest: localLib,
    rawJson: localRaw,
    origin: "local",
    base: "/proj/pdk",
  });
  // Verify serializeManifestForJson emits relative `baseDir: "models"`, never absolute `/proj/pdk/models`
  const serialized = serializeManifestForJson(localMount.manifest, {
    manifestBase: localMount.base,
    rawBaseDirs: localMount.rawBaseDirs,
  });
  assert.equal(serialized.files["top.sp"].baseDir, "models");
  // Dissolve via real Rust mergeManifests -> succeeds cleanly, preserving physical src and anchored base_dir!
  const localDissolve = await executeDissolve(store, localMount.mountId, {
    conflictStrategy: "prefix",
    mergeManifests: rustMerge,
  });
  assert.equal(localDissolve.ok, true, localDissolve.message);
  const dissolvedLocalTop = store.getSession().manifest.files["local-kit/top.sp"];
  assert.equal(dissolvedLocalTop.anchored_source.path, "/proj/pdk/top.sp", "physical disk source must stay invariant");
  assert.equal(dissolvedLocalTop.base_dir, "/proj/pdk/models", "anchored local base_dir must be preserved cleanly");
  assert.equal(dissolvedLocalTop.redirects.subckt.buf.to, "cells/buf.sp");
  assert.equal(store.getSession().manifest.files["cells/buf.sp"].redirects?.subckt?.buf, undefined);
});

test("PhysicalKey normalization and edit buffers share drafts, baselines, and save deduplication across logical aliases", async () => {
  // Windows/POSIX path normalization collapses drive prefix, separators, `..`, and case consistently
  assert.equal(normalizePhysicalPath("D:\\Proj\\sub\\..\\cell.sp"), "d:/proj/cell.sp");
  assert.equal(normalizePhysicalPath("/D:/proj/cell.sp"), "d:/proj/cell.sp");
  assert.equal(normalizePhysicalPath("d:/proj/cell.sp"), "d:/proj/cell.sp");
  assert.equal(normalizePhysicalPath("/home/User/Proj/a.sp", { caseless: false }), "/home/User/Proj/a.sp");
  assert.notEqual(
    normalizePhysicalPath("/home/User/Proj/a.sp", { caseless: false }),
    normalizePhysicalPath("/home/user/proj/a.sp", { caseless: false }),
  );

  // Two logical paths backed by the SAME physical file share one edit buffer state
  const sharedKey = "local:d:/proj/shared.inc";
  const doc = {
    files: [
      { path: "alias_a.inc", name: "alias_a.inc", text: "* orig\nR1 a 0 1k\n" },
      { path: "alias_b.inc", name: "alias_b.inc", text: "* orig\nR1 a 0 1k\n" },
    ],
  };
  const keyOf = () => sharedKey;
  resetBuffers(doc, keyOf);
  setText("alias_a.inc", "* edited\nR1 a 0 5k\n");
  assert.equal(textOf("alias_b.inc"), "* edited\nR1 a 0 5k\n");
  assert.equal(isDirty("alias_a.inc"), true);
  assert.equal(isDirty("alias_b.inc"), true);
  assert.equal(dirtyPhysicalKeys().has(sharedKey), true);
  // `dirty()` deduplicates physical writes to 1 entry while `changes()` supplies both logical paths
  assert.equal(dirty().length, 1);
  assert.equal(Object.keys(changes(false)).length, 2);

  // Migrating to a remapped logical path (e.g. after Dissolve) via `refreshBuffers` retains draft & save baseline
  const remappedDoc = {
    files: [{ path: "lib/alias_a.inc", name: "alias_a.inc", text: "* orig\nR1 a 0 1k\n" }],
  };
  refreshBuffers(remappedDoc, {}, () => sharedKey);
  assert.equal(textOf("lib/alias_a.inc"), "* edited\nR1 a 0 5k\n");
  assert.equal(isDirty("lib/alias_a.inc"), true);
  assert.equal(appliedByPhysicalKey().size, 0);

  // Marking saved clears dirty across aliases
  markSaved([{ path: "lib/alias_a.inc", text: "* edited\nR1 a 0 5k\n" }], true);
  assert.equal(dirtyPaths().length, 0);
  resetBuffers(null);
});

test("ResultCache isolates content entries by structured { sha256, size } integrity without poisoning", async () => {
  const cache = new ResultCache({ memoryLimit: 1024 * 1024 });
  const bytes = new TextEncoder().encode("* ok\nR1 a 0 1k\n");
  const digest = await crypto.subtle.digest("SHA-256", bytes);
  const goodSha = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");
  let fetches = 0;

  // First caller with valid { sha256, size } succeeds
  const okRes = await cache.getOrFetchContent({
    physicalKey: "remote:https://example.test/m.inc",
    integrity: { sha256: goodSha, size: bytes.byteLength },
    trustOrigin: "remote",
    fetchRaw: async () => {
      fetches += 1;
      return { bytes };
    },
  });
  assert.equal(okRes.cached, false);
  assert.equal(fetches, 1);

  // Second caller with mismatched integrity MUST fail with `integrity-mismatch` without poisoning first entry
  await assert.rejects(
    () =>
      cache.getOrFetchContent({
        physicalKey: "remote:https://example.test/m.inc",
        integrity: { sha256: "0".repeat(64), size: bytes.byteLength },
        trustOrigin: "remote",
        fetchRaw: async () => {
          fetches += 1;
          return { bytes };
        },
      }),
    (err) => err?.kind === "integrity-mismatch",
  );

  // Original verified entry is still cached and unaffected
  const hitRes = await cache.getOrFetchContent({
    physicalKey: "remote:https://example.test/m.inc",
    integrity: { sha256: goodSha, size: bytes.byteLength },
    trustOrigin: "remote",
    fetchRaw: async () => {
      throw new Error("should have hit verified cache entry");
    },
  });
  assert.equal(hitRes.cached, true);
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

test("isIsolatedSource isolates all non-local trust tiers (remote, archive, embed, panel)", () => {
  assert.equal(isIsolatedSource({ path: "/a.sp" }), false);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "local-user" }), false);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "local-agent" }), false);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "remote" }), true);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "offline-archive" }), true);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "embed-inline" }), true);
  assert.equal(isIsolatedSource({ path: "/a.sp", trust: "panel-snapshot" }), true);
  assert.equal(isIsolatedSource({ path: "/a.sp", isolated: true }), true);
  assert.equal(isIsolatedSource({ view: "sub.sp", entrySource: { path: "/a.sp", trust: "offline-archive" } }), true);
});

test("refreshBuffers and adoptBuffers never reuse or overwrite a buffer whose PhysicalKey changed", () => {
  resetBuffers({
    path: "/mount-1/top.sp",
    files: [{ path: "top.sp", name: "top.sp", text: "* File A\nR1 a 0 1k\n.end\n" }],
  }, () => "local:/disk/a.sp");
  setText("top.sp", "* File A edited\nR1 a 0 5k\n.end\n");
  assert.equal(isDirty("top.sp"), true);
  assert.equal(physicalKeyOfBuffer("top.sp"), "local:/disk/a.sp");
  assert.equal(dirtyByPhysicalKey().has("local:/disk/a.sp"), true);

  const snap = snapshotBuffers();

  // Rebind same logical path "top.sp" to a DIFFERENT physical file "/disk/b.sp"
  refreshBuffers({
    path: "/mount-1/top.sp",
    files: [{ path: "top.sp", name: "top.sp", text: "* File B\nR1 a 0 2k\n.end\n" }],
  }, {}, () => "local:/disk/b.sp");
  assert.equal(physicalKeyOfBuffer("top.sp"), "local:/disk/b.sp");
  assert.equal(textOf("top.sp"), "* File B\nR1 a 0 2k\n.end\n");
  assert.equal(isDirty("top.sp"), false);

  // Restore snapshot -> original File A dirty draft & PhysicalKey are back intact
  restoreBuffers(snap);
  assert.equal(physicalKeyOfBuffer("top.sp"), "local:/disk/a.sp");
  assert.equal(textOf("top.sp"), "* File A edited\nR1 a 0 5k\n.end\n");
  assert.equal(isDirty("top.sp"), true);

  // Same check for adoptBuffers
  adoptBuffers({
    path: "/mount-1/top.sp",
    files: [{ path: "top.sp", name: "top.sp", text: "* File C\nR1 a 0 3k\n.end\n" }],
  }, () => "local:/disk/c.sp");
  assert.equal(physicalKeyOfBuffer("top.sp"), "local:/disk/c.sp");
  assert.equal(textOf("top.sp"), "* File C\nR1 a 0 3k\n.end\n");
  assert.equal(isDirty("top.sp"), false);

  resetBuffers(null);
});

test("compileBuildContext verifies sha256 and size before injecting inline text dependencies", async () => {
  const goodText = "* good dep\nRg a 0 1k\n";
  const goodBytes = new TextEncoder().encode(goodText);
  const digest = await crypto.subtle.digest("SHA-256", goodBytes);
  const goodSha = [...new Uint8Array(digest)].map((b) => b.toString(16).padStart(2, "0")).join("");

  const parsed = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "inline-int-lib",
      entries: ["top.sp"],
      files: {
        "top.sp": { text: '* top\n.include "good.inc"\n.include "bad.inc"\nR1 a 0 1k\n.end\n' },
        "good.inc": { text: goodText, sha256: goodSha, size: goodBytes.byteLength },
        "bad.inc": { text: "* tampered\nRb a 0 9k\n", sha256: "0".repeat(64) },
      },
    }),
    origin: "local",
    base: "/inline-int",
  });
  const store = createMountStore();
  const mount = store.mountLibrary({ manifest: parsed, origin: "local", base: "/inline-int" });
  const compiled = await store.compileBuildContext(mount.mountId, "top.sp");
  assert.equal(compiled.buildContext.files[`/${mount.mountId}/good.inc`], goodText);
  assert.equal(compiled.buildContext.files[`/${mount.mountId}/bad.inc`], undefined);

  // Tampered entry itself throws integrity-mismatch immediately
  await assert.rejects(
    () => store.compileBuildContext(mount.mountId, "bad.inc"),
    (err) => err?.kind === "integrity-mismatch",
  );
});

test("store.restore preserves original library mount object references in place", () => {
  const store = createMountStore();
  const parsedA = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "tx-lib",
      entries: ["top.sp"],
      files: { "top.sp": { text: "* v1\nR1 a 0 1k\n.end\n" } },
    }),
    origin: "local",
    base: "/tx",
  });
  const parsedB = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "tx-lib",
      entries: ["top.sp"],
      files: { "top.sp": { text: "* v2\nR1 a 0 9k\n.end\n" } },
    }),
    origin: "local",
    base: "/tx",
  });
  const origMount = store.mountLibrary({ manifest: parsedA, origin: "local", base: "/tx" });
  const snap = store.snapshot();
  store.replaceLibraryManifest(origMount.mountId, parsedB);
  assert.equal(origMount.manifest.files["top.sp"].source.text, "* v2\nR1 a 0 9k\n.end\n");

  store.restore(snap);
  assert.strictEqual(store.getMount(origMount.mountId), origMount);
  assert.equal(origMount.manifest.files["top.sp"].source.text, "* v1\nR1 a 0 1k\n.end\n");
  assert.equal(origMount.revision, 1);
});

test("Dissolve overwrite entry succeeds via single-layer Rust merge and prefix handles bidirectional sibling collisions", async () => {
  // Part 1: Overwriting a colliding Session entry (including existing paths/redirects) without dangling-entry errors
  const store1 = createMountStore();
  await store1.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["top.sp"],
      files: {
        "top.sp": {
          text: "* old session top\nR1 a 0 1k\n.end\n",
          paths: [{ path: "old_models", for: ["include"] }],
          redirects: { include: { "old.inc": "helper.inc" } },
        },
        "helper.inc": { text: "* helper\n" },
      },
    }),
    origin: "local",
    base: "/sess",
    mergeManifests: rustMerge,
  });
  const libOver = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "over-lib",
      entries: ["top.sp"],
      files: {
        "top.sp": {
          text: "* new library top\nR1 a 0 9k\n.end\n",
          paths: [{ path: "new_models", for: ["include"] }],
        },
      },
    }),
    origin: "local",
    base: "/over",
  });
  const mOver = store1.mountLibrary({ manifest: libOver, origin: "local", base: "/over" });
  const resOver = await executeDissolve(store1, mOver.mountId, {
    conflictStrategy: "overwrite",
    mergeManifests: rustMerge,
  });
  assert.equal(resOver.ok, true, resOver.message);
  const replaced = store1.getSession().manifest.files["top.sp"];
  assert.equal(replaced.source.text, "* new library top\nR1 a 0 9k\n.end\n");
  assert.deepEqual(replaced.paths.map((p) => p.path), ["new_models"]);
  assert.deepEqual(Object.keys(replaced.redirects?.include || {}), []);

  // Part 2: Bidirectional sibling collision (parent stays unmoved while sibling dep collides and gets prefixed)
  const store2 = createMountStore();
  await store2.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["dep.inc"],
      files: {
        "dep.inc": { text: "* session 1k dep\nRd a 0 1k\n" },
        "sub/dep.inc": { text: "* session sub 1k dep\nRs a 0 1k\n" },
      },
    }),
    origin: "local",
    base: "/sess2",
    mergeManifests: rustMerge,
  });
  const libSib = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "sib-kit",
      entries: ["top.sp", "sub/top.sp"],
      files: {
        "top.sp": { text: '* top\n.include "dep.inc"\nR1 a 0 2k\n.end\n' },
        "dep.inc": { text: "* lib 99k dep\nRd a 0 99k\n" },
        "sub/top.sp": { text: '* sub top\n.include "dep.inc"\nR2 a 0 2k\n.end\n' },
        "sub/dep.inc": { text: "* lib sub 88k dep\nRs a 0 88k\n" },
      },
    }),
    origin: "local",
    base: "/sib",
  });
  const mSib = store2.mountLibrary({ manifest: libSib, origin: "local", base: "/sib" });
  const resSib = await executeDissolve(store2, mSib.mountId, {
    conflictStrategy: "prefix",
    mergeManifests: rustMerge,
  });
  assert.equal(resSib.ok, true, resSib.message);
  assert.equal(resSib.pathMap.get("top.sp"), "top.sp");
  assert.equal(resSib.pathMap.get("dep.inc"), "sib-kit/dep.inc");
  assert.equal(resSib.pathMap.get("sub/top.sp"), "sub/top.sp");
  assert.equal(resSib.pathMap.get("sub/dep.inc"), "sib-kit/sub/dep.inc");

  const sessFiles = store2.getSession().manifest.files;
  assert.equal(sessFiles["top.sp"].redirects.include["dep.inc"].to, "sib-kit/dep.inc");
  assert.equal(sessFiles["sub/top.sp"].redirects.include["dep.inc"].to, "sib-kit/sub/dep.inc");
});

test("Session overrides preserve /session/<lp> targets and survive unrelated session layer merges", async () => {
  const store = createMountStore();
  store.setIncludeOverride(SESSION_MOUNT_ID, "loose-top.sp", "dep.inc", "/session/dep.inc");
  assert.equal(
    store.getFileOverrides(SESSION_MOUNT_ID, "loose-top.sp")?.include?.["dep.inc"]?.to,
    "/session/dep.inc",
  );

  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["m-top.sp"],
      files: {
        "m-top.sp": { text: '* mounted\n.include "dep.inc"\nR1 a 0 1k\n.end\n' },
        "dep.inc": { text: "* mounted dep\nRd a 0 77k\n" },
      },
    }),
    origin: "local",
    base: "/sess",
    mergeManifests: rustMerge,
  });
  // Loose Session file override must NOT be pruned when a Session manifest merges
  assert.equal(
    store.getFileOverrides(SESSION_MOUNT_ID, "loose-top.sp")?.include?.["dep.inc"]?.to,
    "/session/dep.inc",
  );
  // Explicit /session/dep.inc override on mounted Session file compiles to workspace path /session/dep.inc
  store.setIncludeOverride(SESSION_MOUNT_ID, "m-top.sp", "dep.inc", "/session/dep.inc");
  const compiled = await store.compileBuildContext(SESSION_MOUNT_ID, "m-top.sp");
  assert.equal(
    compiled.buildContext.include_redirects["/session/m-top.sp"]["dep.inc"].to,
    "/session/dep.inc",
  );
});

test("Dissolve overwrite handles loose-file-only collisions without format null and prefix preserves explicit top-level redirects", async () => {
  // Part 1: Overwriting a path that exists ONLY as a loose Session file (absent from session.manifest.files)
  const store1 = createMountStore();
  const libLoose = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "loose-over-lib",
      entries: ["top.sp"],
      files: {
        "top.sp": { text: "* Library top replacing loose file\nR1 a 0 5k\n.end\n" },
      },
    }),
    origin: "local",
    base: "/loose-over",
  });
  const mLoose = store1.mountLibrary({ manifest: libLoose, origin: "local", base: "/loose-over" });
  const resLoose = await executeDissolve(store1, mLoose.mountId, {
    conflictStrategy: "overwrite",
    existingSessionPaths: ["top.sp"],
    mergeManifests: rustMerge,
  });
  assert.equal(resLoose.ok, true, resLoose.message);
  assert.equal(store1.getSession().manifest.files["top.sp"].source.text, "* Library top replacing loose file\nR1 a 0 5k\n.end\n");

  // Part 2: Explicit top-level redirect on library is NOT shadowed by auto-generated sibling collision redirect
  const store2 = createMountStore();
  await store2.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["dep.inc"],
      files: {
        "dep.inc": { text: "* Session dep 1k\nRd a 0 1k\n" },
      },
    }),
    origin: "local",
    base: "/sess-explicit",
    mergeManifests: rustMerge,
  });
  const libExplicit = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "explicit-kit",
      entries: ["top.sp"],
      redirects: {
        include: { "dep.inc": "alt.inc" },
      },
      files: {
        "top.sp": { text: '* Top\n.include "dep.inc"\nR1 a 0 2k\n.end\n' },
        "dep.inc": { text: "* Sibling dep 99k\nRd a 0 99k\n" },
        "alt.inc": { text: "* Explicit alt 44k\nRa a 0 44k\n" },
      },
    }),
    origin: "local",
    base: "/explicit-kit",
  });
  const mExplicit = store2.mountLibrary({ manifest: libExplicit, origin: "local", base: "/explicit-kit" });
  const resExplicit = await executeDissolve(store2, mExplicit.mountId, {
    conflictStrategy: "prefix",
    mergeManifests: rustMerge,
  });
  assert.equal(resExplicit.ok, true, resExplicit.message);
  assert.equal(resExplicit.pathMap.get("dep.inc"), "explicit-kit/dep.inc");
  assert.equal(resExplicit.pathMap.get("top.sp"), "top.sp");
  assert.equal(
    store2.getSession().manifest.files["top.sp"].redirects.include["dep.inc"].to,
    "alt.inc",
  );
});

test("Session overrides support Windows drive-letter loose targets without /session/ prefix and block remote callers", async () => {
  const store = createMountStore();
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      entries: ["m-top.sp"],
      files: {
        "m-top.sp": { text: '* Local mounted\n.include "dep.inc"\nR1 a 0 1k\n.end\n' },
      },
    }),
    origin: "local",
    base: "D:/work/sess",
    mergeManifests: rustMerge,
  });

  store.setIncludeOverride(SESSION_MOUNT_ID, "m-top.sp", "dep.inc", "D:\\work\\dep.inc");
  assert.equal(
    store.getFileOverrides(SESSION_MOUNT_ID, "m-top.sp")?.include?.["dep.inc"]?.to,
    "D:/work/dep.inc",
  );

  const compiled = await store.compileBuildContext(SESSION_MOUNT_ID, "m-top.sp");
  assert.equal(
    compiled.buildContext.include_redirects["/session/m-top.sp"]["dep.inc"].to,
    "D:/work/dep.inc",
  );

  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      files: {
        "r-top.sp": { src: "https://example.test/r/top.sp" },
      },
    }),
    origin: "remote",
    base: "https://example.test/r/manifest.json",
    mergeManifests: rustMerge,
  });
  store.setIncludeOverride(SESSION_MOUNT_ID, "r-top.sp", "dep.inc", "D:/work/dep.inc");
  await assert.rejects(
    () => store.compileBuildContext(SESSION_MOUNT_ID, "r-top.sp"),
    /Cross-trust reference blocked/,
  );
});

test("removeLogicalFile on Session prunes top-level and per-file redirects, sections, versions, and symbol refs via Rust", async () => {
  const store = createMountStore();
  const parsedLib = rustParse({
    input: JSON.stringify({
      format: 3,
      kind: "library",
      id: "amp-kit",
      entries: ["top.sp"],
      redirects: {
        include: {
          "models.inc": "models.lib",
          "corners.lib": {
            sections: {
              tt: { to: "models_tt.lib", section: "tt" },
              ff: { to: "models_ff.lib", section: "ff" },
            },
          },
        },
        package: {
          amp_sym: "packages/amp_sym.rnl",
          pdk: { versions: { "1.0": "packages/pdk1.rnl", "2.0": "packages/pdk2.rnl" } },
        },
        subckt: {
          amp: [
            { to: "cells/amp_v1.sp", definition: "amp", symbol: "packages/amp_sym.rnl", label: "v1" },
            { to: "cells/amp_v2.sp", definition: "amp", symbol: "packages/amp_sym.rnl", label: "v2" },
          ],
          buf: { to: "cells/buf.sp", symbol: "packages/amp_sym.rnl" },
        },
      },
      files: {
        "top.sp": {
          label: "Top Testbench",
          text: '* top\n.include "models.inc"\nX1 a b amp\n.end\n',
          redirects: {
            include: { "local.inc": "models.lib" },
            subckt: { local_amp: { to: "cells/amp_v1.sp", symbol: "packages/amp_sym.rnl" } },
          },
        },
        "models.lib": { text: "* models\n" },
        "models_tt.lib": { text: ".lib tt\n.endl tt\n" },
        "models_ff.lib": { text: ".lib ff\n.endl ff\n" },
        "cells/amp_v1.sp": { text: ".subckt amp a b\nR1 a b 1k\n.ends\n", symbol: "packages/amp_sym.rnl" },
        "cells/amp_v2.sp": { text: ".subckt amp a b\nR1 a b 2k\n.ends\n", symbol: "packages/amp_sym.rnl" },
        "cells/buf.sp": { text: ".subckt buf a b\nR1 a b 3k\n.ends\n" },
        "packages/amp_sym.rnl": { text: '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="amp_sym", version="0.1"); }\n' },
        "packages/pdk1.rnl": { text: '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="pdk", version="1.0"); }\n' },
        "packages/pdk2.rnl": { text: '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="pdk", version="2.0"); }\n' },
      },
    }),
    origin: "local",
    base: "/amp-kit",
  });
  const mounted = store.mountLibrary({ manifest: parsedLib, origin: "local", base: "/amp-kit" });
  const dissolved = await executeDissolve(store, mounted.mountId, { mergeManifests: rustMerge });
  assert.equal(dissolved.ok, true, dissolved.message);

  // Also add a top-level Session redirect layer to exercise top-level `session.manifest.redirects` cleanup too.
  await store.mergeSessionLayer({
    input: JSON.stringify({
      format: 3,
      kind: "session",
      redirects: {
        include: {
          "top_models.inc": "models.lib",
          "top_corners.lib": {
            sections: {
              tt: { to: "models_tt.lib", section: "tt" },
              ff: { to: "models_ff.lib", section: "ff" },
            },
          },
        },
        package: {
          top_amp_sym: "packages/amp_sym.rnl",
          top_pdk: { versions: { "1.0": "packages/pdk1.rnl", "2.0": "packages/pdk2.rnl" } },
        },
        subckt: {
          top_amp: [
            { to: "cells/amp_v1.sp", definition: "amp", symbol: "packages/amp_sym.rnl" },
            { to: "cells/amp_v2.sp", definition: "amp", symbol: "packages/amp_sym.rnl" },
          ],
          top_buf: { to: "cells/buf.sp", symbol: "packages/amp_sym.rnl" },
        },
      },
      files: {},
    }),
    origin: "local",
    base: "/amp-kit",
    mergeManifests: rustMerge,
  });

  // 1. Remove symbol file: strips file `symbol`, strips `symbol` from single/multi subckt targets, drops direct package rules.
  await store.removeLogicalFile(SESSION_MOUNT_ID, "packages/amp_sym.rnl", { mergeManifests: rustMerge });
  let sess = store.getSession();
  assert.equal(sess.layers.at(-1).origin, "local", "default removal patch origin should be local");
  assert.equal(Object.hasOwn(sess.manifest.files, "packages/amp_sym.rnl"), false);
  assert.equal(sess.manifest.files["cells/amp_v1.sp"].symbol ?? null, null);
  assert.equal(sess.manifest.redirects.package?.top_amp_sym, undefined);
  assert.equal(sess.manifest.redirects.subckt?.top_buf?.to, "cells/buf.sp");
  assert.equal(sess.manifest.redirects.subckt?.top_buf?.symbol ?? null, null);
  assert.equal(sess.manifest.redirects.subckt?.top_amp?.candidates?.length, 2);
  assert.equal(sess.manifest.redirects.subckt?.top_amp?.candidates?.[0]?.symbol ?? null, null);
  assert.equal(sess.manifest.files["top.sp"].redirects.package?.amp_sym, undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt?.local_amp?.to, "cells/amp_v1.sp");
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt?.local_amp?.symbol ?? null, null);

  // 2. Remove models.lib: removes both top-level and per-file direct include rules.
  await store.removeLogicalFile(SESSION_MOUNT_ID, "models.lib", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.equal(sess.manifest.redirects.include?.["top_models.inc"], undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.include?.["models.inc"], undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.include?.["local.inc"], undefined);

  // 3. Remove partial include section and partial package version, then remaining section.
  await store.removeLogicalFile(SESSION_MOUNT_ID, "models_tt.lib", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.deepEqual(Object.keys(sess.manifest.redirects.include["top_corners.lib"].sections), ["ff"]);
  assert.deepEqual(Object.keys(sess.manifest.files["top.sp"].redirects.include["corners.lib"].sections), ["ff"]);
  await store.removeLogicalFile(SESSION_MOUNT_ID, "models_ff.lib", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.equal(sess.manifest.redirects.include?.["top_corners.lib"], undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.include?.["corners.lib"], undefined);

  await store.removeLogicalFile(SESSION_MOUNT_ID, "packages/pdk1.rnl", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.deepEqual(Object.keys(sess.manifest.redirects.package.top_pdk.versions), ["2.0"]);
  assert.deepEqual(Object.keys(sess.manifest.files["top.sp"].redirects.package.pdk.versions), ["2.0"]);

  // 4. Remove multi subckt candidate (2 -> 1 -> 0) in both top-level and per-file redirects.
  await store.removeLogicalFile(SESSION_MOUNT_ID, "cells/amp_v2.sp", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.equal(sess.manifest.redirects.subckt.top_amp.kind, "single");
  assert.equal(sess.manifest.redirects.subckt.top_amp.to, "cells/amp_v1.sp");
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt.amp.kind, "single");
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt.amp.to, "cells/amp_v1.sp");

  await store.removeLogicalFile(SESSION_MOUNT_ID, "cells/amp_v1.sp", { mergeManifests: rustMerge });
  sess = store.getSession();
  assert.equal(sess.manifest.redirects.subckt?.top_amp, undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt?.amp, undefined);
  assert.equal(sess.manifest.files["top.sp"].redirects.subckt?.local_amp, undefined);
});
