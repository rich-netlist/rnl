// Controlled network access policy, 3-choice consent dialog, File > Allow Network Access toggle,
// Agent/manifest protection, Local X-RNL-Window / capabilities.network probe, background preload
// non-prompting, and zero-copy binary session handoff.

import { expect, test } from "../viewer.js";

const RELEASES = [
  { tag_name: "viewer-v0.7.0", name: "viewer-v0.7.0", draft: false, prerelease: false },
];

function mockGithub(page) {
  const hits = [];
  return page
    .route(
      (url) => url.hostname === "api.github.com",
      (route) => {
        hits.push(route.request().url());
        return route.fulfill({
          status: 200,
          contentType: "application/json; charset=utf-8",
          headers: { "access-control-allow-origin": "*" },
          body: JSON.stringify(RELEASES),
        });
      },
    )
    .then(() => hits);
}

test.describe("desktop network-access setting and consent dialog", () => {
  test("File > Allow Network Access defaults to false, toggles cleanly, and rejects agent overrides", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform: "desktop" });
    await page.evaluate(() => window.viewer.menuBar(true));

    // Default unchecked.
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(false);

    // Open File menu and verify the menu item exists and is unchecked.
    await viewer.menuTitle("File").click();
    const item = page.locator('#menubar .menu-item[data-id="toggle-network-access"]');
    await expect(item).toHaveCount(1);
    await expect(item).toContainText("Allow Network Access");
    await expect(item).toHaveAttribute("aria-checked", "false");

    // Toggle on via menu click and confirm persistence across reload.
    await item.click();
    await expect.poll(() => page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(true);

    await page.reload();
    await page.waitForFunction(() => window.viewer?.doc !== null);
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(true);

    // Toggle back off.
    await page.evaluate(() => window.viewer.command("toggle-network-access"));
    await expect.poll(() => page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(false);

    // Agent API cannot enable network-access via set-setting or toggle-network-access.
    const agentResults = await page.evaluate(async () => {
      const setSetting = await window.rnlViewer.run("set-setting", { key: "network-access", value: true });
      const toggle = await window.rnlViewer.run("toggle-network-access");
      return { setSetting, toggle };
    });
    expect(agentResults.setSetting.ok).toBe(false);
    expect(agentResults.setSetting.reason).toBe("invalid-args");
    expect(agentResults.toggle.ok).toBe(false);
    expect(agentResults.toggle.reason).toBe("refused");
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(false);
  });

  test("3-choice consent dialog enforces Stay offline, per-window session grant, and Always allow over host IPC", async ({ page, viewer }) => {
    const hits = await mockGithub(page);
    await viewer.open("04-hierarchy", { platform: "desktop", network: "ipc" });
    const dialog = page.locator("dialog.dialog");

    // 1. Stay offline: dialog shows origin and 3 choices; 0 outbound requests made.
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
    await expect(dialog.locator(".network-origin code")).toHaveText("https://api.github.com");
    await expect(dialog.getByRole("button")).toHaveText(["Stay offline", "Always allow", "Allow for this session"]);
    expect(hits).toEqual([]);

    await dialog.getByRole("button", { name: "Stay offline" }).click();
    await expect(dialog).toHaveCount(0);
    expect(hits).toEqual([]);
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(false);

    // 2. Allow for this session: succeeds in this window, does NOT persist, prompts again after reload.
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
    await dialog.getByRole("button", { name: "Allow for this session" }).click();
    await expect(dialog.locator(".dialog-title")).toHaveText("Check for Updates");
    await expect(dialog.locator(".dialog-name")).toHaveText("RNL Viewer 0.7.0 is available.");
    expect(hits).toHaveLength(1);
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(false);
    await dialog.getByRole("button", { name: "Cancel" }).click();
    await expect(dialog).toHaveCount(0);

    // Second check in same window does not prompt again.
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    await expect(dialog.locator(".dialog-title")).toHaveText("Check for Updates");
    expect(hits).toHaveLength(2);
    await dialog.getByRole("button", { name: "Cancel" }).click();

    // Reload drops the in-memory session grant -> prompts again!
    await page.reload();
    await page.waitForFunction(() => window.viewer?.doc !== null);
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");

    // 3. Always allow: enables persistent setting and survives reload with zero prompt.
    await dialog.getByRole("button", { name: "Always allow" }).click();
    await expect(dialog.locator(".dialog-title")).toHaveText("Check for Updates");
    expect(hits).toHaveLength(3);
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(true);
    await dialog.getByRole("button", { name: "Cancel" }).click();

    await page.reload();
    await page.waitForFunction(() => window.viewer?.doc !== null);
    expect(await page.evaluate(() => window.viewer.checked("toggle-network-access"))).toBe(true);
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    await expect(dialog.locator(".dialog-title")).toHaveText("Check for Updates");
    expect(hits).toHaveLength(4);
  });

  test("offline host degrades cleanly without prompting or contacting the network", async ({ page, viewer }) => {
    const hits = await mockGithub(page);
    await viewer.open("04-hierarchy", { platform: "desktop", network: "offline" });
    await page.evaluate(() => window.fakeShell.menu("check-updates"));
    const dialog = page.locator("dialog.dialog");
    await expect(dialog.locator(".dialog-title")).toHaveText("Check for Updates");
    await expect(dialog).toContainText("Network access is unavailable.");
    expect(hits).toEqual([]);
  });

  test("background preload never triggers the consent dialog when offline", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform: "desktop", network: "ipc" });
    const status = await page.evaluate(async () => {
      const { preloadFile, preloadEdge } = await import("./file-reading.js");
      const remoteSource = { name: "top.sp", url: "https://example.org/lib/top.sp", remote: true };
      const fakeDoc = { file: "top.sp", outline: { files: [{ path: "top.sp", levels: [0] }], levels: [{ file: 0, calls: [] }] } };
      return {
        file: await preloadFile(remoteSource, fakeDoc, "sub.inc"),
        edge: await preloadEdge(remoteSource, fakeDoc, { kind: "bound", path: "https://example.org/lib/sub.sp", bound: { entry: "https://example.org/lib/sub.sp", definition: "sub" } }),
        networkCalls: window.fakeShell.networkCalls.length,
        dialogs: document.querySelectorAll("dialog.dialog").length,
      };
    });
    expect(status.networkCalls).toBe(0);
    expect(status.dialogs).toBe(0);
    expect(["disabled", "skipped"]).toContain(status.file);
    expect(["disabled", "skipped"]).toContain(status.edge);
  });
});

