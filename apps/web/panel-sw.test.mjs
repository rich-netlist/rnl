import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import vm from "node:vm";

import { PANEL_CACHE_VERSION } from "../viewer-ui/panel-protocol.js";

const swSource = readFileSync(new URL("../viewer-ui/panel-sw.js", import.meta.url), "utf8");

function makeSwEnv(fetchImpl, { shouldFailPut = () => false, now = () => Date.now(), setTimeoutImpl = setTimeout, clearTimeoutImpl = clearTimeout } = {}) {
  const listeners = new Map();
  const cacheStores = new Map();
  const clientsMap = new Map();
  let skippedWaiting = false;
  let claimed = false;

  const openCache = (name) => {
    if (!cacheStores.has(name)) cacheStores.set(name, new Map());
    const map = cacheStores.get(name);
    return {
      async match(key) {
        const k = typeof key === "string" ? key : key.url;
        const found = map.get(k);
        return found ? found.clone() : undefined;
      },
      async put(key, response) {
        const k = typeof key === "string" ? key : key.url;
        if (shouldFailPut(k, name)) throw new Error("QuotaExceededError");
        map.set(k, response.clone());
      },
    };
  };

  const self = {
    location: new URL("http://127.0.0.1:4321/panel-sw.js"),
    registration: { scope: "http://127.0.0.1:4321/" },
    addEventListener(type, fn) {
      if (!listeners.has(type)) listeners.set(type, []);
      listeners.get(type).push(fn);
    },
    skipWaiting() { skippedWaiting = true; return Promise.resolve(); },
    clients: {
      claim() { claimed = true; return Promise.resolve(); },
      async get(id) { return clientsMap.get(id) ?? undefined; },
    },
  };

  const caches = {
    async open(name) { return openCache(name); },
    async keys() { return [...cacheStores.keys()]; },
    async delete(name) { return cacheStores.delete(name); },
  };

  const context = vm.createContext({
    self,
    caches,
    fetch: fetchImpl,
    URL,
    Request,
    Response,
    Headers,
    Map,
    Set,
    Promise,
    Array,
    Object,
    Date: { now },
    AbortController,
    setTimeout: setTimeoutImpl,
    clearTimeout: clearTimeoutImpl,
  });
  vm.runInContext(swSource, context, { filename: "panel-sw.js" });

  async function dispatchFetch({ url, method = "GET", mode = "cors", clientId = "" }) {
    const request = { url, method, mode };
    let responded = false;
    let responsePromise = null;
    const waited = [];
    const event = {
      request,
      clientId,
      respondWith(p) { responded = true; responsePromise = Promise.resolve(p); },
      waitUntil(p) { waited.push(Promise.resolve(p)); },
    };
    for (const fn of listeners.get("fetch") || []) fn(event);
    const response = responded ? await responsePromise : null;
    await Promise.all(waited);
    return { responded, response };
  }

  async function dispatchWarm(urls, requiredUrls) {
    let reply = null;
    const waited = [];
    const port = { postMessage(msg) { reply = structuredClone(msg); } };
    const event = {
      data: requiredUrls === undefined ? { type: "warm", urls } : { type: "warm", urls, requiredUrls },
      ports: [port],
      waitUntil(p) { waited.push(Promise.resolve(p)); },
    };
    for (const fn of listeners.get("message") || []) fn(event);
    await Promise.all(waited);
    return reply;
  }

  async function dispatchLifecycle(type) {
    const waited = [];
    const event = { waitUntil(p) { waited.push(Promise.resolve(p)); } };
    for (const fn of listeners.get(type) || []) fn(event);
    await Promise.all(waited);
  }

  return {
    cacheStores,
    clientsMap,
    dispatchFetch,
    dispatchWarm,
    dispatchLifecycle,
    get skippedWaiting() { return skippedWaiting; },
    get claimed() { return claimed; },
  };
}

