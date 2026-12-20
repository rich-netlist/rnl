import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";

import {
  applyPanelSetting,
  applyPullAck,
  applyRemoteMetadata,
  buildPullFiles,
  bytesToBase64,
  computeRequestAuth,
  computeResponseProof,
  createSnapshotStore,
  deserializeSnapshot,
  importPanelKey,
  isLocalPackagePath,
  isOptionalWarmUrl,
  makePanelHeaders,
  mergePushSnapshot,
  PANEL_CACHE_VERSION,
  PANEL_CSRF_HEADER,
  PANEL_HEADER,
  PANEL_KEY_HEADER,
  PANEL_NONCE_HEADER,
  PANEL_PROOF_HEADER,
  parsePanelKey,
  planWorkspacePool,
  randomNonce,
  reconcileRemoteSnapshot,
  selectWorkspacePoolItems,
  serializeSnapshot,
  snapshotStorageKey,
  timingSafeEqualHex,
  toVirtualPath,
  toWirePath,
  verifyPanelResponse,
  warmServiceWorker,
} from "../viewer-ui/panel-protocol.js";

const nodeHmac = (key, msg) => createHmac("sha256", key).update(msg).digest("hex");

function fakeResponse(status, headers = {}) {
  const map = new Map(Object.entries(headers).map(([k, v]) => [k.toLowerCase(), v]));
  return { status, headers: { get: (name) => map.get(name.toLowerCase()) ?? null } };
}

test("parsePanelKey extracts #k= while ignoring other fragment params", () => {
  assert.equal(parsePanelKey("#k=deadbeef"), "deadbeef");
  assert.equal(parsePanelKey("#foo=1&k=abc123&bar=2"), "abc123");
  assert.equal(parsePanelKey("k=trimmed%20"), "trimmed");
  assert.equal(parsePanelKey(""), "");
  assert.equal(parsePanelKey("#other=1"), "");
  assert.equal(parsePanelKey(null), "");
});

test("HMAC-SHA256 request auth and response proof match Node crypto and never expose raw key", async () => {
  const rawKey = "secret-panel-session-key-0123456789abcdef";
  const key = await importPanelKey(rawKey);
  const nonce = randomNonce();
  assert.match(nonce, /^[0-9a-f]{32}$/);

  const auth = await computeRequestAuth(key, nonce);
  const proof = await computeResponseProof(key, nonce);
  assert.equal(auth, nodeHmac(rawKey, `request:${nonce}`));
  assert.equal(proof, nodeHmac(rawKey, nonce));
  assert.notEqual(auth, rawKey);
  assert.notEqual(auth, proof);

  const { headers } = await makePanelHeaders(key, { "Content-Type": "application/json" }, nonce);
  assert.equal(headers[PANEL_CSRF_HEADER], "1");
  assert.equal(headers[PANEL_NONCE_HEADER], nonce);
  assert.equal(headers[PANEL_KEY_HEADER], auth);
  assert.equal(headers["Content-Type"], "application/json");
  assert.ok(!JSON.stringify(headers).includes(rawKey));
});

test("verifyPanelResponse enforces status, X-RNL-Panel header, and HMAC-SHA256 proof", async () => {
  const rawKey = "verify-key-9999";
  const key = await importPanelKey(rawKey);
  const nonce = "0123456789abcdef0123456789abcdef";
  const proof = nodeHmac(rawKey, nonce);

  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce), true);
  assert.equal(await verifyPanelResponse(fakeResponse(204, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce), true);
  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_HEADER]: "0", [PANEL_PROOF_HEADER]: proof }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_PROOF_HEADER]: proof }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof.toUpperCase() }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: nodeHmac(rawKey, "other") }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(200, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: nodeHmac("wrong", nonce) }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(403, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(500, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(409, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce), false);
  assert.equal(await verifyPanelResponse(fakeResponse(409, { [PANEL_HEADER]: "1", [PANEL_PROOF_HEADER]: proof }), key, nonce, { allowStatus: [200, 409] }), true);
  assert.equal(await verifyPanelResponse(null, key, nonce), false);
});

test("timingSafeEqualHex and bytesToBase64 handle edge cases", () => {
  assert.equal(timingSafeEqualHex("abcd", "abcd"), true);
  assert.equal(timingSafeEqualHex("abcd", "abce"), false);
  assert.equal(timingSafeEqualHex("abc", "abcd"), false);
  assert.equal(timingSafeEqualHex("", ""), false);
  const sample = new Uint8Array(70000);
  for (let i = 0; i < sample.length; i++) sample[i] = i & 0xff;
  assert.equal(bytesToBase64(sample), Buffer.from(sample).toString("base64"));
});

test("path normalization and storage key round-trip POSIX and Windows drive paths", () => {
  assert.equal(toVirtualPath("/work/top.sp"), "/work/top.sp");
  assert.equal(toVirtualPath("C:/work/top.sp"), "/C:/work/top.sp");
  assert.equal(toVirtualPath("C:\\work\\top.sp"), "/C:/work/top.sp");
  assert.equal(toVirtualPath(""), "");

  assert.equal(toWirePath("/work/top.comment.rnl", "/work/top.sp", null), "/work/top.comment.rnl");
  assert.equal(toWirePath("/C:/work/top.comment.rnl", "C:/work/top.sp", null), "C:/work/top.comment.rnl");
  assert.equal(toWirePath("/C:/work/notes.comment.rnl", "C:/work/top.sp", "C:/work/notes.comment.rnl"), "C:/work/notes.comment.rnl");
  assert.equal(snapshotStorageKey("http://127.0.0.1:4321", "k1"), "http://127.0.0.1:4321:k1");
});

