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

  test("rejects 200 OK corrupt or incomplete JSON responses from local network endpoints (P1-7)", async ({ page }) => {
    await setupLocalRoutes(page, { networkCapability: true });
    let mode = "corrupt";
    await page.route("**/api/network/fetch", (route) => {
      if (mode === "corrupt") {
        return route.fulfill({ status: 200, contentType: "text/plain", body: "not-valid-json{" });
      }
      return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ ok: true }) });
    });
    await page.goto(`${process.env.RNL_WEB_URL}/index.html?shell=local`);
    await expect(page.locator("#menubar")).toBeVisible();

    const firstKind = await page.evaluate(async () => {
      const { networkFetch } = await import("./network.js");
      try {
        await networkFetch({ url: "https://example.org/a.sp", purpose: "file", foreground: false });
        return "unexpected-ok";
      } catch (e) {
        return e.kind;
      }
    });
    expect(firstKind).toBe("fetch-failed");

    mode = "incomplete";
    const secondKind = await page.evaluate(async () => {
      const { networkFetch } = await import("./network.js");
      try {
        await networkFetch({ url: "https://example.org/a.sp", purpose: "file", foreground: false });
        return "unexpected-ok";
      } catch (e) {
        return e.kind;
      }
    });
    expect(secondKind).toBe("fetch-failed");
  });
});

test("remote document skips local Library/setPool, disk watch, comment folder watch, and local sidecar discovery (P0-1, P0-2)", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", pool: true });
  const beforeSetPool = (await viewer.calls("setPool")).length;
  const beforeCommentNames = (await viewer.calls("commentNames")).length;
  const beforeConfirm = (await viewer.calls("confirmCommentFile")).length;

  await viewer.build(() => page.evaluate(async () => {
    const { openSource } = await import("./open.js");
    // Omit explicit `readonly` and pass keep=false so open.js reaches sourceOpened(..., true)
    // and proves remote identity alone skips local Library / setPool.
    await openSource({ name: "remote.sp", path: "/remote/remote.sp", fixture: "04-hierarchy", remote: true, trust: "remote" }, false);
  }));

  expect((await viewer.calls("setPool")).length).toBe(beforeSetPool);
  await expect.poll(() => page.evaluate(() => window.fakeShell.watched)).toEqual([]);
  await expect.poll(async () => (await viewer.calls("watchCommentFolder")).at(-1)).toEqual([null]);
  expect((await viewer.calls("commentNames")).length).toBe(beforeCommentNames);
  expect((await viewer.calls("confirmCommentFile")).length).toBe(beforeConfirm);

  const commentInfo = await page.evaluate(async () => {
    const cf = await import("./comment-files.js");
    return { canChoose: cf.canChooseCommentTarget(), target: cf.commentTarget() };
  });
  expect(commentInfo.canChoose).toBe(false);
  expect(commentInfo.target?.writable).toBe(false);
});

