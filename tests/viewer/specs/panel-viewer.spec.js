// End-to-end tests for the ephemeral, offline-capable sidebar panel viewer (?shell=panel#k=<KEY>).
// Runs against a standalone local mock bridge implementing the bidirectional HMAC-SHA256 contract
// (/panel/job and /panel/result) that can stop and restart on the same loopback port.

import { createHash, createHmac, randomBytes } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, statSync } from "node:fs";
import http from "node:http";
import { extname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { expect, test } from "@playwright/test";

const root = resolve(fileURLToPath(new URL("../../..", import.meta.url)));
const distDir = join(root, "apps", "web", "dist");

test.skip(!process.env.RNL_WEB_URL && !existsSync(join(distDir, "index.html")), "the web site is not built");

const MIME = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".ico": "image/x-icon",
  ".inc": "text/plain; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".png": "image/png",
  ".rnl": "text/plain; charset=utf-8",
  ".scs": "text/plain; charset=utf-8",
  ".sp": "text/plain; charset=utf-8",
  ".svg": "image/svg+xml",
  ".txt": "text/plain; charset=utf-8",
  ".wasm": "application/wasm",
  ".woff": "font/woff",
  ".woff2": "font/woff2",
};

const hmac = (key, msg) => createHmac("sha256", key).update(msg).digest("hex");
const sha256 = (text) => createHash("sha256").update(text, "utf8").digest("hex");

const hierarchicalNetlist = `* panel-hierarchy
* @RNL(type="header") { @VERSION("0.4") }
.subckt amp in out
R1 in out 1k
R2 out 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0)
* }
.ends amp

.subckt buf in out
R3 in out 3k
* @RNL {
*   #R3 @PLACE(0, 0)
* }
.ends buf

X1 a b amp
X2 b c buf
* @RNL {
*   #X1 @PLACE(0, 0);
*   #X2 @PLACE(14, 0)
* }
.end
`;

const simpleNetlist = `* panel-simple
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0)
* }
.end
`;

const otherNetlist = `* panel-other
* @RNL(type="header") { @VERSION("0.4") }
R9 x 0 9k
* @RNL {
*   #R9 @PLACE(0, 0)
* }
.end
`;

async function startMockBridge({ host = "127.0.0.1", key = randomBytes(16).toString("hex") } = {}) {
  const state = {
    key,
    host,
    port: 0,
    server: null,
    mode: "valid", // "valid" | "bad-proof" | "missing-header" | "wrong-key"
    queue: [],
    pendingResults: new Map(),
    jobRequests: [],
    resultRequests: [],
    staticRequests: [],
    serveStatic: true,
    rawKeyLeaks: 0,
    nextJobId: 1,
  };

  function proofHeaders(nonce) {
    if (state.mode === "missing-header") return { "X-RNL-Panel-Proof": hmac(key, nonce) };
    if (state.mode === "bad-proof") return { "X-RNL-Panel": "1", "X-RNL-Panel-Proof": hmac(key, "tampered") };
    if (state.mode === "wrong-key") return { "X-RNL-Panel": "1", "X-RNL-Panel-Proof": hmac("impostor", nonce) };
    return { "X-RNL-Panel": "1", "X-RNL-Panel-Proof": hmac(key, nonce) };
  }

  function verifyRequest(req) {
    const rawHeaders = JSON.stringify(req.headers);
    if (rawHeaders.includes(key)) state.rawKeyLeaks += 1;
    const csrf = req.headers["x-rnl"];
    const nonce = req.headers["x-rnl-panel-nonce"];
    const auth = req.headers["x-rnl-panel-key"];
    const ok = csrf === "1"
      && typeof nonce === "string" && /^[0-9a-f]{32}$/.test(nonce)
      && typeof auth === "string" && auth === hmac(key, `request:${nonce}`);
    return { ok, nonce: typeof nonce === "string" ? nonce : "", auth: typeof auth === "string" ? auth : "" };
  }

  function handle(req, res) {
    const url = new URL(req.url || "/", `http://${host}:${state.port}`);
    if (req.method === "GET" && url.pathname === "/panel/job") {
      const check = verifyRequest(req);
      state.jobRequests.push({ ...check, headers: { ...req.headers } });
      if (!check.ok && state.mode === "valid") {
        res.writeHead(403, { "Content-Type": "application/json" });
        res.end(JSON.stringify({ ok: false, error: "bad auth" }));
        return;
      }
      const next = state.queue.shift();
      if (!next) {
        res.writeHead(204, proofHeaders(check.nonce));
        res.end();
        return;
      }
      if (next.waitResult) {
        state.pendingResults.set(String(next.job.id), next);
      }
      res.writeHead(200, { "Content-Type": "application/json", ...proofHeaders(check.nonce) });
      res.end(JSON.stringify(next.job));
      return;
    }

    if (req.method === "POST" && url.pathname === "/panel/result") {
      const check = verifyRequest(req);
      const chunks = [];
      req.on("data", (c) => chunks.push(c));
      req.on("end", () => {
        const raw = Buffer.concat(chunks).toString("utf8");
        let body = null;
        try { body = JSON.parse(raw); } catch { body = null; }
        state.resultRequests.push({ ...check, body });
        if (!check.ok) {
          res.writeHead(403, { "Content-Type": "application/json" });
          res.end(JSON.stringify({ ok: false, error: "bad auth" }));
          return;
        }
        const entry = body ? state.pendingResults.get(String(body.id)) : null;
        if (entry) {
          state.pendingResults.delete(String(body.id));
          entry.resolve(body);
        }
        const status = entry?.resultStatus ?? 200;
        const reply = entry?.resultBody ?? { ok: true, ack: true };
        const respond = () => {
          res.writeHead(status, { "Content-Type": "application/json", ...proofHeaders(check.nonce) });
          res.end(JSON.stringify(reply));
        };
        if (entry?.delayResponse) entry.delayResponse.then(respond);
        else respond();
      });
      return;
    }

    if (req.method !== "GET" && req.method !== "HEAD") {
      res.writeHead(405);
      res.end();
      return;
    }

    let rel = decodeURIComponent(url.pathname);
    if (rel === "/") rel = "/index.html";
    state.staticRequests.push(rel);
    if (!state.serveStatic) {
      res.writeHead(404);
      res.end("Not found");
      return;
    }
    const filePath = resolve(distDir, rel.slice(1));
    if (!filePath.startsWith(distDir) || !existsSync(filePath) || !statSync(filePath).isFile()) {
      res.writeHead(404);
      res.end("Not found");
      return;
    }
    const content = readFileSync(filePath);
    res.writeHead(200, {
      "Content-Type": MIME[extname(filePath).toLowerCase()] || "application/octet-stream",
      "Cache-Control": "no-cache",
      ...(rel === "/panel-sw.js" ? { "Service-Worker-Allowed": "/" } : {}),
    });
    if (req.method === "HEAD") res.end();
    else res.end(content);
  }

  const UNSAFE_PORTS = new Set([1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6665, 6666, 6667, 6668, 6669, 6697, 10080]);

  async function listen(port) {
    const held = [];
    try {
      for (let attempt = 0; attempt < 16; attempt++) {
        const server = await new Promise((resolveListen, rejectListen) => {
          const s = http.createServer(handle);
          s.once("error", rejectListen);
          s.listen(port, host, () => {
            s.off("error", rejectListen);
            resolveListen(s);
          });
        });
        const assigned = server.address().port;
        if (port === 0 && UNSAFE_PORTS.has(assigned)) {
          held.push(server);
          continue;
        }
        state.server = server;
        state.port = assigned;
        return;
      }
      throw new Error("Could not allocate a browser-safe loopback port for mock panel bridge.");
    } finally {
      for (const s of held) s.close();
    }
  }

  await listen(0);

  return {
    get url() { return `http://${host}:${state.port}/?shell=panel#k=${key}`; },
    get origin() { return `http://${host}:${state.port}`; },
    get port() { return state.port; },
    key,
    state,
    enqueue(jobSpec, { resultStatus = 200, resultBody = { ok: true, ack: true }, waitResult = true, delayResponse = null } = {}) {
      const job = { id: `job-${state.nextJobId++}`, ...jobSpec };
      return new Promise((resolveResult) => {
        state.queue.push({ job, resultStatus, resultBody, waitResult, delayResponse, resolve: resolveResult });
        if (!waitResult) resolveResult(null);
      });
    },
    async stop() {
      if (!state.server) return;
      const server = state.server;
      state.server = null;
      server.closeAllConnections?.();
      await new Promise((resolveClose) => server.close(() => resolveClose()));
    },
    async resume() {
      if (state.server) return;
      await listen(state.port);
    },
  };
}

async function openPanel(page, bridge, { waitCache = false, query = "" } = {}) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  const target = query ? `${bridge.origin}/?shell=panel&${query}#k=${bridge.key}` : bridge.url;
  await page.goto(target, { waitUntil: "domcontentloaded" });
  await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
  await expect(page.locator("#panel-sync-button")).toBeVisible();
  if (waitCache) {
    await expect(page.locator("body")).toHaveAttribute("data-panel-cache", "ready", { timeout: 15000 });
  }
}

async function dispatchStroke(page, points) {
  const screenPts = await page.evaluate(async (scenePts) => {
    const { view } = await import("./drawing.js");
    const scale = window.viewer.doc.levels[window.viewer.level].scale;
    const rect = document.getElementById("canvas").getBoundingClientRect();
    return scenePts.map(([sx, sy]) => ({
      x: rect.left + (sx * scale - view.x) * view.k,
      y: rect.top + (-sy * scale - view.y) * view.k,
    }));
  }, points);
  await page.evaluate((pts) => {
    const canvas = document.getElementById("canvas");
    const make = (type, p, buttons) => new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: 9, pointerType: "mouse", button: 0, buttons,
      clientX: p.x, clientY: p.y, isPrimary: true,
    });
    canvas.dispatchEvent(make("pointerdown", pts[0], 1));
    for (const p of pts.slice(1)) canvas.dispatchEvent(make("pointermove", p, 1));
    canvas.dispatchEvent(make("pointerup", pts[pts.length - 1], 0));
  }, screenPts);
}

test("preserves #k=, authenticates via HMAC without sending raw key, locks minimal UI, and works on localhost", async ({ page }) => {
  await page.setViewportSize({ width: 420, height: 700 });
  const bridge = await startMockBridge({ host: "localhost" });
  try {
    await openPanel(page, bridge);
    expect(await page.evaluate(() => location.hash)).toBe(`#k=${bridge.key}`);
    await expect(page.locator("#empty")).toHaveText("Waiting for circuit…");
    await expect(page.locator("#menubar")).toBeHidden();
    await expect(page.locator("#sidebar")).toBeHidden();
    await expect(page.locator("#minimal-full")).toHaveCount(0);
    await expect(page.locator("#minimal-solve")).toHaveCount(0);
    expect(await page.locator(".minimal-toolbar > button, .minimal-toolbar > div > button").evaluateAll((bs) => bs.map((b) => b.id))).toEqual([
      "minimal-fit",
      "minimal-zoom-in",
      "minimal-zoom-out",
      "minimal-grid",
      "minimal-background",
      "minimal-usages",
      "minimal-groups",
      "minimal-currents",
      "minimal-comments",
      "minimal-comment-pen",
      "minimal-comment-tools",
      "panel-sync-button",
    ]);
    await expect(page.locator("#minimal-comments")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#minimal-comments")).toHaveAttribute("title", "Show comments");
    // Distinct iconography: Show comments (speech bubble with text lines) vs Draw a mark (dashed rect + arrow).
    expect(await page.locator("#minimal-comments svg").innerHTML())
      .not.toBe(await page.locator("#minimal-comment-tools svg").innerHTML());
    await expect(page.locator("#minimal-comment-tools svg rect")).toHaveCount(1);
    await expect(page.locator(".minimal-toolbar > .toolbar-sep")).toHaveCount(2);
    await expect(page.locator("#minimal-comment-pen")).toBeVisible();
    await expect(page.locator("#minimal-comment-pen")).toBeDisabled();
    await expect(page.locator("#minimal-comment-eraser")).toHaveCount(0);
    await expect(page.locator("#minimal-comment-tools")).toBeVisible();
    await expect(page.locator("#minimal-comment-tools")).toBeDisabled();
    await expect(page.locator("#minimal-comment-tools")).toHaveAttribute("aria-expanded", "false");
    await expect(page.locator("#minimal-comment-flyout")).toBeHidden();

    await expect.poll(() => bridge.state.jobRequests.length).toBeGreaterThan(0);
    expect(bridge.state.rawKeyLeaks).toBe(0);
    for (const req of bridge.state.jobRequests) {
      expect(req.ok).toBe(true);
      expect(req.auth).not.toBe(bridge.key);
    }
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "connected");

    // Blocked shortcuts must not exit minimal mode or open dialogs/sidebars.
    for (const key of ["m", "Control+o", "Control+q", "Control+s", "Control+b", "1", "2", "3", "7"]) {
      await page.keyboard.press(key);
    }
    await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
    await expect(page.locator("#sidebar")).toBeHidden();
    await expect(page.locator("dialog.dialog[open]")).toHaveCount(0);
    expect(await page.evaluate(() => location.hash)).toBe(`#k=${bridge.key}`);
  } finally {
    await bridge.stop();
  }
});

