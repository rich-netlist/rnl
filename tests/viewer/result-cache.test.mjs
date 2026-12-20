import assert from "node:assert/strict";
import test from "node:test";

import {
  MEMORY_LIMIT,
  ResultCache,
  contentCacheKey,
  sha256Hex,
  sizeOf,
  verifyIntegrity,
} from "../../apps/viewer-ui/result-cache.js";
import {
  applyBuildContextToRequest,
  effectiveRulesVersion,
  solveRequestFiles,
} from "../../apps/viewer-ui/file-results.js";
import { preloadEdges, preloadFiles } from "../../apps/viewer-ui/preload-queue.js";

test("ResultCache defaults to a unified 256 MiB memory-only budget and preserves stats() shape", async () => {
  assert.equal(MEMORY_LIMIT, 256 * 1024 * 1024);
  const cache = new ResultCache();
  await cache.put("c1", { bytes: new Uint8Array(64) }, [], { counted: false, category: "content" });
  await cache.put("o1", { files: ["top.sp"] }, [], { counted: false, category: "outline" });
  await cache.put("r1", { levels: [] }, [], { counted: true, category: "reading" });

  const stats = cache.stats();
  assert.deepEqual(Object.keys(stats).sort(), ["entries", "hits", "kind", "limit", "misses", "used"]);
  assert.equal(stats.kind, "readings");
  assert.equal(stats.entries, 1);
  assert.equal(stats.limit, MEMORY_LIMIT);
  assert.ok(stats.used > 64);

  const bd = cache.breakdown();
  assert.equal(bd.totalEntries, 3);
  assert.equal(bd.byCategory.content.entries, 1);
  assert.equal(bd.byCategory.outline.entries, 1);
  assert.equal(bd.byCategory.reading.entries, 1);
  assert.equal(bd.used, stats.used);
});

test("sizeOf counts binary Uint8Array/ArrayBuffer accurately and rnlFreezeKept skips typed arrays", async () => {
  const bytes = new Uint8Array(1024);
  const est = sizeOf({ bytes });
  assert.ok(est >= 1024 && est < 1200, `expected near 1024 bytes, got ${est}`);

  const prev = globalThis.rnlFreezeKept;
  globalThis.rnlFreezeKept = true;
  try {
    const cache = new ResultCache({ memoryLimit: 64 * 1024 });
    const stored = await cache.put("bin", { bytes, meta: { ok: true } }, [], { category: "content", counted: false });
    assert.equal(stored, true);
    const got = await cache.get("bin", async () => true, { counted: false });
    assert.equal(got.bytes.byteLength, 1024);
    assert.equal(Object.isFrozen(got.meta), true);
  } finally {
    globalThis.rnlFreezeKept = prev;
  }
});

test("working-set pinned entries survive LRU pressure while unpinned entries evict, and limit=0 clears all", async () => {
  // Each chunk(220) is ~462 bytes, so a 2000-byte limit fits 4 entries (<= 1848 B) and LARGEST_SHARE (1/4 = 500 B) allows it.
  const cache = new ResultCache({ memoryLimit: 2000 });
  const chunk = (n) => ({ text: "a".repeat(n) });

  await cache.put("active-outline", chunk(220), [], { counted: false, category: "outline" });
  await cache.put("active-reading", chunk(220), [], { counted: true, category: "reading" });
  cache.setPinned(["active-outline", "active-reading"]);

  await cache.put("other-1", chunk(220), [], { category: "reading" });
  await cache.put("other-2", chunk(220), [], { category: "reading" });
  await cache.put("other-3", chunk(220), [], { category: "reading" });
  await cache.put("other-4", chunk(220), [], { category: "reading" });

  assert.equal(cache.memory.has("active-outline"), true);
  assert.equal(cache.memory.has("active-reading"), true);
  assert.equal(cache.memory.has("other-1"), false);
  assert.equal(cache.memory.has("other-2"), false);

  // Switching documents unpins the old working set and allows it to be trimmed.
  cache.setPinned([]);
  await cache.put("other-5", chunk(220), [], { category: "reading" });
  assert.equal(cache.memory.has("active-outline"), false);

  // Explicit limit=0 disables the cache completely even if something is pinned.
  cache.pin("other-5");
  await cache.setLimits({ memoryLimit: 0 });
  assert.equal(cache.memory.size, 0);
  assert.equal(cache.stats().used, 0);
});