test("mergePushSnapshot preserves non-conflicting pending files and rejects conflicting or cross-entry pushes", () => {
  const base = mergePushSnapshot(null, {
    entry: "/work/top.sp",
    commentFile: "/work/top.comment.rnl",
    level: "amp",
    includeStd: true,
    autoInclude: false,
    files: [
      { path: "/work/top.sp", text: "v1", encoding: "utf-8", baseHash: "h-top-1" },
      { path: "/work/top.comment.rnl", text: "c1", encoding: "gbk", baseHash: "h-c-1" },
    ],
  });
  assert.equal(base.ok, true);
  assert.equal(base.snapshot.level, "amp");
  assert.equal(base.snapshot.files.get("/work/top.comment.rnl").encoding, "gbk");

  // Simulate local pending edit to existing comment file and a newly created extra sidecar.
  const current = base.snapshot;
  current.files.get("/work/top.comment.rnl").text = "c1-edited";
  current.files.get("/work/top.comment.rnl").pending = true;
  current.files.set("/work/extra.comment.rnl", {
    wirePath: "/work/extra.comment.rnl",
    vpath: "/work/extra.comment.rnl",
    text: "new-sidecar",
    encoding: "utf-8",
    baseHash: null,
    created: true,
    pending: true,
  });
  current.pendingCount = 2;

  // Same entry, top.sp updated, comment file shares baseHash -> both pending files preserved.
  const merged = mergePushSnapshot(current, {
    entry: "/work/top.sp",
    files: [
      { path: "/work/top.sp", text: "v2", baseHash: "h-top-2" },
      { path: "/work/top.comment.rnl", text: "c1", encoding: "gbk", baseHash: "h-c-1" },
    ],
  });
  assert.equal(merged.ok, true);
  assert.equal(merged.snapshot.pendingCount, 2);
  assert.equal(merged.snapshot.files.get("/work/top.sp").text, "v2");
  assert.equal(merged.snapshot.files.get("/work/top.comment.rnl").text, "c1-edited");
  assert.equal(merged.snapshot.files.get("/work/top.comment.rnl").pending, true);
  assert.equal(merged.snapshot.files.get("/work/extra.comment.rnl").text, "new-sidecar");
  assert.equal(merged.snapshot.commentFile, "/work/top.comment.rnl");

  // Same entry, comment file diverged on disk -> rejected.
  const diverged = mergePushSnapshot(current, {
    entry: "/work/top.sp",
    files: [
      { path: "/work/top.sp", text: "v2", baseHash: "h-top-2" },
      { path: "/work/top.comment.rnl", text: "c-disk-changed", baseHash: "h-c-2" },
    ],
  });
  assert.equal(diverged.ok, false);
  assert.equal(diverged.reason, "pending-comments");

  // Different entry -> rejected unless force: true.
  const other = mergePushSnapshot(current, {
    entry: "/work/other.sp",
    files: [{ path: "/work/other.sp", text: "other", baseHash: "h-o-1" }],
  });
  assert.equal(other.ok, false);
  assert.equal(other.reason, "pending-comments");

  const forced = mergePushSnapshot(current, {
    entry: "/work/other.sp",
    force: true,
    files: [{ path: "/work/other.sp", text: "other", baseHash: "h-o-1" }],
  });
  assert.equal(forced.ok, true);
  assert.equal(forced.snapshot.pendingCount, 0);
  assert.equal(forced.snapshot.entry, "/work/other.sp");
});

test("applyPullAck separates disk baseline updates from pending clearing across all pull paths", () => {
  const files = new Map([
    ["/work/top.sp", { wirePath: "/work/top.sp", vpath: "/work/top.sp", text: "clean", encoding: "utf-8", baseHash: "h0", created: false, pending: false }],
    ["/work/a.comment.rnl", { wirePath: "/work/a.comment.rnl", vpath: "/work/a.comment.rnl", text: "edited", encoding: "gb18030", baseHash: "ha1", created: false, pending: true }],
    ["/work/b.comment.rnl", { wirePath: "/work/b.comment.rnl", vpath: "/work/b.comment.rnl", text: "created-1", encoding: "utf-8", baseHash: null, created: true, pending: true }],
    ["/work/c.comment.rnl", { wirePath: "/work/c.comment.rnl", vpath: "/work/c.comment.rnl", text: "mem-only-1", encoding: "utf-8", baseHash: null, created: true, pending: true }],
  ]);

  const sent = buildPullFiles(files);
  assert.deepEqual(sent, [
    { path: "/work/a.comment.rnl", text: "edited", encoding: "gb18030", created: false, baseHash: "ha1" },
    { path: "/work/b.comment.rnl", text: "created-1", encoding: "utf-8", created: true },
    { path: "/work/c.comment.rnl", text: "mem-only-1", encoding: "utf-8", created: true },
  ]);

  // (b) --keep --out returns ack: false + baseHashes: updates baseline (and created=false) yet keeps pending.
  const keepRes = applyPullAck(files, sent, { keep: true, ack: false, baseHashes: { "/work/a.comment.rnl": "ha2" } });
  assert.deepEqual(keepRes, { changed: true, baselineChanged: true, clearedAny: false });
  assert.equal(files.get("/work/a.comment.rnl").pending, true);
  assert.equal(files.get("/work/a.comment.rnl").baseHash, "ha2");
  assert.equal(files.get("/work/a.comment.rnl").created, false);
  assert.equal(files.get("/work/b.comment.rnl").pending, true);
  assert.equal(files.get("/work/b.comment.rnl").created, true);

  // Subsequent pull after --keep --out sends the updated baseHash so the backend does not 409.
  assert.equal(buildPullFiles(files).find((f) => f.path === "/work/a.comment.rnl").baseHash, "ha2");

  // (a) Concurrent in-flight edit to b.comment.rnl while pull POST writes it and returns baseHashes.
  // (c) c.comment.rnl is acknowledged with no baseHash (pull without --out) -> keeps created=true, baseHash=null.
  files.get("/work/b.comment.rnl").text = "created-2";
  const ackRes = applyPullAck(files, sent, {
    keep: false,
    ack: true,
    baseHashes: { "/work/a.comment.rnl": "ha2", "/work/b.comment.rnl": "hb1" },
  });
  assert.deepEqual(ackRes, { changed: true, baselineChanged: true, clearedAny: true });

  // a.comment.rnl: cleared cleanly, baseline ha2 preserved.
  assert.equal(files.get("/work/a.comment.rnl").pending, false);
  assert.equal(files.get("/work/a.comment.rnl").created, false);
  assert.equal(files.get("/work/a.comment.rnl").baseHash, "ha2");

  // b.comment.rnl: stays pending with newer text, YET baseline updated to hb1 & created=false so next pull won't 409!
  assert.equal(files.get("/work/b.comment.rnl").pending, true);
  assert.equal(files.get("/work/b.comment.rnl").text, "created-2");
  assert.equal(files.get("/work/b.comment.rnl").created, false);
  assert.equal(files.get("/work/b.comment.rnl").baseHash, "hb1");
  assert.deepEqual(buildPullFiles(files), [
    { path: "/work/b.comment.rnl", text: "created-2", encoding: "utf-8", created: false, baseHash: "hb1" },
  ]);

  // c.comment.rnl: cleared, but since no baseHash was returned, created remains true & baseHash stays null.
  assert.equal(files.get("/work/c.comment.rnl").pending, false);
  assert.equal(files.get("/work/c.comment.rnl").created, true);
  assert.equal(files.get("/work/c.comment.rnl").baseHash, null);
  files.get("/work/c.comment.rnl").text = "mem-only-2";
  files.get("/work/c.comment.rnl").pending = true;
  assert.deepEqual(buildPullFiles(files).find((f) => f.path === "/work/c.comment.rnl"), {
    path: "/work/c.comment.rnl",
    text: "mem-only-2",
    encoding: "utf-8",
    created: true,
  });

  // ack: false with no baseHashes makes no change.
  const noop = applyPullAck(files, buildPullFiles(files), { keep: false, ack: false, baseHashes: null });
  assert.deepEqual(noop, { changed: false, baselineChanged: false, clearedAny: false });
});