test("silently ignores unverified or impostor /panel/job responses and stays calm when offline", async ({ page }) => {
  const bridge = await startMockBridge();
  bridge.state.mode = "bad-proof";
  await bridge.enqueue({
    op: "push",
    entry: "/work/top.sp",
    files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
  }, { waitResult: false });

  try {
    await openPanel(page, bridge);
    await expect.poll(() => bridge.state.jobRequests.length).toBeGreaterThan(1);
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "offline");
    expect(await page.evaluate(() => window.viewer.doc)).toBeNull();
    expect(bridge.state.resultRequests).toHaveLength(0);
    expect(bridge.state.rawKeyLeaks).toBe(0);

    // Stop server completely: no error dialog, no "Failed to fetch" banner.
    await bridge.stop();
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeVisible();
    await expect(page.locator("#panel-sync-now")).toHaveCount(0);
    await expect(page.locator("#panel-sync-download")).toBeVisible();
    await expect(page.locator("#panel-sync-copy")).toBeVisible();
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "offline");
    await expect(page.locator("dialog.dialog[open]")).toHaveCount(0);
    await expect(page.locator("body")).not.toContainText(/Failed to fetch/i);
  } finally {
    await bridge.stop();
  }
});

test("push loads circuit & subcircuit level; exec runs commands and returns exported SVG/PNG with zero browser download", async ({ page }) => {
  const bridge = await startMockBridge();
  const downloads = [];
  page.on("download", (d) => downloads.push(d));

  try {
    await openPanel(page, bridge);

    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      level: "amp",
      includeStd: true,
      autoInclude: false,
      files: [{ path: "/work/top.sp", text: hierarchicalNetlist, encoding: "utf-8", baseHash: sha256(hierarchicalNetlist) }],
    });
    expect(pushRes).toMatchObject({ ok: true, result: { entry: "/work/top.sp", level: "amp", reloaded: true } });
    expect(typeof pushRes.result.rev).toBe("number");
    expect(pushRes.result.rev).toBeGreaterThanOrEqual(1);
    await expect(page.locator("#minimal-path")).toContainText("amp");
    await expect(page.locator("#minimal-comment-pen")).toBeEnabled();

    const darkRes = await bridge.enqueue({ op: "exec", command: "background-dark", args: {} });
    expect(darkRes.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-background", "dark");

    const blockedRes = await bridge.enqueue({ op: "exec", command: "toggle-minimal", args: {} });
    expect(blockedRes.ok).toBe(false);
    expect(blockedRes.reason).toBe("not-found");

    const svgRes = await bridge.enqueue({ op: "exec", command: "export-svg", args: {}, wantsFile: true });
    expect(svgRes.ok).toBe(true);
    expect(svgRes.result.name).toMatch(/\.svg$/);
    expect(svgRes.result.mime).toContain("image/svg+xml");
    const svgText = Buffer.from(svgRes.result.base64, "base64").toString("utf8");
    expect(svgText).toContain("<svg");

    const pngRes = await bridge.enqueue({ op: "exec", command: "export-png", args: {}, wantsFile: true });
    expect(pngRes.ok).toBe(true);
    expect(pngRes.result.name).toMatch(/\.png$/);
    expect(pngRes.result.mime).toBe("image/png");
    const pngBytes = Buffer.from(pngRes.result.base64, "base64");
    expect([...pngBytes.subarray(0, 8)]).toEqual([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]);

    expect(downloads).toHaveLength(0);
    expect(bridge.state.rawKeyLeaks).toBe(0);

    // Offline reload with zero pending comments must not fire beforeunload and must restore level "amp".
    await expect(page.locator("body")).toHaveAttribute("data-panel-cache", "ready", { timeout: 15000 });
    await page.waitForTimeout(300);
    await bridge.stop();
    let sawDialog = false;
    page.on("dialog", async (d) => { sawDialog = true; await d.accept(); });
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(page.locator("#minimal-path")).toContainText("amp", { timeout: 15000 });
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "offline");
    expect(sawDialog).toBe(false);
  } finally {
    await bridge.stop();
  }
});

test("offline sketch auto-creates .comment.rnl, survives reload via SW + IndexedDB, handles pull ack/conflict/keep, and supports escape hatch", async ({ page, browserName }) => {
  const bridge = await startMockBridge();
  const downloads = [];
  page.on("download", (d) => downloads.push(d));

  try {
    await openPanel(page, bridge, { waitCache: true });

    const topHash = sha256(simpleNetlist);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, encoding: "utf-8", baseHash: topHash }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();
    await expect(page.locator("body")).toHaveAttribute("data-panel-cache", "ready");
    expect(await page.evaluate(() => caches.keys())).toContain("rnl-panel-v3");
    // Give the post-open warm pass a moment to settle any newly loaded modules.
    await page.waitForTimeout(300);

    // Go completely offline before drawing.
    await bridge.stop();

    await page.locator("#minimal-comment-pen").click();
    await expect(page.locator("#minimal-comment-pen")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#sketch-toolbar")).toBeVisible();

    await dispatchStroke(page, [[2, 2], [4, 3.5], [7, 3.5], [9, 2]]);
    await expect(page.locator("#canvas g.comment-sketch-draft path")).toHaveCount(1);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();

    // Auto-commits without target chooser dialog or browser download.
    await expect(page.locator("dialog.dialog[open]")).toHaveCount(0);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "pending");
    await expect(page.locator("#panel-sync-badge")).toHaveText("1");
    await expect(page.locator("#canvas g.comment-marks > g.comment")).toHaveCount(1);
    expect(downloads).toHaveLength(0);
    expect(await page.evaluate(() => typeof window.onbeforeunload)).toBe("function");

    // Reload offline: beforeunload must veto/fire, then SW + IndexedDB restore drawing, fragment, and pending comment.
    expect(await page.evaluate(() => !window.dispatchEvent(new Event("beforeunload", { cancelable: true })))).toBe(true);
    let sawBeforeUnloadDialog = false;
    const onDialog = async (dlg) => {
      if (dlg.type() === "beforeunload") sawBeforeUnloadDialog = true;
      await dlg.accept();
    };
    page.on("dialog", onDialog);
    await page.reload({ waitUntil: "domcontentloaded" });
    page.off("dialog", onDialog);
    if (browserName === "chromium") expect(sawBeforeUnloadDialog).toBe(true);

    expect(await page.evaluate(() => location.hash)).toBe(`#k=${bridge.key}`);
    await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
    await expect(page.locator("#canvas g.comment-marks > g.comment")).toHaveCount(1, { timeout: 15000 });
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(page.locator("body")).not.toContainText(/Failed to fetch/i);
    await expect(page.locator("dialog.dialog[open]")).toHaveCount(0);

    // Test escape hatch download & copy from the sync popover while offline.
    await page.evaluate(() => {
      window.__copiedText = null;
      Object.defineProperty(navigator, "clipboard", {
        configurable: true,
        value: { writeText: async (t) => { window.__copiedText = t; } },
      });
    });
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeVisible();
    await page.locator("#panel-sync-copy").click();
    await expect.poll(() => page.evaluate(() => window.__copiedText)).toContain("@RNL");
    await page.locator("#panel-sync-download").click();
    await expect.poll(() => downloads.length).toBe(1);
    expect(downloads[0].suggestedFilename()).toBe("top.comment.rnl");

    // Resume short-lived backend on the exact same port.
    await bridge.resume();

    // Cross-entry push while pending must be rejected.
    const crossPush = await bridge.enqueue({
      op: "push",
      entry: "/work/other.sp",
      files: [{ path: "/work/other.sp", text: otherNetlist, baseHash: sha256(otherNetlist) }],
    });
    expect(crossPush.ok).toBe(false);
    expect(crossPush.reason).toBe("pending-comments");

    // pull with keep: true (ack: false) preserves pending without marking conflict.
    const keepPull = await bridge.enqueue({ op: "pull", keep: true }, { resultStatus: 200, resultBody: { ok: true, ack: false } });
    expect(keepPull.ok).toBe(true);
    expect(keepPull.result.pendingCount).toBe(1);
    expect(keepPull.result.files).toHaveLength(1);
    expect(keepPull.result.files[0]).toMatchObject({
      path: "/work/top.comment.rnl",
      encoding: "utf-8",
      created: true,
    });
    expect(keepPull.result.files[0].text).toContain("@LINE");
    expect(keepPull.result.summary?.total).toBe(1);
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "pending");
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");

    // pull with 409 conflict keeps pending intact and marks conflict with server message.
    await bridge.enqueue({ op: "pull", keep: false }, {
      resultStatus: 409,
      resultBody: { ok: false, ack: false, error: "Target file changed on disk." },
    });
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "conflict");
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(page.locator("#panel-sync-popover")).toContainText("Target file changed on disk.");

    // pull with 200 ack: true clears pending, clears conflict, and clears beforeunload.
    const newHash = sha256(keepPull.result.files[0].text);
    const okPull = await bridge.enqueue({ op: "pull", keep: false }, {
      resultStatus: 200,
      resultBody: { ok: true, ack: true, baseHashes: { "/work/top.comment.rnl": newHash } },
    });
    expect(okPull.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "0");
    await expect(page.locator("body")).toHaveAttribute("data-panel-status", "connected");
    expect(await page.evaluate(() => window.onbeforeunload)).toBeNull();
    expect(bridge.state.rawKeyLeaks).toBe(0);
  } finally {
    await bridge.stop();
  }
});

test("preserves pending comments created while a pull POST is in flight", async ({ page }) => {
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });

    // Add first comment.
    const c1 = await bridge.enqueue({ op: "exec", command: "comment-selection", args: { text: "first", by: "tester" } });
    expect(c1.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");

    // Start a pull whose POST response we hold open.
    let releaseAck;
    const delayResponse = new Promise((r) => { releaseAck = r; });
    const pullPromise = bridge.enqueue({ op: "pull", keep: false }, {
      resultStatus: 200,
      resultBody: { ok: true, ack: true },
      delayResponse,
    });
    const firstPull = await pullPromise;
    expect(firstPull.result.files[0].text).toContain("first");

    // While the ack is still in flight, edit the comment file again via the viewer API.
    const c2 = await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "second", by: "tester" }));
    expect(c2.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "2");

    // Now release the stale ack: the file must stay pending because its live text changed.
    releaseAck();
    await page.waitForTimeout(300);
    expect(Number(await page.locator("body").getAttribute("data-panel-pending"))).toBeGreaterThan(0);

    // Subsequent pull must include "second" and then clear to 0.
    const secondPull = await bridge.enqueue({ op: "pull", keep: false }, {
      resultStatus: 200,
      resultBody: { ok: true, ack: true },
    });
    expect(secondPull.result.files).toHaveLength(1);
    expect(secondPull.result.files[0].text).toContain("second");
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "0");
  } finally {
    await bridge.stop();
  }
});