test("inflight deduplication runs one loader for concurrent callers sharing a key", async () => {
  const cache = new ResultCache();
  let calls = 0;
  let release;
  const gate = new Promise((resolve) => { release = resolve; });

  const loader = async () => {
    calls += 1;
    await gate;
    return { value: 42 };
  };

  const p1 = cache.dedupe("outline:k1", loader);
  const p2 = cache.dedupe("outline:k1", loader);
  const p3 = cache.dedupe("outline:k1", loader);
  assert.equal(cache.breakdown().inflight, 1);

  release();
  const [r1, r2, r3] = await Promise.all([p1, p2, p3]);
  assert.equal(calls, 1);
  assert.equal(r1, r2);
  assert.equal(r2, r3);
  assert.equal(cache.breakdown().inflight, 0);
});

test("content cache shares one physical download while verifying integrity and trust independently", async () => {
  const cache = new ResultCache({ memoryLimit: 1024 * 1024 });
  const payload = new TextEncoder().encode("* remote netlist\nR1 a 0 1k\n.end\n");
  const validSha = await sha256Hex(payload);
  const wrongSha = "0".repeat(64);
  assert.equal(await verifyIntegrity(payload, { sha256: validSha, size: payload.byteLength }), true);
  assert.equal(await verifyIntegrity(payload, { sha256: wrongSha }), false);
  assert.equal(await verifyIntegrity(payload, { size: payload.byteLength + 1 }), false);

  let downloads = 0;
  let releaseDownload;
  const gate = new Promise((resolve) => { releaseDownload = resolve; });
  const fetchRaw = async () => {
    downloads += 1;
    await gate;
    return { bytes: payload, contentType: "text/plain", finalUrl: "https://example.org/lib/top.sp" };
  };

  const goodPromise = cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: validSha, size: payload.byteLength },
    trustOrigin: "remote",
    fetchRaw,
  });
  const badPromise = cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: wrongSha },
    trustOrigin: "remote",
    fetchRaw,
  });

  releaseDownload();
  const good = await goodPromise;
  assert.equal(good.cached, false);
  assert.deepEqual(good.bytes, payload);

  await assert.rejects(badPromise, (err) => err?.kind === "integrity-mismatch");
  assert.equal(downloads, 1, "concurrent callers must share a single physical download");

  // Subsequent lookup for the verified entry hits cache without re-downloading.
  const hit = await cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: validSha, size: payload.byteLength },
    trustOrigin: "remote",
    fetchRaw: async () => {
      downloads += 1;
      throw new Error("should not download again");
    },
  });
  assert.equal(hit.cached, true);
  assert.equal(downloads, 1);

  // Different trustOrigin gets its own verified cache key while still reusing cached physical bytes.
  const kRemote = await contentCacheKey({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: validSha, size: payload.byteLength },
    trustOrigin: "remote",
  });
  const kLocal = await contentCacheKey({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: validSha, size: payload.byteLength },
    trustOrigin: "local",
  });
  assert.notEqual(kRemote, kLocal);

  const localEntry = await cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/top.sp",
    integrity: { sha256: validSha },
    trustOrigin: "local",
    fetchRaw: async () => {
      downloads += 1;
      throw new Error("should reuse cached physical bytes");
    },
  });
  assert.equal(localEntry.cached, false);
  assert.equal(downloads, 1);
});