function makeFakeIndexedDB() {
  const backing = new Map(); // key -> cloned value
  const openActions = []; // queue of "ok" | "error" | "blocked" | "throw"
  const txActions = []; // queue of "ok" | "error" | "abort" | "throw"
  let openCount = 0;
  let lastDb = null;

  const idb = {
    open() {
      openCount += 1;
      const action = openActions.length ? openActions.shift() : "ok";
      if (action === "throw") throw new Error("open boom");
      const req = { result: null, onupgradeneeded: null, onsuccess: null, onerror: null, onblocked: null };
      queueMicrotask(() => {
        if (action === "error") { req.onerror?.(); return; }
        if (action === "blocked") { req.onblocked?.(); return; }
        const db = {
          objectStoreNames: { contains: () => true },
          onclose: null,
          onversionchange: null,
          closed: false,
          close() { this.closed = true; },
          transaction(_storeName, _mode) {
            const txAction = txActions.length ? txActions.shift() : "ok";
            if (txAction === "throw") throw new Error("tx boom");
            const staged = new Map(backing);
            let aborted = false;
            let done = false;
            const tx = {
              error: null,
              oncomplete: null,
              onerror: null,
              onabort: null,
              abort() {
                if (aborted || done) return;
                aborted = true;
                done = true;
                queueMicrotask(() => tx.onabort?.());
              },
              objectStore() {
                return {
                  get(key) {
                    const getReq = { result: undefined, error: null, onsuccess: null, onerror: null };
                    queueMicrotask(() => {
                      if (aborted || done) return;
                      getReq.result = staged.has(key) ? structuredClone(staged.get(key)) : undefined;
                      getReq.onsuccess?.();
                      if (aborted || done) return;
                      queueMicrotask(() => {
                        if (aborted || done) return;
                        done = true;
                        if (txAction === "error") { tx.error = new Error("quota exceeded"); tx.onerror?.(); return; }
                        if (txAction === "abort") { tx.error = new Error("aborted"); tx.onabort?.(); return; }
                        backing.clear();
                        for (const [k, v] of staged) backing.set(k, v);
                        tx.oncomplete?.();
                      });
                    });
                    return getReq;
                  },
                  put(value, key) { staged.set(key, structuredClone(value)); },
                  delete(key) { staged.delete(key); },
                };
              },
            };
            return tx;
          },
        };
        lastDb = db;
        req.result = db;
        req.onsuccess?.();
      });
      return req;
    },
  };

  return {
    idb,
    backing,
    openActions,
    txActions,
    get openCount() { return openCount; },
    get lastDb() { return lastDb; },
  };
}

function makeSnapshot({ entry = "/work/top.sp", level = "amp", pendingCount = 0, extraFile = null } = {}) {
  const files = new Map([
    [entry, { wirePath: entry, vpath: entry, text: "* top\n.end\n", encoding: "utf-8", baseHash: "ht", created: false, pending: false }],
  ]);
  if (extraFile) files.set(extraFile.vpath, extraFile);
  return {
    rev: 0,
    entry,
    entryVpath: entry,
    activeEntry: extraFile ? extraFile.vpath : entry,
    commentFile: "/work/top.comment.rnl",
    commentVpath: "/work/top.comment.rnl",
    level,
    includeStd: true,
    autoInclude: false,
    pendingCount,
    files,
  };
}