test.describe("local shell capabilities.network probe and X-RNL-Window", () => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

  async function setupLocalRoutes(page, { networkCapability }) {
    const seenWindows = [];
    const seenPaths = [];
    let sessionGranted = false;
    await page.route("**/api/session", (route) =>
      route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          initial: [],
          home: "/",
          ...(networkCapability ? { capabilities: { network: true } } : {}),
        }),
      }),
    );
    await page.route("**/api/public-packages", (route) =>
      route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ bundled: false, packages: [], dirs: [], licenses: [] }) }),
    );
    await page.route("**/api/settings", (route) =>
      route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ path: "/settings.json", values: {} }) }),
    );
    await page.route("**/api/network/fetch", (route) => {
      seenPaths.push("fetch");
      seenWindows.push(route.request().headers()["x-rnl-window"]);
      if (!sessionGranted) {
        return route.fulfill({
          status: 403,
          contentType: "application/json",
          body: JSON.stringify({ ok: false, kind: "network-denied", origin: "https://example.org", message: "Network access is turned off." }),
        });
      }
      return route.fulfill({
        status: 200,
        contentType: "application/json",
        body: JSON.stringify({
          ok: true,
          bytes: Buffer.from("local-base64-ok").toString("base64"),
          contentType: "text/plain",
          finalUrl: "https://example.org/a.sp",
        }),
      });
    });
    await page.route("**/api/network/grant", (route) => {
      seenPaths.push("grant");
      seenWindows.push(route.request().headers()["x-rnl-window"]);
      sessionGranted = true;
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
    });
    return { seenWindows, seenPaths };
  }

  test("sends fresh per-document X-RNL-Window without sessionStorage when capabilities.network is true", async ({ page }) => {
    const { seenWindows, seenPaths } = await setupLocalRoutes(page, { networkCapability: true });
    await page.goto(`${process.env.RNL_WEB_URL}/index.html?shell=local`);
    await expect(page.locator("#menubar")).toBeVisible();

    const firstResult = await page.evaluate(async () => {
      const { networkFetch } = await import("./network.js");
      const res = await networkFetch({
        url: "https://example.org/a.sp",
        purpose: "file",
        foreground: true,
        prompt: async () => "session",
      });
      return {
        text: new TextDecoder().decode(res.bytes),
        sessionStorageKeys: Object.keys(sessionStorage),
      };
    });
    expect(firstResult.text).toBe("local-base64-ok");
    expect(firstResult.sessionStorageKeys).toEqual([]);
    expect(seenPaths).toEqual(["fetch", "grant", "fetch"]);
    expect(seenWindows[0]).toMatch(/^[0-9a-f-]{36}$/i);
    expect(seenWindows[1]).toBe(seenWindows[0]);
    expect(seenWindows[2]).toBe(seenWindows[0]);

    // Reloading generates a brand-new X-RNL-Window UUID.
    const firstWindowId = seenWindows[0];
    await page.reload();
    await expect(page.locator("#menubar")).toBeVisible();
    await page.evaluate(async () => {
      const { networkFetch } = await import("./network.js");
      await networkFetch({ url: "https://example.org/a.sp", purpose: "file", foreground: false }).catch(() => {});
    });
    expect(seenWindows.at(-1)).toMatch(/^[0-9a-f-]{36}$/i);
    expect(seenWindows.at(-1)).not.toBe(firstWindowId);
  });

  test("degrades cleanly to offline when capabilities.network is absent", async ({ page }) => {
    const { seenPaths } = await setupLocalRoutes(page, { networkCapability: false });
    await page.goto(`${process.env.RNL_WEB_URL}/index.html?shell=local`);
    await expect(page.locator("#menubar")).toBeVisible();

    const kind = await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      const { networkFetch } = await import("./network.js");
      try {
        await networkFetch({ url: "https://example.org/a.sp", purpose: "file", foreground: true });
        return "unexpected-ok";
      } catch (e) {
        return `${shell.networkOffline}:${e.kind}`;
      }
    });
    expect(kind).toBe("true:offline");
    expect(seenPaths).toEqual([]);
  });
});