test("effectiveRulesVersion ignores pure display order and invalidates only derived outline/reading entries", async () => {
  const vA = await effectiveRulesVersion({
    paths: ["/lib/pdk"],
    leaves: ["nmos", "pmos"],
    formats: { "/lib/top.sp": "spice" },
    registeredPackages: ["/lib/pdk/sky130.rnl"],
    order: ["amp", "bias"],
    title: "Library A",
  });
  const vDisplayOnly = await effectiveRulesVersion({
    paths: ["/lib/pdk"],
    leaves: ["nmos", "pmos"],
    formats: { "/lib/top.sp": "spice" },
    registeredPackages: ["/lib/pdk/sky130.rnl"],
    order: ["bias", "amp"],
    title: "Library B",
  });
  const vSemantic = await effectiveRulesVersion({
    paths: ["/lib/pdk"],
    leaves: ["nmos", "pmos", "res"],
    formats: { "/lib/top.sp": "spice" },
    registeredPackages: ["/lib/pdk/sky130.rnl"],
    order: ["amp", "bias"],
    title: "Library A",
  });

  assert.equal(vA, vDisplayOnly, "display order/title must not change effectiveRulesVersion");
  assert.notEqual(vA, vSemantic, "semantic rule change must change effectiveRulesVersion");

  const cache = new ResultCache({ memoryLimit: 1024 * 1024 });
  cache.setRulesVersion(vA);
  await cache.put("c1", { bytes: new Uint8Array([1, 2, 3]) }, [], { counted: false, category: "content" });
  await cache.put("o1", { files: [] }, [], { counted: false, category: "outline" });
  await cache.put("r1", { levels: [] }, [], { counted: true, category: "reading" });

  assert.equal(cache.setRulesVersion(vDisplayOnly), false);
  assert.equal(cache.memory.size, 3);

  assert.equal(cache.setRulesVersion(vSemantic), true);
  assert.equal(cache.memory.has("c1"), true, "raw content entry must survive rules invalidation");
  assert.equal(cache.memory.has("o1"), false, "derived outline must be invalidated");
  assert.equal(cache.memory.has("r1"), false, "derived reading must be invalidated");

  // P1-1: swapping ordered pool candidates changes effectiveRulesVersion and invalidates only derived entries.
  const vPoolAB = await effectiveRulesVersion({ pool: ["/a/cell.inc", "/b/cell.inc"], autoInclude: true });
  const vPoolBA = await effectiveRulesVersion({ pool: ["/b/cell.inc", "/a/cell.inc"], autoInclude: true });
  assert.notEqual(vPoolAB, vPoolBA, "pool priority order must change effectiveRulesVersion");
  cache.setRulesVersion(vPoolAB);
  await cache.put("o2", { files: ["/a/cell.inc"] }, [], { counted: false, category: "outline" });
  assert.equal(cache.setRulesVersion(vPoolBA), true);
  assert.equal(cache.memory.has("c1"), true, "raw content must still survive pool-order change");
  assert.equal(cache.memory.has("o2"), false, "outline must invalidate on pool-order change");
});