test("snapshot store guards multi-tab writes with monotonic rev and level-only updates", async () => {
  const fake = makeFakeIndexedDB();
  const key = "http://127.0.0.1:4321:k1";

  // Legacy record without `rev` loads as rev 0.
  const legacy = serializeSnapshot(makeSnapshot());
  delete legacy.rev;
  fake.backing.set(key, legacy);

  const tabA = createSnapshotStore({ storageKey: key, getIndexedDB: () => fake.idb });
  const tabB = createSnapshotStore({ storageKey: key, getIndexedDB: () => fake.idb });

  const loadA = await tabA.load();
  const loadB = await tabB.load();
  assert.equal(loadA.ok, true);
  assert.equal(loadA.snapshot.rev, 0);
  assert.equal(loadB.snapshot.rev, 0);
  assert.equal(deserializeSnapshot(legacy).rev, 0);

  // Tab A commits a pending comment -> rev 1.
  const withComment = makeSnapshot({
    level: "amp",
    pendingCount: 1,
    extraFile: {
      wirePath: "/work/top.comment.rnl",
      vpath: "/work/top.comment.rnl",
      text: "* @RNL(type=\"comment\") { @LINE {(0,0) (1,1)} }\n",
      encoding: "utf-8",
      baseHash: null,
      created: true,
      pending: true,
    },
  });
  const writeA = await tabA.saveFull(serializeSnapshot(withComment), 0);
  assert.deepEqual(writeA, { ok: true, rev: 1, prevRev: 0 });

  // Tab B (still on stale rev 0) switches subcircuit -> level-only update must keep Tab A's comment!
  const levelB = await tabB.saveLevel("/work/top.sp", "buf");
  assert.deepEqual(levelB, { ok: true, rev: 2, prevRev: 1, skipped: false });
  const afterLevel = await tabA.load();
  assert.equal(afterLevel.snapshot.rev, 2);
  assert.equal(afterLevel.snapshot.level, "buf");
  assert.equal(afterLevel.snapshot.pendingCount, 1);
  assert.equal(afterLevel.snapshot.files.has("/work/top.comment.rnl"), true);

  // Level-only update for another entry is skipped without touching stored record.
  const wrongEntry = await tabB.saveLevel("/work/other.sp", "x");
  assert.equal(wrongEntry.skipped, true);
  assert.equal((await tabA.load()).snapshot.level, "buf");

  // Stale Tab B full write (expecting rev 0, or expecting absent null) is rejected without overwriting Tab A.
  const staleB = await tabB.saveFull(serializeSnapshot(makeSnapshot({ level: "buf", pendingCount: 0 })), 0);
  assert.equal(staleB.ok, false);
  assert.equal(staleB.reason, "stale");
  assert.equal(staleB.currentRev, 2);
  const staleNull = await tabB.saveFull(serializeSnapshot(makeSnapshot()), null);
  assert.equal(staleNull.ok, false);
  assert.equal(staleNull.reason, "stale");

  const finalSnap = await tabA.load();
  assert.equal(finalSnap.snapshot.pendingCount, 1);
  assert.equal(finalSnap.snapshot.files.get("/work/top.comment.rnl").pending, true);
});

test("snapshot store reports IndexedDB open/transaction failures and retries after reset", async () => {
  const fake = makeFakeIndexedDB();
  const key = "http://127.0.0.1:4321:k2";
  const store = createSnapshotStore({ storageKey: key, getIndexedDB: () => fake.idb });

  // open() error and blocked do NOT permanently cache null.
  fake.openActions.push("error", "blocked", "throw", "ok");
  assert.equal((await store.saveFull(serializeSnapshot(makeSnapshot()), null)).reason, "unavailable");
  assert.equal((await store.saveFull(serializeSnapshot(makeSnapshot()), null)).reason, "unavailable");
  assert.equal((await store.saveFull(serializeSnapshot(makeSnapshot()), null)).reason, "unavailable");
  assert.equal(fake.openCount, 3);

  const ok1 = await store.saveFull(serializeSnapshot(makeSnapshot()), null);
  assert.equal(ok1.ok, true);
  assert.equal(ok1.rev, 1);
  assert.equal(fake.openCount, 4);

  // tx.onerror and tx.onabort return explicit failures and leave stored data intact.
  fake.txActions.push("error", "abort");
  const errRes = await store.saveFull(serializeSnapshot(makeSnapshot({ pendingCount: 1 })), 1);
  assert.equal(errRes.ok, false);
  assert.equal(errRes.reason, "error");
  const abortRes = await store.saveFull(serializeSnapshot(makeSnapshot({ pendingCount: 1 })), 1);
  assert.equal(abortRes.ok, false);
  assert.equal(abortRes.reason, "abort");
  assert.equal((await store.load()).snapshot.rev, 1);

  // db.onclose and db.onversionchange clear cached handle so next call reopens.
  fake.lastDb.onclose();
  assert.equal((await store.load()).ok, true);
  assert.equal(fake.openCount, 5);
  fake.lastDb.onversionchange();
  assert.equal(fake.lastDb.closed, true);
  assert.equal((await store.load()).ok, true);
  assert.equal(fake.openCount, 6);

  // Synchronous throw inside getIndexedDB() getter resolves to unavailable and retries once restored.
  let getterThrows = 2;
  const getterFake = makeFakeIndexedDB();
  const guarded = createSnapshotStore({
    storageKey: "http://127.0.0.1:4321:k-getter",
    getIndexedDB: () => {
      if (getterThrows > 0) {
        getterThrows -= 1;
        throw new Error("SecurityError: indexedDB disabled");
      }
      return getterFake.idb;
    },
  });
  assert.equal((await guarded.load()).reason, "unavailable");
  assert.equal((await guarded.saveFull(serializeSnapshot(makeSnapshot()), null)).reason, "unavailable");
  const recovered = await guarded.saveFull(serializeSnapshot(makeSnapshot()), null);
  assert.equal(recovered.ok, true);
  assert.equal(recovered.rev, 1);

  // saveLevel with unchanged level returns skipped: true without advancing rev.
  const sameLevel = await guarded.saveLevel("/work/top.sp", "amp");
  assert.equal(sameLevel.ok, true);
  assert.equal(sameLevel.skipped, true);
  assert.equal(sameLevel.rev, 1);
});

