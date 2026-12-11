// Real cross-origin opener and real Worker, using only verified local public packages.
import { createHash } from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import { expect, test } from "../viewer.js";

const base = process.env.RNL_WEB_URL;
const token = "test-launch-token-123456";
let host;
let origin;
const circuit = name => `* ${name}\nR1 in out 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n`;

// The opener's page, on an origin of its own: one server for the tests of a worker, not one for each test. WebKit's first
// request to a new server has now and then gone unanswered until the test's timeout, with no cause found; one server a
// worker makes that far rarer, without proving the cause.
test.beforeAll(async () => {
  host = http.createServer((_, response) => {
    response.writeHead(200, { "Content-Type": "text/html", "Cross-Origin-Opener-Policy": "same-origin-allow-popups" });
    response.end(`<button id="open">Open</button><script>
      window.messages=[]; addEventListener('message', e=>{if(e.data?.rnl===1) messages.push(e.data)});
      document.getElementById('open').onclick=()=>{
        const url=new URL(${JSON.stringify(base)}); url.search=new URLSearchParams({api:'1',origin:location.origin,token:${JSON.stringify(token)}});
        window.target=window.open(url,'rnl-viewer');
      };</script>`);
  });
  await new Promise(resolve => host.listen(0, "127.0.0.1", resolve));
  origin = `http://127.0.0.1:${host.address().port}`;
});
test.afterAll(async () => { host.closeAllConnections(); await new Promise(resolve => host.close(resolve)); });
test.beforeEach(async ({ page }) => { await page.goto(origin); });

async function launch(page) {
  const opened = page.waitForEvent("popup");
  await page.locator("#open").click();
  const viewer = await opened;
  await expect.poll(() => page.evaluate(() => messages.find(m => m.type === "ready"))).toMatchObject({
    token, features: expect.arrayContaining(["requestId", "packages", "opener", "command"]),
    maxOpenBytes: 67108864, maxCommandBytes: 1048576,
  });
  return viewer;
}
async function send(page, message) {
  await page.evaluate(({ message, base, token }) => target.postMessage({ rnl: 1, token, ...message }, new URL(base).origin), { message, base, token });
}
async function result(page, requestId, type) {
  await expect.poll(() => page.evaluate(({ requestId, type }) => messages.find(m => m.requestId === requestId && m.type === type), { requestId, type })).toBeTruthy();
  return page.evaluate(({ requestId, type }) => messages.find(m => m.requestId === requestId && m.type === type), { requestId, type });
}

test("API backgrounds affect only this page while menu choices keep saving the preference", async ({ page }) => {
  const viewer = await launch(page);
  await viewer.evaluate(() => window.viewer.command("background-dark"));
  await send(page, { type: "background", value: "light" });
  await expect(viewer.locator("body")).toHaveAttribute("data-background", "light");
  expect(await viewer.evaluate(() => JSON.parse(localStorage.getItem("background")))).toBe("dark");
  await viewer.reload();
  await expect(viewer.locator("body")).toHaveAttribute("data-background", "dark");
  await viewer.evaluate(() => window.viewer.command("background-light"));
  expect(await viewer.evaluate(() => JSON.parse(localStorage.getItem("background")))).toBe("light");
});

test("the complete Viewer advertises and runs commands with correlated results", async ({ page }) => {
  const viewer = await launch(page);
  const contract = await page.request.get(new URL("/viewer-api.json", base).href);
  expect(await contract.json()).toMatchObject({
    rnl: 1, features: expect.arrayContaining(["command"]), maxCommandBytes: 1048576,
  });
  await send(page, { type: "open", requestId: "source", name: "source.sp", text: circuit("source") });
  await result(page, "source", "loaded");
  await send(page, { type: "command", requestId: "minimal", command: "toggle-minimal" });
  await send(page, { type: "command", requestId: "background", command: "set-setting",
    args: { key: "background", value: "dark" } });
  expect(await result(page, "minimal", "result")).toMatchObject({ rnl: 1, token, ok: true });
  expect(await result(page, "background", "result")).toMatchObject({ ok: true });
  await expect(viewer.locator("#app")).toHaveClass(/\bminimal\b/);
  await expect(viewer.locator("body")).toHaveAttribute("data-background", "dark");
});