test("solveRequestFiles forwards leaves independently of bindings and forwards all Format 3 fields", () => {
  const withoutBindings = solveRequestFiles({
    entry: "/lib/top.sp",
    files: { "/lib/top.sp": "* top\n.end\n" },
    include_std: true,
    leaves: ["nmos", "pmos"],
    registered_packages: [],
    base_dirs: ["/lib"],
    file_paths: { "/lib/top.sp": ["/lib/models"] },
    scope_paths: [{ scope: "/lib", paths: ["/lib/shared"] }],
    include_redirects: [{ from: "old.inc", to: "/lib/new.inc" }],
    package_redirects: [{ from: "pdk", to: "/lib/pdk.rnl" }],
    catalog: { entries: [{ name: "amp", file: "/lib/amp.sp" }] },
  }, { "top.sp": "* edited\n.end\n" });

  assert.deepEqual(withoutBindings.leaves, ["nmos", "pmos"]);
  assert.equal("bindings" in withoutBindings, false);
  assert.deepEqual(withoutBindings.registered_packages, []);
  assert.deepEqual(withoutBindings.base_dirs, ["/lib"]);
  assert.deepEqual(withoutBindings.file_paths, { "/lib/top.sp": ["/lib/models"] });
  assert.deepEqual(withoutBindings.scope_paths, [{ scope: "/lib", paths: ["/lib/shared"] }]);
  assert.deepEqual(withoutBindings.include_redirects, [{ from: "old.inc", to: "/lib/new.inc" }]);
  assert.deepEqual(withoutBindings.package_redirects, [{ from: "pdk", to: "/lib/pdk.rnl" }]);
  assert.deepEqual(withoutBindings.catalog, { entries: [{ name: "amp", file: "/lib/amp.sp" }] });
  assert.equal(withoutBindings.files["/lib/top.sp"], "* edited\n.end\n");

  const withBindingsOnly = solveRequestFiles({
    entry: "/lib/top.sp",
    files: { "/lib/top.sp": "* top\n.end\n" },
    include_std: true,
    bindings: [{ name: "amp", entry: "/lib/amp.sp", definition: "amp" }],
  });
  assert.deepEqual(withBindingsOnly.bindings, [{ name: "amp", entry: "/lib/amp.sp", definition: "amp" }]);
  assert.deepEqual(withBindingsOnly.leaves, []);
  assert.equal("registered_packages" in withBindingsOnly, false);
});

test("preloadEdges includes BFS files, primary bound target and symbol, never secondary bound_candidates", () => {
  const doc = {
    file: "top.sp",
    outline: {
      files: [
        { path: "top.sp", levels: [0] },
        { path: "sub.inc", levels: [1] },
      ],
      levels: [
        { file: 0, calls: [{ master: "sub", level: 1 }] },
        { file: 1, calls: [] },
      ],
    },
    children: [
      {
        master: "amp",
        bound: { entry: "/lib/amp_v2.sp", definition: "amp", symbol: "/lib/amp.rnl" },
        bound_candidates: [
          { entry: "/lib/amp_v2.sp", definition: "amp", symbol: "/lib/amp.rnl" },
          { entry: "/lib/amp_v1_secondary.sp", definition: "amp", symbol: "/lib/amp_v1.rnl" },
        ],
      },
    ],
  };

  assert.deepEqual(preloadFiles(doc), ["sub.inc"]);
  const edges = preloadEdges(doc);
  assert.deepEqual(
    edges.map((e) => [e.kind, e.path]),
    [
      ["file", "sub.inc"],
      ["bound", "/lib/amp_v2.sp"],
      ["symbol", "/lib/amp.rnl"],
    ],
  );
  assert.equal(edges.some((e) => e.path.includes("secondary") || e.path.includes("amp_v1")), false);
});

test("stale cached bytes for a URL fall back to a fresh fetch when a new integrity hash is requested (P1-5)", async () => {
  const cache = new ResultCache({ memoryLimit: 1024 * 1024 });
  const v1 = new TextEncoder().encode("* v1\nR1 a 0 1k\n.end\n");
  const v2 = new TextEncoder().encode("* v2\nR1 a 0 2k\n.end\n");
  const shaV1 = await sha256Hex(v1);
  const shaV2 = await sha256Hex(v2);

  let serverPayload = v1;
  let fetches = 0;
  const fetchRaw = async () => {
    fetches += 1;
    return { bytes: serverPayload, contentType: "text/plain", finalUrl: "https://example.org/lib/cell.sp" };
  };

  // First load caches v1 under shaV1.
  const first = await cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/cell.sp",
    integrity: { sha256: shaV1, size: v1.byteLength },
    trustOrigin: "remote",
    fetchRaw,
  });
  assert.deepEqual(first.bytes, v1);
  assert.equal(fetches, 1);

  // Server updates to v2; requesting the same URL with shaV2 must NOT fail on stale v1 bytes.
  serverPayload = v2;
  const refreshed = await cache.getOrFetchContent({
    physicalKey: "https://example.org/lib/cell.sp",
    integrity: { sha256: shaV2, size: v2.byteLength },
    trustOrigin: "remote",
    fetchRaw,
  });
  assert.deepEqual(refreshed.bytes, v2);
  assert.equal(refreshed.cached, false);
  assert.equal(fetches, 2);

  // If the server still does not match a bogus hash, it properly throws integrity-mismatch.
  await assert.rejects(
    cache.getOrFetchContent({
      physicalKey: "https://example.org/lib/cell.sp",
      integrity: { sha256: "f".repeat(64) },
      trustOrigin: "remote",
      fetchRaw,
    }),
    (err) => err?.kind === "integrity-mismatch",
  );
  assert.equal(fetches, 3);
});

