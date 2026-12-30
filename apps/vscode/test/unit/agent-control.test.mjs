import assert from "node:assert/strict";
import { request } from "node:http";
import { test } from "node:test";
import { setTimeout } from "node:timers/promises";
import { AgentControl, uriCommand } from "../../src/agent-control.mjs";
import { AgentPage } from "../../src/agent-page.mjs";

async function listening(t, options = {}) {
  const control = new AgentControl({ trusted: () => true, page: () => null, ...options });
  t.after(() => control.stop());
  const info = await control.start();
  const send = (path = "", options = {}) => new Promise((resolve, reject) => {
    const { body, headers, authenticated = true, method = body === undefined ? "GET" : "POST" } = options;
    const payload = body === undefined ? "" : typeof body === "string" ? body : JSON.stringify(body);
    const defaults = { "Content-Length": Buffer.byteLength(payload) };
    if (authenticated) defaults["X-RNL-Control"] = info.token;
    if (body !== undefined) defaults["Content-Type"] = "application/json";
    const req = request(info.address + path, { method, headers: { ...defaults, ...headers } }, (res) => {
      res.setEncoding("utf8");
      let text = "";
      res.on("data", (part) => { text += part; });
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, body: text ? JSON.parse(text) : null }));
      res.on("error", reject);
    });
    req.on("error", reject);
    req.end(payload);
  });
  return { control, info, send };
}

test("the control listener requires trust and a session token, and only serves loopback control", async (t) => {
  const untrusted = new AgentControl({ trusted: () => false, page: () => null });
  await assert.rejects(untrusted.start(), /trusted workspace/);
  assert.equal(untrusted.info(), null);

  const { control, info, send } = await listening(t);
  assert.equal(new URL(info.address).hostname, "127.0.0.1");
  assert.match(info.token, /^[0-9a-f]{64}$/);
  assert.deepEqual(await control.start(), info);
  const post = (headers) => send("", { body: { list: true }, headers });
  for (const headers of [
    { Host: "example.test" }, { Host: "127.0.0.1.example.test" }, { Origin: "https://example.test" },
    { "X-RNL-Control": "wrong" }, { "X-RNL-Control": [info.token, "wrong"] },
  ]) assert.equal((await post(headers)).status, 403);
  const options = await send("", { method: "OPTIONS", headers: { Origin: "https://example.test" } });
  assert.equal(options.status, 405);
  assert.equal(options.headers["access-control-allow-origin"], undefined);
  assert.equal((await send("/unrelated")).status, 404);
  assert.equal((await post()).body.reason, "no-page");
  assert.equal((await post({ Host: "localhost:1234" })).status, 409);
  assert.equal((await post({ "Content-Type": "text/plain" })).status, 415);
  assert.equal((await send("", { body: "{" })).status, 400);
  assert.equal((await send("", { body: { state: true, list: true } })).status, 400);
  assert.equal((await send("", { body: { command: "find", args: [] } })).status, 400);
  assert.equal((await send("", { body: " ".repeat(1024 * 1024 + 1) })).status, 413);
  control.stop();
  assert.equal(control.info(), null);
  assert.equal(control.accepts(info.token), false);
  const restarted = await control.start();
  assert.notEqual(restarted.token, info.token);
  assert.equal(control.accepts(info.token), false);
  assert.equal(control.accepts(restarted.token), true);
  assert.equal(control.accepts(restarted.token + "\n"), false);
});

test("control checks every credential, including repeated and mixed headers", async (t) => {
  const { send, info } = await listening(t);
  const token = info.token;
  const other = (token[0] === "0" ? "1" : "0") + token.slice(1);
  const bearer = `Bearer ${token}`;
  const status = async (headers) => (await send("", { authenticated: false, headers, body: { state: true } })).status;
  for (const headers of [
    { Authorization: bearer }, { Authorization: `bEaReR ${token}` },
    { Authorization: [bearer, bearer] }, { "X-RNL-Control": [token, token] },
    { "X-RNL-Control": token, Authorization: bearer },
  ]) assert.equal(await status(headers), 409);
  for (const headers of [
    {}, { Authorization: "Bearer" }, { Authorization: `Bearer  ${token}` }, { Authorization: `Bearer\t${token}` },
    { Authorization: `Basic ${token}` }, { Authorization: `Bearer ${token.toUpperCase()}` },
    { Authorization: [bearer, `Bearer ${other}`] }, { Authorization: ["Basic invalid", bearer] },
    { "X-RNL-Control": token, Authorization: `Bearer ${other}` }, { "X-RNL-Control": other, Authorization: bearer },
  ]) assert.equal(await status(headers), 403);
});