test("posted commands refuse paths, downloads and commands for a person", async ({ page }) => {
  await launch(page);
  await send(page, { type: "open", requestId: "source", name: "source.sp", text: circuit("source") });
  await result(page, "source", "loaded");
  for (const [command, args] of [["open", { path: "/example/source.sp" }], ["save", {}], ["about", {}]]) {
    await send(page, { type: "command", requestId: command, command, args });
    expect(await result(page, command, "result")).toMatchObject({ ok: false, reason: "refused" });
  }
  await send(page, { type: "command", requestId: "bad-args", command: "set-setting", args: { key: true } });
  expect(await result(page, "bad-args", "result")).toMatchObject({ ok: false, reason: "invalid-args" });
});

test("invalid command envelopes return an error without reflecting an invalid request ID", async ({ page }) => {
  await launch(page);
  await send(page, { type: "command", requestId: "x".repeat(129), command: "fit" });
  const unidentified = await result(page, undefined, "error");
  expect(unidentified).toMatchObject({ reason: "invalid" });
  expect(unidentified).not.toHaveProperty("requestId");
  for (const message of [{ requestId: "bad-command", command: 42 }, { requestId: "bad-args", command: "fit", args: [] }]) {
    await send(page, { type: "command", ...message });
    expect(await result(page, message.requestId, "error")).toMatchObject({ reason: "invalid" });
  }
  await send(page, { type: "command", requestId: "large-command", command: "find", args: { text: "x".repeat(1048576) } });
  expect(await result(page, "large-command", "error")).toMatchObject({
    reason: "invalid", message: expect.stringContaining("1048576 bytes (1 MiB)"),
  });
});

test("a complete Viewer imports exact packages and asks before replacing unsaved text", async ({ page, browserName }) => {
  const viewer = await launch(page);
  const text = fs.readFileSync(new URL("../inputs/missing-canvas-package.sp", import.meta.url), "utf8");
  await send(page, { type: "open", requestId: "first", name: "canvas.sp", text,
    packages: [{ name: "analog-canvas-extensions", version: "0.7" }] });
  expect(await result(page, "first", "loaded")).toMatchObject({ errors: 0 });
  await expect(viewer.locator("#canvas > svg")).toBeVisible();
  await viewer.locator("#tab-files").click();
  await expect(viewer.getByRole("button", { name: "Open analog-canvas-extensions 0.7", exact: true })).toBeVisible();
  await viewer.locator("#tab-netlist").click();
  await viewer.evaluate(() => window.viewer.command("toggle-edit"));
  const editor = viewer.locator("#source textarea").first();
  await editor.fill(text.replace("E1", "E2"));
  const edited = await editor.inputValue();
  expect(edited).toContain("E2 b 0 a 0 2");
  await send(page, { type: "command", requestId: "discard", command: "discard-edits" });
  expect(await result(page, "discard", "result")).toMatchObject({
    ok: true, waiting: true, dialog: { title: "Discard Changes" },
  });
  await viewer.getByRole("button", { name: "Cancel", exact: true }).click();
  expect(await editor.inputValue()).toBe(edited);
  await send(page, { type: "open", requestId: "decline", name: "new.sp", text: circuit("new") });
  await expect(viewer.getByRole("dialog")).toBeVisible();
  await viewer.getByRole("button", { name: "Cancel", exact: true }).click();
  expect(await result(page, "decline", "error")).toMatchObject({ reason: "declined" });
  expect(await editor.inputValue()).toBe(edited);
  await send(page, { type: "open", requestId: "accept", name: "new.sp", text: circuit("new") });
  await viewer.getByRole("button", { name: "Discard Changes", exact: true }).click();
  await result(page, "accept", "loaded");
  await expect(viewer.locator("#source textarea:visible")).toHaveValue(circuit("new"));
  if (browserName === "chromium") await viewer.screenshot({ path: "test-results/api-full-viewer.png" });
  // The existing same-origin session mechanism must still work when its source is an API tab.
  const copied = viewer.waitForEvent("popup");
  await viewer.evaluate(() => window.viewer.command("new-window"));
  const duplicate = await copied;
  await expect(duplicate.locator("#source")).toContainText("* new");
  expect(new URL(duplicate.url()).searchParams.has("api")).toBe(false);
  expect(await duplicate.evaluate(() => window.opener)).toBeNull();
});