test("desktop shell solve(), newWindow(), and reader() preserve remote isolation, context, bindings, and leaves (P0-1, P0-3, P1-1, P1-3)", async ({ page, viewer }) => {
  await viewer.open(null, { platform: "desktop" });
  const captured = await page.evaluate(async () => {
    const calls = [];
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args) => {
          calls.push([cmd, args]);
          if (cmd === "reading_core") return { version: "0.7.0", format: 1 };
          if (cmd === "solve_preview") return { document: {}, report: {}, files: {} };
          if (cmd === "new_window") return 42;
          return null;
        },
      },
      event: { listen: async () => () => {} },
      app: { getVersion: async () => "0.7.0" },
      webview: { getCurrentWebview: () => ({ onDragDropEvent: async () => () => {} }) },
    };
    const desktop = (await import("./shells/desktop.js")).default;
    await desktop.setPool([{ path: "/local/pool.sp", name: "pool.sp", source: { path: "/local/pool.sp", name: "pool.sp" } }]);

    const remoteSource = {
      path: "/remote/top.sp",
      name: "top.sp",
      remote: true,
      trust: "remote",
      rulesVersion: "rv-1",
      buildContext: {
        files: { "/remote/top.sp": "* remote\nR1 a 0 1k\n.end\n" },
        bindings: [{ name: "dut", entry: "/remote/dut.sp", definition: "amp" }],
        leaves: ["nch_leaf"],
        auto_include: true,
      },
    };
    await desktop.solve(remoteSource, { config: "limit=seed" }, { "top.sp": "* edited\n.end\n" });
    const reader = await desktop.reader(remoteSource, undefined);
    await desktop.newWindow({
      entry: remoteSource,
      path: [{ title: "top", via: null, entry: remoteSource }],
      pool: [{ path: "/local/pool.sp", name: "pool.sp", source: { path: "/local/pool.sp", name: "pool.sp" } }],
    });

    // P1-1: Local BuildContext keeps BOTH context.pool and local fallback pool order in cache key / rulesVersion.
    const localCtxSource = {
      path: "/local/top.sp",
      name: "top.sp",
      buildContext: { pool: ["/ctx/first.inc"], auto_include: true },
    };
    await desktop.setPool([
      { path: "/local/a.inc", name: "a.inc", source: { path: "/local/a.inc", name: "a.inc" } },
      { path: "/local/b.inc", name: "b.inc", source: { path: "/local/b.inc", name: "b.inc" } },
    ]);
    const localReaderAB = await desktop.reader(localCtxSource, undefined);
    await desktop.setPool([
      { path: "/local/b.inc", name: "b.inc", source: { path: "/local/b.inc", name: "b.inc" } },
      { path: "/local/a.inc", name: "a.inc", source: { path: "/local/a.inc", name: "a.inc" } },
    ]);
    const localReaderBA = await desktop.reader(localCtxSource, undefined);

    return {
      solveCall: calls.find(([c]) => c === "solve_preview")?.[1],
      newWindowCall: calls.find(([c]) => c === "new_window")?.[1],
      readerOptions: reader.options,
      localPoolAB: localReaderAB.options.pool,
      localPoolBA: localReaderBA.options.pool,
      localRulesChanged: localReaderAB.options.rulesVersion !== localReaderBA.options.rulesVersion,
    };
  });

  expect(captured.solveCall.remote).toBe(true);
  expect(captured.solveCall.pool).toEqual([]);
  expect(captured.solveCall.unit).toBeNull();
  expect(captured.solveCall.bindings).toEqual([{ name: "dut", entry: "/remote/dut.sp", definition: "amp" }]);
  expect(captured.solveCall.leaves).toEqual(["nch_leaf"]);
  expect(captured.solveCall.context.files["/remote/top.sp"]).toContain("* remote");

  expect(captured.newWindowCall.session.entry.remote).toBe(true);
  expect(captured.newWindowCall.session.entry.trust).toBe("remote");
  expect(captured.newWindowCall.session.entry.buildContext.leaves).toEqual(["nch_leaf"]);
  expect(captured.newWindowCall.session.pool).toEqual([]);

  expect(captured.readerOptions.remote).toBe(true);
  expect(captured.readerOptions.trust).toBe("remote");
  expect(captured.readerOptions.rulesVersion).toBe("rv-1");
  expect(captured.readerOptions.bindings).toEqual([{ name: "dut", entry: "/remote/dut.sp", definition: "amp" }]);
  expect(captured.readerOptions.leaves).toEqual(["nch_leaf"]);
  expect(captured.localPoolAB).toEqual(["/ctx/first.inc", "/local/a.inc", "/local/b.inc"]);
  expect(captured.localPoolBA).toEqual(["/ctx/first.inc", "/local/b.inc", "/local/a.inc"]);
  expect(captured.localRulesChanged).toBe(true);
});