test("supports B/X sketch shortcuts, leaves C unbound, and clicks an existing sketch to continue drawing", async ({ page }) => {
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    await page.locator("#canvas").click({ position: { x: 10, y: 10 } });
    // C is no longer bound to commenting.
    await page.keyboard.press("c");
    await expect(page.locator("#comment-float")).toBeHidden();
    await expect(page.locator(".comment-float")).toHaveCount(0);

    // B activates the sketch pen and draws the first stroke.
    await page.keyboard.press("b");
    await expect(page.locator("#minimal-comment-pen")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#canvas")).toHaveClass(/\bsketch-pen\b/);
    await dispatchStroke(page, [[2, 2], [5, 2], [8, 2]]);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(page.locator("#canvas g.comment-marks > g.comment")).toHaveCount(1);

    // Clicking the existing sketch selects it into edit mode while keeping focus on the canvas.
    const hit = await page.evaluate(async () => {
      const { view } = await import("./drawing.js");
      const scale = window.viewer.doc.levels[window.viewer.level].scale;
      const rect = document.getElementById("canvas").getBoundingClientRect();
      return { x: rect.left + (5 * scale - view.x) * view.k, y: rect.top + (-2 * scale - view.y) * view.k };
    });
    await page.mouse.click(hit.x, hit.y);
    await expect(page.locator("#sketch-toolbar")).toBeVisible();
    await expect(page.locator("#canvas")).toBeFocused();

    // Press B to add a second stroke to the same sketch record, then finish.
    await page.keyboard.press("b");
    await expect(page.locator("#canvas")).toHaveClass(/\bsketch-pen\b/);
    await dispatchStroke(page, [[2, 4], [8, 4]]);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
    await expect(page.locator("#sketch-toolbar")).toBeHidden();
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "2");
    await expect(page.locator("#canvas g.comment-marks > g.comment")).toHaveCount(1);
    const markCount = await page.evaluate(() => window.viewer.doc.levels[0].comments[0].marks.length);
    expect(markCount).toBe(2);

    // Select again and press X to activate the sketch eraser, then erase the second stroke.
    await page.mouse.click(hit.x, hit.y);
    await expect(page.locator("#sketch-toolbar")).toBeVisible();
    await page.keyboard.press("x");
    await expect(page.locator('#sketch-toolbar [data-sketch-tool="eraser"]')).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#canvas")).toHaveClass(/\bsketch-eraser\b/);
    await dispatchStroke(page, [[5, 4]]);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
    await expect(page.locator("#sketch-toolbar")).toBeHidden();
    expect(await page.evaluate(() => window.viewer.doc.levels[0].comments[0].marks.length)).toBe(1);
  } finally {
    await bridge.stop();
  }
});

test("passive second tab adopts consecutive pending edits and defers polling while busy or syncing", async ({ page, context }) => {
  const bridge = await startMockBridge();
  let pageB = null;
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    // Open a second tab on the same panel session; it restores the pushed snapshot from IndexedDB.
    pageB = await context.newPage();
    await openPanel(pageB, bridge);
    await expect(pageB.locator("#canvas > svg")).toBeVisible();

    // Tab A commits comment 1 -> passive tab B adopts it (pending=1, ok).
    const c1 = await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "c1", by: "a" }));
    expect(c1.ok).toBe(true);
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-storage", "ok");

    // Tab A commits comment 2 -> passive tab B must replace cleanly (NOT go stale despite pendingCount > 0).
    const c2 = await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "c2", by: "a" }));
    expect(c2.ok).toBe(true);
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-pending", "2");
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-storage", "ok");
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-status", "pending");

    // Start an unfinished sketch draft on tab B so remote sync must be deferred.
    await pageB.locator("#minimal-comment-pen").click();
    await dispatchStroke(pageB, [[2, 2], [6, 2]]);
    await expect(pageB.locator("#canvas g.comment-sketch-draft path")).toHaveCount(1);

    // Tab A commits comment 3, broadcasts to tab B, then closes so only tab B could poll.
    const c3 = await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "c3", by: "a" }));
    expect(c3.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "3");
    await pageB.waitForTimeout(150);
    await page.close();

    // While tab B holds a draft and remoteSyncNeeded is true, it must NOT claim GET /panel/job.
    // Wait briefly for any poll already in flight before the broadcast to settle.
    await pageB.waitForTimeout(150);
    bridge.state.jobRequests.length = 0;
    await pageB.evaluate(() => {
      window.dispatchEvent(new Event("focus"));
      document.dispatchEvent(new Event("visibilitychange"));
    });
    await pageB.locator("#panel-sync-button").click();
    await expect(pageB.locator("#panel-sync-now")).toHaveCount(0);
    await pageB.waitForTimeout(300);
    expect(bridge.state.jobRequests).toHaveLength(0);

    // Hold tab B's next IndexedDB get so concurrent focus/sync-now events exercise pollWaitingSync.
    await pageB.evaluate(() => {
      const origGet = IDBObjectStore.prototype.get;
      let intercepted = false;
      window.__idbHeld = false;
      window.__releaseIdbGet = null;
      IDBObjectStore.prototype.get = function (...args) {
        const req = origGet.apply(this, args);
        if (intercepted) return req;
        intercepted = true;
        IDBObjectStore.prototype.get = origGet;
        let userOnSuccess = null;
        let pendingEvent = null;
        const origDesc = Object.getOwnPropertyDescriptor(IDBRequest.prototype, "onsuccess");
        Object.defineProperty(req, "onsuccess", {
          configurable: true,
          get() { return userOnSuccess; },
          set(fn) {
            userOnSuccess = fn;
            origDesc.set.call(req, function (ev) {
              window.__idbHeld = true;
              pendingEvent = ev;
              window.__releaseIdbGet = () => {
                window.__idbHeld = false;
                userOnSuccess?.call(req, pendingEvent);
              };
            });
          },
        });
        return req;
      };
    });

    await pageB.locator('#sketch-toolbar [data-sketch-action="cancel"]').click();
    await expect.poll(() => pageB.evaluate(() => window.__idbHeld)).toBe(true);

    await pageB.evaluate(() => {
      window.dispatchEvent(new Event("focus"));
      document.dispatchEvent(new Event("visibilitychange"));
    });
    // Clicking Cancel on the sketch toolbar dismissed the popover; reopen it and dispatch focus to trigger probeNow.
    await pageB.locator("#panel-sync-button").click();
    await pageB.evaluate(() => window.dispatchEvent(new Event("focus")));
    await pageB.waitForTimeout(200);
    expect(bridge.state.jobRequests).toHaveLength(0);

    await pageB.evaluate(() => window.__releaseIdbGet?.());
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-pending", "3");
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-storage", "ok");
    await expect.poll(() => bridge.state.jobRequests.length).toBeGreaterThan(0);
  } finally {
    await pageB?.close().catch(() => {});
    await bridge.stop();
  }
});

test("set-setting auto-include updates session state, admits workspace .sp files, and overrides stale localStorage", async ({ page }) => {
  const topWithHelper = `* panel-auto-include
* @RNL(type="header") { @VERSION("0.4") }
X1 a b helper
* @RNL { #X1 @PLACE(0, 0) }
.end
`;
  const helperFile = `* panel-helper
.subckt helper in out
R1 in out 1k
* @RNL { #R1 @PLACE(0, 0) }
.ends helper
`;
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      autoInclude: false,
      includeStd: true,
      files: [
        { path: "/work/top.sp", text: topWithHelper, baseHash: sha256(topWithHelper) },
        { path: "/work/helper.sp", text: helperFile, baseHash: sha256(helperFile) },
      ],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();
    const hasHelper = () => page.evaluate(() => window.rnlViewer.state().files.some((f) => String(f).includes("helper.sp")));
    expect(await hasHelper()).toBe(false);

    const setRes = await bridge.enqueue({
      op: "exec",
      command: "set-setting",
      args: { key: "auto-include", value: true },
    });
    expect(setRes.ok).toBe(true);
    expect(setRes.result).toEqual({ "auto-include": true });
    await expect.poll(hasHelper).toBe(true);
    const goRes = await bridge.enqueue({ op: "exec", command: "go-level", args: { name: "helper" } });
    expect(goRes.ok).toBe(true);
    await expect(page.locator("#minimal-path")).toContainText("helper");

    // Simulate another same-origin tab flipping localStorage back to false; the next edit restores session state.
    await page.evaluate(async () => {
      const { STORAGE_PREFIX } = await import("./storage-prefix.js");
      localStorage.setItem(`${STORAGE_PREFIX}auto-include`, "false");
    });
    const noteRes = await bridge.enqueue({
      op: "exec",
      command: "comment-selection",
      args: { text: "keep-auto-include", by: "tester" },
    });
    expect(noteRes.ok).toBe(true);
    const storedAfter = await page.evaluate(async () => {
      const { STORAGE_PREFIX } = await import("./storage-prefix.js");
      return localStorage.getItem(`${STORAGE_PREFIX}auto-include`);
    });
    expect(storedAfter).toBe("true");
    expect(await hasHelper()).toBe(true);

    // If another tab advances the stored rev before set-setting persists, report stale instead of ok.
    await page.evaluate(async (key) => {
      const { snapshotStorageKey } = await import("./panel-protocol.js");
      const storageKey = snapshotStorageKey(location.origin, key);
      await new Promise((resolve, reject) => {
        const req = indexedDB.open("rnl-panel-store", 1);
        req.onerror = () => reject(req.error);
        req.onsuccess = () => {
          const db = req.result;
          const tx = db.transaction("snapshots", "readwrite");
          const store = tx.objectStore("snapshots");
          const getReq = store.get(storageKey);
          getReq.onsuccess = () => {
            const rec = getReq.result;
            rec.rev = (rec.rev || 0) + 10;
            store.put(rec, storageKey);
          };
          tx.oncomplete = () => { db.close(); resolve(); };
          tx.onerror = () => reject(tx.error);
        };
      });
    }, bridge.key);
    const staleRes = await bridge.enqueue({
      op: "exec",
      command: "set-setting",
      args: { key: "include-std", value: false },
    });
    expect(staleRes.ok).toBe(false);
    expect(staleRes.reason).toBe("stale");
    await expect(page.locator("body")).toHaveAttribute("data-panel-storage", "failed");
    await expect(page.locator("body")).toHaveAttribute("data-panel-storage-reason", "stale");
  } finally {
    await bridge.stop();
  }
});

test("closing a modal dialog with Escape flushes deferred remote sync and resumes polling", async ({ page, context }) => {
  const bridge = await startMockBridge();
  let pageB = null;
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    pageB = await context.newPage();
    await openPanel(pageB, bridge);
    await expect(pageB.locator("#canvas > svg")).toBeVisible();

    // Open a native modal dialog on tab B so dialog-shown hooks close before dialog.js finish().
    await pageB.evaluate(async () => {
      const { inform } = await import("./dialog.js");
      void inform({ title: "Notice", paragraphs: ["Wait"] });
    });
    await expect(pageB.locator("dialog.dialog[open]")).toHaveCount(1);

    // Tab A commits a comment while tab B's dialog is open, broadcasts, then closes.
    const c1 = await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "during-modal", by: "a" }));
    expect(c1.ok).toBe(true);
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await pageB.waitForTimeout(150);
    await page.close();

    // Wait for any in-flight poll on tab B to finish; deferred sync keeps polling paused.
    await pageB.waitForTimeout(150);
    bridge.state.jobRequests.length = 0;
    await pageB.waitForTimeout(300);
    expect(bridge.state.jobRequests).toHaveLength(0);
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-pending", "0");

    // Dismiss the dialog natively via Escape (no focus/sync-now click); sync and polling must resume.
    await pageB.keyboard.press("Escape");
    await expect(pageB.locator("dialog.dialog[open]")).toHaveCount(0);
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-pending", "1");
    await expect(pageB.locator("body")).toHaveAttribute("data-panel-storage", "ok");
    await expect.poll(() => bridge.state.jobRequests.length).toBeGreaterThan(0);
  } finally {
    await pageB?.close().catch(() => {});
    await bridge.stop();
  }
});