test("reconcileRemoteSnapshot and applyRemoteMetadata protect diverged text and mutate in place when texts match", () => {
  const mkFile = (vpath, text, { pending = false, baseHash = null, created = false } = {}) => ({
    wirePath: vpath, vpath, text, encoding: "utf-8", baseHash, created, pending,
  });

  // 1. --keep --out from another tab (same texts, pending stays > 0, baseHash updated) -> merge-metadata, not stale.
  const localKeep = {
    rev: 1, entryVpath: "/w/top.sp", activeEntry: "/w/top.comment.rnl", pendingCount: 2,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/top.comment.rnl", mkFile("/w/top.comment.rnl", "X", { pending: true, created: true })],
    ]),
  };
  const remoteKeep = {
    rev: 2, entryVpath: "/w/top.sp", activeEntry: "/w/top.comment.rnl", pendingCount: 2,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/top.comment.rnl", mkFile("/w/top.comment.rnl", "X", { pending: true, created: false, baseHash: "hx" })],
    ]),
  };
  const origFilesRef = localKeep.files;
  assert.deepEqual(reconcileRemoteSnapshot(localKeep, remoteKeep, { filesChanged: false }), { action: "merge-metadata" });
  const keepMeta = applyRemoteMetadata(localKeep, remoteKeep);
  assert.deepEqual(keepMeta, { updatedCount: 1, allMatched: true });
  assert.equal(localKeep.files, origFilesRef);
  assert.equal(localKeep.files.get("/w/top.comment.rnl").baseHash, "hx");
  assert.equal(localKeep.files.get("/w/top.comment.rnl").created, false);
  assert.equal(localKeep.files.get("/w/top.comment.rnl").pending, true);
  assert.equal(localKeep.pendingCount, 2);

  // 2. Remote pull ack (pending cleared) while local has matching text -> merge-metadata clears pending in place.
  const remoteAck = {
    rev: 3, entryVpath: "/w/top.sp", activeEntry: "/w/top.comment.rnl", pendingCount: 0,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/top.comment.rnl", mkFile("/w/top.comment.rnl", "X", { pending: false, created: false, baseHash: "hx" })],
    ]),
  };
  assert.deepEqual(reconcileRemoteSnapshot(localKeep, remoteAck, { filesChanged: false }), { action: "merge-metadata" });
  applyRemoteMetadata(localKeep, remoteAck);
  assert.equal(localKeep.files, origFilesRef);
  assert.equal(localKeep.pendingCount, 0);
  assert.equal(localKeep.files.get("/w/top.comment.rnl").pending, false);

  // 3. Local committed newer text "Y" while remote ACK is for older text "X" -> stale, never overwrite "Y".
  const localNewer = {
    rev: 1, entryVpath: "/w/top.sp", activeEntry: "/w/a.comment.rnl", pendingCount: 2,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/a.comment.rnl", mkFile("/w/a.comment.rnl", "Y", { pending: true })],
      ["/w/b.comment.rnl", mkFile("/w/b.comment.rnl", "B", { pending: true })],
    ]),
  };
  const remoteOlder = {
    rev: 2, entryVpath: "/w/top.sp", activeEntry: "/w/a.comment.rnl", pendingCount: 0,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/a.comment.rnl", mkFile("/w/a.comment.rnl", "X", { pending: false, baseHash: "hx" })],
      ["/w/b.comment.rnl", mkFile("/w/b.comment.rnl", "B", { pending: false, baseHash: "hb" })],
    ]),
  };
  assert.deepEqual(reconcileRemoteSnapshot(localNewer, remoteOlder, { filesChanged: false, hasLocalDivergence: true }), { action: "stale" });
  const partial = applyRemoteMetadata(localNewer, remoteOlder);
  assert.deepEqual(partial, { updatedCount: 1, allMatched: false });
  assert.equal(localNewer.files.get("/w/a.comment.rnl").text, "Y");
  assert.equal(localNewer.files.get("/w/a.comment.rnl").pending, true);
  assert.equal(localNewer.files.get("/w/a.comment.rnl").baseHash, null);
  assert.equal(localNewer.files.get("/w/b.comment.rnl").pending, false);
  assert.equal(localNewer.files.get("/w/b.comment.rnl").baseHash, "hb");
  assert.equal(localNewer.pendingCount, 1);

  // 4. Clean local tab with changed remote text (even if filesChanged flag was collapsed to false) -> replace.
  const localClean = {
    rev: 1, entryVpath: "/w/top.sp", activeEntry: "/w/top.sp", pendingCount: 0,
    files: new Map([["/w/top.sp", mkFile("/w/top.sp", "v1")]]),
  };
  const remoteChanged = {
    rev: 2, entryVpath: "/w/top.sp", activeEntry: "/w/top.sp", pendingCount: 0,
    files: new Map([["/w/top.sp", mkFile("/w/top.sp", "v2")]]),
  };
  assert.deepEqual(reconcileRemoteSnapshot(localClean, remoteChanged, { filesChanged: false }), { action: "replace" });
  assert.deepEqual(reconcileRemoteSnapshot(null, remoteChanged, { filesChanged: false }), { action: "replace" });
  assert.deepEqual(reconcileRemoteSnapshot(localNewer, remoteChanged, { filesChanged: true, hasLocalDivergence: true }), { action: "stale" });

  // 5. Passive tab B already adopted tab A's comment 1 (pendingCount: 1, hasLocalDivergence: false).
  //    When tab A commits comment 2 (rev 2, pendingCount: 2), B must replace cleanly (NOT go stale).
  const tabBAdopted1 = {
    rev: 1, entryVpath: "/w/top.sp", activeEntry: "/w/top.comment.rnl", pendingCount: 1,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/top.comment.rnl", mkFile("/w/top.comment.rnl", "C1", { pending: true, created: true })],
    ]),
  };
  const tabACommit2 = {
    rev: 2, entryVpath: "/w/top.sp", activeEntry: "/w/top.comment.rnl", pendingCount: 2,
    files: new Map([
      ["/w/top.sp", mkFile("/w/top.sp", "top")],
      ["/w/top.comment.rnl", mkFile("/w/top.comment.rnl", "C1\nC2", { pending: true, created: true })],
    ]),
  };
  assert.deepEqual(
    reconcileRemoteSnapshot(tabBAdopted1, tabACommit2, { filesChanged: true, hasLocalDivergence: false }),
    { action: "replace" },
  );
  // 6. If tab B has an unpersisted/failed local edit, it must still be marked stale.
  assert.deepEqual(
    reconcileRemoteSnapshot(tabBAdopted1, tabACommit2, { filesChanged: true, hasLocalDivergence: true }),
    { action: "stale" },
  );
  // 7. Workspace setting change with identical file texts must replace rather than merge-metadata.
  const localSettings = { ...localClean, autoInclude: false, includeStd: true };
  const remoteSettings = { ...localClean, rev: 2, autoInclude: true, includeStd: true };
  assert.deepEqual(
    reconcileRemoteSnapshot(localSettings, remoteSettings, { filesChanged: false, hasLocalDivergence: false }),
    { action: "replace" },
  );
});