test("superseded requests finish explicitly and late reads cannot replace the latest drawing", async ({ page }) => {
  const viewer = await launch(page);
  let release;
  const blocked = new Promise(resolve => { release = resolve; });
  await viewer.route("**/slow.sp", async route => { await blocked; await route.fulfill({ body: circuit("slow") }); });
  await send(page, { type: "open", requestId: "slow", url: "slow.sp" });
  await expect.poll(() => viewer.evaluate(() => !!document.querySelector("#loading:not([hidden])"))).toBe(true);
  await send(page, { type: "command", requestId: "during-open", command: "fit" });
  expect(await result(page, "during-open", "result")).toMatchObject({
    ok: false, reason: "busy", message: "A netlist is being read.",
  });
  await send(page, { type: "open", requestId: "latest", name: "latest.sp", text: circuit("latest") });
  expect(await result(page, "slow", "error")).toMatchObject({ reason: "superseded" });
  await result(page, "latest", "loaded");
  release();
  await expect(viewer.locator("#loading")).toBeHidden();
  await expect(viewer.locator("#source")).toContainText("* latest");
  await expect(viewer).toHaveTitle("latest.sp - RNL Viewer");
  expect(await page.evaluate(() => messages.some(m => m.type === "loaded" && m.requestId === "slow"))).toBe(false);
});

test('an approved package finishing its Library index cannot cancel a newer API open',async({page})=>{
  const viewer=await launch(page);
  const missing=fs.readFileSync(new URL('../inputs/missing-canvas-package.sp',import.meta.url));
  await viewer.locator('#file-input').setInputFiles({name:'missing.sp',mimeType:'text/plain',buffer:missing});
  const prompt=viewer.getByRole('dialog',{name:'Public Packages Found'});
  await expect(prompt).toBeVisible();
  await viewer.evaluate(async()=>{
    const shell=(await import('./shells/web.js')).default, original=shell.setPool;
    let held=false;
    shell.setPool=async(...args)=>{
      const result=await original(...args);
      if (!held && args[0].some(item=>item.name==='analog-canvas-extensions 0.7')) {
        held=true;window.packageIndexBlocked=true;
        await new Promise(resolve=>{window.finishPackageIndex=resolve;});
      }
      return result;
    };
  });
  await prompt.getByRole('button',{name:'Add to Library',exact:true}).click();
  await expect.poll(()=>viewer.evaluate(()=>!!window.packageIndexBlocked)).toBe(true);
  let incoming;
  await viewer.route('**/newer-api.sp',route=>{incoming=route;});
  await send(page,{type:'open',requestId:'newer',url:'newer-api.sp'});
  await expect.poll(()=>!!incoming).toBe(true);
  await viewer.evaluate(()=>window.finishPackageIndex());
  await incoming.fulfill({body:circuit('newer')});
  await result(page,'newer','loaded');
  await expect(viewer).toHaveTitle('newer-api.sp - RNL Viewer');
  expect(await page.evaluate(()=>messages.some(m=>m.type==='error' && m.requestId==='newer'))).toBe(false);
});

