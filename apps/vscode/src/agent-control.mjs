// The loopback protocol of crates/rnl-viewer-serve/src/control.rs, with the VS Code webview as its page.
import { randomBytes, timingSafeEqual } from "node:crypto";
import { createServer } from "node:http";

const MAX_BODY = 1024 * 1024;
const WAIT = 60000;
const KEPT = 60000;
const QUEUE = 16;
const PER_SECOND = 10;
const LOOPBACK_HOST = /^(?:127\.0\.0\.1|localhost|\[::1\])(?::[0-9]{1,5})?$/i;
const record = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const refused = (status, error, reason) => ({ status, body: reason ? { error, reason } : { error } });
export const agentFailure = (reason, message) => ({ ok: false, reason, message });

function request(body) {
  if (!record(body) || Buffer.byteLength(JSON.stringify(body)) > MAX_BODY) throw new Error("the control request must be a JSON object of at most 1 MiB");
  const hasCommand = Object.hasOwn(body, "command");
  const state = Object.hasOwn(body, "state") && body.state === true;
  const list = Object.hasOwn(body, "list") && body.list === true;
  if (hasCommand && !state && !list && typeof body.command === "string" && body.command) {
    const args = Object.hasOwn(body, "args") ? body.args : {};
    if (!record(args)) throw new Error("args is an object of the command's arguments");
    if (body.command === "set-setting" && args.key === "network-access") throw new Error("only the user can grant network access");
    return { command: body.command, args };
  }
  if (!hasCommand && state !== list) return state ? { state: true } : { list: true };
  throw new Error("the control request must ask for one command, state or list");
}

function send(response, { status, body }) {
  if (response.destroyed) return;
  const bytes = Buffer.from(JSON.stringify(body));
  response.writeHead(status, { "Content-Type": "application/json", "Content-Length": bytes.length,
    "Cache-Control": "no-store", Connection: "close" });
  response.end(bytes);
}

function readBody(input) {
  return new Promise((resolve) => {
    const chunks = [];
    let size = 0;
    const timer = setTimeout(() => done(refused(408, "the request body took too long")), 15000);
    timer.unref();
    function done(result) {
      clearTimeout(timer);
      input.pause();
      input.off("data", read);
      input.off("end", parse);
      input.off("close", closed);
      resolve(result);
    }
    function read(chunk) {
      size += chunk.length;
      if (size > MAX_BODY) done(refused(413, "the body is too large"));
      else chunks.push(chunk);
    }
    function parse() {
      try { done({ body: JSON.parse(Buffer.concat(chunks).toString("utf8")) }); }
      catch { done(refused(400, "the body is not valid JSON")); }
    }
    function closed() { done(refused(400, "the request body was interrupted")); }
    input.on("data", read).once("end", parse).once("close", closed);
  });
}

/** The listener and credentials belong to one opt-in session. */
export class AgentControl {
  #session = null;

  constructor({ page, trusted, wait = WAIT, kept = KEPT, now = () => performance.now() }) {
    Object.assign(this, { page, trusted, wait, kept, now });
  }

  info() {
    const session = this.#session;
    return session?.address && this.trusted() ? { address: session.address, token: session.token } : null;
  }

  accepts(token) {
    const active = this.info();
    return !!active && typeof token === "string" && token.length === 64 && /^[0-9a-f]+$/.test(token)
      && timingSafeEqual(Buffer.from(token, "hex"), Buffer.from(active.token, "hex"));
  }