test("expands comment mark tools horizontally, handles shortcuts and collapse, and places a point mark", async ({ page }) => {
  await page.setViewportSize({ width: 520, height: 600 });
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const trigger = page.locator("#minimal-comment-tools");
    const flyout = page.locator("#minimal-comment-flyout");
    await expect(page.locator("#minimal-comment-eraser")).toHaveCount(0);
    await expect(trigger).toBeDisabled();
    await expect(flyout).toBeHidden();

    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    await expect(trigger).toBeEnabled();
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(trigger).toHaveAttribute("aria-pressed", "false");
    const penBox = await page.locator("#minimal-comment-pen").boundingBox();
    const toolsBox = await trigger.boundingBox();
    expect(toolsBox.y).toBeGreaterThanOrEqual(penBox.y + penBox.height - 0.5);

    // Click expands horizontally to the left in Rectangle, Arrow, Point order.
    await trigger.click();
    await expect(trigger).toHaveAttribute("aria-expanded", "true");
    await expect(flyout).toBeVisible();
    const items = await flyout.locator("button").evaluateAll((els) => els.map((el) => ({
      id: el.id,
      label: el.getAttribute("aria-label"),
      title: el.getAttribute("title"),
    })));
    expect(items).toEqual([
      { id: "minimal-comment-rectangle", label: "Rectangle (R)", title: "Rectangle (R)" },
      { id: "minimal-comment-arrow", label: "Arrow (A)", title: "Arrow (A)" },
      { id: "minimal-comment-point", label: "Point (P)", title: "Point (P)" },
      { id: "minimal-comment-clear", label: "Delete all comments", title: "Delete all comments" },
    ]);
    await expect(page.locator("#minimal-comment-clear")).toBeDisabled();
    const flyoutBox = await flyout.boundingBox();
    const rectBox = await page.locator("#minimal-comment-rectangle").boundingBox();
    const arrowBox = await page.locator("#minimal-comment-arrow").boundingBox();
    const pointBox = await page.locator("#minimal-comment-point").boundingBox();
    expect(flyoutBox.x + flyoutBox.width).toBeLessThanOrEqual(toolsBox.x + 0.5);
    expect(Math.abs(flyoutBox.y - toolsBox.y)).toBeLessThanOrEqual(2);
    expect(rectBox.x + rectBox.width).toBeLessThanOrEqual(arrowBox.x + 0.5);
    expect(arrowBox.x + arrowBox.width).toBeLessThanOrEqual(pointBox.x + 0.5);
    expect(Math.abs(rectBox.y - pointBox.y)).toBeLessThanOrEqual(1);

    // Choosing Point closes the flyout, activates the tool, focuses the canvas, and clicking places a mark.
    await page.locator("#minimal-comment-point").click();
    await expect(flyout).toBeHidden();
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(trigger).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#canvas")).toBeFocused();
    await expect(page.locator(".comment-tool-hint")).toBeVisible();
    await page.locator("#canvas").click({ position: { x: 180, y: 180 } });
    await expect(page.locator(".comment-float .composer textarea")).toBeVisible();
    await page.locator(".comment-float .comment-close").click();
    await expect(page.locator(".comment-float")).toHaveCount(0);
    await expect(trigger).toHaveAttribute("aria-pressed", "false");

    // R/A/P shortcuts work while closed and while open, collapsing an open flyout.
    await page.keyboard.press("r");
    await expect(trigger).toHaveAttribute("aria-pressed", "true");
    await trigger.click();
    await expect(page.locator("#minimal-comment-rectangle")).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator("#minimal-comment-arrow")).toHaveAttribute("aria-pressed", "false");
    await expect(page.locator("#minimal-comment-point")).toHaveAttribute("aria-pressed", "false");

    await page.keyboard.press("a");
    await expect(flyout).toBeHidden();
    await trigger.click();
    await expect(page.locator("#minimal-comment-arrow")).toHaveAttribute("aria-pressed", "true");

    await page.keyboard.press("p");
    await expect(flyout).toBeHidden();
    await trigger.click();
    await expect(page.locator("#minimal-comment-point")).toHaveAttribute("aria-pressed", "true");

    // Escape closes the flyout without cancelling the active tool, returning focus to the trigger.
    await page.keyboard.press("Escape");
    await expect(flyout).toBeHidden();
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(trigger).toBeFocused();
    await expect(trigger).toHaveAttribute("aria-pressed", "true");
    await expect(page.locator(".comment-tool-hint")).toBeVisible();

    // A second Escape cancels the active comment tool.
    await page.keyboard.press("Escape");
    await expect(trigger).toHaveAttribute("aria-pressed", "false");

    // Clicking outside collapses the flyout.
    await trigger.click();
    await expect(flyout).toBeVisible();
    await page.locator("#canvas").click({ position: { x: 80, y: 80 } });
    await expect(flyout).toBeHidden();
    await expect(trigger).toHaveAttribute("aria-expanded", "false");

    // Under max-height: 390px the toolbar is horizontal and the flyout opens downward without overlap.
    await page.setViewportSize({ width: 520, height: 240 });
    await trigger.click();
    await expect(flyout).toBeVisible();
    const shortTools = await trigger.boundingBox();
    const shortFlyout = await flyout.boundingBox();
    const shortRect = await page.locator("#minimal-comment-rectangle").boundingBox();
    const shortPoint = await page.locator("#minimal-comment-point").boundingBox();
    expect(shortFlyout.y).toBeGreaterThanOrEqual(shortTools.y + shortTools.height - 0.5);
    expect(Math.abs((shortFlyout.x + shortFlyout.width) - (shortTools.x + shortTools.width))).toBeLessThanOrEqual(2);
    expect(shortRect.x).toBeLessThan(shortPoint.x);

    // At 300x240 with the sketch toolbar open, the toolbar stays clickable and all three mark tools are hit-testable.
    await page.keyboard.press("Escape");
    await page.setViewportSize({ width: 300, height: 240 });
    await page.keyboard.press("b");
    await expect(page.locator("#sketch-toolbar")).toBeVisible();
    const sketchBox = await page.locator("#sketch-toolbar").boundingBox();
    const tinyTools = await trigger.boundingBox();
    expect(sketchBox.y).toBeGreaterThanOrEqual(tinyTools.y + tinyTools.height - 0.5);

    for (const id of ["minimal-comment-rectangle", "minimal-comment-arrow", "minimal-comment-point"]) {
      await trigger.click();
      await expect(flyout).toBeVisible();
      const zIndex = await page.locator(".canvas-toolbar").evaluate((el) => getComputedStyle(el).zIndex);
      expect(Number(zIndex)).toBeGreaterThan(30);
      await page.locator(`#${id}`).click();
      await expect(flyout).toBeHidden();
      await expect(trigger).toHaveAttribute("aria-pressed", "true");
    }
    const hintBox = await page.locator(".comment-tool-hint").boundingBox();
    expect(hintBox.y).toBeGreaterThanOrEqual(tinyTools.y + tinyTools.height - 0.5);
    await page.keyboard.press("Escape");

    // Keyboard navigation keeps #minimal-comment-flyout and #panel-sync-popover mutually exclusive.
    await page.setViewportSize({ width: 520, height: 600 });
    const syncButton = page.locator("#panel-sync-button");
    const syncPopover = page.locator("#panel-sync-popover");
    await syncButton.focus();
    await page.keyboard.press("Enter");
    await expect(syncPopover).toBeVisible();
    await expect(flyout).toBeHidden();

    await page.keyboard.press("Shift+Tab");
    await expect(trigger).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(syncPopover).toBeHidden();
    await expect(syncButton).toHaveAttribute("aria-expanded", "false");
    await expect(flyout).toBeVisible();
    await expect(trigger).toHaveAttribute("aria-expanded", "true");

    for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
    await expect(syncButton).toBeFocused();
    await page.keyboard.press("Enter");
    await expect(flyout).toBeHidden();
    await expect(trigger).toHaveAttribute("aria-expanded", "false");
    await expect(syncPopover).toBeVisible();
  } finally {
    await bridge.stop();
  }
});

test("uses Unsaved changes (N) copy without Sync now, and clears all comments only after confirmation", async ({ page }) => {
  await page.setViewportSize({ width: 520, height: 600 });
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const trigger = page.locator("#minimal-comment-tools");
    const flyout = page.locator("#minimal-comment-flyout");
    const clearBtn = page.locator("#minimal-comment-clear");
    await trigger.click();
    await expect(clearBtn).toBeDisabled();
    await expect(clearBtn).not.toHaveAttribute("aria-pressed");
    await page.keyboard.press("Escape");

    expect((await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "one", by: "a" }))).ok).toBe(true);
    expect((await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "two", by: "a" }))).ok).toBe(true);
    await expect(page.locator("#panel-sync-button")).toHaveAttribute("aria-label", "Unsaved changes (2)");
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover .panel-sync-status")).toHaveText("Unsaved changes (2)");
    await expect(page.locator("#panel-sync-now")).toHaveCount(0);
    await expect(page.locator("#panel-sync-download")).toBeEnabled();
    await expect(page.locator("#panel-sync-copy")).toBeEnabled();
    await page.keyboard.press("Escape");

    // With comments present, #minimal-comment-clear is enabled and reachable via keyboard Tab.
    await trigger.focus();
    await page.keyboard.press("Enter");
    await expect(clearBtn).toBeEnabled();
    for (let i = 0; i < 4; i++) await page.keyboard.press("Tab");
    await expect(clearBtn).toBeFocused();
    await page.keyboard.press("Tab");
    await expect(page.locator("#panel-sync-button")).toBeFocused();

    // Cancel keeps both comments; Delete all removes them and disables the button again.
    await expect(flyout).toBeVisible();
    await clearBtn.click();
    await expect(flyout).toBeHidden();
    const dialog = page.getByRole("dialog", { name: "Delete all comments" });
    await expect(dialog).toContainText("Delete all 2 comments on this level? Their records are taken out of the file.");
    await dialog.getByRole("button", { name: "Cancel", exact: true }).click();
    expect(await page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).length)).toBe(2);

    await trigger.click();
    await clearBtn.click();
    await dialog.getByRole("button", { name: "Delete all", exact: true }).click();
    await expect.poll(() => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).length)).toBe(0);
    await trigger.click();
    await expect(clearBtn).toBeDisabled();
    await page.keyboard.press("Escape");

    // Singular confirmation wording for 1 comment.
    expect((await page.evaluate(() => window.rnlViewer.run("comment-selection", { text: "solo", by: "a" }))).ok).toBe(true);
    await trigger.click();
    await clearBtn.click();
    await expect(dialog).toContainText("Delete 1 comment on this level? Its record is taken out of the file.");
    await dialog.getByRole("button", { name: "Delete all", exact: true }).click();
    await expect.poll(() => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).length)).toBe(0);
  } finally {
    await bridge.stop();
  }
});