test("warmServiceWorker waits for activation when active is null, prefers upgrades, and checks cache version", async () => {
  // 1. Installing worker (active === null) activates after 25ms and responds { ok: true, cache: v2 }.
  let stateListener = null;
  const installingWorker = {
    state: "installing",
    addEventListener(type, fn) { if (type === "statechange") stateListener = fn; },
    removeEventListener(type, fn) { if (type === "statechange" && stateListener === fn) stateListener = null; },
    postMessage(msg, ports) {
      assert.equal(msg.type, "warm");
      setTimeout(() => ports[0].postMessage({ ok: true, failed: [], cache: PANEL_CACHE_VERSION }), 10);
    },
  };
  const reg = { active: null, waiting: null, installing: installingWorker };
  setTimeout(() => {
    installingWorker.state = "activated";
    reg.active = installingWorker;
    stateListener?.();
  }, 25);

  const readyRes = await warmServiceWorker({
    serviceWorker: { ready: new Promise(() => {}) },
    registrationPromise: Promise.resolve(reg),
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(readyRes, { status: "ready", failed: [], cache: PANEL_CACHE_VERSION });

  // 2. Partial failure when a required core asset fails -> NOT ready.
  const partialRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: { postMessage: (_m, ports) => ports[0].postMessage({ ok: false, failed: ["core/core.js"], cache: PANEL_CACHE_VERSION }) } }) },
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(partialRes, { status: "partial", failed: ["core/core.js"] });

  // 3. Budget expires while waiting for reply -> pending (NOT ready).
  const timeoutRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: { postMessage: () => {} } }) },
    urls: ["index.html"],
    budgetMs: 30,
  });
  assert.deepEqual(timeoutRes, { status: "pending", failed: [] });

  // 4. Registration failure (null) -> unavailable immediately.
  const unavailRes = await warmServiceWorker({
    serviceWorker: { ready: new Promise(() => {}) },
    registrationPromise: Promise.resolve(null),
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(unavailRes, { status: "unavailable", failed: [] });

  // 5. Upgrade in progress (active old v1 + installing new v2): waits for v2 instead of messaging old v1.
  let oldMessaged = false;
  const oldV1 = {
    postMessage(_m, ports) {
      oldMessaged = true;
      ports[0].postMessage({ ok: true, failed: [], cache: "rnl-panel-v1" });
    },
  };
  let v2Listener = null;
  const newV2 = {
    state: "installing",
    addEventListener(type, fn) { if (type === "statechange") v2Listener = fn; },
    removeEventListener(type, fn) { if (type === "statechange" && v2Listener === fn) v2Listener = null; },
    postMessage(_m, ports) { ports[0].postMessage({ ok: true, failed: [], cache: PANEL_CACHE_VERSION }); },
  };
  const upgradeReg = { active: oldV1, waiting: null, installing: newV2 };
  setTimeout(() => {
    newV2.state = "activated";
    upgradeReg.active = newV2;
    upgradeReg.installing = null;
    v2Listener?.();
  }, 20);
  const upgraded = await warmServiceWorker({
    serviceWorker: { ready: new Promise(() => {}) },
    registrationPromise: Promise.resolve(upgradeReg),
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.equal(oldMessaged, false);
  assert.deepEqual(upgraded, { status: "ready", failed: [], cache: PANEL_CACHE_VERSION });

  // 6. Upgrade in progress but new worker never activates within budget -> pending (NOT ready).
  const stuckV2 = { state: "installed", addEventListener() {}, removeEventListener() {}, postMessage() {} };
  const stuckRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: stuckV2, installing: null }) },
    urls: ["index.html"],
    budgetMs: 30,
  });
  assert.deepEqual(stuckRes, { status: "pending", failed: [] });

  // 7. Old worker replies ok: true with stale cache name and no pending upgrade -> partial (NOT ready).
  const staleCacheRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: null, installing: null }) },
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(staleCacheRes, { status: "partial", failed: [], cache: "rnl-panel-v1" });

  // 8. serviceWorker.ready returns stale reg without installing while registrationPromise has installing v2 -> retries on v2.
  let v2bListener = null;
  const newV2b = {
    state: "installing",
    addEventListener(type, fn) { if (type === "statechange") v2bListener = fn; },
    removeEventListener(type, fn) { if (type === "statechange" && v2bListener === fn) v2bListener = null; },
    postMessage(_m, ports) { ports[0].postMessage({ ok: true, failed: [], cache: PANEL_CACHE_VERSION }); },
  };
  setTimeout(() => { newV2b.state = "activated"; v2bListener?.(); }, 25);
  const splitRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: null, installing: null }) },
    registrationPromise: Promise.resolve({ active: oldV1, waiting: null, installing: newV2b }),
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(splitRes, { status: "ready", failed: [], cache: PANEL_CACHE_VERSION });

  // 9. Delayed registrationPromise: ready resolves early to stale v1 while registrationPromise
  //    resolves later with installing v2 -> waits within budget and finishes ready (not partial).
  let v2cListener = null;
  const receivedMsgs = [];
  const newV2c = {
    state: "installing",
    addEventListener(type, fn) { if (type === "statechange") v2cListener = fn; },
    removeEventListener(type, fn) { if (type === "statechange" && v2cListener === fn) v2cListener = null; },
    postMessage(msg, ports) {
      receivedMsgs.push(msg);
      ports[0].postMessage({ ok: true, failed: [], cache: PANEL_CACHE_VERSION });
    },
  };
  let resolveDelayedReg;
  const delayedRegPromise = new Promise((r) => { resolveDelayedReg = r; });
  setTimeout(() => {
    resolveDelayedReg({ active: oldV1, waiting: null, installing: newV2c });
    setTimeout(() => { newV2c.state = "activated"; v2cListener?.(); }, 15);
  }, 30);
  const delayedRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: null, installing: null }) },
    registrationPromise: delayedRegPromise,
    urls: ["index.html", "state.js"],
    requiredUrls: ["state.js"],
    budgetMs: 1000,
  });
  assert.deepEqual(delayedRes, { status: "ready", failed: [], cache: PANEL_CACHE_VERSION });
  assert.deepEqual(receivedMsgs, [{ type: "warm", urls: ["index.html", "state.js"], requiredUrls: ["state.js"] }]);

  // 10. Delayed registrationPromise resolving to an already-activated new v2 -> retries and succeeds.
  const activeV2d = {
    state: "activated",
    postMessage(_m, ports) { ports[0].postMessage({ ok: true, failed: [], cache: PANEL_CACHE_VERSION }); },
  };
  const alreadyActiveRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: null, installing: null }) },
    registrationPromise: new Promise((r) => setTimeout(() => r({ active: activeV2d, waiting: null, installing: null }), 20)),
    urls: ["index.html"],
    budgetMs: 1000,
  });
  assert.deepEqual(alreadyActiveRes, { status: "ready", failed: [], cache: PANEL_CACHE_VERSION });

  // 11. Delayed registrationPromise that never settles within budget -> pending (not partial).
  const pendingRegRes = await warmServiceWorker({
    serviceWorker: { ready: Promise.resolve({ active: oldV1, waiting: null, installing: null }) },
    registrationPromise: new Promise(() => {}),
    urls: ["index.html"],
    budgetMs: 60,
  });
  assert.deepEqual(pendingRegRes, { status: "pending", failed: [] });
});

