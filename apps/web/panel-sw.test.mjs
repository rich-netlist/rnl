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

  async function dispatchWarm(urls) {
    let reply = null;
    const waited = [];
    const port = { postMessage(msg) { reply = structuredClone(msg); } };
    const event = {
      data: { type: "warm", urls },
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
  let version = "v1";
  let behavior = () => new Response(`${version}`, { status: 200 });
  const cacheModes = [];
  const env = makeSwEnv(async (input, init) => {
    const url = typeof input === "string" ? input : input.url;
    cacheModes.push(init?.cache ?? null);
    return behavior(new URL(url).pathname);
  });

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

  // Network error on warm keeps existing cached v2 entries and stays ok.
  behavior = () => { throw new TypeError("ECONNREFUSED"); };
  const rOff = await env.dispatchWarm([]);
  assert.deepEqual(rOff, { ok: true, failed: [], cache: PANEL_CACHE_VERSION });
  assert.equal(await cache.get("http://127.0.0.1:4321/main.js").clone().text(), "v2:/main.js");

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

  // Activate prunes stale rnl-panel-v1 cache while preserving rnl-panel-v2 and unrelated caches.
  env.cacheStores.set("rnl-panel-v1", new Map());
  env.cacheStores.set("other-app-v1", new Map());
  await env.dispatchLifecycle("activate");
  assert.equal(env.claimed, true);
  assert.equal(env.cacheStores.has("rnl-panel-v1"), false);
  assert.equal(env.cacheStores.has("rnl-panel-v2"), true);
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