test("panel-sw.js ignores non-panel navigations and dynamic routes, and passes non-panel window subresources straight through", async () => {
  let online = true;
  const fetches = [];
  const env = makeSwEnv(async (input, init) => {
    const url = typeof input === "string" ? input : input.url;
    fetches.push({ url, cache: init?.cache ?? null });
    if (!online) throw new TypeError("ECONNREFUSED");
    return new Response(`net:${url}`, { status: 200 });
  });

  env.clientsMap.set("local-win", { id: "local-win", type: "window", url: "http://127.0.0.1:4321/?shell=local" });
  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });

  // Non-panel navigations are NOT intercepted at all.
  assert.equal((await env.dispatchFetch({ url: "http://127.0.0.1:4321/", mode: "navigate" })).responded, false);
  assert.equal((await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=local", mode: "navigate" })).responded, false);
  assert.equal((await env.dispatchFetch({ url: "http://127.0.0.1:4321/index.html?shell=local", mode: "navigate" })).responded, false);

  // Dynamic endpoints are never intercepted.
  for (const path of ["/panel/job", "/panel/result", "/api/state", "/f/top.sp", "/rnl-solver", "/__start?t=1"]) {
    assert.equal((await env.dispatchFetch({ url: `http://127.0.0.1:4321${path}` })).responded, false, path);
  }

  // Prime cache via panel window.
  const p1 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(p1.responded, true);
  assert.equal(await p1.response.text(), "net:http://127.0.0.1:4321/main.js");
  assert.equal(fetches.at(-1).cache, "no-cache");

  // Non-panel window passes straight through (no cache fallback even when offline, and no cache write).
  online = false;
  await assert.rejects(
    () => env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "local-win" }),
    /ECONNREFUSED/,
  );
  // Panel window still falls back to cached main.js while offline.
  const pOffline = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(pOffline.response.status, 200);
  assert.equal(await pOffline.response.text(), "net:http://127.0.0.1:4321/main.js");
});

test("panel-sw.js uses network-first with refresh online and cache fallback offline/5xx for panel & worker requests", async () => {
  let version = "v1";
  let mode = "ok"; // "ok" | "offline" | "500" | "404"
  const env = makeSwEnv(async (input) => {
    const url = typeof input === "string" ? input : input.url;
    if (mode === "offline") throw new TypeError("ECONNREFUSED");
    if (mode === "500") return new Response("boom", { status: 500 });
    if (mode === "404") return new Response("missing", { status: 404 });
    return new Response(`${version}:${new URL(url).pathname}`, { status: 200 });
  });

  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });
  env.clientsMap.set("wasm-worker", { id: "wasm-worker", type: "worker", url: "http://127.0.0.1:4321/core/worker.js" });

  // Online navigation fetches v1 index.html and caches it.
  const nav1 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(nav1.responded, true);
  assert.equal(await nav1.response.text(), "v1:/index.html");

  // Server upgrades to v2 -> network-first immediately returns v2 and updates cache.
  version = "v2";
  const nav2 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(await nav2.response.text(), "v2:/index.html");

  // Worker fetches wasm online (v2) then falls back offline.
  const w1 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/core/rnl_runtime_wasm.wasm", clientId: "wasm-worker" });
  assert.equal(await w1.response.text(), "v2:/core/rnl_runtime_wasm.wasm");

  // Offline: both panel navigation and worker fall back to v2 cached copy.
  mode = "offline";
  const navOff = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(navOff.response.status, 200);
  assert.equal(await navOff.response.text(), "v2:/index.html");
  const wOff = await env.dispatchFetch({ url: "http://127.0.0.1:4321/core/rnl_runtime_wasm.wasm", clientId: "wasm-worker" });
  assert.equal(wOff.response.status, 200);
  assert.equal(await wOff.response.text(), "v2:/core/rnl_runtime_wasm.wasm");

  // 5xx falls back to cache; uncached offline returns 503.
  mode = "500";
  const nav500 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(nav500.response.status, 200);
  assert.equal(await nav500.response.text(), "v2:/index.html");

  mode = "offline";
  const uncached = await env.dispatchFetch({ url: "http://127.0.0.1:4321/never-cached.js", clientId: "panel-win" });
  assert.equal(uncached.response.status, 503);
});