test("token, origin and window identity reject unrelated opens; package failures retain the document", async ({ page }) => {
  const viewer = await launch(page);
  await send(page, { type: "open", requestId: "valid", name: "valid.sp", text: circuit("valid") });
  await result(page, "valid", "loaded");
  await send(page, { token: "expired-launch-token", type: "open", requestId: "expired", name: "wrong.sp", text: circuit("wrong") });
  await send(page, { token: "expired-launch-token", type: "command", requestId: "untrusted-command", command: "toggle-minimal" });
  await viewer.evaluate(({ token, origin }) => {
    for (const fields of [{ source: window, origin }, { source: opener, origin: "https://wrong.example" }])
      dispatchEvent(new MessageEvent("message", { ...fields, data: { rnl: 1, token, type: "open", requestId: "unrelated", name: "wrong.sp", text: "wrong" } }));
  }, { token, origin });
  await send(page, { type: "open", requestId: "missing", name: "missing.sp", text: circuit("missing"), packages: [{ name: "does-not-exist", version: "0.1" }] });
  expect(await result(page, "missing", "error")).toMatchObject({ message: expect.stringContaining("does-not-exist 0.1") });
  await expect(viewer.locator("#source")).toContainText("* valid");
  await expect(viewer.locator("#app")).not.toHaveClass(/\bminimal\b/);
  expect(await page.evaluate(() => messages.some(m => ["expired", "unrelated", "untrusted-command"].includes(m.requestId)))).toBe(false);
  await viewer.route("**/public-packages/packages/analog-canvas-extensions/0.7/*.rnl", route => route.fulfill({ body: "altered bytes" }));
  await send(page, { type: "open", requestId: "corrupt", name: "corrupt.sp", text: circuit("corrupt"), packages: [{ name: "analog-canvas-extensions", version: "0.7" }] });
  expect(await result(page, "corrupt", "error")).toMatchObject({ message: expect.stringContaining("SHA-256 mismatch for analog-canvas-extensions 0.7") });
  await expect(viewer.locator("#source")).toContainText("* valid");
});

test("oversize messages fail with measured bytes instead of truncating", async ({ page }) => {
  await launch(page);
  await page.evaluate(({ base, token }) => target.postMessage({ rnl: 1, token, type: "open", requestId: "large", name: "large.sp", text: "x".repeat(67108865) }, new URL(base).origin), { base, token });
  expect(await result(page, "large", "error")).toMatchObject({ message: expect.stringContaining("67108864 bytes (64 MiB)") });
});

test("edits typed during a delayed import require a fresh confirmation", async ({ page }) => {
  const viewer = await launch(page);
  await send(page, { type: "open", requestId: "initial", name: "initial.sp", text: "* initial\nRkeep a 0 1k\n.end\n" });
  await result(page, "initial", "loaded");
  let release, started;
  const blocked = new Promise(resolve => { release = resolve; });
  const requested = new Promise(resolve => { started = resolve; });
  await viewer.route("**/editing-slow.sp", async route => { started(); await blocked; await route.fulfill({ body: "* incoming\nCdiscard a 0 1n\n.end\n" }); });
  await send(page, { type: "open", requestId: "incoming", url: "editing-slow.sp" });
  await requested;
  await viewer.evaluate(() => window.viewer.command("toggle-edit"));
  await viewer.locator("#source textarea").first().fill(circuit("typed while fetching"));
  release();
  await expect(viewer.getByRole("dialog")).toBeVisible();
  await viewer.getByRole("button", { name: "Cancel", exact: true }).click();
  expect(await result(page, "incoming", "error")).toMatchObject({ reason: "declined" });
  await expect(viewer.locator("#source textarea").first()).toHaveValue(circuit("typed while fetching"));
  await viewer.locator("#tab-unplaced").click();
  await expect(viewer.locator("#unplaced-list svg").first()).toBeVisible();
  await expect(viewer.locator("#unplaced-list")).toContainText("Rkeep");
  await expect(viewer.locator("#unplaced-list")).not.toContainText("document was built again");
});

