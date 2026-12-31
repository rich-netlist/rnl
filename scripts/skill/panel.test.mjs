import assert from "node:assert/strict";
import fs from "node:fs";
import os from "node:os";
import { once } from "node:events";
import { createServer } from "node:http";
import { spawn, spawnSync } from "node:child_process";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  assetForPlatform,
  compareSemver,
  createPushHeaderFilter,
  extractPortAndKey,
  mergeNoProxy,
  normalizeExecArgs,
  parseSemver,
  parseSha256Sums,
  redactPanelLine,
  selectLatestViewerTag,
} from "../../skills/rnl/scripts/panel.mjs";

const HERE = path.dirname(fileURLToPath(import.meta.url));
const SCRIPT = path.resolve(HERE, "../../skills/rnl/scripts/panel.mjs");

test("parseSemver handles versions, Windows 4-part versions, and --serve --version lines", () => {
  assert.deepEqual(parseSemver("0.6.6"), { major: 0, minor: 6, patch: 6, prerelease: "", raw: "0.6.6" });
  assert.deepEqual(parseSemver("v0.6.6.0"), { major: 0, minor: 6, patch: 6, prerelease: "", raw: "0.6.6" });
  assert.deepEqual(parseSemver("viewer-v1.2.3"), { major: 1, minor: 2, patch: 3, prerelease: "", raw: "1.2.3" });
  assert.equal(parseSemver("rnl-viewer --serve 0.6.6 (core 0.6.7 7647c57)\n")?.raw, "0.6.6");
  assert.equal(parseSemver("rnl-viewer-local 0.6.6 (core 0.6.7 7647c57)")?.raw, "0.6.6");
  assert.equal(parseSemver("0.6.6-rc.1")?.raw, "0.6.6-rc.1");
  assert.equal(parseSemver(""), null);
  assert.equal(parseSemver("not a version"), null);
});

test("compareSemver orders releases and prereleases", () => {
  assert.ok(compareSemver("0.6.7", "0.6.6") > 0);
  assert.ok(compareSemver("0.6.6", "0.6.5") > 0);
  assert.equal(compareSemver("0.6.6.0", "0.6.6"), 0);
  assert.ok(compareSemver("0.6.6-rc.1", "0.6.6") < 0);
  assert.ok(compareSemver("0.6.6-rc.10", "0.6.6-rc.2") > 0);
  assert.ok(compareSemver("1.0.0", "0.99.99") > 0);
});

test("assetForPlatform picks portable assets and rejects invalid tags", () => {
  const win = assetForPlatform("viewer-v0.6.6", "win32", "x64");
  assert.equal(win.supported, true);
  assert.equal(win.kind, "zip");
  assert.equal(win.asset, "RNL-Viewer-0.6.6-with-packages-windows-x64.zip");

  const lin = assetForPlatform("viewer-v0.6.6", "linux", "x64");
  assert.equal(lin.supported, true);
  assert.equal(lin.kind, "tgz");
  assert.equal(lin.asset, "rnl-viewer-local-0.6.6-linux-x86_64-with-packages.tar.gz");

  const mac = assetForPlatform("viewer-v0.6.6", "darwin", "arm64");
  assert.equal(mac.supported, false);
  assert.equal(mac.reason, "manual-install-required");
  assert.equal(mac.asset, "RNL-Viewer-0.6.6-with-packages-macos-arm64.dmg");
  const intel = assetForPlatform("viewer-v0.7.2", "darwin", "x64");
  assert.equal(intel.asset, "RNL-Viewer-0.7.2-with-packages-macos-x86_64.dmg");

  const other = assetForPlatform("viewer-v0.6.6", "linux", "arm64");
  assert.equal(other.supported, false);
  assert.equal(other.reason, "unsupported-platform");

  assert.throws(() => assetForPlatform("core-v0.6.7", "win32", "x64"));
  assert.throws(() => assetForPlatform("viewer-v0.6.6/../x", "win32", "x64"));
});

test("parseSha256Sums matches unique entries and rejects missing or duplicate ones", () => {
  const sum = "a".repeat(64);
  const other = "b".repeat(64);
  const text = `${other}  other.zip\r\n${sum.toUpperCase()}  ./RNL-Viewer-0.6.6-with-packages-windows-x64.zip\r\n`;
  assert.equal(parseSha256Sums(text, "RNL-Viewer-0.6.6-with-packages-windows-x64.zip"), sum);
  assert.equal(parseSha256Sums(`${sum} *foo.tar.gz\n`, "foo.tar.gz"), sum);
  assert.throws(() => parseSha256Sums(text, "missing.zip"));
  assert.throws(() => parseSha256Sums(`${sum}  dup.zip\n${other}  dup.zip\n`, "dup.zip"));
});