test("planWorkspacePool exposes local .rnl packages without adding netlists to pool when autoInclude is false", () => {
  assert.equal(isLocalPackagePath("/D:/work/acme.rnl"), true);
  assert.equal(isLocalPackagePath("/D:/work/top.comment.rnl"), false);
  assert.equal(isLocalPackagePath("/D:/work/helper.sp"), false);

  const vpaths = [
    "/D:/work/top.sp",
    "/D:/work/helper.sp",
    "/D:/work/top.comment.rnl",
    "/D:/work/pkgs/0.4/verpkg.rnl",
    "/D:/work/acme.rnl",
    "/D:/work/extra/custom.rnl",
  ];

  const off = planWorkspacePool(vpaths, { entryVpath: "/D:/work/top.sp", autoInclude: false });
  assert.deepEqual(off.poolPaths, []);
  assert.deepEqual(off.searchPaths, [
    "/D:/work/pkgs/0.4/verpkg.rnl",
    "/D:/work/acme.rnl",
    "/D:/work/extra/custom.rnl",
  ]);
  // Entry dir comes first; numeric version directory rolls up to its parent directory.
  assert.deepEqual(off.searched, ["/D:/work", "/D:/work/pkgs", "/D:/work/extra"]);

  const on = planWorkspacePool(vpaths, { entryVpath: "/D:/work/top.sp", autoInclude: true });
  assert.deepEqual(on.searchPaths, []);
  assert.ok(on.poolPaths.includes("/D:/work/helper.sp"));
  assert.ok(on.poolPaths.includes("/D:/work/acme.rnl"));
  assert.ok(!on.poolPaths.includes("/D:/work/top.comment.rnl"));
  assert.deepEqual(on.searched, ["/D:/work", "/D:/work/pkgs", "/D:/work/extra"]);
});

test("selectWorkspacePoolItems filters workspace baseItems through planWorkspacePool", () => {
  const ws = new Map([
    ["/D:/work/top.sp", () => "top"],
    ["/D:/work/helper.sp", () => "helper"],
    ["/D:/work/top.comment.rnl", () => "comment"],
    ["/D:/work/acme.rnl", () => "acme"],
    ["/D:/work/pkgs/0.4/verpkg.rnl", () => "verpkg"],
  ]);
  const otherWs = new Map([["/D:/old/old.sp", () => "old"]]);
  const builtin = { path: "/<bundled>/std.rnl", builtin: true };
  const baseItems = [
    builtin,
    { path: "/D:/work/top.sp", read: ws.get("/D:/work/top.sp"), source: { files: ws } },
    { path: "/D:/work/acme.rnl", read: ws.get("/D:/work/acme.rnl"), source: { files: ws } },
    { path: "/D:/work/top.comment.rnl", read: ws.get("/D:/work/top.comment.rnl"), source: { files: ws } },
    { path: "/D:/old/old.sp", read: otherWs.get("/D:/old/old.sp"), source: { files: otherWs } },
  ];
  const makeItem = (path, read, isSearchPath) => ({
    path, read, source: { files: ws }, ...(isSearchPath ? { searchPath: true } : {}),
  });

  // autoInclude: false drops opened top.sp from baseItems, enforces searchPath: true on acme.rnl, adds verpkg.rnl.
  const off = selectWorkspacePoolItems(baseItems, { workspaceFiles: ws, entryVpath: "/D:/work/top.sp", autoInclude: false, makeItem });
  assert.deepEqual(off.searched, ["/D:/work", "/D:/work/pkgs"]);
  assert.deepEqual(
    off.items.map((i) => ({ path: i.path, builtin: !!i.builtin, searchPath: !!i.searchPath })),
    [
      { path: "/<bundled>/std.rnl", builtin: true, searchPath: false },
      { path: "/D:/work/acme.rnl", builtin: false, searchPath: true },
      { path: "/D:/work/pkgs/0.4/verpkg.rnl", builtin: false, searchPath: true },
    ],
  );

  // autoInclude: true retains top.sp, helper.sp, acme.rnl, verpkg.rnl without searchPath: true, and drops comments/other ws.
  const on = selectWorkspacePoolItems(baseItems, { workspaceFiles: ws, entryVpath: "/D:/work/top.sp", autoInclude: true, makeItem });
  assert.deepEqual(
    on.items.map((i) => ({ path: i.path, builtin: !!i.builtin, searchPath: !!i.searchPath })),
    [
      { path: "/<bundled>/std.rnl", builtin: true, searchPath: false },
      { path: "/D:/work/top.sp", builtin: false, searchPath: false },
      { path: "/D:/work/acme.rnl", builtin: false, searchPath: false },
      { path: "/D:/work/helper.sp", builtin: false, searchPath: false },
      { path: "/D:/work/pkgs/0.4/verpkg.rnl", builtin: false, searchPath: false },
    ],
  );

  // No active workspace: keeps builtins only.
  assert.deepEqual(selectWorkspacePoolItems(baseItems, { workspaceFiles: null }), { items: [builtin], searched: [] });

  // P2-4: applyPanelSetting keeps snapshot.autoInclude/includeStd in sync so pool filtering admits .sp.
  const snap = { autoInclude: false, includeStd: true };
  assert.equal(applyPanelSetting(snap, "auto-include", false), false);
  assert.equal(applyPanelSetting(snap, "auto-include", "true"), false);
  assert.equal(applyPanelSetting(snap, "unknown", true), false);
  assert.equal(applyPanelSetting(snap, "auto-include", true), true);
  assert.equal(snap.autoInclude, true);
  assert.equal(applyPanelSetting(snap, "include-std", false), true);
  assert.equal(snap.includeStd, false);
  const afterSetting = selectWorkspacePoolItems(baseItems, {
    workspaceFiles: ws,
    entryVpath: "/D:/work/top.sp",
    autoInclude: snap.autoInclude,
    makeItem,
  });
  assert.deepEqual(afterSetting.items.map((x) => x.path), on.items.map((x) => x.path));
  assert.ok(afterSetting.items.some((x) => x.path === "/D:/work/helper.sp"));
});