test("supports focus, set-view, fit, and state().view in scene units without altering selection", async ({ page }) => {
  await page.setViewportSize({ width: 640, height: 480 });
  const cameraNetlist = `* panel-camera
* @RNL(type="header") { @VERSION("0.4") }
M1 out inp 0 0 nch
R2 far 0 2k
* @RNL {
*   #M1 @PLACE(0, 0);
*   #R2 @PLACE(40, 20)
* }
.end
`;
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/cam.sp",
      includeStd: true,
      files: [{ path: "/work/cam.sp", text: cameraNetlist, baseHash: sha256(cameraNetlist) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const run = (cmd, args = {}) => page.evaluate(([c, a]) => window.rnlViewer.run(c, a), [cmd, args]);
    const st = () => page.evaluate(() => window.rnlViewer.state());

    const initial = (await st()).view;
    expect(initial).toMatchObject({ units: "scene" });
    expect(initial.bounds).toHaveLength(4);
    expect(initial.center).toHaveLength(2);
    expect(initial.zoom).toBeCloseTo(initial.fitZoom, 6);
    expect(initial.bounds[0]).toBeLessThan(initial.bounds[2]);
    expect(initial.bounds[1]).toBeLessThan(initial.bounds[3]);

    // focus zooms in on M1 without changing selected.
    const f1 = await run("focus", { name: "M1" });
    expect(f1.ok).toBe(true);
    expect(f1.result.units).toBe("scene");
    expect(f1.result.zoom).toBeGreaterThan(initial.fitZoom);
    expect(Math.abs(f1.result.center[0])).toBeLessThan(6);
    expect(Math.abs(f1.result.center[1])).toBeLessThan(6);
    expect((await st()).selected).toBeNull();

    // select inp, then focus R2: selection must remain inp.
    expect((await run("select", { name: "inp" })).ok).toBe(true);
    const f2 = await run("focus", { name: "R2" });
    expect(f2.ok).toBe(true);
    expect(f2.result.center[0]).toBeGreaterThan(30);
    expect(f2.result.center[1]).toBeGreaterThan(10);
    expect((await st()).selected).toMatchObject({ name: "inp", kind: "net" });

    // focus error cases.
    expect(await run("focus", { name: "NO_SUCH" })).toMatchObject({ ok: false, reason: "not-found" });
    expect(await run("focus", { name: "M1", zoom: 2, factor: 2 })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("focus", { name: "M1", zoom: 0 })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("focus", { name: "M1", padding: -1 })).toMatchObject({ ok: false, reason: "invalid-args" });

    // set-view: center, zoom, factor, reversed bounds, degenerate zero-area bounds.
    const svCenter = await run("set-view", { center: [10, 5] });
    expect(svCenter.ok).toBe(true);
    expect(svCenter.result.center[0]).toBeCloseTo(10, 5);
    expect(svCenter.result.center[1]).toBeCloseTo(5, 5);
    expect(svCenter.result.zoom).toBeCloseTo(f2.result.zoom, 6);

    const svZoom = await run("set-view", { zoom: 3 });
    expect(svZoom.ok).toBe(true);
    expect(svZoom.result.zoom).toBeCloseTo(3, 6);
    expect(svZoom.result.center[0]).toBeCloseTo(10, 5);
    expect(svZoom.result.center[1]).toBeCloseTo(5, 5);

    const svFactor = await run("set-view", { factor: 0.5 });
    expect(svFactor.ok).toBe(true);
    expect(svFactor.result.zoom).toBeCloseTo(1.5, 6);

    const svBounds = await run("set-view", { bounds: [20, 10, 0, 0], padding: 20 });
    expect(svBounds.ok).toBe(true);
    expect(svBounds.result.center[0]).toBeCloseTo(10, 5);
    expect(svBounds.result.center[1]).toBeCloseTo(5, 5);
    expect(svBounds.result.bounds[0]).toBeLessThanOrEqual(0.01);
    expect(svBounds.result.bounds[1]).toBeLessThanOrEqual(0.01);
    expect(svBounds.result.bounds[2]).toBeGreaterThanOrEqual(19.99);
    expect(svBounds.result.bounds[3]).toBeGreaterThanOrEqual(9.99);

    const svPoint = await run("set-view", { bounds: [5, 5, 5, 5] });
    expect(svPoint.ok).toBe(true);
    expect(Number.isFinite(svPoint.result.zoom)).toBe(true);
    expect(svPoint.result.center[0]).toBeCloseTo(5, 5);
    expect(svPoint.result.center[1]).toBeCloseTo(5, 5);

    // set-view invalid argument combinations.
    for (const bad of [
      {},
      { center: [0, 0], bounds: [0, 0, 1, 1] },
      { bounds: [0, 0, 1, 1], zoom: 2 },
      { bounds: [0, 0, 1, 1], factor: 2 },
      { zoom: 2, factor: 2 },
      { center: [1] },
      { bounds: [1, 2, 3] },
      { zoom: -1 },
      { factor: 0 },
      { padding: -5, bounds: [0, 0, 1, 1] },
    ]) {
      expect(await run("set-view", bad)).toMatchObject({ ok: false, reason: "invalid-args" });
    }
    expect(await page.evaluate(() => window.rnlViewer.run("set-view", { zoom: Number.NaN }))).toMatchObject({ ok: false, reason: "invalid-args" });

    // fit returns null and resets zoom to fitZoom.
    expect(await run("fit")).toEqual({ ok: true, result: null });
    const afterFit = (await st()).view;
    expect(afterFit.zoom).toBeCloseTo(afterFit.fitZoom, 6);
  } finally {
    await bridge.stop();
  }
});

test("supports delete-comment and clear-comments with ambiguity checks, filters, and idempotency", async ({ page }) => {
  const top = `* panel-comments
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
* @RNL { #R1 @PLACE(0, 0) }
.include "a.comment.rnl"
.include "b.comment.rnl"
.end
`;
  const fileA = `* comments-a
* @RNL(type="comment", id="dup", anchor="#R1", text="from-a") {}
* @RNL(type="comment", id="red1", anchor="#R1", layer="red", text="red-note") {}
* @RNL(type="comment", id="res1", anchor="#R1", status="resolved", text="done-note") {}
`;
  const fileB = `* comments-b
* @RNL(type="comment", id="dup", anchor="#R1", text="from-b") {}
* @RNL(type="comment", id="keep1", anchor="#R1", text="default-open") {}
* @RNL(type="comment", id="rep1", reply="keep1", text="reply-to-keep") {}
`;
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [
        { path: "/work/top.sp", text: top, baseHash: sha256(top) },
        { path: "/work/a.comment.rnl", text: fileA, baseHash: sha256(fileA) },
        { path: "/work/b.comment.rnl", text: fileB, baseHash: sha256(fileB) },
      ],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const run = (cmd, args = {}) => page.evaluate(([c, a]) => window.rnlViewer.run(c, a), [cmd, args]);
    const list = () => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).map((c) => ({ id: c.id, file: c.file, text: c.text })));

    expect(await list()).toHaveLength(6);
    expect(await run("delete-comment", { id: "" })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("delete-comment", { id: "missing" })).toMatchObject({ ok: false, reason: "not-found" });

    // Duplicate id across files requires source to disambiguate.
    const amb = await run("delete-comment", { id: "dup" });
    expect(amb).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(amb.message).toContain("source");

    const sourceA = (await list()).find((c) => c.text === "from-a").file;
    const delA = await run("delete-comment", { id: "dup", source: sourceA });
    expect(delA).toMatchObject({ ok: true, result: { id: "dup", replies: 0 } });
    expect((await list()).map((c) => c.text).sort()).toEqual(["default-open", "done-note", "from-b", "red-note", "reply-to-keep"]);

    expect(await run("clear-comments", { status: "bogus" })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("clear-comments", { layer: "" })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("clear-comments", { source: "" })).toMatchObject({ ok: false, reason: "invalid-args" });

    const clrRed = await run("clear-comments", { layer: "red" });
    expect(clrRed).toMatchObject({ ok: true, result: { deleted: 1, replies: 0, skipped: 0, remaining: 0 } });
    expect((await list()).map((c) => c.text).sort()).toEqual(["default-open", "done-note", "from-b", "reply-to-keep"]);

    const clrResolved = await run("clear-comments", { status: "resolved" });
    expect(clrResolved).toMatchObject({ ok: true, result: { deleted: 1, replies: 0, skipped: 0, remaining: 0 } });
    expect((await list()).map((c) => c.text).sort()).toEqual(["default-open", "from-b", "reply-to-keep"]);

    const clrAll = await run("clear-comments", {});
    expect(clrAll).toMatchObject({ ok: true, result: { deleted: 2, replies: 1, skipped: 0, remaining: 0 } });
    expect(await list()).toEqual([]);

    // Idempotent when empty.
    const clrEmpty = await run("clear-comments", {});
    expect(clrEmpty).toMatchObject({ ok: true, result: { deleted: 0, replies: 0, skipped: 0, remaining: 0 } });
  } finally {
    await bridge.stop();
  }
});

test("rejects filtered clear-comments with unmatched same-file replies and guards against active sketch drafts", async ({ page }) => {
  const guarded = `* panel-guarded-comments
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
* @RNL { #R1 @PLACE(0, 0) }
* @RNL(type="comment", id="resSolo", anchor="#R1", status="resolved", text="solo-resolved") {}
* @RNL(type="comment", id="resParent", anchor="#R1", status="resolved", text="parent-resolved") {}
* @RNL(type="comment", id="openChild", reply="resParent", text="child-open") {}
* @RNL(type="comment", id="redParent", anchor="#R1", layer="red", text="parent-red") {}
* @RNL(type="comment", id="defChild", reply="redParent", text="child-default") {}
.end
`;
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: guarded, baseHash: sha256(guarded) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const run = (cmd, args = {}) => page.evaluate(([c, a]) => window.rnlViewer.run(c, a), [cmd, args]);
    const ids = () => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).map((c) => c.id).sort());
    const allIds = ["defChild", "openChild", "redParent", "resParent", "resSolo"];
    expect(await ids()).toEqual(allIds);

    // Filtered clear must reject the entire batch without deleting even resSolo when a same-file reply does not match.
    const badStatus = await run("clear-comments", { status: "resolved" });
    expect(badStatus).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await ids()).toEqual(allIds);

    const badLayer = await run("clear-comments", { layer: "red" });
    expect(badLayer).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await ids()).toEqual(allIds);

    // While a sketch draft is active, agent delete-comment and clear-comments both return busy and delete nothing.
    await page.locator("#canvas").focus();
    await page.keyboard.press("b");
    await dispatchStroke(page, [[2, 2], [6, 2]]);
    await expect(page.locator("#sketch-toolbar")).toBeVisible();
    expect(await run("delete-comment", { id: "resSolo" })).toMatchObject({ ok: false, reason: "busy" });
    expect(await run("clear-comments", {})).toMatchObject({ ok: false, reason: "busy" });
    expect(await ids()).toEqual(allIds);

    // Cancelling the sketch draft lifts the guard.
    await page.locator('#sketch-toolbar [data-sketch-action="cancel"]').click();
    await expect(page.locator("#sketch-toolbar")).toBeHidden();
    expect(await run("delete-comment", { id: "resSolo" })).toMatchObject({ ok: true, result: { id: "resSolo", replies: 0 } });
    expect(await run("clear-comments", {})).toMatchObject({ ok: true, result: { deleted: 2, replies: 2, skipped: 0, remaining: 0 } });
    expect(await ids()).toEqual([]);
  } finally {
    await bridge.stop();
  }
});

test("rejects filtered clear-comments when a same-file reply lives on another level", async ({ page }) => {
  const crossLevel = `* panel-cross-level-comments
* @RNL(type="header") { @VERSION("0.4") }
.subckt child a b
R2 a b 2k
* @RNL { #R2 @PLACE(0, 0) }
* @RNL(type="comment", id="subReply", reply="topCross", status="resolved", text="reply-in-subckt") {}
.ends child
X1 a 0 child
R1 a 0 1k
* @RNL { #X1 @PLACE(0, 0); #R1 @PLACE(10, 0) }
* @RNL(type="comment", id="resSolo", anchor="#R1", status="resolved", text="solo-resolved") {}
* @RNL(type="comment", id="topCross", anchor="#R1", status="resolved", text="cross-parent") {}
.end
`;
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: crossLevel, baseHash: sha256(crossLevel) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const run = (cmd, args = {}) => page.evaluate(([c, a]) => window.rnlViewer.run(c, a), [cmd, args]);
    const byLevel = () => page.evaluate(() => window.viewer.doc.levels.map((l) => (l.comments ?? []).map((c) => c.id).sort()));
    const allIds = () => page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.comments ?? []).map((c) => c.id).sort());
    expect(await byLevel()).toEqual([["resSolo", "topCross"], ["subReply"]]);

    // Even when the reply on another level matches status/layer, filtered clear must reject with 0 deletions.
    expect(await run("clear-comments", { status: "resolved" })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await run("clear-comments", { layer: "default" })).toMatchObject({ ok: false, reason: "invalid-args" });
    expect(await allIds()).toEqual(["resSolo", "subReply", "topCross"]);

    // Unfiltered clear still deletes the top-level comments and core removes the same-file cross-level reply with them.
    expect(await run("clear-comments", {})).toMatchObject({ ok: true, result: { deleted: 2, replies: 1, skipped: 0, remaining: 0 } });
    expect(await allIds()).toEqual([]);
  } finally {
    await bridge.stop();
  }
});