  async start() {
    if (!this.trusted()) throw new Error("Agent control requires a trusted workspace.");
    if (this.#session) return this.#session.ready;
    const session = { token: randomBytes(32).toString("hex"), address: null, id: 0,
      taken: [], entries: new Map(), queue: [], running: false, abort: new AbortController() };
    this.#session = session;
    const receive = (input, response) => {
      input.on("error", () => {});
      void this.#respond(session, input).then((result) => send(response, result), () => send(response, refused(500, "control request failed")));
    };
    const server = createServer({ requestTimeout: 15000, headersTimeout: 5000, maxHeaderSize: 8192 }, receive);
    server.maxConnections = 64;
    server.on("checkContinue", (_input, response) => send(response, refused(417, "send the JSON body without Expect")));
    session.server = server;
    session.ready = new Promise((resolve, reject) => {
      const stop = () => reject(new Error("Agent control was stopped while starting."));
      session.abort.signal.addEventListener("abort", stop, { once: true });
      server.once("error", reject);
      server.listen(0, "127.0.0.1", () => {
        if (this.#session !== session) { server.close(); return; }
        session.abort.signal.removeEventListener("abort", stop);
        session.address = `http://127.0.0.1:${server.address().port}/control`;
        resolve(this.info());
      });
    });
    try { return await session.ready; }
    catch (error) {
      if (this.#session === session) this.stop();
      throw error;
    }
  }

  stop() {
    const session = this.#session;
    if (!session) return;
    this.#session = null;
    session.server.close();
    session.server.closeAllConnections();
    session.abort.abort();
    for (const entry of session.entries.values()) {
      clearTimeout(entry.expiry);
      entry.resolve?.(agentFailure("failed", "agent control was stopped"));
    }
    session.entries.clear();
    for (const job of session.queue) job.unsubscribe?.();
    session.queue.length = 0;
  }

  /** Calls from VS Code and URI links share the queue and validation with HTTP. */
  async invoke(body, target) {
    const queued = this.#enqueue(this.#session, body, target);
    return queued.entry ? queued.entry.answer :
      agentFailure(queued.body.reason ?? "refused", queued.body.error);
  }

  #enqueue(session, body, target) {
    if (!this.info() || this.#session !== session) return refused(403, "agent control is not on");
    let asked;
    try { asked = request(body); }
    catch (error) { return refused(400, error.message, "invalid-args"); }
    const page = this.page(target);
    if (!page) return refused(409, "no viewer page is ready to run the command", "no-page");
    const now = this.now();
    session.taken = session.taken.filter((at) => now - at < 1000);
    if (session.taken.length >= PER_SECOND) return refused(429, "10 requests came in the last second: ask again in a moment", "too-fast");
    if (session.queue.length + Number(session.running) >= QUEUE) return refused(429, "16 requests wait already: ask again when one is answered", "full");
    this.#expire(session);
    // The result record can outlive the queued request and its webview.
    const entry = { id: ++session.id, doneAt: null };
    entry.answer = new Promise((resolve) => { entry.resolve = resolve; });
    session.taken.push(now);
    session.entries.set(entry.id, entry);
    const job = { entry, asked, page, generation: page.generation };
    session.queue.push(job);
    job.unsubscribe = page.onInvalidate?.((answer) => {
      const index = session.queue.indexOf(job);
      if (index < 0 || this.#session !== session) return;
      session.queue.splice(index, 1);
      this.#finish(session, entry, answer);
    });
    void this.#run(session);
    return { entry };
  }

  async #run(session) {
    if (session.running || this.#session !== session) return;
    session.running = true;
    while (session.queue.length && this.#session === session) {
      const { entry, asked, page, generation, unsubscribe } = session.queue.shift();
      unsubscribe?.();
      let answer;
      try {
        answer = await page.call(asked, session.abort.signal, generation);
        if (!record(answer) || Buffer.byteLength(JSON.stringify(answer)) > MAX_BODY) {
          answer = agentFailure("failed", "the answer must be an object of at most 1 MiB");
        }
      } catch {
        answer = agentFailure("failed", "the viewer page could not answer the command");
      }
      if (this.#session === session) this.#finish(session, entry, answer);
    }
    session.running = false;
  }

  #finish(session, entry, answer) {
    entry.doneAt = this.now();
    entry.expiry = setTimeout(() => session.entries.delete(entry.id), this.kept);
    entry.expiry.unref();
    entry.resolve(answer);
    entry.resolve = null;
  }

  #expire(session) {
    const now = this.now();
    for (const [id, entry] of session.entries) {
      if (entry.doneAt !== null && now - entry.doneAt >= this.kept) {
        clearTimeout(entry.expiry);
        session.entries.delete(id);
      }
    }
  }

  async #waitFor(entry) {
    let timer;
    const pending = new Promise((resolve) => {
      timer = setTimeout(() => resolve({ status: 202, body: { id: entry.id, pending: true } }), this.wait);
      timer.unref();
    });
    try {
      return await Promise.race([entry.answer.then((body) => ({ status: 200, body })), pending]);
    } finally { clearTimeout(timer); }
  }

  async #respond(session, input) {
    const headers = input.headersDistinct;
    const host = headers.host;
    if (host?.length !== 1 || !LOOPBACK_HOST.test(host[0])) return refused(403, "the control address must name this machine");
    const [pathname] = input.url.split("?", 1);
    if (!["/control", "/control/result", "/control/health"].includes(pathname)) return refused(404, "this listener serves agent control only");
    const post = pathname === "/control" && input.method === "POST";
    const readOnly = pathname !== "/control" && ["GET", "HEAD"].includes(input.method);
    if (!post && !readOnly) {
      return refused(405, "POST /control, GET /control/result?id=, or GET /control/health");
    }
    // Check every occurrence before accepting either spelling of the credential.
    const tokens = headers["x-rnl-control"] ?? [];
    const authorization = headers.authorization ?? [];
    if (headers.origin || this.#session !== session || !(tokens.length || authorization.length)
      || !tokens.every(token => this.accepts(token))
      || !authorization.every(value => /^Bearer /i.test(value) && this.accepts(value.slice("Bearer ".length)))) {
      return refused(403, "the control token is not this session's");
    }
    if (Number(input.headers["content-length"]) > MAX_BODY) return refused(413, "the body is too large");
    if (pathname === "/control/health") return { status: 200, body: { ok: true, ready: Boolean(this.page()) } };
    if (pathname === "/control/result") {
      const id = new URLSearchParams(input.url.slice(pathname.length)).get("id") ?? "";
      if (!/^\d+$/.test(id) || !Number.isSafeInteger(Number(id))) return refused(400, "id is the number of a request");
      this.#expire(session);
      const entry = session.entries.get(Number(id));
      return entry ? this.#waitFor(entry) : refused(404, "no such control request or its answer expired");
    }
    if (!/^application\/json/i.test(input.headers["content-type"] ?? "")) return refused(415, "the body is JSON");
    const read = await readBody(input);
    if (read.status) return read;
    const queued = this.#enqueue(session, read.body);
    return queued.entry ? this.#waitFor(queued.entry) : queued;
  }
}

/** VS Code decodes Uri.query once. Make args the final field so JSON can contain ampersands. */
export function uriCommand(uri, scheme, authority, accepts) {
  const match = uri.scheme === scheme && uri.authority === authority && uri.path === "/run" && !uri.fragment
    && /^token=([0-9a-f]{64})&command=([a-z0-9-]+)(?:&args=([\s\S]*))?$/.exec(uri.query);
  if (!match || !accepts(match[1])) throw new Error("The RNL Viewer control link was refused.");
  if (Buffer.byteLength(uri.query) > MAX_BODY) throw new Error("The RNL Viewer control link is too large.");
  return { command: match[2], args: match[3] === undefined ? {} : JSON.parse(match[3]) };
}