test("panel-sw.js warmUrls revalidates with no-cache, keeps cache on network error, and reports missing CORE_PRECACHE", async () => {
  let clock = 1000;
  let version = "v1";
  let behavior = () => new Response(`${version}`, { status: 200 });
  const cacheModes = [];
  const env = makeSwEnv(async (input, init) => {
    const url = typeof input === "string" ? input : input.url;
    cacheModes.push(init?.cache ?? null);
    return behavior(new URL(url).pathname);
  }, { now: () => clock });

  // Initial warm with optional fonts/fonts.css returning 404 still succeeds because all core assets are cached.
  behavior = (pathname) => pathname === "/fonts/fonts.css"
    ? new Response("no font", { status: 404 })
    : new Response(`${version}:${pathname}`, { status: 200 });
  const r1 = await env.dispatchWarm(["fonts/fonts.css"]);
  assert.deepEqual(r1, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.ok(cacheModes.every((m) => m === "no-cache"));

  // Server updates to v2: warmUrls MUST NOT skip already-cached entries; it refreshes them to v2.
  version = "v2";
  const r2 = await env.dispatchWarm([]);
  assert.deepEqual(r2, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  const cache = env.cacheStores.get(PANEL_CACHE_VERSION);
  assert.equal(await cache.get("http://127.0.0.1:4321/main.js").clone().text(), "v2:/main.js");

  // Network error on warm keeps existing cached v2 entries, engages cooldown, and stays ok.
  behavior = () => { throw new TypeError("ECONNREFUSED"); };
  const rOff = await env.dispatchWarm([]);
  assert.deepEqual(rOff, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.equal(await cache.get("http://127.0.0.1:4321/main.js").clone().text(), "v2:/main.js");

  // Advance past the offline cooldown so the next warm probes again.
  clock += 6000;

  // HTTP 500 on a required core asset fails warm and does NOT overwrite the cached copy.
  behavior = (pathname) => pathname === "/core/core.js"
    ? new Response("err", { status: 500 })
    : new Response(`v3:${pathname}`, { status: 200 });
  const r500 = await env.dispatchWarm([]);
  assert.equal(r500.ok, false);
  assert.equal(r500.cache, PANEL_CACHE_VERSION);
  assert.deepEqual(r500.failed, ["core/core.js"]);
  assert.equal(await cache.get("http://127.0.0.1:4321/core/core.js").clone().text(), "v2:/core/core.js");

  // Network error on a cold cache (missing required core asset) reports ok: false with that asset.
  const coldEnv = makeSwEnv(async (input) => {
    const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
    if (pathname === "/core/rnl_runtime_wasm.wasm") throw new TypeError("ECONNREFUSED");
    return new Response(`ok:${pathname}`, { status: 200 });
  });
  const rCold = await coldEnv.dispatchWarm([]);
  assert.deepEqual(rCold, { ok: false, failed: ["core/rnl_runtime_wasm.wasm"], cache: PANEL_CACHE_VERSION });

  // Activate prunes stale rnl-panel-v1/v2 caches while preserving rnl-panel-v3 and unrelated caches.
  assert.equal(PANEL_CACHE_VERSION, "rnl-panel-v3");
  env.cacheStores.set("rnl-panel-v1", new Map());
  env.cacheStores.set("rnl-panel-v2", new Map());
  env.cacheStores.set("other-app-v1", new Map());
  await env.dispatchLifecycle("activate");
  assert.equal(env.claimed, true);
  assert.equal(env.cacheStores.has("rnl-panel-v1"), false);
  assert.equal(env.cacheStores.has("rnl-panel-v2"), false);
  assert.equal(env.cacheStores.has("rnl-panel-v3"), true);
  assert.equal(env.cacheStores.has("other-app-v1"), true);
});

test("panel-sw.js separates cache.put failures from fetch failures in networkFirst and warmUrls", async () => {
  let version = "v1";
  let failPutFor = () => false;
  const env = makeSwEnv(
    async (input) => {
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      return new Response(`${version}:${pathname}`, { status: 200 });
    },
    { shouldFailPut: (k) => failPutFor(k) },
  );
  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });

  // Seed v1 cache.
  assert.deepEqual(await env.dispatchWarm([]), { ok: true, failed: [], cache: PANEL_CACHE_VERSION });

  // Server serves v2, but cache.put throws QuotaExceededError for main.js and core/core.js.
  version = "v2";
  failPutFor = (k) => k.endsWith("/main.js") || k.endsWith("/core/core.js");

  // networkFirst MUST still return the fresh 200 v2 network response (not stale v1 or 503).
  const res = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(res.response.status, 200);
  assert.equal(await res.response.text(), "v2:/main.js");

  // warmUrls MUST report ok: false for required core assets whose cache.put threw, even though v1 exists.
  const warmRes = await env.dispatchWarm([]);
  assert.equal(warmRes.ok, false);
  assert.equal(warmRes.cache, PANEL_CACHE_VERSION);
  assert.deepEqual(warmRes.failed.sort(), ["core/core.js", "main.js"]);

  // cache.put failure on an optional non-core asset still reports ok: true.
  failPutFor = (k) => k.endsWith("/fonts/fonts.css");
  const optRes = await env.dispatchWarm(["fonts/fonts.css"]);
  assert.deepEqual(optRes, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
});

test("panel-sw.js serves cached subresources immediately during offline cooldown while probing on navigate and warm", async () => {
  let clock = 1000;
  let mode = "v1"; // "v1" | "v2" | "offline" | "500"
  const calls = [];
  const env = makeSwEnv(
    async (input) => {
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      calls.push(pathname);
      if (mode === "offline") throw new TypeError("ECONNREFUSED");
      if (mode === "500") return new Response("boom", { status: 500 });
      return new Response(`${mode}:${pathname}`, { status: 200 });
    },
    { now: () => clock },
  );
  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });

  await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  calls.length = 0;

  // Offline navigation probes network once and activates cooldown; cached subresource avoids another fetch.
  mode = "offline";
  const navOff = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(await navOff.response.text(), "v1:/index.html");
  assert.deepEqual(calls, ["/index.html"]);

  const subOff = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await subOff.response.text(), "v1:/main.js");
  assert.deepEqual(calls, ["/index.html"]);

  // Uncached asset still probes network during cooldown.
  const miss = await env.dispatchFetch({ url: "http://127.0.0.1:4321/missing.js", clientId: "panel-win" });
  assert.equal(miss.response.status, 503);
  assert.deepEqual(calls, ["/index.html", "/missing.js"]);

  // Next navigation probes immediately even within cooldown and clears it on success.
  mode = "v2";
  clock += 100;
  calls.length = 0;
  const navBack = await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  assert.equal(await navBack.response.text(), "v2:/index.html");
  const subBack = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await subBack.response.text(), "v2:/main.js");
  assert.deepEqual(calls, ["/index.html", "/main.js"]);

  // HTTP 500 does not engage the offline cooldown.
  mode = "500";
  calls.length = 0;
  const sub500 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await sub500.response.text(), "v2:/main.js");
  const sub500b = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await sub500b.response.text(), "v2:/main.js");
  assert.deepEqual(calls, ["/main.js", "/main.js"]);

  // Once cooldown expires, subresources probe again without requiring a navigation.
  mode = "offline";
  await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  mode = "v1";
  clock += 6000;
  calls.length = 0;
  const afterExpiry = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await afterExpiry.response.text(), "v1:/main.js");
  assert.deepEqual(calls, ["/main.js"]);
});