test("web Format 3 catalog resolves on demand without /<pool> mismatch, excludes L3 bundled packages on remote, and preserves remote across New Window (P0-3, P1-2, P1-4, P1-6)", async ({ page }) => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();

  const report = await page.evaluate(async () => {
    const webMod = await import("./shells/web.js");
    const web = webMod.default;
    const { preloadEdge } = await import("./file-reading.js");

    // 1. Register a synthetic L3 host-bundled public package and confirm a remote build excludes it.
    webMod.useBundledPackages(Promise.resolve({
      files: {
        "/host-bundled/secret-l3/0.1/secret-l3.rnl":
          '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="secret-l3", version="0.1"); }\n@RNL { $l3 = @DEFINE-STYLE(linecolor="#ff0000") {}; }\n',
      },
      dirs: ["/host-bundled"],
    }));
    const l3Source = {
      name: "remote.sp",
      path: "/remote/remote.sp",
      remote: true,
      trust: "remote",
      open: async () => ({
        path: "/remote/remote.sp",
        text: '* remote\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="secret-l3", version="0.1"); }\nR1 a 0 1k\n.end\n',
      }),
      read: async () => null,
    };
    const l3Reader = await web.reader(l3Source, undefined);
    const l3Outline = await l3Reader.outline();
    const l3Res = await l3Reader.readFile(l3Outline.files[0].path, false);
    l3Reader.finish(null, false);
    const l3Blocked = l3Res.diagnostics.some((d) => /secret-l3 0\.1 cannot be found/.test(d.message));

    // 2. Real WASM Format 3 buildContext resolves unloaded files on demand in the logical namespace
    // (library_prefix === "", no /<pool> mismatch) and forwards catalog hints through reader.options.
    const readLog = [];
    const remoteFiles = new Map([
      ["/design/top.sp", '* top\n.include "inc.sp"\nX1 a 0 amp\n.end\n'],
      ["/design/sub/inc.sp", "* inc\nRINC a 0 2k\n"],
      ["/design/amp.sp", "* amp\n.subckt amp p q\nRAMP p q 5k\n.ends\n"],
      ["/design/amp.rnl", '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="amp-sym", version="0.1"); }\n'],
    ]);
    const f3Source = {
      name: "top.sp",
      path: "/design/top.sp",
      remote: true,
      trust: "remote",
      files: new Map([...remoteFiles].map(([p, t]) => [p, () => new File([t], p.split("/").pop())])),
      open: async () => ({ path: "/design/top.sp", text: remoteFiles.get("/design/top.sp") }),
      read: async (p) => { readLog.push(p); return remoteFiles.get(p) ?? null; },
      buildContext: {
        bindings: [{ name: "amp", entry: "/design/amp.sp", definition: "amp" }],
        search_paths: ["/design/sub"],
        auto_include: true,
      },
    };
    const reader = await web.reader(f3Source, undefined);
    const outline = await reader.outline();
    const built = await reader.readFile(outline.files[0].path, false);
    const f3Prefix = reader.options.library_prefix;
    reader.finish(null, false);

    // Also verify catalog-carrying Format 3 buildContext aligns library_prefix === "" in web.reader(),
    // and genuinely resolves `/design/amp.sp` on demand via 4A WASM outline()/readFile() with zero errors.
    const catalogReadLog = [];
    const catalogFiles = new Map([
      ["/design/cat-top.sp", "* catalog top\nX1 a 0 amp\n.end\n"],
      ["/design/amp.sp", remoteFiles.get("/design/amp.sp")],
    ]);
    const catalogSource = {
      name: "cat-top.sp",
      path: "/design/cat-top.sp",
      remote: true,
      trust: "remote",
      files: new Map([...catalogFiles].map(([p, t]) => [p, () => new File([t], p.split("/").pop())])),
      open: async () => ({ path: "/design/cat-top.sp", text: catalogFiles.get("/design/cat-top.sp") }),
      read: async (p) => { catalogReadLog.push(p); return catalogFiles.get(p) ?? null; },
      buildContext: {
        catalog: { "/design/amp.sp": ["amp"] },
        auto_include: true,
      },
    };
    const catalogReader = await web.reader(catalogSource, undefined);
    const catalogOptions = {
      library_prefix: catalogReader.options.library_prefix,
      catalog: catalogReader.options.catalog,
      remote: catalogReader.options.remote,
      trust: catalogReader.options.trust,
    };
    const has4aWasm = (await fetch("./core/manifest-api.js", { method: "HEAD" })).ok;
    const catOutline = await catalogReader.outline();
    const catBuilt = await catalogReader.readFile(catOutline.files[0].path, false);
    const catErrors = catBuilt.diagnostics.filter((d) => d.severity === "error").map((d) => d.message);
    const catalogHit = catOutline.files.some((f) => f.path.includes("amp.sp"))
      && catOutline.levels.some((l) => l.title === "amp")
      && catalogReadLog.includes("/design/amp.sp")
      && catErrors.length === 0;
    catalogReader.finish(null, false);

    // 3. New Window handoff preserves remote/trust/buildContext and excludes local pool rows.
    const packed = await webMod.packWindowSession({
      entry: catalogSource,
      path: [{ title: "top", via: null, entry: catalogSource }],
      pool: [{ path: "/local/leak.sp", name: "leak.sp", read: () => new File(["* leak\n"], "leak.sp"), source: { path: "/local/leak.sp", name: "leak.sp" } }],
    }, null, { binary: true });
    const unpacked = webMod.unpackWindowSession(structuredClone(packed));

    // 4. Lazy setPool does not eagerly decode lazy items when auto-include is off.
    let lazyReads = 0;
    const { save } = await import("./util.js");
    await save("auto-include", false);
    const lazyItem = {
      path: "/lazy/big.sp",
      name: "big.sp",
      lazy: true,
      read: () => { lazyReads += 1; return new File(["* big\nR1 a 0 1k\n.end\n"], "big.sp"); },
      source: { path: "/lazy/big.sp", name: "big.sp" },
    };
    await web.setPool([lazyItem]);
    await save("auto-include", true);

    // 5. preloadEdge resolves non-unit Format 3 bound target & external symbol (and rejects missing symbol).
    const localF3 = {
      ...f3Source,
      remote: false,
      trust: "local",
      buildContext: { files: { "/design/top.sp": remoteFiles.get("/design/top.sp") } },
    };
    const fakeDoc = { file: "top.sp", outline };
    const boundStatus = await preloadEdge(localF3, fakeDoc, { kind: "bound", path: "/design/amp.sp", bound: { entry: "/design/amp.sp", definition: "amp" } });
    const symStatus = await preloadEdge(localF3, fakeDoc, { kind: "symbol", path: "/design/amp.rnl", bound: { entry: "/design/amp.sp", definition: "amp", symbol: "/design/amp.rnl" } });
    const missingSymStatus = await preloadEdge(localF3, fakeDoc, { kind: "symbol", path: "/design/missing.rnl", bound: { entry: "/design/amp.sp", definition: "amp", symbol: "/design/missing.rnl" } });

    return {
      l3Blocked,
      f3Prefix,
      incInOutline: outline.files.some((f) => f.path.includes("inc.sp")),
      hasBoundX1: built.levels.some((l) => (l.children || []).some((c) => c.bound?.entry === "/design/amp.sp")),
      catalogOptions,
      has4aWasm,
      catErrors,
      catalogHit,
      readAmpOnDemand: readLog.includes("/design/amp.sp") && readLog.includes("/design/sub/inc.sp"),
      unpackedRemote: unpacked.entry.remote === true && unpacked.entry.trust === "remote" && unpacked.entry.buildContext?.catalog?.["/design/amp.sp"]?.[0] === "amp",
      unpackedPoolLen: unpacked.pool.length,
      lazyReads,
      boundStatus,
      symStatus,
      missingSymStatus,
    };
  });

  expect(report.l3Blocked).toBe(true);
  expect(report.f3Prefix).toBe("");
  expect(report.incInOutline).toBe(true);
  expect(report.hasBoundX1).toBe(true);
  expect(report.catalogOptions).toEqual({
    library_prefix: "",
    catalog: { "/design/amp.sp": ["amp"] },
    remote: true,
    trust: "remote",
  });
  expect(report.has4aWasm).toBe(true);
  expect(report.catErrors).toEqual([]);
  expect(report.catalogHit).toBe(true);
  expect(report.readAmpOnDemand).toBe(true);
  expect(report.unpackedRemote).toBe(true);
  expect(report.unpackedPoolLen).toBe(0);
  expect(report.lazyReads).toBe(0);
  expect(report.boundStatus).toBe("ready");
  expect(report.symStatus).toBe("ready");
  expect(report.missingSymStatus).toBe("skipped");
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

test("Local machineShell preserves remote identity across initialSession() and never reads disk during remote preload (P0-2, P0-3)", async ({ page }) => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
  await page.route("**/api/session", (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ initial: [], home: "/" }) }),
  );
  await page.route("**/api/public-packages", (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ bundled: false, packages: [], dirs: [], licenses: [] }) }),
  );
  await page.route("**/api/settings", (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify({ path: "/settings.json", values: {} }) }),
  );
  const diskCalls = [];
  await page.route("**/api/file**", (route) => {
    diskCalls.push(route.request().url());
    return route.fulfill({ status: 200, contentType: "text/plain", body: "* local disk secret\nRSECRET a 0 99k\n.end\n" });
  });

  await page.goto(`${process.env.RNL_WEB_URL}/index.html?shell=local`);
  await expect(page.locator("#menubar")).toBeVisible();

  const report = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const webMod = await import("./shells/web.js");
    const { preloadEdge } = await import("./file-reading.js");

    const remoteFiles = new Map([
      ["/design/top.sp", "* remote top\nX1 a 0 amp\n.end\n"],
      ["/design/amp.sp", "* remote amp\n.subckt amp p q\nRREMOTE p q 5k\n.ends\n"],
      ["/design/amp.rnl", '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="amp-sym", version="0.1"); }\n'],
    ]);
    const remoteEntry = {
      name: "top.sp",
      path: "/design/top.sp",
      remote: true,
      trust: "remote",
      files: new Map([...remoteFiles].map(([p, t]) => [p, () => new File([t], p.split("/").pop())])),
      open: async () => ({ path: "/design/top.sp", text: remoteFiles.get("/design/top.sp") }),
      read: async (p) => remoteFiles.get(p) ?? null,
      buildContext: {
        files: Object.fromEntries(remoteFiles),
        bindings: [{ name: "amp", entry: "/design/amp.sp", definition: "amp", symbol: "/design/amp.rnl" }],
      },
    };

    // P0-2: Local initialSession() must preserve remote/trust/buildContext on rooted paths and drop local pool.
    const packed = await webMod.packWindowSession({
      entry: remoteEntry,
      path: [{ title: "top", via: null, entry: remoteEntry }],
      pool: [{ path: "/local/leak.sp", name: "leak.sp", read: () => new File(["* leak\n"], "leak.sp"), source: { path: "/local/leak.sp", name: "leak.sp" } }],
    }, null, { binary: false });
    const origInit = webMod.default.initialSession;
    webMod.default.initialSession = async () => webMod.unpackWindowSession(structuredClone(packed));
    let restored;
    try {
      restored = await shell.initialSession();
    } finally {
      webMod.default.initialSession = origInit;
    }

    // P0-3: sourceForPath, sourceForFile, and remote preloadEdge (bound + symbol) must never construct machineSource.
    const childFromPath = shell.sourceForPath(remoteEntry, "/design/amp.sp");
    const childFromFile = shell.sourceForFile(remoteEntry, { path: "/design/top.sp", files: [{ path: "amp.sp", name: "amp.sp" }] }, 0);
    const reader = await shell.reader(remoteEntry, undefined);
    const outline = await reader.outline();
    reader.finish(null, false);
    const fakeDoc = { file: "top.sp", outline };
    // Even with network-access allowed on Local, remote preload must read from remoteEntry context, never disk.
    const { setNetworkAccess } = await import("./network.js");
    await setNetworkAccess(true, { persist: true });
    const boundStatus = await preloadEdge(remoteEntry, fakeDoc, { kind: "bound", path: "/design/amp.sp", bound: { entry: "/design/amp.sp", definition: "amp" } });
    const symStatus = await preloadEdge(remoteEntry, fakeDoc, { kind: "symbol", path: "/design/amp.rnl", bound: { entry: "/design/amp.sp", definition: "amp", symbol: "/design/amp.rnl" } });
    await setNetworkAccess(false, { persist: true });

    return {
      restoredRemote: restored.entry.remote === true && restored.entry.trust === "remote",
      restoredNotMachine: !restored.entry.machineFile,
      restoredHasContext: Boolean(restored.entry.buildContext?.bindings?.length === 1),
      restoredPoolLen: restored.pool.length,
      childPathRemote: childFromPath.remote === true && !childFromPath.machineFile,
      childFileRemote: childFromFile.remote === true && !childFromFile.machineFile,
      boundStatus,
      symStatus,
    };
  });

  expect(diskCalls).toEqual([]);
  expect(report.restoredRemote).toBe(true);
  expect(report.restoredNotMachine).toBe(true);
  expect(report.restoredHasContext).toBe(true);
  expect(report.restoredPoolLen).toBe(0);
  expect(report.childPathRemote).toBe(true);
  expect(report.childFileRemote).toBe(true);
  expect(report.boundStatus).toBe("ready");
  expect(report.symStatus).toBe("ready");
});