test("isOptionalWarmUrl excludes cross-origin, solver, font, and icon assets from required warm URLs", () => {
  const base = "http://127.0.0.1:4321/?shell=panel#k=abc";
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/state.js", base), false);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/dialog.js", base), false);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/style.css", base), false);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/startup.js", base), false);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/core/client.js", base), false);

  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/fonts/fonts.css", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/fonts/noto-sans-sc-400-latin.woff2", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/icons/favicon-32.png", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/icons/favicon.svg", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/solver.json", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/solver-worker.js", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/core/solver.js", base), true);
  assert.equal(isOptionalWarmUrl("http://127.0.0.1:4321/core/rnl_solver_wasm.wasm", base), true);
  assert.equal(isOptionalWarmUrl("https://other.example/state.js", base), true);
});

const wasmDir = new URL("../../bindings/runtime-wasm/dist/", import.meta.url);
const wasmFile = fileURLToPath(new URL("rnl_runtime_wasm.wasm", wasmDir));
const coreJs = fileURLToPath(new URL("core.js", wasmDir));

test("WASM runtime resolves @USE-PACKAGE local acme package with autoInclude false without auto-including helper.sp", { skip: !existsSync(wasmFile) || !existsSync(coreJs) }, async () => {
  const { loadCore } = await import(pathToFileURL(coreJs).href);
  const core = await loadCore(readFileSync(wasmFile));

  const acmeText = [
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="acme", version="0.1"); }',
    '@RNL { $acme_s = @DEFINE-STYLE(linestyle="solid") {}; }',
    "",
  ].join("\n");
  const verPkgText = [
    '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="verpkg", version="0.4"); }',
    '@RNL { $ver_s = @DEFINE-STYLE(linestyle="dashed") {}; }',
    "",
  ].join("\n");
  const topText = [
    "* acme-test",
    '* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="acme", version="0.1"); @USE-PACKAGE(name="verpkg", version="0.4") }',
    "R1 a 0 1k",
    "X1 a b helper",
    "* @RNL { #R1 @PLACE(0, 0); #X1 @PLACE(10, 0) }",
    ".end",
    "",
  ].join("\n");
  const helperText = [
    ".subckt helper in out",
    "R9 in out 9k",
    ".ends helper",
    "",
  ].join("\n");

  const workspace = new Map([
    ["/D:/work/top.sp", topText],
    ["/D:/work/acme.rnl", acmeText],
    ["/D:/work/pkgs/0.4/verpkg.rnl", verPkgText],
    ["/D:/work/helper.sp", helperText],
  ]);

  // Mirror web.js prepare() with searchPath: true items placed under /<pool> and excluded from pool.
  const plan = planWorkspacePool(workspace.keys(), { entryVpath: "/D:/work/top.sp", autoInclude: false });
  const files = { "/D:/work/top.sp": topText };
  for (const p of plan.searchPaths) files[`/<pool>${p}`] = workspace.get(p);
  const packageDirs = plan.searched.map((d) => `/<pool>${d}`);

  const doc = core.build({
    entry: "/D:/work/top.sp",
    files,
    pool: plan.poolPaths.map((p) => `/<pool>${p}`),
    package_dirs: packageDirs,
    search_paths: packageDirs,
    auto_include: false,
    include_std: true,
    library_prefix: "/<pool>",
    svg: false,
  });

  const errors = (doc.diagnostics || []).filter((d) => d.severity === "error");
  assert.deepEqual(errors, [], `Unexpected errors: ${JSON.stringify(errors)}`);
  // helper.sp must NOT have been auto-included when auto_include is false.
  assert.equal((doc.levels || []).some((l) => l.title === "helper"), false);
  assert.equal((doc.files || []).some((f) => String(f.path).includes("helper.sp")), false);

  // Negative control: without searchPaths / package_dirs, @USE-PACKAGE("acme") reports RNL2205.
  const missingPkg = core.build({
    entry: "/D:/work/top.sp",
    files: { "/D:/work/top.sp": topText },
    pool: [],
    package_dirs: [],
    search_paths: [],
    auto_include: false,
    include_std: true,
    library_prefix: "/<pool>",
    svg: false,
  });
  assert.ok((missingPkg.diagnostics || []).some((d) => d.code === "RNL2205"));
});

test("a partial manifest index survives persistence and changes trigger a new workspace", () => {
  const root = "/panel/" + "a".repeat(64);
  const manifest = { root, entry: "a.sp", partial: true, index: { format: 3, files: { "a.sp": {}, "b.sp": {} } } };
  const entry = root + "/a.sp";
  const job = { entry, manifest, files: [{ path: entry, text: "* a" }] };
  const { snapshot } = mergePushSnapshot(null, job);
  const restored = deserializeSnapshot(serializeSnapshot(snapshot));
  assert.deepEqual(restored.manifest, manifest);
  restored.manifest = { ...manifest, partial: false };
  assert.equal(reconcileRemoteSnapshot(snapshot, restored).action, "replace");
  assert.equal(mergePushSnapshot(null, { ...job, entry: "/unrelated.sp" }).ok, false);
});