test("Delete shortcut handles selected sketches, sketch replies, active drafts, and open flyout in panel mode", async ({ page }) => {
  const withSketchReply = `* panel-delete-shortcut
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
* @RNL { #R1 @PLACE(0, 0) }
* @RNL(type="comment", id="p1", anchor="#R1", text="parent-note") {}
* @RNL(type="comment", id="sr1", reply="p1", anchor="#R1", layer="purple", text="sketch-reply") { @LINE {(2, 2) (8, 2)} }
.end
`;
  const bridge = await startMockBridge();
  const confirm = page.locator("dialog.dialog[open]");
  try {
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: withSketchReply, baseHash: sha256(withSketchReply) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    const ids = () => page.evaluate(() => (window.viewer.doc.levels[0].comments ?? []).map((c) => c.id).sort());
    expect(await ids()).toEqual(["p1", "sr1"]);

    // Select the sketch reply (not the parent root) and verify focus stays on the canvas.
    const selected = await page.evaluate(async () => {
      const { recordKey } = await import("./comments.js");
      const { sketchState } = await import("./comment-sketch.js");
      const sr = window.viewer.doc.levels[0].comments.find((c) => c.id === "sr1");
      window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "p1", recordKey: recordKey(sr) } }));
      return sketchState();
    });
    expect(selected.mode).toBe("selected");
    expect(selected.exactSelection?.id).toBe("sr1");
    await expect(page.locator("#canvas")).toBeFocused();

    // An open #minimal-comment-flyout suppresses Delete.
    await page.locator("#minimal-comment-tools").click();
    await expect(page.locator("#minimal-comment-flyout")).toBeVisible();
    await page.keyboard.press("Delete");
    await expect(confirm).toHaveCount(0);
    await page.evaluate(() => document.getElementById("canvas").dispatchEvent(new KeyboardEvent("keydown", { key: "Delete", bubbles: true, cancelable: true })));
    await expect(confirm).toHaveCount(0);
    await page.keyboard.press("Escape");
    await expect(page.locator("#minimal-comment-flyout")).toBeHidden();

    // While actively editing a sketch draft (hasSketchDrafts()), Delete is ignored.
    await page.locator("#canvas").focus();
    await page.keyboard.press("b");
    await dispatchStroke(page, [[2, 4], [8, 4]]);
    await expect(page.locator('#sketch-toolbar [data-sketch-action="finish"]')).toBeEnabled();
    await page.keyboard.press("Delete");
    await expect(confirm).toHaveCount(0);
    await page.locator('#sketch-toolbar [data-sketch-action="cancel"]').click();

    // Re-select the unedited sketch reply: Delete confirms deleting only sr1, keeping p1.
    await page.evaluate(async () => {
      const { recordKey } = await import("./comments.js");
      const sr = window.viewer.doc.levels[0].comments.find((c) => c.id === "sr1");
      window.dispatchEvent(new CustomEvent("comment-mark-clicked", { detail: { thread: "p1", recordKey: recordKey(sr) } }));
    });
    await expect(page.locator("#canvas")).toBeFocused();
    await page.keyboard.press("Delete");
    await expect(confirm).toContainText("Delete the comment");
    await expect(confirm).toContainText("sketch-reply");
    await expect(confirm).not.toContainText("parent-note");
    await confirm.getByRole("button", { name: "Delete" }).click();
    await expect.poll(ids).toEqual(["p1"]);

    // With sr1 removed and p1's floating card still open, Delete targets p1.
    await page.locator("#canvas").focus();
    await page.keyboard.press("Delete");
    await expect(confirm).toContainText("parent-note");
    await confirm.getByRole("button", { name: "Delete" }).click();
    await expect.poll(ids).toEqual([]);
  } finally {
    await bridge.stop();
  }
});

test("resolves UI language from ?lang=, job.systemLang, saved, and job.lang, keeps it offline, and avoids warm storms on edits", async ({ browser }) => {
  const bridge1 = await startMockBridge();
  const ctx1 = await browser.newContext({ locale: "en-US" });
  const bridge2 = await startMockBridge();
  const ctx2 = await browser.newContext({ locale: "en-US" });
  try {
    // 1. Explicit ?lang=zh-CN loads Chinese on first paint, survives offline reload, and shows 未保存的修改(1).
    const p1 = await ctx1.newPage();
    await openPanel(p1, bridge1, { waitCache: true, query: "lang=zh-CN" });
    await expect(p1.locator("html")).toHaveAttribute("lang", "zh-CN");
    const push1 = await bridge1.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    });
    expect(push1.ok).toBe(true);
    await expect(p1.locator("#canvas > svg")).toBeVisible();
    await expect(p1.locator("body")).toHaveAttribute("data-panel-cache", "ready", { timeout: 15000 });
    expect((await p1.evaluate(() => window.rnlViewer.run("comment-selection", { text: "zh-note", by: "a" }))).ok).toBe(true);
    await expect(p1.locator("#panel-sync-button")).toHaveAttribute("aria-label", "未保存的修改(1)");

    // Stop server and reload offline: zh-CN and the unsynced comment survive.
    await bridge1.stop();
    await p1.reload({ waitUntil: "domcontentloaded" });
    await expect(p1.locator("html")).toHaveAttribute("lang", "zh-CN");
    await expect(p1.locator("#canvas > svg")).toBeVisible();
    await expect(p1.locator("#panel-sync-button")).toHaveAttribute("aria-label", "未保存的修改(1)");

    // 2. ?lang=zh short tag also resolves to zh-CN.
    const pShort = await ctx2.newPage();
    await openPanel(pShort, bridge2, { query: "lang=zh" });
    await expect(pShort.locator("html")).toHaveAttribute("lang", "zh-CN");
    await pShort.close();

    // 3. Precedence: job.systemLang (without persisting) < saved < job.lang, plus zero warm messages on offline edits.
    const p2 = await ctx2.newPage();
    await openPanel(p2, bridge2, { waitCache: true });
    await expect(p2.locator("html")).toHaveAttribute("lang", "en");

    expect((await bridge2.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      systemLang: "ja",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    })).ok).toBe(true);
    await expect(p2.locator("html")).toHaveAttribute("lang", "ja");
    expect(await p2.evaluate(() => localStorage.getItem("language"))).toBeNull();

    expect((await bridge2.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      lang: "de",
      systemLang: "fr",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    })).ok).toBe(true);
    await expect(p2.locator("html")).toHaveAttribute("lang", "de");
    expect(await p2.evaluate(() => JSON.parse(localStorage.getItem("language")))).toBe("de");

    // Saved "de" beats a later systemLang "fr".
    expect((await bridge2.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      systemLang: "fr",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    })).ok).toBe(true);
    await expect(p2.locator("html")).toHaveAttribute("lang", "de");

    // Explicit job.lang "zh_CN" (underscore) overrides saved "de" and warms zh-CN.json before responding.
    expect((await bridge2.enqueue({
      op: "push",
      entry: "/work/top.sp",
      commentFile: "/work/top.comment.rnl",
      lang: "zh_CN",
      files: [{ path: "/work/top.sp", text: simpleNetlist, baseHash: sha256(simpleNetlist) }],
    })).ok).toBe(true);
    await expect(p2.locator("html")).toHaveAttribute("lang", "zh-CN");
    await expect(p2.locator("body")).toHaveAttribute("data-panel-cache", "ready", { timeout: 15000 });

    // Offline comment edits must NOT trigger warmCache postMessages.
    await bridge2.stop();
    await p2.evaluate(() => {
      window.__warmMessages = 0;
      const orig = ServiceWorker.prototype.postMessage;
      ServiceWorker.prototype.postMessage = function (msg, ...rest) {
        if (msg?.type === "warm") window.__warmMessages += 1;
        return orig.call(this, msg, ...rest);
      };
    });
    for (let i = 1; i <= 5; i++) {
      expect((await p2.evaluate((n) => window.rnlViewer.run("comment-selection", { text: `edit-${n}`, by: "a" }), i)).ok).toBe(true);
    }
    await expect(p2.locator("#panel-sync-button")).toHaveAttribute("aria-label", "未保存的修改(5)");
    expect(await p2.evaluate(() => window.__warmMessages)).toBe(0);

    // Offline reload keeps the job.lang-selected zh-CN catalog.
    await p2.reload({ waitUntil: "domcontentloaded" });
    await expect(p2.locator("html")).toHaveAttribute("lang", "zh-CN");
    await expect(p2.locator("#panel-sync-button")).toHaveAttribute("aria-label", "未保存的修改(5)");
    await expect(p2.locator("body")).toHaveAttribute("data-panel-cache", "ready", { timeout: 15000 });

    // Changing language offline flips panelCache to pending; reconnecting to a siteless pull server must NOT warm/404.
    await p2.evaluate(async () => {
      window.__warmMessages = 0;
      const orig = ServiceWorker.prototype.postMessage;
      ServiceWorker.prototype.postMessage = function (msg, ...rest) {
        if (msg?.type === "warm") window.__warmMessages += 1;
        return orig.call(this, msg, ...rest);
      };
      const { setLanguage } = await import("./i18n.js");
      await setLanguage("en", { persist: false });
    });
    await expect(p2.locator("body")).toHaveAttribute("data-panel-cache", "pending");

    bridge2.state.serveStatic = false;
    bridge2.state.staticRequests.length = 0;
    await bridge2.resume();
    await p2.evaluate(() => window.dispatchEvent(new Event("focus")));
    const pullRes = await bridge2.enqueue({ op: "pull", keep: false }, { resultStatus: 200, resultBody: { ok: true, ack: true } });
    expect(pullRes.ok).toBe(true);
    await expect(p2.locator("body")).toHaveAttribute("data-panel-pending", "0");
    await p2.waitForTimeout(300);
    expect(await p2.evaluate(() => window.__warmMessages)).toBe(0);
    expect(bridge2.state.staticRequests).toEqual([]);
  } finally {
    await ctx1.close().catch(() => {});
    await ctx2.close().catch(() => {});
    await bridge1.stop();
    await bridge2.stop();
  }
});

test("a partial manifest keeps its directory and rejects missing files and external agent sources", async ({ page }) => {
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const root = "/panel/" + "a".repeat(64);
    const entry = root + "/top.sp";
    const text = "* top\nR1 a b 1k\n.end\n";
    const response = await bridge.enqueue({
      op: "push", entry, commentFile: entry + ".comment.rnl",
      files: [{ path: entry, text, encoding: "utf-8", baseHash: sha256(text) }],
      manifest: { root, entry: "top.sp", partial: true, index: {
        format: 3, entries: ["top.sp"], files: { "top.sp": {}, "missing.sp": {}, "extra.sp": {} },
      } },
    });
    expect(response, JSON.stringify(response)).toMatchObject({ ok: true });
    const state = await page.evaluate(() => window.rnlViewer.state().library);
    expect(state.libraries[0].files.map(f => f.logicalPath)).toEqual(["top.sp", "missing.sp", "extra.sp"]);
    const mountId = state.libraries[0].mountId;
    expect(await bridge.enqueue({ op: "exec", command: "library-remove", args: { mountId, logicalPath: "extra.sp" } })).toMatchObject({ ok: true });
    expect(await page.evaluate(async id => {
      const { mountStore } = await import("./library-mounts.js");
      return Object.keys((await mountStore.compileBuildContext(id, "top.sp")).buildContext.files);
    }, mountId)).toEqual([entry]);
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toContainText("This file is not in the current snapshot. Push the manifest again with --entry missing.sp");
    await page.locator("#panel-sync-button").click();
    for (const args of [{ path: "/local.sp" }, { url: "https://example.org/" }]) {
      expect((await bridge.enqueue({ op: "exec", command: "library-load", args })).ok).toBe(false);
    }
    const message = await page.evaluate(async (id) => {
      const { createMountSource } = await import("./manifest-engine.js");
      try { await createMountSource(id, "missing.sp"); } catch (e) { return e.message; }
    }, state.libraries[0].mountId);
    expect(message).toContain("Push the manifest again");
  } finally {
    await bridge.stop();
  }
});

