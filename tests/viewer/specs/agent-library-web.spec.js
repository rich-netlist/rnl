import { expect, test } from "@playwright/test";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const run = (page, command, args = {}) => page.evaluate(([id, options]) => window.rnlViewer.run(id, options), [command, args]);
const manifest = {
  format: 3, kind: "library", id: "board", entries: ["top.sp"],
  files: {
    "top.sp": { text: "* top\nR1 a b 1k\n.end\n" },
    "spare.inc": { text: "* spare\n" },
  },
};

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.RNL_WEB_URL);
  await page.waitForFunction(() => window.rnlViewer?.commands().length);
});

test("agent libraries use mount identity, and clearing Session keeps library overrides", async ({ page }) => {
  const load = async (mode) => {
    const reply = await run(page, "library-load", { manifest, mode });
    expect(reply, JSON.stringify(reply)).toMatchObject({ ok: true, result: { opened: true } });
    return reply.result.mountId;
  };
  const a = await load("library");
  const b = await load("library");
  expect(a).not.toEqual(b);
  const redirect = { mountId: a, logicalPath: "top.sp", kind: "include", match: "aux.inc" };
  expect((await run(page, "set-redirect", { ...redirect, to: "spare.inc" })).ok).toBe(true);
  expect(await load("session")).toBe("session");
  expect((await run(page, "library-remove", { mountId: "session", logicalPath: "spare.inc" })).ok).toBe(true);
  expect((await run(page, "library-remove", { mountId: "session" })).ok).toBe(true);
  expect((await run(page, "library-remove", { mountId: b })).ok).toBe(true);
  const state = (await run(page, "library-state")).result;
  expect(state).toEqual(await page.evaluate(() => window.rnlViewer.state().library));
  expect(state.session.files).toEqual([]);
  expect(state.libraries.map(l => l.mountId)).toEqual([a]);
  expect(state.libraries[0].files[0].overrides.include["aux.inc"].to).toBe("spare.inc");
  expect((await run(page, "set-redirect", { ...redirect, clear: true })).ok).toBe(true);
  expect((await run(page, "library-remove", { mountId: a, logicalPath: "spare.inc" })).ok).toBe(true);
  expect((await run(page, "library-state", { mountId: a })).result.files).toHaveLength(1);
});

test("inline manifests and agent settings cannot enable networking or acquire disk access", async ({ page }) => {
  for (const args of [{}, { manifest, url: "https://example.org/" }, { path: "/tmp/file" },
    { manifest: { ...manifest, files: { "top.sp": { src: "local.sp" } } } }]) {
    expect((await run(page, "library-load", args)).ok).toBe(false);
  }
  expect((await run(page, "set-setting", { key: "network-access", value: true })).ok).toBe(false);
  expect((await run(page, "library-load", { manifest: { ...manifest, config: { "network-access": true } }, applyConfig: true })).ok).toBe(true);
  expect(await page.evaluate(async () => (await import("./network.js")).networkAccessEnabled())).toBe(false);
});

test("a machine checks the manifest and every source without invoking a chooser or granting network access", async ({ page }) => {
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const texts = new Map([
      ["/allowed/design.json", JSON.stringify({ format: 3, entries: ["top.sp"], files: { "top.sp": {} } })],
      ["/allowed/top.sp", "* top\nR1 a b 1k\n.end\n"],
      ["/allowed/other.json", JSON.stringify({ format: 3, files: { "top.sp": { src: "../other.sp" } } })],
    ]);
    window.reads = [];
    window.checkedPaths = [];
    Object.assign(shell, {
      platform: "desktop",
      agentPath: async path => {
        window.checkedPaths.push(path);
        if (!texts.has(path)) throw new Error("Not authorized");
        return path;
      },
      readFile: async path => {
        window.reads.push(path);
        return new TextEncoder().encode(texts.get(path));
      },
      networkOffline: true,
    });
  });
  expect((await run(page, "library-load", { path: "/allowed/design.json" })).ok).toBe(true);
  expect((await run(page, "library-load", { path: "/allowed/other.json" })).ok).toBe(false);
  expect(await page.evaluate(() => window.checkedPaths)).toEqual(["/allowed/design.json", "/allowed/top.sp", "/allowed/other.json", "/other.sp"]);
  expect(await page.evaluate(() => window.reads)).toEqual(["/allowed/design.json", "/allowed/top.sp", "/allowed/other.json"]);
  expect(await run(page, "library-load", { url: "https://example.org/lib.json" })).toMatchObject({ ok: false, reason: "offline" });
});