test("pool order swap refreshes outline while keeping content cache, PATH packages work with Auto Include off, and Library UI does not decode lazy handles (P1-1, P1-2, P1-3)", async ({ page }) => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();

  const report = await page.evaluate(async () => {
    const web = (await import("./shells/web.js")).default;
    const { readDocument, getOrFetchCachedContent } = await import("./file-reading.js");
    const { save } = await import("./util.js");
    const poolUi = await import("./pool.js");

    // P1-1: Put a raw content entry in unified ResultCache, then open a source with ordered pool [A, B],
    // then swap pool order to [B, A] without manually setting source.rulesVersion.
    let contentFetches = 0;
    await getOrFetchCachedContent({
      physicalKey: "content:p1-1-keep",
      trustOrigin: "local",
      fetchRaw: async () => { contentFetches += 1; return { bytes: new TextEncoder().encode("keep-me") }; },
    });

    const filesMap = new Map([
      ["/work/top.sp", '* top\n.include "cell.inc"\nX1 a 0 cell\n.end\n'],
      ["/a/cell.inc", "* A\n.subckt cell p q\nR_A p q 1k\n.ends\n"],
      ["/b/cell.inc", "* B\n.subckt cell p q\nR_B p q 9k\n.ends\n"],
    ]);
    const makeSource = (poolOrder) => ({
      name: "top.sp",
      path: "/work/top.sp",
      open: async () => ({ path: "/work/top.sp", text: filesMap.get("/work/top.sp") }),
      read: async (p) => filesMap.get(p) ?? null,
      buildContext: {
        files: Object.fromEntries(filesMap),
        pool: poolOrder,
        auto_include: false,
      },
    });
    const docAB = await readDocument(makeSource(["/a/cell.inc", "/b/cell.inc"]), undefined);
    const docBA = await readDocument(makeSource(["/b/cell.inc", "/a/cell.inc"]), undefined);
    await getOrFetchCachedContent({
      physicalKey: "content:p1-1-keep",
      trustOrigin: "local",
      fetchRaw: async () => { contentFetches += 1; return { bytes: new TextEncoder().encode("refetched") }; },
    });

    // P1-2: Turning Auto Include OFF must still resolve named .rnl packages from PATH.
    await save("auto-include", false);
    const pathPkgText = '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="path-demo", version="0.1"); }\n@RNL { $demo = @DEFINE-STYLE(linecolor="#123456") {}; }\n';
    await web.setPool([
      {
        path: "/pathpkg/path-demo.rnl",
        name: "path-demo.rnl",
        searchPath: true,
        read: () => new File([pathPkgText], "path-demo.rnl"),
        source: { path: "/pathpkg/path-demo.rnl", name: "path-demo.rnl" },
      },
    ], true, [], ["/pathpkg"]);
    const pkgUser = {
      name: "uses-path.sp",
      path: "/work/uses-path.sp",
      open: async () => ({
        path: "/work/uses-path.sp",
        text: '* uses path pkg\n* @RNL(type="header") { @VERSION("0.4"); @USE-PACKAGE(name="path-demo", version="0.1"); }\nR1 a 0 1k\n.end\n',
      }),
      read: async () => null,
    };
    const pkgReader = await web.reader(pkgUser, undefined);
    const pkgOutline = await pkgReader.outline();
    const pkgBuilt = await pkgReader.readFile(pkgOutline.files[0].path, false);
    pkgReader.finish(null, false);
    await save("auto-include", true);

    // P1-3: Rendering a lazy: true item in the real Library UI sidebar must NOT call read() via detectFormat.
    let lazyUiReads = 0;
    const lazyUiItem = {
      path: "/lazy-ui/huge.sp",
      name: "huge.sp",
      lazy: true,
      read: () => { lazyUiReads += 1; return new File(["* huge\nR1 a 0 1k\n.end\n"], "huge.sp"); },
      source: { path: "/lazy-ui/huge.sp", name: "huge.sp" },
    };
    await poolUi.restorePool([lazyUiItem]);
    await new Promise((r) => setTimeout(r, 50));
    const renderedLazyChip = Boolean(document.querySelector(".format-chip"));
    const directDetect = await web.detectFormat("/lazy-ui/huge.sp");
    await web.setPool([], true, [], []);

    return {
      abPickedA: docAB.outline.files.some((f) => f.path === "/a/cell.inc"),
      baPickedB: docBA.outline.files.some((f) => f.path === "/b/cell.inc"),
      contentKept: contentFetches === 1,
      pkgErrors: pkgBuilt.diagnostics.filter((d) => d.severity === "error").map((d) => d.message),
      pathPkgResolved: pkgBuilt.diagnostics.filter((d) => d.severity === "error").length === 0,
      renderedLazyChip,
      lazyUiReads,
      directDetect,
    };
  });

  expect(report.abPickedA).toBe(true);
  expect(report.baPickedB).toBe(true);
  expect(report.contentKept).toBe(true);
  expect(report.pkgErrors).toEqual([]);
  expect(report.pathPkgResolved).toBe(true);
  expect(report.renderedLazyChip).toBe(true);
  expect(report.lazyUiReads).toBe(0);
  expect(report.directDetect).toBeNull();
});