test("extractPortAndKey parses loopback URLs and panel header lines and rejects non-loopback hosts", () => {
  assert.deepEqual(
    extractPortAndKey("http://127.0.0.1:45123/?shell=panel&lang=zh-CN#k=abcdef123456\npanel: port=45123 key=abcdef123456\n"),
    { port: 45123, key: "abcdef123456" },
  );
  assert.deepEqual(
    extractPortAndKey("http://localhost:8080/?shell=panel#k=ABCDEF_1234-"),
    { port: 8080, key: "ABCDEF_1234-" },
  );
  assert.deepEqual(
    extractPortAndKey("panel: port=9001 key=0123456789abcdef"),
    { port: 9001, key: "0123456789abcdef" },
  );
  assert.deepEqual(extractPortAndKey("http://127.0.0.1:9002/?shell=panel"), { port: 9002, key: null });
  assert.throws(() => extractPortAndKey("https://127.0.0.1:9002/?shell=panel#k=0123456789"));
  assert.throws(() => extractPortAndKey("http://example.com:9002/?shell=panel#k=0123456789"));
  assert.throws(() => extractPortAndKey("http://127.0.0.1:9002/?shell=panel#k=short"));
});

test("normalizeExecArgs promotes only known numeric/array keys with valid JSON", () => {
  assert.deepEqual(
    normalizeExecArgs([
      { flag: "--arg", value: "name=#M1" },
      { flag: "--arg", value: "text=123" },
      { flag: "--arg", value: "factor=2" },
      { flag: "--arg", value: "zoom=1.5" },
      { flag: "--arg", value: "center=[10,15]" },
      { flag: "--arg", value: "bounds=[0,0,100,50]" },
      { flag: "--arg", value: "offset=0" },
      { flag: "--arg", value: "limit=null" },
      { flag: "--arg", value: "factor=not-json" },
      { flag: "--arg", value: "zoom=1e999" },
      { flag: "--json", value: "custom={\"a\":1}" },
    ]),
    [
      "--arg", "name=#M1",
      "--arg", "text=123",
      "--json", "factor=2",
      "--json", "zoom=1.5",
      "--json", "center=[10,15]",
      "--json", "bounds=[0,0,100,50]",
      "--json", "offset=0",
      "--json", "limit=null",
      "--arg", "factor=not-json",
      "--arg", "zoom=1e999",
      "--json", "custom={\"a\":1}",
    ],
  );
  assert.throws(() => normalizeExecArgs([{ flag: "--arg", value: "missing-equals" }]));
});

test("mergeNoProxy appends loopback hosts without duplicating or overriding wildcard", () => {
  assert.equal(mergeNoProxy({}).NO_PROXY, "127.0.0.1,localhost");
  assert.equal(mergeNoProxy({ no_proxy: "LOCALHOST,internal.test" }).NO_PROXY, "LOCALHOST,internal.test,127.0.0.1");
  assert.equal(mergeNoProxy({ NO_PROXY: "*" }).no_proxy, "*");
});

test("selectLatestViewerTag ignores core/spec tags, drafts, and prereleases", () => {
  const tag = selectLatestViewerTag([
    { tag_name: "core-v0.6.7", draft: false, prerelease: false },
    { tag_name: "spec-0.4-r4", draft: false, prerelease: false },
    { tag_name: "viewer-v0.7.0", draft: true, prerelease: false },
    { tag_name: "viewer-v0.6.8-rc.1", draft: false, prerelease: true },
    { tag_name: "viewer-v0.6.5", draft: false, prerelease: false },
    { tag_name: "viewer-v0.6.10", draft: false, prerelease: false },
    { tag_name: "viewer-v0.6.6", draft: false, prerelease: false },
  ]);
  assert.equal(tag, "viewer-v0.6.10");
});