test("a complete manifest keeps pending comments through an offline reload", async ({ page }) => {
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge, { waitCache: true });
    const root = "/panel/" + "b".repeat(64);
    const entry = root + "/top.sp";
    const reply = await bridge.enqueue({
      op: "push", entry, commentFile: entry + ".comment.rnl",
      files: [{ path: entry, text: simpleNetlist, encoding: "utf-8", baseHash: sha256(simpleNetlist) }],
      manifest: { root, entry: "top.sp", partial: false, index: {
        format: 3, entries: ["top.sp"], files: { "top.sp": {} },
      } },
    });
    expect(reply, JSON.stringify(reply)).toMatchObject({ ok: true });
    await expect(page.locator("body")).toHaveAttribute("data-panel-cache", "ready");
    await page.locator("#minimal-comment-pen").click();
    await dispatchStroke(page, [[2, 2], [4, 3.5], [7, 3.5], [9, 2]]);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    const pull = await bridge.enqueue({ op: "pull", keep: true }, { resultBody: { ok: true, ack: false } });
    expect(pull.result.files).toHaveLength(1);
    expect(pull.result.files[0]).toMatchObject({ path: entry + ".comment.rnl", created: true });
    expect(pull.result.files[0].text).toContain("@LINE");
    // A newly created file has no disk baseline until acknowledged. The entry keeps its hash.
    expect(pull.result.files[0]).not.toHaveProperty("baseHash");
    const sidecar = entry + ".comment.rnl";
    const baseHash = sha256(pull.result.files[0].text);
    await bridge.enqueue({ op: "pull", keep: true }, {
      resultBody: { ok: true, ack: true, baseHashes: { [sidecar]: baseHash } },
    });
    const again = await bridge.enqueue({ op: "pull", keep: true });
    expect(again.result.files).toMatchObject([{ path: sidecar, created: false, baseHash }]);
    await bridge.stop();
    await page.reload({ waitUntil: "domcontentloaded" });
    await expect(page.locator("#canvas g.comment-marks > g.comment")).toHaveCount(1);
    expect(await page.evaluate(async key => {
      const { createSnapshotStore, snapshotStorageKey } = await import("./panel-protocol.js");
      const { snapshot } = await createSnapshotStore({ storageKey: snapshotStorageKey(location.origin, key) }).load();
      return snapshot.files.get(snapshot.entryVpath);
    }, bridge.key)).toMatchObject({ text: simpleNetlist, baseHash: sha256(simpleNetlist), pending: false });
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
  } finally {
    await bridge.stop();
  }
});

test("a panel manifest still writes a sidecar after redirect and removal rebuilds", async ({ page }) => {
  const bridge = await startMockBridge();
  try {
    await openPanel(page, bridge);
    const root = "/panel/" + "c".repeat(64);
    const entry = root + "/top.sp";
    const files = { "top.sp": simpleNetlist, "part.inc": "* part\n", "unused.inc": "* unused\n" };
    const response = await bridge.enqueue({
      op: "push", entry, commentFile: entry + ".comment.rnl",
      files: Object.entries(files).map(([lp, text]) => ({ path: root + "/" + lp, text, encoding: "utf-8", baseHash: sha256(text) })),
      manifest: { root, entry: "top.sp", partial: false, index: {
        format: 3, entries: ["top.sp"], files: { "top.sp": {}, "part.inc": {}, "unused.inc": {} },
      } },
    });
    expect(response).toMatchObject({ ok: true });
    const mountId = await page.evaluate(() => window.rnlViewer.state().library.libraries[0].mountId);
    for (const [command, args] of [
      ["set-redirect", { mountId, logicalPath: "top.sp", kind: "include", match: "part", to: "part.inc" }],
      ["library-remove", { mountId, logicalPath: "unused.inc" }],
    ]) {
      expect(await bridge.enqueue({ op: "exec", command, args })).toMatchObject({ ok: true });
      await expect.poll(() => page.evaluate(async () => (await import("./comment-files.js")).commentTarget()?.path)).toBe(entry + ".comment.rnl");
    }
    await page.locator("#minimal-comment-pen").click();
    await dispatchStroke(page, [[2, 2], [4, 3.5], [7, 3.5], [9, 2]]);
    await page.locator('#sketch-toolbar [data-sketch-action="finish"]').click();
    await expect(page.locator("body")).toHaveAttribute("data-panel-pending", "1");
    const pull = await bridge.enqueue({ op: "pull", keep: true });
    expect(pull.result.files).toMatchObject([{ path: entry + ".comment.rnl", created: true, text: expect.stringContaining("@LINE") }]);
  } finally {
    await bridge.stop();
  }
});

test("panel sidebar toolbar provides all 8 base buttons + comment/sync controls without clipping flyouts or bleeding OS theme", async ({ page, browserName }) => {
  await page.setViewportSize({ width: 420, height: 700 });
  const bridge = await startMockBridge();
  const otaText = readFileSync(resolve(root, "tests/viewer/inputs/ota-groups.sp"), "utf8");
  try {
    await page.emulateMedia({ colorScheme: "dark" });
    await openPanel(page, bridge);
    const pushRes = await bridge.enqueue({
      op: "push",
      entry: "/work/ota-groups.sp",
      commentFile: "/work/ota-groups.sp.comment.rnl",
      files: [{ path: "/work/ota-groups.sp", text: otaText, encoding: "utf-8", baseHash: sha256(otaText) }],
    });
    expect(pushRes.ok).toBe(true);
    await expect(page.locator("#canvas > svg")).toBeVisible();

    // Never clip popovers/flyouts with overflow-y: auto on the panel toolbar.
    const overflowY = await page.locator(".minimal-toolbar").evaluate((el) => getComputedStyle(el).overflowY);
    expect(overflowY).toBe("visible");

    // Light canvas under dark OS uses light active highlight (#e3edf8 / #14345c) on base toggles.
    const gridBtn = page.locator("#minimal-grid");
    const groupsBtn = page.locator("#minimal-groups");
    await gridBtn.click();
    await expect(gridBtn).toHaveAttribute("aria-pressed", "true");
    expect(await gridBtn.evaluate((el) => ({
      bg: getComputedStyle(el).backgroundColor,
      color: getComputedStyle(el).color,
    }))).toEqual({ bg: "rgb(227, 237, 248)", color: "rgb(20, 52, 92)" });

    // #minimal-groups draws real @GROUP frames on canvas.
    await groupsBtn.click();
    await expect(groupsBtn).toHaveAttribute("aria-pressed", "true");
    await expect.poll(() => page.locator("#canvas .usage-frame").count()).toBeGreaterThan(0);

    // Comment flyout and sync popover open cleanly to the left of the toolbar without clipping.
    await page.locator("#minimal-comment-tools").click();
    await expect(page.locator("#minimal-comment-flyout")).toBeVisible();
    const flyoutBox = await page.locator("#minimal-comment-flyout").boundingBox();
    const triggerBox = await page.locator("#minimal-comment-tools").boundingBox();
    expect(flyoutBox.x).toBeGreaterThanOrEqual(0);
    expect(flyoutBox.x + flyoutBox.width).toBeLessThanOrEqual(triggerBox.x + 1);
    await page.locator("#minimal-comment-tools").click();
    await expect(page.locator("#minimal-comment-flyout")).toBeHidden();

    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeVisible();
    const popBox = await page.locator("#panel-sync-popover").boundingBox();
    const syncBox = await page.locator("#panel-sync-button").boundingBox();
    expect(popBox.x).toBeGreaterThanOrEqual(0);
    expect(popBox.x + popBox.width).toBeLessThanOrEqual(syncBox.x + 1);
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeHidden();

    // Comment pen keeps its solid-fill pressed state when active.
    await page.locator("#minimal-comment-pen").click();
    await expect(page.locator("#minimal-comment-pen")).toHaveAttribute("aria-pressed", "true");
    expect(await page.locator("#minimal-comment-pen").evaluate((el) => ({
      bg: getComputedStyle(el).backgroundColor,
      color: getComputedStyle(el).color,
    }))).toEqual({ bg: "rgb(20, 52, 92)", color: "rgb(255, 255, 255)" });
    await page.locator('#sketch-toolbar [data-sketch-action="cancel"]').click();

    // Capture review screenshot if requested.
    const reviewDir = process.env.RNL_EMBED_REVIEW_DIR;
    if (reviewDir && browserName === "chromium") {
      mkdirSync(reviewDir, { recursive: true });
      await page.screenshot({ path: join(reviewDir, "panel-sidebar.png") });
    }

    // Dark canvas under light OS uses dark active highlight (#2c3f58 / #8fb4e6).
    await page.emulateMedia({ colorScheme: "light" });
    await page.locator("#minimal-background").click();
    await expect(page.locator("body")).toHaveAttribute("data-background", "dark");
    expect(await gridBtn.evaluate((el) => ({
      bg: getComputedStyle(el).backgroundColor,
      color: getComputedStyle(el).color,
    }))).toEqual({ bg: "rgb(44, 63, 88)", color: "rgb(143, 180, 230)" });

    // At 420x320 (<= 430px breakpoint), all 12 buttons stay inside #canvas and the sync popover opens downward with full height.
    await page.setViewportSize({ width: 420, height: 320 });
    expect(await page.locator(".minimal-toolbar").evaluate((el) => getComputedStyle(el).flexDirection)).toBe("row");
    expect(await page.locator(".minimal-toolbar > .toolbar-sep").first().evaluate((el) => ({
      width: getComputedStyle(el).width,
      height: getComputedStyle(el).height,
    }))).toEqual({ width: "1px", height: "18px" });
    const assertAllToolbarButtonsInside = async () => {
      const canvasBox = await page.locator("#canvas").boundingBox();
      const boxes = await page.locator(".minimal-toolbar > button, .minimal-toolbar > div > button").evaluateAll((bs) =>
        bs.map((b) => {
          const r = b.getBoundingClientRect();
          return { id: b.id, x: r.x, y: r.y, right: r.right, bottom: r.bottom };
        }),
      );
      expect(boxes).toHaveLength(12);
      for (const box of boxes) {
        expect(box.x, box.id).toBeGreaterThanOrEqual(canvasBox.x - 0.5);
        expect(box.y, box.id).toBeGreaterThanOrEqual(canvasBox.y - 0.5);
        expect(box.right, box.id).toBeLessThanOrEqual(canvasBox.x + canvasBox.width + 0.5);
        expect(box.bottom, box.id).toBeLessThanOrEqual(canvasBox.y + canvasBox.height + 0.5);
      }
      return canvasBox;
    };
    const canvasBox420 = await assertAllToolbarButtonsInside();
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeVisible();
    const shortSyncBox = await page.locator("#panel-sync-button").boundingBox();
    const shortPopBox = await page.locator("#panel-sync-popover").boundingBox();
    const popLayout = await page.locator("#panel-sync-popover").evaluate((el) => ({
      hasStyleMap: typeof el.computedStyleMap === "function",
      bottom: el.computedStyleMap ? el.computedStyleMap().get("bottom")?.toString() : null,
      usedBottom: getComputedStyle(el).bottom,
      overflows: el.scrollHeight > el.clientHeight + 1,
    }));
    expect(popLayout.usedBottom).not.toBe("0px");
    if (popLayout.hasStyleMap) expect(popLayout.bottom).toBe("auto");
    expect(popLayout.overflows).toBe(false);
    expect(shortPopBox.height).toBeGreaterThan(60);
    expect(shortPopBox.y).toBeGreaterThanOrEqual(shortSyncBox.y + shortSyncBox.height - 0.5);
    expect(shortPopBox.x).toBeGreaterThanOrEqual(canvasBox420.x - 0.5);
    expect(shortPopBox.x + shortPopBox.width).toBeLessThanOrEqual(canvasBox420.x + canvasBox420.width + 0.5);
    expect(shortPopBox.y + shortPopBox.height).toBeLessThanOrEqual(canvasBox420.y + canvasBox420.height + 0.5);
    await page.locator("#panel-sync-button").click();
    await expect(page.locator("#panel-sync-popover")).toBeHidden();

    // At 320x380 (narrow and short), the toolbar wraps right-aligned so every button from #minimal-fit to #panel-sync-button fits inside #canvas.
    await page.setViewportSize({ width: 320, height: 380 });
    await assertAllToolbarButtonsInside();
  } finally {
    await bridge.stop();
  }
});

