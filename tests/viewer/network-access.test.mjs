import assert from "node:assert/strict";
import test from "node:test";

import {
  NetworkFetchError,
  decodeBase64,
  formatNetworkErrorCode,
  formatNetworkFailureParagraphs,
  isNetworkAllowed,
  isNetworkSessionGranted,
  isRemoteSource,
  networkAccessEnabled,
  networkFetch,
  originOf,
  resetNetworkSessionGrant,
  setNetworkAccess,
} from "../../apps/viewer-ui/network.js";

function toBase64(bytes) {
  return Buffer.from(bytes).toString("base64");
}

test("decodeBase64 decodes ASCII, UTF-8, empty and raw binary bytes cleanly", () => {
  assert.deepEqual([...decodeBase64("")], []);
  assert.equal(new TextDecoder().decode(decodeBase64(toBase64(Buffer.from("RNL 电路 0.7")))), "RNL 电路 0.7");
  assert.deepEqual([...decodeBase64(toBase64(Uint8Array.from([0x00, 0x7f, 0x80, 0xff])))], [0x00, 0x7f, 0x80, 0xff]);
});

test("originOf accepts only http/https origins", () => {
  assert.equal(originOf("https://api.github.com/repos/rich-netlist/rnl/releases"), "https://api.github.com");
  assert.equal(originOf("http://127.0.0.1:8080/a.sp"), "http://127.0.0.1:8080");
  assert.equal(originOf("file:///etc/passwd"), null);
  assert.equal(originOf("not-a-url"), null);
});