test("dark UI theme renders Network Access origin code box with high contrast and surfaces remote fetch errors after consent", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", network: "ipc" });
  const dialog = page.locator("dialog.dialog");

  // 1. Dark UI theme: `.network-origin code` must use dark `--tab` surface (#2b2b30) with light `--fg` text (#e8e8ea).
  await page.evaluate(() => window.viewer.command("theme-dark"));
  await page.evaluate(() => window.fakeShell.menu("check-updates"));
  await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
  const originCode = dialog.locator(".network-origin code");
  await expect(originCode).toHaveCSS("background-color", "rgb(43, 43, 48)");
  await expect(originCode).toHaveCSS("color", "rgb(232, 232, 234)");
  await dialog.getByRole("button", { name: "Stay offline" }).click();
  await expect(dialog).toHaveCount(0);

  // 2. Mount a Format 3 library with a local inline entry (`top.sp`) and an unreachable remote dependency (`remote_bias.inc`).
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { mountStore } = await import("./library-mounts.js");
    let granted = false;
    shell.networkGrant = async () => { granted = true; return { ok: true, scope: "session" }; };
    shell.networkFetch = async (req) => {
      if (!granted) {
        return {
          ok: false,
          kind: "network-denied",
          origin: new URL(req.url).origin,
          message: "Network access is turned off.",
        };
      }
      return {
        ok: false,
        kind: "fetch-failed",
        status: 502,
        message: "remote server returned HTTP 502",
      };
    };
    const manifest = {
      format: 3,
      kind: "library",
      id: "remote-fail-kit",
      name: "Remote Fail Kit",
      entries: ["top.sp"],
      pool: ["remote_bias.inc"],
      files: {
        "top.sp": {
          source: { kind: "text", text: '* Top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
          anchored_source: { kind: "inline" },
          trust: "local-user",
          paths: [],
          redirects: { include: {}, package: {}, subckt: {} },
        },
        "remote_bias.inc": {
          source: { kind: "src", value: "https://fail.example.test/remote_bias.inc" },
          anchored_source: { kind: "remote", url: "https://fail.example.test/remote_bias.inc" },
          trust: "local-user",
          paths: [],
          redirects: { include: {}, package: {}, subckt: {} },
        },
      },
      meta: {},
      leaves: [],
      paths: [],
      redirects: { include: {}, package: {}, subckt: {} },
      order: ["top.sp", "remote_bias.inc"],
      config: { display: {}, display_ignored: [] },
      trust: "local-user",
      compat: { mode: "native-format3" },
    };
    mountStore.mountLibrary({ manifest, origin: "local", base: "/remote-fail" });
  });

  await page.locator("#tab-files").click();
  const remoteRow = page.locator('.lib-mounted .lib-mount-file[data-logical-path="remote_bias.inc"] .pool-open');
  const topRow = page.locator('.lib-mounted .lib-mount-file[data-logical-path="top.sp"] .pool-open');
  await expect(remoteRow).toBeVisible();

  // 2a. Clicking remote file while offline and choosing "Stay offline" shows NO follow-up error modal.
  await remoteRow.click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
  await dialog.getByRole("button", { name: "Stay offline" }).click();
  await expect(dialog).toHaveCount(0);
  await page.waitForTimeout(100);
  await expect(dialog).toHaveCount(0);

  // 2b. Clicking remote file and allowing for this session surfaces URL, HTTP status/kind, and underlying reason.
  await remoteRow.click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
  await dialog.getByRole("button", { name: "Allow for this session" }).click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Remote Resource Error");
  await expect(dialog).toContainText("remote_bias.inc");
  await expect(dialog).toContainText("https://fail.example.test/remote_bias.inc");
  await expect(dialog).toContainText("HTTP 502 (fetch-failed)");
  await expect(dialog).toContainText("remote server returned HTTP 502");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);

  // 2c. Clicking primary entry (`top.sp`) opens the entry AND reports its failed remote dependency (`remote_bias.inc`).
  await page.evaluate(() => { window.fakeShell.next = "04-hierarchy"; });
  await topRow.click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Remote Resource Error");
  await expect(dialog).toContainText("Some remote dependencies could not be loaded:");
  await expect(dialog).toContainText("remote_bias.inc");
  await expect(dialog).toContainText("https://fail.example.test/remote_bias.inc");
  await expect(dialog).toContainText("HTTP 502 (fetch-failed)");
  await expect(dialog).toContainText("remote server returned HTTP 502");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
});