test("handlePush returns rev/reloaded, exec list-comments supports withMarks/withContext, and polling recovers from job/result timeouts and pageshow", async ({ page }) => {
  test.setTimeout(60000);
  const commentedNetlist = `* panel-review-bundle
* @RNL(type="header") { @VERSION("0.4") }
R1 a 0 1k
R2 b 0 2k
* @RNL {
*   #R1 @PLACE(0, 0);
*   #R2 @PLACE(12, 0);
* }
* @RNL(type="comment", id="panel-c1", anchor="#R1", layer="red", text="Check panel R1") {
*   @LINE {(0, 1) (2, 1)};
* }
.end
`;
  const bridge = await startMockBridge();
  let stallJobCount = 0;
  let stalledResultDone = null;
  const openSockets = [];
  const origHandler = bridge.state.server.listeners("request")[0];
  bridge.state.server.removeAllListeners("request");
  bridge.state.server.on("request", (req, res) => {
    const url = new URL(req.url || "/", bridge.origin);
    if (req.method === "GET" && url.pathname === "/panel/job" && stallJobCount > 0) {
      stallJobCount -= 1;
      // Hold socket open past JOB_TIMEOUT_MS without writing headers to simulate a hung local bridge.
      openSockets.push(res);
      return;
    }
    if (req.method === "POST" && url.pathname === "/panel/result" && stalledResultDone) {
      const done = stalledResultDone;
      stalledResultDone = null;
      const chunks = [];
      req.on("data", (c) => chunks.push(c));
      req.on("end", () => {
        try { done(JSON.parse(Buffer.concat(chunks).toString("utf8"))); } catch { done(null); }
        // Intentionally hold response open past RESULT_TIMEOUT_MS so POST /panel/result must time out cleanly.
        openSockets.push(res);
      });
      return;
    }
    origHandler(req, res);
  });

  try {
    await openPanel(page, bridge);

    // 1. Sequential pushes return explicit reloaded: true and monotonically increasing rev.
    const push1 = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: commentedNetlist, encoding: "utf-8", baseHash: sha256(commentedNetlist) }],
    });
    expect(push1).toMatchObject({ ok: true, result: { entry: "/work/top.sp", level: "top.sp", reloaded: true } });
    expect(Number.isInteger(push1.result.rev)).toBe(true);

    // 2. exec list-comments supports withMarks and withContext over panel.
    const bundleRes = await bridge.enqueue({
      op: "exec",
      command: "list-comments",
      args: { withMarks: true, withContext: true },
    });
    expect(bundleRes.ok).toBe(true);
    expect(bundleRes.result.revision).toMatchObject({
      document_sha256: expect.stringMatching(/^[0-9a-f]{64}$/),
      comment_files: ["top.sp"],
    });
    expect(bundleRes.result.comments[0]).toMatchObject({
      id: "panel-c1",
      marks: [expect.objectContaining({ kind: "LINE", statement: expect.stringContaining("@LINE") })],
      context: {
        objects: expect.arrayContaining([
          expect.objectContaining({ ref: "#R1", source: expect.objectContaining({ text: expect.stringContaining("R1 a 0 1k") }) }),
        ]),
      },
    });

    // 3. Blocked push during active sketch draft returns structured busy error and resumes cleanly once cleared.
    await page.evaluate(async () => {
      const sketch = await import("./comment-sketch.js");
      sketch.beginStroke("pen");
      sketch.finishStroke([{ kind: "LINE", points: [[1, 1], [3, 1]] }]);
    });
    const busyPush = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: simpleNetlist, encoding: "utf-8", baseHash: sha256(simpleNetlist) }],
    });
    expect(busyPush).toMatchObject({ ok: false, reason: "busy", error: expect.stringContaining("sketch draft") });
    await page.evaluate(async () => {
      (await import("./comment-sketch.js")).cancelSketch();
    });

    // 4. Stalled GET /panel/job aborts after JOB_TIMEOUT_MS (5s) without wedging polling, then accepts push2 with incremented rev.
    stallJobCount = 1;
    const tJobStart = Date.now();
    const push2 = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: simpleNetlist, encoding: "utf-8", baseHash: sha256(simpleNetlist) }],
    });
    expect(Date.now() - tJobStart).toBeGreaterThanOrEqual(4500);
    expect(push2).toMatchObject({ ok: true, result: { entry: "/work/top.sp", level: "top.sp", reloaded: true } });
    expect(push2.result.rev).toBeGreaterThan(push1.result.rev);

    // 5. Stalled POST /panel/result aborts after RESULT_TIMEOUT_MS (10s) without wedging polling, and pageshow triggers an immediate probe.
    const stalledSeen = new Promise((resolve) => { stalledResultDone = resolve; });
    await bridge.enqueue({ op: "exec", command: "state", args: {} }, { waitResult: false });
    const stalledPayload = await stalledSeen;
    expect(stalledPayload).toMatchObject({ ok: true });
    const tResultStart = Date.now();
    const afterStall = await bridge.enqueue({ op: "exec", command: "state", args: {} });
    expect(Date.now() - tResultStart).toBeGreaterThanOrEqual(9000);
    expect(afterStall.ok).toBe(true);
    expect(afterStall.result.circuit).toBe("top.sp");

    const beforePageshow = bridge.state.jobRequests.length;
    await page.evaluate(() => window.dispatchEvent(new Event("pageshow")));
    await expect.poll(() => bridge.state.jobRequests.length).toBeGreaterThan(beforePageshow);
  } finally {
    for (const res of openSockets) { try { res.destroy(); } catch { /* ignore */ } }
    await bridge.stop();
  }
});

test("panel returns busy on in-flight GET /panel/job when another tab updates files, then syncs and resumes, and reports persisted:false on IndexedDB failure", async ({ page }) => {
  test.setTimeout(45000);
  const bridge = await startMockBridge();
  let holdJobResolve = null;
  let heldJobArrived = null;
  const origHandler = bridge.state.server.listeners("request")[0];
  bridge.state.server.removeAllListeners("request");
  bridge.state.server.on("request", (req, res) => {
    const url = new URL(req.url || "/", bridge.origin);
    if (req.method === "GET" && url.pathname === "/panel/job" && holdJobResolve) {
      const release = holdJobResolve;
      holdJobResolve = null;
      heldJobArrived?.();
      heldJobArrived = null;
      release.then(() => origHandler(req, res));
      return;
    }
    origHandler(req, res);
  });

  try {
    await openPanel(page, bridge);
    const push1 = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: simpleNetlist, encoding: "utf-8", baseHash: sha256(simpleNetlist) }],
    });
    expect(push1).toMatchObject({ ok: true, result: { entry: "/work/top.sp", level: "top.sp", reloaded: true } });
    expect(push1.result).not.toHaveProperty("persisted");

    // 1. Hold page's next GET /panel/job in flight while simulating a sibling tab updating IndexedDB and broadcasting filesChanged.
    let releaseHeldJob = null;
    holdJobResolve = new Promise((r) => { releaseHeldJob = r; });
    const jobHeld = new Promise((r) => { heldJobArrived = r; });
    await page.evaluate(() => window.dispatchEvent(new Event("focus")));
    await jobHeld;

    await page.evaluate(async ({ origin, key, nextText, nextHash }) => {
      const { createSnapshotStore, serializeSnapshot, snapshotStorageKey } = await import("./panel-protocol.js");
      const storageKey = snapshotStorageKey(origin, key);
      const store = createSnapshotStore({ storageKey, dbName: "rnl-panel-store", dbVersion: 1, storeName: "snapshots" });
      const loaded = await store.load();
      const prev = loaded.snapshot;
      const updated = {
        ...prev,
        entry: "/work/other.sp",
        entryVpath: "/work/other.sp",
        activeEntry: "/work/other.sp",
        level: "other.sp",
        files: new Map([[
          "/work/other.sp",
          {
            wirePath: "/work/other.sp",
            vpath: "/work/other.sp",
            text: nextText,
            encoding: "utf-8",
            baseHash: nextHash,
            created: false,
            pending: false,
          },
        ]]),
      };
      const saved = await store.saveFull(serializeSnapshot(updated), prev.rev);
      if (!saved.ok) throw new Error(`saveFull failed: ${JSON.stringify(saved)}`);
      const ch = new BroadcastChannel(`rnl-panel-sync:${storageKey}`);
      ch.postMessage({
        type: "updated",
        sender: "external-tab",
        rev: saved.rev,
        prevRev: saved.prevRev,
        levelOnly: false,
        entryVpath: "/work/other.sp",
        pendingCount: 0,
        filesChanged: true,
      });
      ch.close();
    }, { origin: bridge.origin, key: bridge.key, nextText: otherNetlist, nextHash: sha256(otherNetlist) });

    // Enqueue a job and release the held GET /panel/job: panel must return busy rather than executing on stale state or dropping the job.
    const busyExecPromise = bridge.enqueue({ op: "exec", command: "state", args: {} });
    releaseHeldJob();
    const busyExec = await busyExecPromise;
    expect(busyExec).toMatchObject({
      ok: false,
      reason: "busy",
      error: "Panel session is syncing updates from another tab.",
    });

    // After returning busy, panel flushes remote sync to adopt other.sp and handles the next command cleanly.
    const afterSync = await bridge.enqueue({ op: "exec", command: "state", args: {} });
    expect(afterSync.ok).toBe(true);
    expect(afterSync.result.circuit).toBe("other.sp");

    // 2. IndexedDB persistence failure on handlePush still reloads the circuit, sets persisted: false, and keeps rev honest.
    const revBeforeFail = await page.evaluate(async ({ origin, key }) => {
      const { createSnapshotStore, snapshotStorageKey } = await import("./panel-protocol.js");
      const store = createSnapshotStore({ storageKey: snapshotStorageKey(origin, key), dbName: "rnl-panel-store", dbVersion: 1, storeName: "snapshots" });
      return (await store.load()).snapshot.rev;
    }, { origin: bridge.origin, key: bridge.key });

    await page.evaluate(() => {
      const origPut = IDBObjectStore.prototype.put;
      window.__restoreIdbPut = () => { IDBObjectStore.prototype.put = origPut; };
      IDBObjectStore.prototype.put = function failingPut() {
        throw new DOMException("Simulated quota error", "QuotaExceededError");
      };
    });
    const unpersistedPush = await bridge.enqueue({
      op: "push",
      entry: "/work/top.sp",
      files: [{ path: "/work/top.sp", text: simpleNetlist, encoding: "utf-8", baseHash: sha256(simpleNetlist) }],
    });
    await page.evaluate(() => window.__restoreIdbPut?.());

    expect(unpersistedPush).toMatchObject({
      ok: true,
      result: {
        entry: "/work/top.sp",
        level: "top.sp",
        rev: revBeforeFail,
        reloaded: true,
        persisted: false,
      },
    });
    await expect(page.locator("body")).toHaveAttribute("data-panel-storage", "failed");
    expect(await page.evaluate(() => window.viewer.doc.levels[0].title)).toBe("top.sp");
  } finally {
    await bridge.stop();
  }
});