test("panel-sw.js aborts a hanging fetch and falls back to cache only when a cached copy exists", async () => {
  let clock = 1000;
  let hang = false;
  let aborted = false;
  let timers = [];
  const env = makeSwEnv(
    async (input, init) => {
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      if (!hang) return new Response(`ok:${pathname}`, { status: 200 });
      init?.signal?.addEventListener("abort", () => { aborted = true; });
      return new Promise(() => {});
    },
    {
      now: () => clock,
      setTimeoutImpl: (fn, ms) => {
        const id = timers.length + 1;
        timers.push({ id, fn, ms, cleared: false });
        return id;
      },
      clearTimeoutImpl: (id) => {
        const t = timers.find((x) => x.id === id);
        if (t) t.cleared = true;
      },
    },
  );
  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });

  await env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  timers = [];

  hang = true;
  const pending = env.dispatchFetch({ url: "http://127.0.0.1:4321/?shell=panel#k=abc", mode: "navigate" });
  await new Promise((r) => setImmediate(r));
  assert.equal(timers.length, 1);
  assert.equal(timers[0].cleared, false);
  timers[0].fn();
  const res = await pending;
  assert.equal(aborted, true);
  assert.equal(res.response.status, 200);
  assert.equal(await res.response.text(), "ok:/index.html");

  // Uncached fetch installs no timeout timer so slow first loads are never prematurely aborted.
  timers = [];
  const uncachedPending = env.dispatchFetch({ url: "http://127.0.0.1:4321/first-load.js", clientId: "panel-win" });
  await new Promise((r) => setImmediate(r));
  assert.equal(timers.length, 0);
  void uncachedPending;
});