test("health authenticates before reporting readiness and old sessions cannot probe it", async (t) => {
  let trusted = true, ready = false;
  const { send, info, control } = await listening(t, { trusted: () => trusted, page: () => ready ? {} : null });
  const health = (options) => send("/health", options);
  assert.equal((await health({ authenticated: false })).status, 403);
  assert.equal((await health({ headers: { Origin: "https://example.test" } })).status, 403);
  assert.equal((await health({ headers: { Host: "example.test" } })).status, 403);
  const wrong = await health({ method: "POST" });
  assert.equal(wrong.status, 405);
  assert.equal(wrong.body.error, "POST /control, GET /control/result?id=, or GET /control/health");
  const empty = await health();
  assert.equal(empty.status, 200);
  assert.deepEqual(empty.body, { ok: true, ready: false });
  ready = true;
  const get = await health({ headers: { "Content-Type": "text/plain" } });
  assert.deepEqual(get.body, { ok: true, ready: true });
  const head = await health({ method: "HEAD" });
  assert.equal(head.status, 200);
  assert.equal(head.headers["content-length"], get.headers["content-length"]);
  assert.equal(head.body, null);
  trusted = false;
  assert.equal((await health()).status, 403);
  trusted = true;
  control.stop();
  const next = await control.start();
  const stale = await fetch(next.address + "/health", { headers: { Authorization: `Bearer ${info.token}` } });
  assert.equal(stale.status, 403);
});

test("network access cannot be changed through agent settings", async (t) => {
  const { control, send } = await listening(t);
  const body = { command: "set-setting", args: { key: "network-access", value: true } };
  const reply = await send("", { body });
  assert.equal(reply.status, 400);
  assert.equal(reply.body.error, "only the user can grant network access");
  assert.equal((await control.invoke(body)).reason, "invalid-args");
});

test("the control listener retains finished answers and returns pending requests by id", async (t) => {
  let finish;
  const answer = new Promise((resolve) => { finish = resolve; });
  let time = 0;
  const { send, info } = await listening(t, { page: () => ({ call: () => answer }), wait: 20, now: () => time });
  const pending = await send("", { body: { command: "solve" } });
  assert.equal(pending.status, 202);
  assert.deepEqual(pending.body, { id: 1, pending: true });
  assert.equal((await send("/result?id=1")).status, 202);
  assert.equal((await send("/result?id=invalid")).status, 400);
  finish({ ok: true, result: "solved" });
  const finished = await send("/result?id=1", { authenticated: false, headers: { Authorization: `Bearer ${info.token}` } });
  assert.equal(finished.status, 200);
  assert.deepEqual(finished.body, { ok: true, result: "solved" });
  assert.equal((await send("/result?id=1", { method: "HEAD" })).body, null);
  time = 60000;
  assert.equal((await send("/result?id=1")).status, 404);
});

test("finished control answers expire even with no further requests", async (t) => {
  const { send } = await listening(t, {
    page: () => ({ call: () => ({ ok: true }) }),
    kept: 20,
    now: () => 0,
  });
  assert.equal((await send("", { body: { state: true } })).status, 200);
  await setTimeout(40);
  assert.equal((await send("/result?id=1")).status, 404);
});

test("extension and HTTP requests share the rate limit and run serially in FIFO order", async (t) => {
  let resume;
  const first = new Promise((resolve) => { resume = resolve; });
  let time = 0;
  const ran = [];
  const page = { async call({ args }) {
    ran.push(args.index);
    if (args.index === 0) await first;
    return { ok: true, result: args.index };
  } };
  const { control, send } = await listening(t, { page: () => page, now: () => time });
  const body = (index) => ({ command: "select", args: { index } });
  assert.equal((await send("/health")).status, 200);
  const waiting = Array.from({ length: 10 }, (_, i) => control.invoke(body(i)));
  assert.deepEqual(ran, [0]);
  const fast = await send("", { body: body(10) });
  assert.deepEqual([fast.status, fast.body.reason], [429, "too-fast"]);
  assert.equal((await send("/health")).status, 200);
  time = 1000;
  for (let i = 10; i < 16; i++) waiting.push(control.invoke(body(i)));
  const full = await send("", { body: body(16) });
  assert.deepEqual([full.status, full.body.reason], [429, "full"]);
  assert.deepEqual((await send("/health")).body, { ok: true, ready: true });
  resume();
  await Promise.all(waiting);
  assert.deepEqual(ran, Array.from({ length: 16 }, (_, i) => i));
});