test("a newer open replaces an obsolete confirmation instead of falsely declining", async ({ page }) => {
  const viewer = await launch(page);
  await send(page, { type: "open", requestId: "initial", name: "initial.sp", text: circuit("initial") });
  await result(page, "initial", "loaded");
  await viewer.evaluate(() => window.viewer.command("toggle-edit"));
  await viewer.locator("#source textarea").first().fill(circuit("edited"));
  await send(page, { type: "open", requestId: "obsolete", name: "obsolete.sp", text: circuit("obsolete") });
  await expect(viewer.getByRole("dialog")).toBeVisible();
  await send(page, { type: "open", requestId: "newest", name: "newest.sp", text: circuit("newest") });
  expect(await result(page, "obsolete", "error")).toMatchObject({ reason: "superseded" });
  await expect(viewer.getByRole("dialog")).toContainText("newest.sp");
  await viewer.getByRole("button", { name: "Discard Changes", exact: true }).click();
  await result(page, "newest", "loaded");
  await expect(viewer.locator("#source textarea:visible")).toHaveValue(circuit("newest"));
});

for (const first of ["api", "ordinary"]) test(`API and ordinary opens share ownership when ${first} starts first`, async ({ page }) => {
  const viewer = await launch(page);
  let release, started;
  const blocked = new Promise(resolve => { release = resolve; });
  const requested = new Promise(resolve => { started = resolve; });
  await viewer.route("**/ownership-slow.sp", async route => { started(); await blocked; await route.fulfill({ body: circuit("obsolete") }); });
  const slow = `${base}/ownership-slow.sp`;
  if (first === "api") await send(page, { type: "open", requestId: "slow", url: slow });
  else {
    await viewer.evaluate(() => { void window.viewer.command("open-url"); });
    await viewer.getByRole("textbox").fill(slow);
    await viewer.getByRole("button", { name: "Open", exact: true }).click();
  }
  await requested;
  if (first === "api") {
    await viewer.locator("#file-input").setInputFiles({ name: "manual.sp", mimeType: "text/plain", buffer: Buffer.from(circuit("manual")) });
    expect(await result(page, "slow", "error")).toMatchObject({ reason: "superseded" });
    await expect(viewer.locator("#source")).toContainText("* manual");
  } else {
    await send(page, { type: "open", requestId: "latest", name: "latest.sp", text: circuit("latest") });
    await result(page, "latest", "loaded");
  }
  release();
  await expect(viewer.locator("#loading")).toBeHidden();
  await expect(viewer.locator("#source")).toContainText(first === "api" ? "* manual" : "* latest");
  await expect(viewer).toHaveTitle(`${first === "api" ? "manual" : "latest"}.sp - RNL Viewer`);
});

async function serveManifest(viewer, { id, files, entry = "top.sp", level }) {
  const manifestBase = `https://raw.githubusercontent.com/someone/${id}/0123456789abcdef0123456789abcdef01234567/`;
  const manifestUrl = `https://manifests.test/api/${id}.json`;
  const manifest = {
    format: 1, id, title: { en: id }, base: manifestBase, entry, ...(level ? { level } : {}),
    files: Object.entries(files).map(([file, body]) => {
      const bytes = Buffer.from(body);
      return { path: file, sha256: createHash("sha256").update(bytes).digest("hex"), size: bytes.length };
    }),
    pool: [],
  };
  await viewer.route(manifestUrl, (route) => route.fulfill({
    status: 200, contentType: "application/json", headers: { "Access-Control-Allow-Origin": "*" }, body: JSON.stringify(manifest),
  }));
  await viewer.route(`${manifestBase}**`, (route) => {
    const file = new URL(route.request().url()).pathname.split("/").slice(4).join("/");
    const body = files[file] ?? null;
    return body === null ? route.fulfill({ status: 404, body: "missing" })
      : route.fulfill({ status: 200, contentType: "text/plain", headers: { "Access-Control-Allow-Origin": "*" }, body });
  });
  return manifestUrl;
}