test("panel-sw.js covers cached response body reads with the 2s timeout, handles body interruption, and survives cache.put errors", async () => {
  let clock = 1000;
  let mode = "seed"; // "seed" | "hang-body" | "drop-body" | "v2" | "500"
  let failPut = false;
  let abortedCount = 0;
  let fetchCount = 0;
  let timers = [];
  const env = makeSwEnv(
    async (input, init) => {
      fetchCount += 1;
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      init?.signal?.addEventListener("abort", () => { abortedCount += 1; });
      if (mode === "seed") return new Response(`v1:${pathname}`, { status: 200, headers: { "Content-Type": "text/javascript" } });
      if (mode === "hang-body") {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          headers: new Headers({ "Content-Type": "text/javascript" }),
          arrayBuffer: () => new Promise(() => {}),
        };
      }
      if (mode === "drop-body") {
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          headers: new Headers({ "Content-Type": "text/javascript" }),
          arrayBuffer: () => Promise.reject(new TypeError("premature close")),
        };
      }
      if (mode === "500") return new Response("boom", { status: 500 });
      return new Response(`v2:${pathname}`, { status: 200, headers: { "Content-Type": "text/javascript" } });
    },
    {
      shouldFailPut: () => failPut,
      now: () => clock,
      setTimeoutImpl: (fn, ms) => {
        const id = timers.length + 1;
        timers.push({ id, fn, ms, cleared: false });
        return id;
      },
      clearTimeoutImpl: (id) => {
        const t = timers.find((x) => x.id === id);
        if (t) t.cleared = true;
      },
    },
  );
  env.clientsMap.set("panel-win", { id: "panel-win", type: "window", url: "http://127.0.0.1:4321/?shell=panel#k=abc" });

  // Seed cache.
  const seeded = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await seeded.response.text(), "v1:/main.js");

  // 1. 200 headers arrive, then body hangs -> timer stays active, firing it aborts and falls back to v1 + engages cooldown.
  mode = "hang-body";
  timers = [];
  abortedCount = 0;
  const hangReq = env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  await new Promise((r) => setImmediate(r));
  await new Promise((r) => setImmediate(r));
  assert.equal(timers.length, 1);
  assert.equal(timers[0].cleared, false);
  timers[0].fn();
  const hangRes = await hangReq;
  assert.equal(abortedCount, 1);
  assert.equal(hangRes.response.status, 200);
  assert.equal(await hangRes.response.text(), "v1:/main.js");

  // Cooldown is active right after stalled body.
  const callsBeforeCooldown = fetchCount;
  const coolRes = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(await coolRes.response.text(), "v1:/main.js");
  assert.equal(fetchCount, callsBeforeCooldown);

  // 2. 200 headers arrive, then body stream fails -> clears timer and falls back to v1.
  clock += 6000;
  mode = "drop-body";
  timers = [];
  const dropRes = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(timers.length, 1);
  assert.equal(timers[0].cleared, true);
  assert.equal(dropRes.response.status, 200);
  assert.equal(await dropRes.response.text(), "v1:/main.js");

  // 3. 500 with cached copy -> aborts request, clears timer, returns v1 without cooldown.
  clock += 6000;
  mode = "500";
  timers = [];
  abortedCount = 0;
  const err500 = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(abortedCount, 1);
  assert.equal(timers[0].cleared, true);
  assert.equal(await err500.response.text(), "v1:/main.js");

  // 4. Complete 200 body + cache.put throws -> returns complete v2 response and preserves v1 in cache.
  mode = "v2";
  failPut = true;
  timers = [];
  const putFailRes = await env.dispatchFetch({ url: "http://127.0.0.1:4321/main.js", clientId: "panel-win" });
  assert.equal(timers[0].cleared, true);
  assert.equal(putFailRes.response.status, 200);
  assert.equal(await putFailRes.response.text(), "v2:/main.js");
  assert.equal(putFailRes.response.headers.get("content-type"), "text/javascript");
});