test("network-access defaults to false and session grant stays strictly in memory", async () => {
  resetNetworkSessionGrant();
  assert.equal(networkAccessEnabled(), false);
  assert.equal(isNetworkSessionGranted(), false);
  assert.equal(isNetworkAllowed(), false);

  let hostSession = false;
  let hostAlways = false;
  const grants = [];
  const fetches = [];
  const hostShell = {
    platform: "desktop",
    async networkFetch(req) {
      fetches.push(req);
      if (!hostSession && !hostAlways) {
        return { ok: false, kind: "network-denied", message: "Network access is turned off.", origin: originOf(req.url) };
      }
      return {
        ok: true,
        bytes: toBase64(Buffer.from("hello from host")),
        contentType: "text/plain",
        finalUrl: req.url,
      };
    },
    async networkGrant(req) {
      grants.push(req);
      if (req.scope === "session") hostSession = true;
      if (req.scope === "always") hostAlways = true;
      return { ok: true };
    },
  };

  // 1. Stay offline: no grant, no retry, throws offline with stayedOffline=true.
  const prompted = [];
  await assert.rejects(
    networkFetch({
      url: "https://example.org/manifest.json",
      purpose: "manifest",
      foreground: true,
      targetShell: hostShell,
      prompt: async (origin) => { prompted.push(origin); return "offline"; },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "offline" && err.stayedOffline === true,
  );
  assert.deepEqual(prompted, ["https://example.org"]);
  assert.deepEqual(grants, []);
  assert.equal(fetches.length, 1);
  assert.equal(isNetworkAllowed(), false);

  // 2. Background preload (foreground: false): NEVER opens consent dialog.
  await assert.rejects(
    networkFetch({
      url: "https://example.org/sub.sp",
      purpose: "file",
      foreground: false,
      targetShell: hostShell,
      prompt: async () => { throw new Error("background preload must never prompt"); },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "network-denied",
  );
  assert.equal(prompted.length, 1);

  // 3. Allow for this session: grants session, retries once, decodes base64, does NOT persist.
  const res = await networkFetch({
    url: "https://example.org/manifest.json",
    purpose: "manifest",
    foreground: true,
    targetShell: hostShell,
    prompt: async (origin) => { prompted.push(origin); return "session"; },
  });
  assert.equal(res.ok, true);
  assert.equal(new TextDecoder().decode(res.bytes), "hello from host");
  assert.deepEqual(grants, [{ scope: "session" }]);
  assert.equal(isNetworkSessionGranted(), true);
  assert.equal(networkAccessEnabled(), false);

  // Turning network-access off clears the session grant as well.
  await setNetworkAccess(false, { persist: false });
  assert.equal(isNetworkSessionGranted(), false);
  assert.equal(isNetworkAllowed(), false);
});

test("host without capabilities.network degrades cleanly to offline without prompting or browser fetch", async () => {
  resetNetworkSessionGrant();
  let browserFetched = false;
  let prompted = false;
  const offlineShell = { platform: "desktop", networkOffline: true };

  await assert.rejects(
    networkFetch({
      url: "https://api.github.com/repos/rich-netlist/rnl/releases",
      purpose: "update",
      foreground: true,
      targetShell: offlineShell,
      prompt: async () => { prompted = true; return "session"; },
      fetcher: async () => { browserFetched = true; throw new Error("must not call browser fetch"); },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "offline" && !err.stayedOffline,
  );
  assert.equal(prompted, false);
  assert.equal(browserFetched, false);
});

test("unsupported fetch purpose is rejected immediately before host IPC or consent prompt", async () => {
  let called = false;
  await assert.rejects(
    networkFetch({
      url: "https://example.org/anything",
      purpose: "arbitrary-proxy",
      foreground: true,
      targetShell: {
        platform: "desktop",
        networkFetch: async () => { called = true; return { ok: true, bytes: "" }; },
      },
      prompt: async () => { called = true; return "session"; },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "network-denied",
  );
  assert.equal(called, false);
});

test("malformed host networkFetch/networkGrant responses fail explicitly instead of silently succeeding (P1-7)", async () => {
  resetNetworkSessionGrant();
  await assert.rejects(
    networkFetch({
      url: "https://example.org/a.sp",
      purpose: "file",
      foreground: true,
      targetShell: { platform: "desktop", networkFetch: async () => ({ ok: true }) },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "fetch-failed",
  );

  await assert.rejects(
    networkFetch({
      url: "https://example.org/a.sp",
      purpose: "file",
      foreground: true,
      targetShell: { platform: "desktop", networkFetch: async () => ({ ok: true, bytes: "!!!not-base64!!!", finalUrl: "https://example.org/a.sp" }) },
    }),
    (err) => err instanceof NetworkFetchError && err.kind === "fetch-failed",
  );

  // P2-1 / P2-2: invalid networkGrant responses ({}, null, undefined) must fail without retrying fetch
  // and must leave session grant off; networkFetch must provide a non-empty finalUrl.
  for (const badGrant of [{}, null, undefined]) {
    resetNetworkSessionGrant();
    let fetchCalls = 0;
    await assert.rejects(
      networkFetch({
        url: "https://example.org/a.sp",
        purpose: "file",
        foreground: true,
        targetShell: {
          platform: "desktop",
          networkFetch: async () => {
            fetchCalls += 1;
            return { ok: false, kind: "network-denied", origin: "https://example.org", message: "off" };
          },
          networkGrant: async () => badGrant,
        },
        prompt: async () => "session",
      }),
      (err) => err instanceof NetworkFetchError && err.kind === "network-denied",
    );
    assert.equal(fetchCalls, 1, "invalid grant must not retry networkFetch");
    assert.equal(isNetworkSessionGranted(), false, "invalid grant must keep session grant disabled");
  }

  for (const badFinalUrl of [undefined, null, "", "   "]) {
    await assert.rejects(
      networkFetch({
        url: "https://example.org/a.sp",
        purpose: "file",
        foreground: true,
        targetShell: {
          platform: "desktop",
          networkFetch: async () => ({ ok: true, bytes: toBase64(Buffer.from("ok")), finalUrl: badFinalUrl }),
        },
      }),
      (err) => err instanceof NetworkFetchError && err.kind === "fetch-failed",
    );
  }
});

test("isRemoteSource identifies remote trust sources and nested view entrySource cleanly", () => {
  assert.equal(isRemoteSource({ path: "/local/a.sp" }, { platform: "desktop" }), false);
  assert.equal(isRemoteSource({ path: "/remote/a.sp", remote: true }, { platform: "desktop" }), true);
  assert.equal(isRemoteSource({ path: "/remote/a.sp", trust: "remote" }, { platform: "web" }), true);
  assert.equal(isRemoteSource({ url: "https://example.org/a.sp" }, { platform: "desktop" }), true);
  assert.equal(isRemoteSource({ view: "sub.inc", entrySource: { path: "/remote/a.sp", remote: true } }, { platform: "desktop" }), true);
});

test("NetworkFetchError preserves host HTTP status and formats error code, URL, and reason", async () => {
  resetNetworkSessionGrant();
  await assert.rejects(
    networkFetch({
      url: "https://bad.example.test/remote_bias.inc",
      purpose: "file",
      foreground: true,
      targetShell: {
        platform: "desktop",
        networkFetch: async () => ({
          ok: false,
          kind: "fetch-failed",
          status: 502,
          message: "remote server returned HTTP 502",
        }),
      },
    }),
    (err) => {
      assert.ok(err instanceof NetworkFetchError);
      assert.equal(err.kind, "fetch-failed");
      assert.equal(err.status, 502);
      assert.equal(err.url, "https://bad.example.test/remote_bias.inc");
      assert.equal(formatNetworkErrorCode(err), "HTTP 502 (fetch-failed)");
      const lines = formatNetworkFailureParagraphs(err, { label: "remote_bias.inc" }).map(String);
      assert.deepEqual(lines, [
        "Could not load remote_bias.inc.",
        "URL: https://bad.example.test/remote_bias.inc",
        "Error: HTTP 502 (fetch-failed)",
        "Reason: remote server returned HTTP 502",
      ]);
      return true;
    },
  );

  const dnsErr = new NetworkFetchError("fetch-failed", "DNS resolution failed: no such host (os error 11001)", {
    url: "https://nonexistent.invalid/bias.inc",
  });
  assert.equal(dnsErr.status, null);
  assert.equal(formatNetworkErrorCode(dnsErr), "fetch-failed");
  assert.deepEqual(
    formatNetworkFailureParagraphs(dnsErr, { label: "bias.inc" }).map(String),
    [
      "Could not load bias.inc.",
      "URL: https://nonexistent.invalid/bias.inc",
      "Error: fetch-failed",
      "Reason: DNS resolution failed: no such host (os error 11001)",
    ],
  );
});