test("reloading a page drops both dispatched and queued commands for its old generation", async (t) => {
  const sent = [];
  const page = new AgentPage({ postMessage: async (message) => { sent.push(message); return true; } });
  page.receive({ kind: "agent-ready", generation: "old" });
  const { control } = await listening(t, { page: () => page });
  const running = control.invoke({ command: "fit" });
  const queued = control.invoke({ command: "zoom-in" });
  await Promise.resolve();
  assert.deepEqual(sent.map((message) => message.request.command), ["fit"]);
  page.receive({ kind: "agent-accepted", generation: "old", agentId: sent[0].agentId });
  page.receive({ kind: "agent-ready", generation: "new" });
  assert.deepEqual((await Promise.all([running, queued])).map((answer) => answer.reason), ["failed", "failed"]);
  assert.equal(sent.length, 1);

  const current = control.invoke({ command: "zoom-out" });
  await Promise.resolve();
  const message = sent.at(-1);
  assert.deepEqual([message.generation, message.request.command], ["new", "zoom-out"]);
  page.receive({ kind: "agent-answer", generation: "new", agentId: message.agentId, answer: { ok: true } });
  assert.deepEqual(await current, { ok: true });
});

test("a reloaded page drops its queued commands while another tab is still running", { timeout: 5000 }, async (t) => {
  const page = new AgentPage({ postMessage: async () => assert.fail("the stale command was delivered") });
  page.receive({ kind: "agent-ready", generation: "old" });
  let finish;
  const pending = new Promise((resolve) => { finish = resolve; });
  const other = { call: () => pending };
  const { control } = await listening(t, { page: (target) => target });
  const running = control.invoke({ command: "solve" }, other);
  const stale = control.invoke({ command: "fit" }, page);
  page.receive({ kind: "agent-ready", generation: "new" });
  assert.equal((await stale).reason, "failed");
  finish({ ok: true });
  assert.deepEqual(await running, { ok: true });
});

test("a URI command verifies its token before parsing arguments and preserves ampersands in JSON", () => {
  const token = "a".repeat(64);
  const uri = { scheme: "vscode", authority: "rich-netlist.rnl-viewer", path: "/run", fragment: "",
    query: `token=${token}&command=find&args={"text":"a&b"}` };
  const command = (at) => uriCommand(at, uri.scheme, uri.authority, (key) => key === token);
  assert.deepEqual(command(uri), { command: "find", args: { text: "a&b" } });
  assert.throws(() => command({ ...uri, query: `token=${"b".repeat(64)}&command=find&args={` }), /control link was refused/);
  assert.throws(() => command({ ...uri, fragment: "extra" }), /control link was refused/);
});

test("a reloaded page invalidates commands outstanding in its old generation", async () => {
  const page = new AgentPage({ postMessage: async () => true });
  page.receive({ kind: "agent-ready", generation: "old" });
  const signal = new AbortController().signal;
  const first = page.call({ state: true }, signal, page.generation);
  page.receive({ kind: "agent-accepted", generation: "old", agentId: 1 });
  page.receive({ kind: "agent-ready", generation: "new" });
  assert.equal((await first).reason, "failed");
  const next = page.call({ state: true }, signal, page.generation);
  page.receive({ kind: "agent-answer", generation: "old", agentId: 2, answer: { old: true } });
  page.receive({ kind: "agent-answer", generation: "new", agentId: 2, answer: { ok: true } });
  assert.deepEqual(await next, { ok: true });
});

test("stopping before delivery leaves a queued page message unsent", async () => {
  let posted = false;
  const page = new AgentPage({ postMessage: async () => { posted = true; return true; } });
  page.receive({ kind: "agent-ready", generation: "page" });
  const abort = new AbortController();
  const pending = page.call({ state: true }, abort.signal, page.generation);
  abort.abort();
  assert.equal((await pending).reason, "failed");
  assert.equal(posted, false);
});