test("panel-sw.js warmUrls fails ready check when a required modulepreload URL cannot be cached", async () => {
  let failPutPath = null;
  let status404Path = null;
  const env = makeSwEnv(
    async (input) => {
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      if (pathname === status404Path) return new Response("missing", { status: 404 });
      return new Response(`ok:${pathname}`, { status: 200 });
    },
    { shouldFailPut: (k) => Boolean(failPutPath && k.endsWith(failPutPath)) },
  );

  // Required modulepreload cache.put failure -> ok: false.
  failPutPath = "/state.js";
  const r1 = await env.dispatchWarm(
    ["http://127.0.0.1:4321/state.js", "http://127.0.0.1:4321/fonts/fonts.css"],
    ["http://127.0.0.1:4321/state.js"],
  );
  assert.equal(r1.ok, false);
  assert.deepEqual(r1.failed, ["state.js"]);
  assert.equal(r1.cache, PANEL_CACHE_VERSION);

  // Required modulepreload 404 -> ok: false.
  failPutPath = null;
  status404Path = "/dialog.js";
  const r2 = await env.dispatchWarm(["http://127.0.0.1:4321/dialog.js"], ["http://127.0.0.1:4321/dialog.js"]);
  assert.equal(r2.ok, false);
  assert.deepEqual(r2.failed, ["dialog.js"]);

  // Required module succeeds while optional font 404s -> ok: true.
  status404Path = "/fonts/fonts.css";
  const r3 = await env.dispatchWarm(
    ["http://127.0.0.1:4321/state.js", "http://127.0.0.1:4321/fonts/fonts.css"],
    ["http://127.0.0.1:4321/state.js"],
  );
  assert.deepEqual(r3, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
});

test("panel-sw.js warmUrls caps concurrency at 4, skips cached and uncached entries during offline cooldown, and enforces header/body timeouts", async () => {
  let clock = 1000;
  let inFlight = 0;
  let maxInFlight = 0;
  const fetches = [];
  const resolvers = [];
  let mode = "gate"; // "gate" | "offline" | "hang" | "hang-body"
  let timers = [];
  let aborted = 0;
  const env = makeSwEnv(
    async (input, init) => {
      const pathname = new URL(typeof input === "string" ? input : input.url).pathname;
      fetches.push(pathname);
      if (mode === "offline") throw new TypeError("ECONNREFUSED");
      if (mode === "hang") {
        init?.signal?.addEventListener("abort", () => { aborted += 1; });
        return new Promise(() => {});
      }
      if (mode === "hang-body") {
        init?.signal?.addEventListener("abort", () => { aborted += 1; });
        return {
          ok: true,
          status: 200,
          statusText: "OK",
          headers: new Headers({ "Content-Type": "text/javascript" }),
          arrayBuffer: () => new Promise(() => {}),
        };
      }
      inFlight += 1;
      maxInFlight = Math.max(maxInFlight, inFlight);
      await new Promise((resolve) => resolvers.push(resolve));
      inFlight -= 1;
      return new Response(`ok:${pathname}`, { status: 200 });
    },
    {
      now: () => clock,
      setTimeoutImpl: (fn, ms) => {
        const id = timers.length + 1;
        timers.push({ id, fn, ms, cleared: false });
        return id;
      },
      clearTimeoutImpl: (id) => {
        const t = timers.find((x) => x.id === id);
        if (t) t.cleared = true;
      },
    },
  );

  // Concurrency stays <= 4 across many URLs and all timers are cleared on success.
  const extras = Array.from({ length: 12 }, (_, i) => `extra-${i}.js`);
  const warmPromise = env.dispatchWarm(extras);
  for (let tick = 0; tick < 100; tick++) {
    await new Promise((r) => setImmediate(r));
    while (resolvers.length) resolvers.shift()();
    if (fetches.length >= 26 && inFlight === 0) break;
  }
  const r1 = await warmPromise;
  assert.deepEqual(r1, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.ok(maxInFlight >= 2 && maxInFlight <= 4, `expected 2..4 in flight, got ${maxInFlight}`);
  assert.ok(timers.length > 0 && timers.every((t) => t.cleared && t.ms === 4000));

  // Offline warm fails on at most the initial 4 in-flight workers, engages cooldown, and skips remaining cached URLs.
  mode = "offline";
  fetches.length = 0;
  timers = [];
  const rOff = await env.dispatchWarm(extras);
  assert.deepEqual(rOff, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.ok(fetches.length >= 1 && fetches.length <= 4, `expected <=4 probes, got ${fetches.length}`);
  assert.ok(timers.every((t) => t.cleared && t.ms === 2000));

  // A second warm inside the cooldown makes zero fetches for both cached and uncached URLs.
  fetches.length = 0;
  const rCool = await env.dispatchWarm(extras);
  assert.deepEqual(rCool, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.deepEqual(fetches, []);
  const rMiss = await env.dispatchWarm(["brand-new.js"], ["brand-new.js"]);
  assert.deepEqual(rMiss, { ok: false, failed: ["brand-new.js"], cache: PANEL_CACHE_VERSION });
  assert.deepEqual(fetches, []);
  const rMissOpt = await env.dispatchWarm(["opt-new.js"]);
  assert.deepEqual(rMissOpt, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.deepEqual(fetches, []);

  // Hanging fetch headers after cooldown abort on the 2000ms timer, set cooldown, and preserve cached entries.
  clock += 6000;
  mode = "hang";
  fetches.length = 0;
  timers = [];
  aborted = 0;
  const hangPromise = env.dispatchWarm([]);
  for (let i = 0; i < 10; i++) await new Promise((r) => setImmediate(r));
  assert.equal(timers.length, 4);
  assert.ok(timers.every((t) => t.ms === 2000 && !t.cleared));
  for (const t of timers) t.fn();
  const rHang = await hangPromise;
  assert.deepEqual(rHang, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.equal(aborted, 4);
  assert.equal(fetches.length, 4);
  assert.ok(timers.every((t) => t.cleared));

  // Hanging response body after 200 headers stays under the timeout, aborts, engages cooldown, and keeps cached entries.
  clock += 6000;
  mode = "hang-body";
  fetches.length = 0;
  timers = [];
  aborted = 0;
  const bodyHangPromise = env.dispatchWarm([]);
  for (let i = 0; i < 10; i++) await new Promise((r) => setImmediate(r));
  assert.equal(timers.length, 4);
  assert.ok(timers.every((t) => t.ms === 2000 && !t.cleared));
  for (const t of timers) t.fn();
  const rBodyHang = await bodyHangPromise;
  assert.deepEqual(rBodyHang, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.equal(aborted, 4);
  assert.equal(fetches.length, 4);
  assert.ok(timers.every((t) => t.cleared));
  fetches.length = 0;
  assert.deepEqual(await env.dispatchWarm(["after-body-hang.js"], ["after-body-hang.js"]), {
    ok: false,
    failed: ["after-body-hang.js"],
    cache: PANEL_CACHE_VERSION,
  });
  assert.deepEqual(fetches, []);
  const cache = env.cacheStores.get(PANEL_CACHE_VERSION);
  assert.equal(await cache.get("http://127.0.0.1:4321/main.js").clone().text(), "ok:/main.js");
});