test("binary New Window handoff avoids decoding unvisited library files", async ({ page }) => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  const report = await page.evaluate(async () => {
    const { packWindowSession, unpackWindowSession } = await import("./shells/web.js");
    let arrayBufferCalls = 0;
    const makeTrackedFile = (name, content) => {
      const f = new File([content], name);
      const orig = f.arrayBuffer.bind(f);
      f.arrayBuffer = () => { arrayBufferCalls += 1; return orig(); };
      return f;
    };
    const collection = new Map();
    for (let i = 0; i < 20; i += 1) {
      const p = `/lib/cell_${i}.sp`;
      const f = makeTrackedFile(`cell_${i}.sp`, `* cell ${i}\nR1 a 0 ${i + 1}k\n.end\n`);
      collection.set(p, () => f);
    }
    const entry = { path: "/lib/cell_0.sp", name: "cell_0.sp", files: collection };
    const packed = await packWindowSession({ entry, path: [], pool: [] }, null, { binary: true });
    const readsDuringPack = arrayBufferCalls;
    const unpacked = unpackWindowSession(structuredClone(packed));
    const readZero = await unpacked.entry.read("/lib/cell_19.sp", false);
    return {
      readsDuringPack,
      snapshotKeys: Object.keys(unpacked.entry.snapshot || {}),
      handleCount: unpacked.entry.files.size,
      readZero,
    };
  });
  expect(report.readsDuringPack).toBe(0);
  expect(report.snapshotKeys).toEqual([]);
  expect(report.handleCount).toBe(20);
  expect(report.readZero).toContain("20k");
});
