// Smoke-test a release executable in serve mode, with no browser and with settings of its own.
// node apps/desktop/tests/serve-smoke.mjs EXECUTABLE [with|without]
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as wait } from "node:timers/promises";

const [exe, packages] = process.argv.slice(2);
assert.ok(exe && [undefined, "with", "without"].includes(packages), "Give an executable and optionally with or without packages.");
const work = await mkdtemp(join(tmpdir(), "rnl-desktop-serve-"));
const unix = process.platform !== "win32";
const app = spawn(exe, ["--serve", "--no-browser", "--settings", join(work, "settings.json")], {
  detached: unix,
  windowsHide: true,
  stdio: ["ignore", "pipe", "inherit"],
});
const closed = new Promise((resolve) => app.once("close", resolve));
const lines = createInterface({ input: app.stdout });
const request = (url, options = {}) => fetch(url, { ...options, signal: AbortSignal.timeout(5000) });

try {
  const first = await Promise.race([
    once(lines, "line").then(([line]) => line),
    once(app, "exit").then(([code]) => { throw new Error(`Serve mode exited early (${code}).`); }),
    wait(30_000, null, { ref: false }).then(() => { throw new Error("Serve mode printed no address."); }),
  ]);
  assert.ok(/^http:\/\/127\.0\.0\.1:\d+\/__start\?t=[0-9a-f]{64}$/.test(first), "The first line must be the one-time loopback address.");
  const address = new URL(first);
  const privateSession = new URL("/api/session", address);
  assert.equal((await request(privateSession)).status, 403);
  const redirect = await request(address, { redirect: "manual" });
  assert.equal(redirect.status, 302);
  const location = redirect.headers.get("location");
  assert.ok(/^\/\?shell=local#k=[0-9a-f]{64}$/.test(location), "The redirect must give the page a session fragment.");
  assert.equal((await request(address, { redirect: "manual" })).status, 403);
  const page = await request(new URL(location, address));
  assert.equal(page.status, 200, "The program must embed the Viewer page.");
  await page.body.cancel();
  const options = { headers: { "X-RNL-Key": new URL(location, address).hash.slice(3) } };
  const session = await request(privateSession, options);
  assert.equal(session.status, 200);
  const data = await session.json();
  assert.ok(data.version);
  assert.deepEqual(data.initial, []);
  if (packages !== undefined) {
    const response = await request(new URL("/api/public-packages", address), options);
    assert.equal(response.status, 200);
    assert.equal((await response.json()).bundled, packages === "with");
  }
  console.log("Serve mode printed a one-time address, served the embedded page and opened a session.");
} finally {
  lines.close();
  if (app.pid && app.exitCode === null && app.signalCode === null) {
    // AppImage can run the application as a child of its runtime.
    if (unix) {
      try { process.kill(-app.pid, "SIGTERM"); } catch (e) { if (e.code !== "ESRCH") throw e; }
    } else app.kill();
  }
  await closed;
  await rm(work, { recursive: true, force: true });
}