test("opening a manifest through the full Viewer API honors named levels, explicit (top), and single-root auto-entry", async ({ page }) => {
  const viewer = await launch(page);
  const stage = ".subckt stage a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n";

  // 1. Non-empty top level with manifest level="stage" opens on stage.
  const namedUrl = await serveManifest(viewer, {
    id: "api-named",
    level: "stage",
    files: {
      "top.sp": '* top\n.include "stage.inc"\nX1 in out stage\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n',
      "stage.inc": stage,
    },
  });
  await send(page, { type: "open", requestId: "named", manifest: namedUrl });
  expect(await result(page, "named", "loaded")).toMatchObject({ name: "top.sp", level: "stage", errors: 0 });
  await expect(viewer.locator("#level-name")).toHaveText("stage");
  await expect(viewer.locator("#level-path .crumb .name, #level-path #level-name")).toHaveText(["top.sp", "stage"]);
  await expect(viewer.locator("#manifest-bar")).toBeVisible();

  // 2. Empty top with one uncalled subcircuit and explicit level="(top)" stays on top.sp.
  const emptyFiles = {
    "top.sp": '* top\n.include "stage.inc"\n.end\n',
    "stage.inc": stage,
  };
  const explicitTopUrl = await serveManifest(viewer, { id: "api-top", level: "(top)", files: emptyFiles });
  await send(page, { type: "open", requestId: "explicit-top", manifest: explicitTopUrl });
  expect(await result(page, "explicit-top", "loaded")).toMatchObject({ name: "top.sp", level: "top.sp", errors: 0 });
  await expect(viewer.locator("#level-name")).toHaveText("top.sp");
  await expect(viewer.locator("#entry-card")).toBeVisible();
  await expect(viewer.locator("#entry-card .entry-title")).toHaveText(["stage"]);
  await expect(viewer.locator("#up")).toBeHidden();

  // 3. Empty top with one uncalled subcircuit and no manifest level auto-enters stage; level "(top)" returns to top.
  const autoRootUrl = await serveManifest(viewer, { id: "api-auto", files: emptyFiles });
  await send(page, { type: "open", requestId: "auto-root", manifest: autoRootUrl });
  expect(await result(page, "auto-root", "loaded")).toMatchObject({ name: "top.sp", level: "stage", errors: 0 });
  await expect(viewer.locator("#level-name")).toHaveText("stage");
  await expect(viewer.locator("#entry-card")).toBeHidden();
  await expect(viewer.locator("#up")).toBeVisible();
  await expect(viewer.locator("#up-name")).toHaveText("top.sp");

  await send(page, { type: "level", name: "(top)" });
  await expect(viewer.locator("#level-name")).toHaveText("top.sp");
  await expect(viewer.locator("#entry-card")).toBeVisible();
});

test("level (top) returns to the entry top level from a per-file subcircuit view after reload", async ({ page }) => {
  const viewer = await launch(page);
  const manifestUrl = await serveManifest(viewer, {
    id: "api-per-file-top",
    files: {
      "top.sp": '* top\n.include "stage.inc"\nX1 in out stage\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n',
      "stage.inc": ".subckt stage a b\nR1 a b 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n",
    },
  });
  await send(page, { type: "open", requestId: "open", manifest: manifestUrl });
  expect(await result(page, "open", "loaded")).toMatchObject({ name: "top.sp", level: "top.sp", errors: 0 });

  await send(page, { type: "command", requestId: "reload", command: "reload" });
  expect(await result(page, "reload", "result")).toMatchObject({ ok: true });
  await send(page, { type: "command", requestId: "go-stage", command: "go-level", args: { name: "stage" } });
  expect(await result(page, "go-stage", "result")).toMatchObject({ ok: true });
  await expect(viewer.locator("#level-name")).toHaveText("stage");
  await expect(viewer.locator("#level-path .crumb .name, #level-path #level-name")).toHaveText(["top.sp", "stage"]);
  expect(await viewer.evaluate(() => ({ file: window.viewer.doc.file, first: window.viewer.doc.levels[0]?.title }))).toEqual({
    file: "stage.inc", first: "stage",
  });

  await send(page, { type: "level", name: "(top)" });
  await expect(viewer.locator("#level-name")).toHaveText("top.sp");
  await expect(viewer.locator("#up")).toBeHidden();
  expect(await viewer.evaluate(() => ({ file: window.viewer.doc.file, level: window.viewer.doc.levels[window.viewer.level]?.title }))).toEqual({
    file: "top.sp", level: "top.sp",
  });
});
