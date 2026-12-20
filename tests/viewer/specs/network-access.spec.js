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

test("remote document skips disk watch, comment folder watch, and local sidecar discovery (P0-2)", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const beforeCommentNames = (await viewer.calls("commentNames")).length;
  const beforeConfirm = (await viewer.calls("confirmCommentFile")).length;

  await viewer.build(() => page.evaluate(async () => {
    const { openSource } = await import("./open.js");
    await openSource({ name: "remote.sp", path: "/remote/remote.sp", fixture: "04-hierarchy", remote: true, trust: "remote" }, false);
  }));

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
    return {
      solveCall: calls.find(([c]) => c === "solve_preview")?.[1],
      newWindowCall: calls.find(([c]) => c === "new_window")?.[1],
      readerOptions: reader.options,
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
      files: { "/host-bundled/secret-l3/0.1/secret-l3.rnl": '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="secret-l3", version="0.1"); }\n' },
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
    const l3Blocked = l3Res.diagnostics.some((d) => /secret-l3/.test(d.message));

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

    // Also verify catalog-carrying Format 3 buildContext aligns library_prefix === "" in web.reader().
    const catalogSource = {
      ...f3Source,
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