test("CLI --help prints usage and exits 0; --key on argv is rejected", () => {
  const help = spawnSync(process.execPath, [SCRIPT, "--help"], { encoding: "utf8", windowsHide: true });
  assert.equal(help.status, 0);
  assert.match(help.stdout, /usage: node scripts\/panel\.mjs/);

  const bad = spawnSync(process.execPath, [SCRIPT, "pull", "--port", "1234", "--key", "secret1234"], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(bad.status, 2);
  const payload = JSON.parse(bad.stdout);
  assert.equal(payload.ok, false);
  assert.match(payload.error, /RNL_PANEL_KEY/);
  assert.doesNotMatch(bad.stdout, /secret1234/);

  const oldTag = spawnSync(process.execPath, [SCRIPT, "install", "--tag", "viewer-v0.6.5"], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(oldTag.status, 2);
  assert.match(JSON.parse(oldTag.stdout).error, /below minimum/);

  const missingFile = spawnSync(process.execPath, [SCRIPT, "push", path.join(HERE, "does-not-exist.sp")], {
    encoding: "utf8",
    windowsHide: true,
  });
  assert.equal(missingFile.status, 1);
  assert.equal(JSON.parse(missingFile.stdout).code, "not-found");

  const sampleSp = path.resolve(HERE, "../../skills/rnl/examples/solver-cs-amp.sp");
  const samePath = spawnSync(
    process.execPath,
    [SCRIPT, "push", "--url-file", "same.url", "--from-url-file", "./same.url", sampleSp],
    { encoding: "utf8", windowsHide: true },
  );
  assert.equal(samePath.status, 2);
  assert.match(JSON.parse(samePath.stdout).error, /same path/i);

  const missingFrom = spawnSync(
    process.execPath,
    [SCRIPT, "push", "--from-url-file", path.join(HERE, "no-such-session.url"), sampleSp],
    { encoding: "utf8", windowsHide: true },
  );
  assert.equal(missingFrom.status, 2);
  assert.equal(JSON.parse(missingFrom.stdout).ok, false);
});

test("redactPanelLine masks #k= and key= tokens", () => {
  const s = redactPanelLine("http://127.0.0.1:4000/?shell=panel#k=supersecret99 panel: port=4000 key=supersecret99");
  assert.doesNotMatch(s, /supersecret99/);
  assert.match(s, /#k=\[REDACTED\]/);
  assert.match(s, /key=\[REDACTED\]/);
});

test("createPushHeaderFilter redacts headers across split chunks, CRLF, reuse, and error paths", () => {
  const secret = "s3cr3t_token_xyz";
  const run = (chunks, opts = {}) => {
    let out = "";
    const writes = [];
    const aborts = [];
    const f = createPushHeaderFilter({
      ...opts,
      writeFile: (dest, content) => {
        if (opts.failWrite) throw new Error("disk full");
        writes.push({ dest, content });
      },
      writeStdout: (t) => { out += t; },
      onAbort: (code, msg) => aborts.push({ code, msg }),
    });
    for (const c of chunks) f.push(c);
    f.end();
    return { out, writes, aborts };
  };

  // Fresh push with --url-file, split mid-line with CRLF
  const fresh = run(
    ["http://127.0.0.1:5001/?shell=panel#k=", `${secret}\r\npanel: port=5001 `, `key=${secret}\r\n{"ok":true,"op":"push"}\n`],
    { urlFile: "/tmp/p.url", reused: false },
  );
  assert.doesNotMatch(fresh.out, new RegExp(secret));
  assert.equal(fresh.writes.length, 1);
  assert.equal(fresh.writes[0].dest, "/tmp/p.url");
  assert.match(fresh.writes[0].content, new RegExp(secret));
  const lines = fresh.out.trim().split("\n").map((l) => JSON.parse(l));
  assert.deepEqual(lines[0], { ok: true, ready: true, port: 5001, urlFile: "/tmp/p.url" });
  assert.deepEqual(lines[1], { ok: true, op: "push" });
  assert.equal(fresh.aborts.length, 0);

  // Re-push without --url-file: redacts stdout and writes nothing
  const reuse = run(
    [`http://127.0.0.1:5002/?shell=panel#k=${secret}\npanel: port=5002 key=${secret}\n`],
    { urlFile: null, reused: true },
  );
  assert.doesNotMatch(reuse.out, new RegExp(secret));
  assert.equal(reuse.writes.length, 0);
  assert.deepEqual(JSON.parse(reuse.out.trim()), { ok: true, ready: true, port: 5002, reused: true });

  // Fresh --redact without --url-file
  const redacted = run(
    [`http://127.0.0.1:5003/?shell=panel#k=${secret}\npanel: port=5003 key=${secret}\n`],
    { urlFile: null, reused: false },
  );
  assert.doesNotMatch(redacted.out, new RegExp(secret));
  assert.deepEqual(JSON.parse(redacted.out.trim()), { ok: true, ready: true, port: 5003 });

  // Premature EOF after line 1 must not leak raw key
  const eof = run([`http://127.0.0.1:5004/?shell=panel#k=${secret}\n`], { reused: true });
  assert.doesNotMatch(eof.out, new RegExp(secret));
  assert.equal(eof.aborts[0].code, "protocol");

  // Malformed line 2 must not leak raw key
  const bad2 = run([`http://127.0.0.1:5005/?shell=panel#k=${secret}\nnot-a-header\n`], { reused: true });
  assert.doesNotMatch(bad2.out, new RegExp(secret));
  assert.equal(bad2.aborts[0].code, "protocol");

  // Write failure aborts with io and never leaks raw key
  const ioErr = run(
    [`http://127.0.0.1:5006/?shell=panel#k=${secret}\npanel: port=5006 key=${secret}\n`],
    { urlFile: "/tmp/p.url", failWrite: true },
  );
  assert.doesNotMatch(ioErr.out, new RegExp(secret));
  assert.equal(ioErr.aborts[0].code, "io");
  assert.match(ioErr.aborts[0].msg, /disk full/);

  // Non-URL JSON error line passes through
  const errLine = run([`{"ok":false,"code":"usage","error":"bad arg"}\n`], { reused: true });
  assert.equal(errLine.out, `{"ok":false,"code":"usage","error":"bad arg"}\n`);
  assert.equal(errLine.aborts.length, 0);
});

test("manifest push has an exclusive file operand and an optional entry", () => {
  for (const args of [["--entry", "a.sp", "board.sp"], ["--manifest", "board.json", "a.sp"]]) {
    const result = spawnSync(process.execPath, [SCRIPT, "push", ...args], { encoding: "utf8", windowsHide: true });
    assert.notEqual(result.status, 0);
    assert.match(result.stdout + result.stderr, /--manifest/);
  }
});

// Exercise the CLI in a separate process without inheriting a developer's session.
const secret = "test-credential-123456";
function folder(t) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "rnl-session-"));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  return dir;
}