test("openMountEntry guards concurrent file removal, suppresses repeat Stay offline prompts per open, and deduplicates config.file errors (P1-1, P1-2, P2-2)", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", network: "ipc" });
  const dialog = page.locator("dialog.dialog");

  // P1-1: If a file is removed while its remote fetch is still pending, stale openMountEntry must not open it or revive activeEntry.
  const raceResult = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { mountStore } = await import("./library-mounts.js");
    const { openMountEntry } = await import("./manifest-engine.js");
    const { currentSource } = await import("./open.js");
    let releaseFetch;
    const fetchStarted = new Promise((resolve) => { window.__markRaceFetch = resolve; });
    shell.networkFetch = async (req) => {
      window.__markRaceFetch();
      await new Promise((resolve) => { releaseFetch = resolve; });
      return {
        ok: true,
        bytes: btoa("* slow remote\nR1 a 0 1k\n.end\n"),
        contentType: "text/plain",
        finalUrl: req.url,
      };
    };
    const m = mountStore.mountLibrary({
      manifest: {
        format: 3,
        kind: "library",
        id: "race-kit",
        name: "Race Kit",
        entries: ["keep.sp", "slow.sp"],
        files: {
          "keep.sp": {
            source: { kind: "text", text: "* keep\nR1 a 0 1k\n.end\n" },
            anchored_source: { kind: "inline" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
          "slow.sp": {
            source: { kind: "src", value: "https://slow.example.test/slow.sp" },
            anchored_source: { kind: "remote", url: "https://slow.example.test/slow.sp" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
        },
        meta: {},
        leaves: [],
        pool: [],
        paths: [],
        redirects: { include: {}, package: {}, subckt: {} },
        order: ["keep.sp", "slow.sp"],
        config: { display: {}, display_ignored: [] },
        trust: "local-user",
        compat: { mode: "native-format3" },
      },
      origin: "local",
      base: "/race",
    });
    const beforeSource = currentSource();
    const pending = openMountEntry(m.mountId, "slow.sp");
    await fetchStarted;
    delete m.manifest.files["slow.sp"];
    releaseFetch();
    const opened = await pending;
    const result = {
      opened,
      sameSource: currentSource() === beforeSource,
      activeEntry: m.activeEntry,
    };
    mountStore.unmountLibrary(m.mountId);
    return result;
  });
  expect(raceResult).toEqual({ opened: false, sameSource: true, activeEntry: "keep.sp" });

  // P1-2: Choosing "Stay offline" once suppresses repeat consent dialogs for additional remote deps in the same open,
  // while a brand-new user click on a remote file still prompts again.
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { mountStore } = await import("./library-mounts.js");
    const { resetNetworkSessionGrant } = await import("./network.js");
    resetNetworkSessionGrant();
    window.__networkCalls = [];
    shell.networkGrant = async () => ({ ok: true, scope: "session" });
    shell.networkFetch = async (req) => {
      window.__networkCalls.push(req.url);
      return {
        ok: false,
        kind: "network-denied",
        origin: new URL(req.url).origin,
        message: "Network access is turned off.",
      };
    };
    const m = mountStore.mountLibrary({
      manifest: {
        format: 3,
        kind: "library",
        id: "multi-remote-kit",
        name: "Multi Remote Kit",
        entries: ["top.sp"],
        pool: ["dep1.inc", "dep2.inc"],
        files: {
          "top.sp": {
            source: { kind: "text", text: "* top\nR1 a 0 1k\n.end\n" },
            anchored_source: { kind: "inline" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
          "dep1.inc": {
            source: { kind: "src", value: "https://one.example.test/dep1.inc" },
            anchored_source: { kind: "remote", url: "https://one.example.test/dep1.inc" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
          "dep2.inc": {
            source: { kind: "src", value: "https://two.example.test/dep2.inc" },
            anchored_source: { kind: "remote", url: "https://two.example.test/dep2.inc" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
        },
        meta: {},
        leaves: [],
        paths: [],
        redirects: { include: {}, package: {}, subckt: {} },
        order: ["top.sp", "dep1.inc", "dep2.inc"],
        config: { display: {}, display_ignored: [] },
        trust: "local-user",
        compat: { mode: "native-format3" },
      },
      origin: "local",
      base: "/multi",
    });
    window.__multiMountId = m.mountId;
    window.fakeShell.next = "04-hierarchy";
  });

  await page.locator("#tab-files").click();
  await page.locator('.lib-mounted[data-mount] .lib-mount-file[data-logical-path="top.sp"] .pool-open').click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
  await dialog.getByRole("button", { name: "Stay offline" }).click();
  await expect(dialog).toHaveCount(0);
  // Wait briefly to verify no second consent dialog or error dialog appears for dep2.inc.
  await page.waitForTimeout(150);
  await expect(dialog).toHaveCount(0);

  // Starting a NEW open by clicking dep1.inc directly still prompts for consent.
  await page.locator('.lib-mounted .lib-mount-file[data-logical-path="dep1.inc"] .pool-open').click();
  await expect(dialog.locator(".dialog-title")).toHaveText("Network Access");
  await dialog.getByRole("button", { name: "Stay offline" }).click();
  await expect(dialog).toHaveCount(0);

  // P2-2: Recursive openMountEntry triggered by config.file reports a shared failed pool dependency only ONCE.
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { mountStore } = await import("./library-mounts.js");
    const { openMountEntry } = await import("./manifest-engine.js");
    mountStore.unmountLibrary(window.__multiMountId);
    shell.networkFetch = async () => ({
      ok: false,
      kind: "fetch-failed",
      status: 502,
      message: "remote server returned HTTP 502",
    });
    const m = mountStore.mountLibrary({
      manifest: {
        format: 3,
        kind: "library",
        id: "cfg-dedup-kit",
        name: "Config Dedup Kit",
        entries: ["a.sp", "b.sp"],
        pool: ["broken.inc"],
        files: {
          "a.sp": {
            source: { kind: "text", text: "* a\nR1 a 0 1k\n.end\n" },
            anchored_source: { kind: "inline" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
          "b.sp": {
            source: { kind: "text", text: "* b\nR1 a 0 2k\n.end\n" },
            anchored_source: { kind: "inline" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
          "broken.inc": {
            source: { kind: "src", value: "https://broken.example.test/broken.inc" },
            anchored_source: { kind: "remote", url: "https://broken.example.test/broken.inc" },
            trust: "local-user",
            paths: [],
            redirects: { include: {}, package: {}, subckt: {} },
          },
        },
        meta: {},
        leaves: [],
        paths: [],
        redirects: { include: {}, package: {}, subckt: {} },
        order: ["a.sp", "b.sp", "broken.inc"],
        config: { file: "b.sp", display: {}, display_ignored: [] },
        trust: "local-user",
        compat: { mode: "native-format3" },
      },
      origin: "local",
      base: "/cfg-dedup",
    });
    const origBuild = shell.build.bind(shell);
    shell.build = async (src, ...rest) => {
      window.fakeShell.next = "04-hierarchy";
      return origBuild(src, ...rest);
    };
    window.__dedupPromise = openMountEntry(m.mountId, "a.sp", { navigateLocation: true, promptDisplay: false });
  });
  await expect(dialog.locator(".dialog-title")).toHaveText("Remote Resource Error");
  await expect(dialog).toContainText("broken.inc");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  await page.evaluate(() => window.__dedupPromise);
  await page.waitForTimeout(100);
  await expect(dialog).toHaveCount(0);
});

test("lazy Web source.read integrity-mismatch on a non-entry remote dependency rejects it and shows Remote Resource Error (P2-1)", async ({ page }) => {
  test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();

  await page.route("https://tampered.example.test/bad_dep.inc", (route) => route.fulfill({
    status: 200,
    contentType: "text/plain",
    headers: { "access-control-allow-origin": "*" },
    body: "* tampered content\nRbad a 0 99k\n",
  }));

  await page.evaluate(async () => {
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "lazy-integrity-kit",
        entries: ["top.sp"],
        files: {
          "top.sp": { text: '* Top\n.include "bad_dep.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
          "bad_dep.inc": {
            src: "https://tampered.example.test/bad_dep.inc",
            sha256: "0".repeat(64),
          },
        },
      }),
      origin: "local",
      base: "/lazy-int",
    });
    const m = mountStore.mountLibrary({ manifest: parsed, origin: "local", base: "/lazy-int" });
    window.__lazyIntResult = openMountEntry(m.mountId, "top.sp", { promptDisplay: false });
  });

  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".dialog-title")).toHaveText("Remote Resource Error");
  await expect(dialog).toContainText("bad_dep.inc");
  await expect(dialog).toContainText("https://tampered.example.test/bad_dep.inc");
  await expect(dialog).toContainText("integrity-mismatch");
  await dialog.getByRole("button", { name: "Close" }).click();
  await expect(dialog).toHaveCount(0);
  expect(await page.evaluate(() => window.__lazyIntResult)).toBe(false);
});