test("effectiveRulesVersion maps camelCase and snake_case uniformly and isolates trust origins (P1-3)", async () => {
  const camel = await effectiveRulesVersion({
    trust: "remote",
    includeRedirects: { "/a.sp": { "x.inc": { kind: "direct", to: "/b.inc" } } },
    packageRedirects: { "": { pdk: { to: "/pdk.rnl" } } },
    baseDirs: { "/a.sp": "/dir" },
    filePaths: { "/a.sp": [{ path: "/inc" }] },
    scopePaths: [{ path: "/scope" }],
    registeredPackages: ["/pdk.rnl"],
    autoInclude: true,
    includeStd: false,
    ignoreCircuit: true,
    order: ["a", "b"],
  });
  const snake = await effectiveRulesVersion({
    remote: true,
    include_redirects: { "/a.sp": { "x.inc": { kind: "direct", to: "/b.inc" } } },
    package_redirects: { "": { pdk: { to: "/pdk.rnl" } } },
    base_dirs: { "/a.sp": "/dir" },
    file_paths: { "/a.sp": [{ path: "/inc" }] },
    scope_paths: [{ path: "/scope" }],
    registered_packages: ["/pdk.rnl"],
    auto_include: true,
    include_std: false,
    ignore_circuit: true,
    order: ["b", "a"],
  });
  const local = await effectiveRulesVersion({
    trust: "local",
    include_redirects: { "/a.sp": { "x.inc": { kind: "direct", to: "/b.inc" } } },
    package_redirects: { "": { pdk: { to: "/pdk.rnl" } } },
    base_dirs: { "/a.sp": "/dir" },
    file_paths: { "/a.sp": [{ path: "/inc" }] },
    scope_paths: [{ path: "/scope" }],
    registered_packages: ["/pdk.rnl"],
    auto_include: true,
    include_std: false,
    ignore_circuit: true,
  });
  assert.equal(camel, snake);
  assert.notEqual(camel, local);
});

test("applyBuildContextToRequest unifies logical namespace, preserves edits, and isolates remote builds (P1-2)", () => {
  const req = {
    entry: "/design/top.sp",
    files: { "/design/top.sp": "* orig\n", "/local/pool.sp": "* local\n" },
    pool: ["/local/pool.sp"],
    package_dirs: ["/local/pdk"],
    search_paths: ["/local/path"],
    library_prefix: "/<pool>",
    auto_include: false,
  };
  applyBuildContextToRequest(
    req,
    {
      files: { "/design/top.sp": "* ctx\n", "/design/sub.sp": "* sub\n" },
      pool: ["/design/sub.sp"],
      package_dirs: ["/design/pkgs"],
      catalog: { "/design/amp.sp": ["amp"] },
      auto_include: true,
      leaves: ["nch"],
    },
    { remote: true, editOverrides: { "/design/top.sp": "* user-edit\n" } },
  );
  assert.equal(req.library_prefix, "");
  assert.equal(req.files["/design/top.sp"], "* user-edit\n");
  assert.equal(req.files["/design/sub.sp"], "* sub\n");
  assert.deepEqual(req.pool, ["/design/sub.sp"]);
  assert.deepEqual(req.package_dirs, ["/design/pkgs"]);
  assert.deepEqual(req.search_paths, []);
  assert.equal(req.auto_include, true);
  assert.deepEqual(req.catalog, { "/design/amp.sp": ["amp"] });
  assert.deepEqual(req.leaves, ["nch"]);
});