async function cli(args, env = {}, prefix = [SCRIPT], cwd) {
  const child = spawn(process.execPath, [...prefix, ...args], {
    cwd,
    env: { ...process.env, RNL_VIEWER_SESSION: "", RNL_PANEL_URL: "", RNL_CONTROL_TOKEN: secret, ...env },
    windowsHide: true,
  });
  let out = "", err = "";
  child.stdout.setEncoding("utf8").on("data", s => { out += s; });
  child.stderr.setEncoding("utf8").on("data", s => { err += s; });
  const [status] = await once(child, "close");
  assert.doesNotMatch(out, /test-credential-123456|#k=/);
  assert.equal(err, "");
  const result = JSON.parse(out);
  assert.equal(status === 0, result.ok, out);
  return result;
}

async function bridge(t, handle) {
  const server = createServer(async (req, res) => {
    assert.equal(req.headers.authorization, "Bearer " + secret);
    let text = "";
    for await (const chunk of req) text += chunk;
    const data = await handle(req.url, text ? JSON.parse(text) : null);
    if (!data) return req.socket.destroy();
    res.writeHead(data.pending ? 202 : data.reason === "too-fast" ? 429 : 200, { "Content-Type": "application/json" });
    res.end(JSON.stringify(data));
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  t.after(() => server.close());
  return "http://localhost:" + server.address().port;
}

test("VS Code credentials work with explicit control targets and never select one", async t => {
  const session = path.join(folder(t), "session.json");
  const url = await bridge(t, (route, body) => {
    if (route === "/control/health") return { ok: true, ready: true };
    if (body.state) return { ok: true, result: { file: { path: "top.sp" }, circuit: "top" } };
    if (body.command === "list-comments") return { ok: true, result: { total: 0, comments: [], offset: 0 } };
    return { ok: true, result: body.command };
  });
  const env = { RNL_CONTROL_TOKEN: undefined, RNL_VIEWER_CONTROL: secret, RNL_VIEWER_CONTROL_URL: url };
  const save = ["session", "save", "--session-file", session, "--url", url, "--check"];
  const status = ["session", "status", "--control-url", url];
  assert.equal((await cli(save, env)).ready, true);
  assert.equal((await cli(["exec", "fit", "--control-url", url], env)).result, "fit");
  assert.equal((await cli(["review", "--control-url", url], env)).returned, 0);
  assert.equal((await cli(["sync", "--control-url", url], env)).reloaded, true);
  assert.equal((await cli(status, { ...env, RNL_CONTROL_TOKEN: "" })).ready, true);
  assert.equal((await cli(["session", "status"], { ...env, RNL_PANEL_KEY: "" })).ok, false);
  for (const args of [save, status]) {
    assert.equal((await cli(args, { ...env, RNL_CONTROL_TOKEN: secret, RNL_VIEWER_CONTROL: "other" })).ready, true);
    for (const CUSTOM of ["", undefined]) {
      const result = await cli([...args, "--token-env", "CUSTOM"], { ...env, RNL_CONTROL_TOKEN: secret, CUSTOM });
      assert.equal(result.ok, false);
    }
  }
});

test("an explicit token variable cannot silently defer to stored credentials", async t => {
  const file = path.join(folder(t), "control.json");
  const url = await bridge(t, () => ({ ok: true, ready: true }));
  const env = { ...process.env, CUSTOM: secret, RNL_VIEWER_SESSION: "" };
  const saved = await cli(["session", "save", "--url", url, "--session-file", file, "--token-env", "CUSTOM"], env);
  assert.equal(saved.ok, true);
  for (const target of [["--session-file", file], []]) {
    const child = spawn(process.execPath, [SCRIPT, "session", "status", ...target, "--token-env", "CUSTOM"], {
      env: { ...env, RNL_VIEWER_SESSION: target.length ? "" : file }, windowsHide: true,
    });
    let output = "";
    child.stdout.on("data", chunk => { output += chunk; });
    const [status] = await once(child, "close");
    assert.equal(status, 2);
    assert.match(JSON.parse(output).error, /--token-env requires --control-url/);
  }
});

test("private session save, discovery, health, control exec polling and reload", async t => {
  const file = path.join(folder(t), "session.json");
  const calls = [];
  let polls = 0;
  const url = await bridge(t, async (route, body) => {
    if (route === "/control/health") return { ok: true, ready: true };
    if (route === "/control/result?id=7") {
      polls++;
      return { ok: true, result: "done" };
    }
    calls.push(body);
    if (body.state) return { ok: true, result: { file: { path: path.resolve("one.sp") }, circuit: "demo" } };
    if (body.command === "set-setting") return { ok: true, result: body.args };
    await new Promise(resolve => setTimeout(resolve, 200));
    if (body.command === "reload") return { ok: true };
    return { pending: true, id: 7 };
  });
  assert.equal((await cli(["session", "save", "--url", url, "--session-file", file, "--check"])).ready, true);
  if (process.platform !== "win32") assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  const env = { RNL_VIEWER_SESSION: file };
  assert.equal((await cli(["session", "status"], env)).kind, "control");
  assert.equal((await cli(["exec", "list-comments", "--arg", "withMarks=true", "--arg", "withContext=false"], env)).result, "done");
  assert.deepEqual(calls[0].args, { withMarks: true, withContext: false });
  assert.equal((await cli(["sync", "one.sp"], env)).reloaded, true);
  assert.deepEqual(calls.slice(-3), [{ state: true }, { command: "reload" }, { state: true }]);
  assert.equal(polls, 1);
  const setting = await cli(["exec", "set-setting", "--arg", "key=auto-include", "--arg", "value=false"], env);
  assert.deepEqual(setting.result, { key: "auto-include", value: false });
  assert.equal((await cli(["--token=" + secret])).ok, false);
  assert.equal((await cli(["sync", "two.sp"], env)).code, "stale");
  assert.equal((await cli(["session", "status", "--control-url", url, "--token-env", "TEST_TOKEN"], { TEST_TOKEN: secret })).ready, true);
  for (const args of [["--token", secret], ["--token=" + secret], ["--key", secret], ["--control-url", "http://example.org:8888"]]) {
    assert.equal((await cli(["session", "status", ...args])).ok, false);
  }
});

test("review joins stable pages and protects inputs on export", async t => {
  const dir = folder(t);
  const [session, source, out] = ["session", "one.sp", "bundle.json"].map(f => path.join(dir, f));
  fs.writeFileSync(source, "original");
  let stale = null, empty = false;
  const url = await bridge(t, (_, { state, command, args }) => {
    if (state) return { ok: true, result: { file: { path: "top.sp" } } };
    assert.equal(command, "list-comments");
    const offset = args.offset;
    return { ok: true, result: {
      level: stale === "level" && offset ? "child" : "top",
      host: stale === "host" && offset ? "spectre" : "spice", offset, total: 2,
      revision: { document_sha256: stale === "hash" && offset ? "second" : "first", sources: [{ path: source }] },
      comments: empty ? [] : [{ id: offset, marks: args.withMarks, context: args.withContext }],
      ...(offset ? {} : { truncated: true }),
    } };
  });
  await cli(["session", "save", "--session-file", session, "--url", url]);
  const review = (...args) => cli(["review", "--session-file", session, ...args]);
  const meta = await review("--json-out", out);
  assert.equal(meta.returned, 2);
  assert.equal(meta.bytes, fs.statSync(out).size);
  assert.equal(meta.comments, undefined);
  const data = JSON.parse(fs.readFileSync(out, "utf8"));
  assert.deepEqual(data.comments.map(c => c.id), [0, 1]);
  assert.ok(data.comments.every(c => c.marks && c.context));
  assert.equal(data.truncated, undefined);
  const one = await review("--limit", "1", "--no-context", "--no-marks");
  assert.deepEqual(one.comments, [{ id: 0, context: false, marks: false }]);
  for (const target of [source, session]) assert.equal((await review("--json-out", target)).ok, false);
  assert.equal(fs.readFileSync(source, "utf8"), "original");
  for (stale of ["hash", "level", "host"]) {
    assert.equal((await review()).code, "stale");
  }
  empty = true;
  assert.equal((await review()).code, "busy");
});

// Substitute only the viewer process so the real CLI parser, environment and wire format run on all platforms.
const panelStub = [
  "--input-type=module", "-e", `
    import child from "node:child_process";
    import { syncBuiltinESMExports } from "node:module";
    import { pathToFileURL } from "node:url";
    const replies = JSON.parse(process.env.REPLIES);
    child.spawnSync = (_, args, opts) => {
      if (args.includes("--version") || args.includes("-NoProfile")) return { status: 0, stdout: "0.7.1" };
      const [op, response, command] = replies.shift();
      if (command && !args.includes(command)) throw Error("unexpected panel command");
      if (!args.includes(op) || opts.env.RNL_PANEL_KEY !== process.env.TEST_KEY || args.includes(process.env.TEST_KEY)) throw Error("bad panel invocation");
      if (op === "--panel-push" && !args.includes("--no-browser")) throw Error("expected --no-browser");
      if (op === "--panel-pull" && !response.files && !args.includes("--out")) throw Error("expected --out");
      const text = JSON.stringify(response);
      return { status: response.ok ? 0 : 1, stdout: opts.encoding ? text : Buffer.from(text) };
    };
    syncBuiltinESMExports();
    const script = process.argv[1];
    process.argv[1] = "panel-test-driver";
    const { main } = await import(pathToFileURL(script));
    process.exitCode = await main(process.argv.slice(2));
    if (replies.length) throw Error("unused responses");
  `, SCRIPT,
];

function panelCli(args, replies, cwd) {
  return cli(args, { REPLIES: JSON.stringify(replies), TEST_KEY: secret, RNL_VIEWER: process.execPath }, panelStub, cwd);
}

test("panel review protects the current sources after sync and without revision data", async t => {
  const a = folder(t), b = folder(t);
  const sessionFile = path.join(a, "session.json"), legacy = path.join(a, "old.url");
  const header = "http://127.0.0.1:5001/?shell=panel#k=" + secret + "\npanel: port=5001 key=" + secret + "\n";
  fs.writeFileSync(legacy, header);
  for (const dir of [a, b]) fs.writeFileSync(path.join(dir, "top.sp"), "original");
  createPushHeaderFilter({ sessionFile, entry: path.join(a, "top.sp"), writeStdout() {}, onAbort: assert.fail }).push(header);
  const sync = await panelCli(["sync", "--session-file", sessionFile, "top.sp"], [
    ["--panel-push", { ok: true, result: { reloaded: true, rev: 2, entry: path.join(b, "top.sp") } }],
  ], b);
  assert.ok(sync.reloaded);
  const review = ["review", "--json-out", "top.sp"];
  const page = { offset: 0, total: 1, comments: [{}], revision: { sources: [{ path: "top.sp" }] } };
  const denied = await panelCli([...review, "--session-file", sessionFile], [
    ["--panel-exec", { ok: true, result: page }, "list-comments"],
  ], b);
  assert.match(denied.error, /overwrite/);
  const empty = ["--panel-exec", { ok: true, result: { offset: 0, total: 0, comments: [] } }, "list-comments"];
  const state = ["--panel-exec", { ok: true, result: { file: { path: "top.sp" }, files: ["top.sp", "leaf.inc"] } }, "state"];
  for (const file of ["top.sp", "leaf.inc"]) {
    const result = await panelCli(["review", "--url-file", legacy, "--no-context", "--json-out", file], [empty, state], b);
    assert.match(result.error, /overwrite/);
  }
  assert.equal(fs.readFileSync(path.join(b, "top.sp"), "utf8"), "original");
});

test("panel exec and pull redact only the active credential in JSON string values", async t => {
  const file = path.join(folder(t), "session.url");
  fs.writeFileSync(file, "panel: port=5001 key=" + secret);
  const text = '* @RNL { key="value" } key=ordinary';
  const row = { text, message: text + " #k=" + secret + " key=" + secret + " " + secret };
  for (const op of ["exec", "pull"]) {
    const args = op === "exec" ? ["exec", "list-comments"] : ["pull"];
    const result = await panelCli([...args, "--url-file", file], [
      ["--panel-" + op, { ok: true, files: [row] }],
    ]);
    assert.equal(result.files[0].text, text);
    assert.ok(result.files[0].message.startsWith(text));
  }
});

test("legacy and JSON panel discovery, pull before review, bounded sync retries", async t => {
  const dir = folder(t);
  const file = path.join(dir, "session");
  const legacy = path.join(dir, "old.url");
  const header = "http://127.0.0.1:5001/?shell=panel#k=" + secret + "\npanel: port=5001 key=" + secret + "\n";
  fs.writeFileSync(legacy, header);
  let ready = "";
  createPushHeaderFilter({ sessionFile: file, entry: "one.sp", writeStdout: line => { ready += line; }, onAbort: assert.fail }).push(header);
  assert.doesNotMatch(ready, /test-credential|#k=/);
  assert.equal(JSON.parse(fs.readFileSync(file, "utf8")).key, secret);
  if (process.platform !== "win32") assert.equal(fs.statSync(file).mode & 0o777, 0o600);
  for (const target of [file, legacy]) assert.equal((await cli(["session", "status", "--url-file", target])).kind, "panel");
  for (const flag of ["--url-file", "--from-url-file"]) {
    const bad = await cli(["push", SCRIPT, flag, legacy, "--session-file", legacy]);
    assert.equal(bad.ok, false);
    assert.equal(fs.readFileSync(legacy, "utf8"), header);
  }
  const run = (args, replies) => panelCli([...args, "--session-file", file], replies);
  const pull = ["--panel-pull", { ok: true, pendingCount: 1 }];
  const page = ["--panel-exec", { ok: true, result: { offset: 0, total: 0, comments: [] } }];
  assert.equal((await run(["review"], [page])).returned, 0);
  const pages = [0, 1].map(offset => ["--panel-exec", { ok: true, result: {
    level: "demo", host: "spice", offset, total: 2, comments: [{ id: offset }],
  } }]);
  assert.equal((await run(["review"], pages)).returned, 2);
  assert.deepEqual((await run(["exec", "list-comments"], [page])).result.comments, []);
  const output = path.join(dir, "out.rnl");
  assert.equal((await run(["review", "--pull-out", output], [pull, page])).pulled.pendingCount, 1);
  assert.equal((await run(["review", "--pull-out", output], [["--panel-pull", { ok: false, code: "conflict" }]])).code, "conflict");
  assert.equal((await run(["review", "--pull-out", output, "--json-out", output], [])).ok, false);
  const push = response => ["--panel-push", response];
  const sync = replies => run(["sync", "one.sp", "--retry-delay", "0"], replies);
  const receipt = await sync([push({ ok: false, reason: "busy" }), push({ ok: true, result: { reloaded: true, rev: 3, persisted: false } })]);
  assert.deepEqual([receipt.attempts, receipt.rev, receipt.persisted], [2, 3, false]);
  const echo = ["--panel-exec", { ok: true, result: "http://localhost:5001/#k=" + secret }];
  assert.equal((await run(["exec", "state"], [echo])).ok, true);
  for (const reason of ["pending-comments", "stale", "port-in-use", "not-found"]) {
    assert.equal((await sync([push({ ok: false, reason })])).code, reason);
  }
  assert.equal((await sync([push({ ok: true, result: {} })])).code, "protocol");
  const timeout = push({ ok: false, code: "timeout" });
  assert.equal((await sync([timeout, timeout, timeout])).code, "timeout");
});

test("review protects relative sources across directories, including empty and context-free reviews", async t => {
  const dir = folder(t);
  const top = path.join(dir, "top.sp");
  const dep = path.join(dir, "leaf.inc");
  const report = path.join(dir, "report.json");
  for (const file of [top, dep]) fs.writeFileSync(file, "original");
  let entry = "top.sp";
  const url = await bridge(t, (_, body) => {
    if (body.state) return { ok: true, result: { file: { path: entry }, files: [entry, "leaf.inc"] } };
    const revision = { sources: [{ path: "child.sp" }], comment_files: ["top.comment.rnl"] };
    return { ok: true, result: { total: 0, offset: 0, comments: [], ...(body.args.withContext ? { revision } : {}) } };
  });
  const review = (file, ...extra) => cli(["review", "--control-url", url, "--json-out", file, ...extra]);
  for (const file of [top, dep]) {
    assert.equal((await review(file, "--no-context")).ok, false);
    assert.equal(fs.readFileSync(file, "utf8"), "original");
  }
  for (const name of ["child.sp", "top.comment.rnl"]) assert.equal((await review(path.join(dir, name))).ok, false);
  entry = process.platform === "win32" ? "/" + top.replaceAll("\\", "/") : top;
  assert.equal((await review(top)).ok, false);
  assert.equal((await review(dep)).ok, false);
  assert.equal((await review(report)).ok, true);
  assert.equal((await review(report)).ok, true);
});

test("control sync verifies the file identity and the circuit after reload", async t => {
  let reloads = 0;
  const url = await bridge(t, (_, body) => {
    if (!body.state) {
      reloads++;
      return { ok: true, result: null };
    }
    const file = { path: "top.sp" };
    return { ok: true, result: reloads === 1 ? { file: null } : { file, circuit: reloads > 2 ? "new" : "old" } };
  });
  const sync = (...args) => cli(["sync", "--control-url", url, ...args]);
  assert.equal((await sync("top.sp")).code, "stale");
  assert.equal(reloads, 0);
  assert.equal((await sync()).code, "failed");
  reloads = 2; // Simulate reopening the document before the next refresh.
  assert.equal((await sync()).circuit, "new");
});

test("sync does not retry a broken control connection", async t => {
  let calls = 0;
  const url = await bridge(t, () => { calls++; return null; });
  assert.equal((await cli(["sync", "--control-url", url, "--retry-delay", "0"])).code, "connection");
  assert.equal(calls, 1);
});

test("review retries the same rate-limited page without duplicating comments", async t => {
  let limited = false;
  const url = await bridge(t, (_, { args: { offset } }) => {
    if (offset === 10 && !limited) {
      limited = true;
      return { ok: false, reason: "too-fast" };
    }
    return { ok: true, result: { level: "top", host: "spice", offset, total: 11, comments: [{ id: offset }] } };
  });
  const result = await cli(["review", "--control-url", url]);
  assert.ok(limited);
  assert.deepEqual(result.comments.map(c => c.id), Array.from({ length: 11 }, (_, i) => i));
});

test("a custom panel site cannot contain the session or URL file", async t => {
  const site = folder(t);
  const file = path.join(site, "nested", "private");
  for (const flag of ["--session-file", "--url-file"]) {
    const rejected = await cli(["push", SCRIPT, "--site", site, flag, file]);
    assert.match(rejected.error, /outside --site/);
    assert.equal(fs.existsSync(file), false);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, "panel: port=5001 key=" + secret);
    assert.match((await cli(["sync", SCRIPT, "--site", site, flag, file])).error, /outside --site/);
    fs.unlinkSync(file);
  }
});
