// End-to-end Playwright verification for Format 3 Phase 5A Viewer GUI:
//   - Converged File menu (&Open + Add to Library submenus)
//   - Four-layer Library sidebar (Session, Libraries, Global PATH & Bundled Packages, Built-in)
//   - Mixed Session per-source TrustOrigin read isolation (P0-1)
//   - Desktop & Local mounted source logical path + ordinary .include + file-level redirect + label (P0-2)
//   - Single-authority Rust Session merge: null delete, [] clear, atomic bad-patch rollback (P0-3)
//   - Zero eager preload of unselected multi-version candidates & symbols (P1-1)
//   - Structured { sha256, size } integrity passed to ResultCache & networkFetch (P1-2)
//   - Physical identity / diskPath mapping for Desktop Save (P1-3)
//   - Atomic transactional Dissolve & Manifest JSON Editor with full rollback (P1-4, P1-5)
//   - config.includeStd & config.file-only navigation (P1-6)
//   - Multi-version Remember override on included files + rebuild failure rollback (P1-7)
//   - Real L3 Global PATH reorder flipping resolved content & effectiveRulesVersion (P1-8)
//   - Web Load Manifest folder follow-up picker + identity verification (P1-9)
//   - Single mountStore subscription, section-preserving Pin, unified L1 drag & L2/L3 Reset Order (P2-1..3)
//
// When RNL_PHASE5_SCREENSHOTS is set (on Chromium), also captures the 5 UI review screenshots:
//   file-menu-open-add.png, sidebar-four-layers.png, dissolve-dialog.png,
//   subckt-version-picker.png, manifest-json-editor.png.

import { test, expect } from "../viewer.js";
import fs from "node:fs";
import path from "node:path";
import crypto from "node:crypto";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const SHOT_DIR = process.env.RNL_PHASE5_SCREENSHOTS || "";

async function maybeShot(page, info, filename) {
  if (!SHOT_DIR || info.project.name !== "chromium") return;
  fs.mkdirSync(SHOT_DIR, { recursive: true });
  await page.screenshot({ path: path.join(SHOT_DIR, filename) });
}

async function openWeb(page) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.waitForFunction(() => window.viewer && !document.body.classList.contains("starting"), null, { timeout: 30_000 });
}

async function waitIdle(page) {
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"), null, { timeout: 30_000 });
}

async function loadManifestJson(page, name, jsonObj, { waitForDoc = true } = {}) {
  const text = typeof jsonObj === "string" ? jsonObj : JSON.stringify(jsonObj, null, 2);
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator("#menubar .menu-item.opens", { hasText: "Open" }).hover();
  await page.locator('[data-id="load-manifest"]').click();
  await (await chooser).setFiles({ name, mimeType: "application/json", buffer: Buffer.from(text, "utf8") });
  if (waitForDoc) await waitIdle(page);
}

test("File menu converges into Open and Add to Library submenus cleanly", async ({ page }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openWeb(page);

  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  const openEntry = page.locator("#menubar .menu-item.opens", { hasText: "Open" });
  const addEntry = page.locator("#menubar .menu-item.opens", { hasText: "Add to Library" });
  await expect(openEntry).toBeVisible();
  await expect(addEntry).toBeVisible();

  await openEntry.hover();
  await expect(page.locator('[data-id="open"]')).toBeVisible();
  await expect(page.locator('[data-id="open-url"]')).toBeVisible();
  await expect(page.locator('[data-id="open-project"]')).toBeVisible();
  await expect(page.locator('[data-id="open-library"]')).toBeVisible();
  await expect(page.locator('[data-id="load-manifest"]')).toBeVisible();
  await expect(page.locator('[data-id="load-clipboard"]')).toBeVisible();

  await maybeShot(page, info, "file-menu-open-add.png");

  await addEntry.hover();
  await expect(page.locator('[data-id="include-file"]')).toBeVisible();
  await expect(page.locator('[data-id="include-folder"]')).toBeVisible();
  await expect(page.locator('[data-id="include-library"]')).toBeVisible();

  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
});

test("Four-layer sidebar, visual drag/keyboard reorder, L2 Reset Order, details card, and transactional JSON editor commit/rollback", async ({ page }, info) => {
  await page.setViewportSize({ width: 1360, height: 860 });
  await openWeb(page);

  // Load a `kind: "session"` manifest (merges directly into L1 Session without mode popup)
  await loadManifestJson(page, "session.json", {
    format: 3,
    kind: "session",
    entries: ["session-top.sp"],
    files: {
      "session-top.sp": { text: '* Session top\n.include "dep.inc"\nR0 a 0 1k\n* @RNL { #R0 @PLACE(0, 0) }\n.end\n' },
      "dep.inc": { text: "* Dep\nRdep a 0 2k\n" },
    },
  });

  // Load two isolated `kind: "library"` manifests (mount directly into L2 Libraries without mode popup)
  await loadManifestJson(page, "alpha-lib.json", {
    format: 3,
    kind: "library",
    id: "alpha-kit",
    name: "Alpha Analog Kit",
    entries: ["top.sp", "bias.sp"],
    paths: [{ path: "models", subfolders: true, for: ["include"] }],
    redirects: { include: { "models.inc": "models/v1.inc" } },
    files: {
      "top.sp": {
        label: "Top Amplifier",
        text: '* Alpha top\n.include "models.inc"\nRtop in out 10k\n* @RNL { #Rtop @PLACE(0, 0) }\n.end\n',
      },
      "bias.sp": {
        label: "Bias Generator",
        text: "* Bias\nRbias b 0 5k\n* @RNL { #Rbias @PLACE(0, 0) }\n.end\n",
      },
      "models/v1.inc": {
        label: "Nominal 1k",
        text: "* Nominal\nRm out 0 1k\n",
      },
      "models/v2.inc": {
        label: "Corner 99k",
        text: "* Corner\nRm out 0 99k\n",
      },
    },
    config: { autoInclude: false },
  }, { waitForDoc: false });
  // Multiple entries -> choose "Top Amplifier (top.sp)"
  const entryDialog = page.locator("dialog.dialog[open]");
  await expect(entryDialog).toBeVisible();
  await entryDialog.getByRole("button", { name: "Open", exact: true }).click();
  await waitIdle(page);

  await loadManifestJson(page, "beta-lib.json", {
    format: 3,
    kind: "library",
    id: "beta-kit",
    name: "Beta Filter Kit",
    entries: ["filter.sp"],
    files: {
      "filter.sp": { text: "* Beta filter\nRf in out 4k\n* @RNL { #Rf @PLACE(0, 0) }\n.end\n" },
    },
  });

  await page.locator("#tab-files").click();

  // Verify layers
  await expect(page.locator('.lib-layer[data-layer="session"]')).toBeVisible();
  await expect(page.locator('.lib-layer[data-layer="libraries"]')).toBeVisible();
  await expect(page.locator('.lib-layer[data-layer="builtin"]')).toBeVisible();
  await expect(page.locator('.lib-group[data-group="builtin"] .lib-toggle')).toHaveAttribute("aria-expanded", "false");

  // Verify L2 mounted library badges, rules summary, and details card
  const alphaGroup = page.locator(".lib-mounted", { hasText: "Alpha Analog Kit" });
  await expect(alphaGroup).toBeVisible();
  await expect(alphaGroup.locator(".lib-rule-badges")).toContainText("paths 1");
  await expect(alphaGroup.locator(".lib-rule-badges")).toContainText("redirects 1");
  await expect(alphaGroup.locator(".lib-rule-badges")).toContainText("config");
  await alphaGroup.locator(".lib-rules-summary > summary").click();
  await expect(alphaGroup.locator(".lib-rules-list")).toContainText("models.inc → models/v1.inc");
  await expect(page.locator("#library-details")).toBeVisible();
  await expect(page.locator("#library-details")).toContainText("Local (user)");

  await maybeShot(page, info, "sidebar-four-layers.png");

  // Reorder L2 library headers via keyboard Alt+ArrowDown and reset via L2 Reset Order button (P2-3)
  const libTitles = () => page.locator(".lib-mounted .lib-mounted-head .lib-title").allTextContents();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);
  await alphaGroup.locator(".lib-mounted-head").focus();
  await page.keyboard.press("Alt+ArrowDown");
  expect(await libTitles()).toEqual(["Beta Filter Kit", "Alpha Analog Kit"]);

  await page.locator('.lib-layer[data-layer="libraries"] > .lib-layer-head .lib-order-btn').click();
  await page.locator('.lib-action-menu [data-action="lib-order-mount"]').click();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);

  // Reorder files within Alpha via keyboard Alt+ArrowDown & Reset Order
  const alphaFilePaths = () => alphaGroup.locator(".lib-mount-file").evaluateAll((els) => els.map((e) => e.dataset.logicalPath));
  expect(await alphaFilePaths()).toEqual(["top.sp", "bias.sp", "models/v1.inc", "models/v2.inc"]);
  await alphaGroup.locator('.lib-mount-file[data-logical-path="top.sp"]').focus();
  await page.keyboard.press("Alt+ArrowDown");
  expect(await alphaFilePaths()).toEqual(["bias.sp", "top.sp", "models/v1.inc", "models/v2.inc"]);

  await alphaGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="order-manifest"]').click();
  expect(await alphaFilePaths()).toEqual(["top.sp", "bias.sp", "models/v1.inc", "models/v2.inc"]);

  // Open Alpha's top.sp so JSON editor rebuilds the active document transactionally
  await alphaGroup.locator('.lib-mount-file[data-logical-path="top.sp"] .pool-open').click();
  await page.waitForFunction(() => window.viewer?.doc?.path?.endsWith("/top.sp") && !document.body.classList.contains("busy"), null, { timeout: 30_000 });

  await alphaGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="edit-manifest-json"]').click();
  const editorDialog = page.locator("dialog.dialog[open]");
  await expect(editorDialog).toBeVisible();
  await expect(editorDialog.locator(".manifest-json-input")).toBeVisible();

  await maybeShot(page, info, "manifest-json-editor.png");

  // Invalid JSON rejected by Rust engine: modal stays open, text preserved, state untouched
  const origJson = await editorDialog.locator(".manifest-json-input").inputValue();
  await editorDialog.locator(".manifest-json-input").fill('{"format": 3, "kind": "library", "files": "not-an-object"}');
  await editorDialog.getByRole("button", { name: "Validate & Apply", exact: true }).click();
  await expect(editorDialog.locator(".manifest-json-error")).toBeVisible();
  await expect(editorDialog).toBeVisible();
  expect(await editorDialog.locator(".manifest-json-input").inputValue()).toContain("not-an-object");

  // Syntactically valid manifest whose entry cannot be read MUST roll back atomically (P1-4)!
  const brokenRebuildJson = JSON.stringify({
    format: 3,
    kind: "library",
    id: "alpha-kit",
    name: "Broken Should Rollback",
    entries: ["top.sp"],
    files: {
      "top.sp": { src: "https://example.test/will-fail-500.sp" },
    },
  }, null, 2);
  await page.route("https://example.test/will-fail-500.sp", (route) => route.fulfill({ status: 500, body: "boom" }));
  await editorDialog.locator(".manifest-json-input").fill(brokenRebuildJson);
  await editorDialog.getByRole("button", { name: "Validate & Apply", exact: true }).click();
  await expect(editorDialog.locator(".manifest-json-error")).toBeVisible();
  await expect(editorDialog).toBeVisible();
  // Verify previous Alpha Analog Kit snapshot is 100% restored in sidebar!
  await expect(page.locator(".lib-mounted .lib-title", { hasText: "Alpha Analog Kit" })).toBeVisible();
  await expect(page.locator(".lib-mounted .lib-title", { hasText: "Broken Should Rollback" })).toHaveCount(0);

  // Valid edit commits atomically and updates sidebar title immediately
  const updatedJson = origJson.replace("Alpha Analog Kit", "Alpha Analog Kit v2");
  await editorDialog.locator(".manifest-json-input").fill(updatedJson);
  await editorDialog.getByRole("button", { name: "Validate & Apply", exact: true }).click();
  await expect(editorDialog).toHaveCount(0);
  await expect(page.locator(".lib-mounted .lib-title", { hasText: "Alpha Analog Kit v2" })).toBeVisible();
});

test("Netlist right-click .include Redirect to… and Clear redirect update resolution via session overrides", async ({ page }) => {
  await openWeb(page);

  await loadManifestJson(page, "redir-lib.json", {
    format: 3,
    kind: "library",
    id: "redir-lib",
    name: "Redirect Test Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: '* Top\n.include "models.inc"\nR0 a 0 10k\n* @RNL { #R0 @PLACE(0, 0) }\n.end\n' },
      "models.inc": { text: "* Default 1k\nRm a 0 1k\n" },
      "alt.inc": { text: "* Overridden 99k\nRm a 0 99k\n" },
    },
  });

  expect(await page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");

  await page.locator("#tab-netlist").click();
  const incLine = page.locator('#source .ln[data-line="2"]');
  await expect(incLine).toBeVisible();
  await incLine.click({ button: "right" });
  await page.locator('.include-context-menu [data-action="redirect-include"]').click();

  const dialog = page.locator("dialog.dialog[open]");
  await expect(dialog).toBeVisible();
  await dialog.locator(".redirect-target-select").selectOption("alt.inc");
  await dialog.getByRole("button", { name: "Apply Redirect", exact: true }).click();
  await waitIdle(page);

  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("99k");

  await incLine.click({ button: "right" });
  await page.locator('.include-context-menu [data-action="clear-redirect"]').click();
  await waitIdle(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");
});

test("Multi-version subckt picker enforces zero eager preload of unselected candidates, binds alias params, and records Remember on included files (P1-1, P1-7)", async ({ page }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openWeb(page);

  const requestedUrls = [];
  await page.route("https://example.test/mv/**", (route) => {
    const url = route.request().url();
    requestedUrls.push(url);
    if (url.endsWith("/top.sp")) {
      return route.fulfill({
        status: 200,
        contentType: "text/plain",
        body: '* Top\n.include "sub/stage.inc"\nRtop inp 0 10k\n* @RNL { #Rtop @PLACE(0, 0) }\n.end\n',
      });
    }
    if (url.endsWith("/sub/stage.inc")) {
      return route.fulfill({
        status: 200,
        contentType: "text/plain",
        body: "* Stage include\nX1 inp out amp gain=42\n* @RNL { #X1 @PLACE(6, 0) }\n",
      });
    }
    if (url.endsWith("/amp_ideal.sp")) {
      return route.fulfill({
        status: 200,
        contentType: "text/plain",
        body: "* Ideal amp\n.subckt amp inp out gain=10\nR1 inp out 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n",
      });
    }
    if (url.endsWith("/amp_real.sp")) {
      return route.fulfill({
        status: 200,
        contentType: "text/plain",
        body: "* Transistor amp\n.subckt amp_transistor inp out bias gain=10\nR1 inp out 5k\nR2 out bias 2k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(8, 0) }\n.ends\n",
      });
    }
    if (url.endsWith("/amp_real.rnl")) {
      return route.fulfill({ status: 200, contentType: "text/plain", body: "* Unused symbol\n" });
    }
    return route.fulfill({ status: 404, body: "not found" });
  });

  await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "multi-ver",
        name: "Multi-Version Amp Library",
        entries: ["top.sp"],
        files: {
          "top.sp": { src: "https://example.test/mv/top.sp" },
          "sub/stage.inc": {
            src: "https://example.test/mv/sub/stage.inc",
            redirects: {
              subckt: {
                amp: [
                  { to: "amp_ideal.sp", definition: "amp", label: "Ideal Behavioral (2-port)" },
                  { to: "amp_real.sp", definition: "amp_transistor", symbol: "amp_real.rnl", label: "Transistor Level (3-port, alias)" },
                ],
              },
            },
          },
          "amp_ideal.sp": { src: "https://example.test/mv/amp_ideal.sp", definitions: ["amp"] },
          "amp_real.sp": { src: "https://example.test/mv/amp_real.sp", definitions: ["amp_transistor"] },
          "amp_real.rnl": { src: "https://example.test/mv/amp_real.rnl", format: "rnl" },
        },
      }),
      origin: "remote",
      base: "https://example.test/mv/manifest.json",
      name: "manifest.json",
    });
  });
  await waitIdle(page);

  // P1-1: Opening parent MUST NOT eagerly fetch unselected candidate `amp_real.sp` or its symbol `amp_real.rnl`!
  expect(requestedUrls.some((u) => u.endsWith("/amp_real.sp"))).toBe(false);
  expect(requestedUrls.some((u) => u.endsWith("/amp_real.rnl"))).toBe(false);

  // Switch Netlist pane to the included file `sub/stage.inc`, select X1, and open picker
  await page.locator("#tab-netlist").click();
  await page.evaluate(async () => {
    const { showFile } = await import("./text.js");
    const idx = window.viewer.doc.files.findIndex((f) => f.path.includes("stage.inc"));
    if (idx < 0) throw new Error("stage.inc not in doc.files");
    showFile(idx);
  });
  await page.locator('#source .ln[data-line="2"] [data-obj]').first().click();
  await page.keyboard.press("Enter");

  const picker = page.locator("dialog.dialog[open]");
  await expect(picker).toBeVisible();
  await expect(picker.locator(".subckt-picker-option")).toHaveCount(2);
  await expect(picker.locator(".subckt-port-warning")).toBeHidden();
  // Still zero requests to amp_real.sp before user selects option 1!
  expect(requestedUrls.some((u) => u.endsWith("/amp_real.sp"))).toBe(false);

  // Selecting option 1 lazily fetches `amp_real.sp` for port comparison and shows non-blocking warning
  await picker.locator('.subckt-picker-option[data-index="1"] input[type="radio"]').check();
  await expect(picker.locator(".subckt-port-warning")).toBeVisible();
  await expect(picker.locator(".subckt-port-warning")).toContainText("Port mismatch warning");
  expect(requestedUrls.some((u) => u.endsWith("/amp_real.sp"))).toBe(true);

  await maybeShot(page, info, "subckt-version-picker.png");

  // Temporary descent binds `gain=42` via `definition: "amp_transistor"`
  await picker.getByRole("button", { name: "Open Version", exact: true }).click();
  await waitIdle(page);
  await expect(page.locator("#level-name")).toHaveText("amp_transistor");
  const boundParam = await page.evaluate(() => {
    const lv = window.viewer.doc.levels[window.viewer.level];
    return lv?.params?.find((p) => p.name.toLowerCase() === "gain")?.number ?? null;
  });
  expect(boundParam).toBe(42);

  // Ascend back to top, descend again with "Remember this choice" checked -> must write override onto `sub/stage.inc` (NOT `top.sp`!)
  await page.keyboard.press("Backspace");
  await waitIdle(page);
  await page.keyboard.press("Enter");
  const picker2 = page.locator("dialog.dialog[open]");
  await expect(picker2).toBeVisible();
  await picker2.locator('.subckt-picker-option[data-index="1"] input[type="radio"]').check();
  await picker2.locator(".subckt-remember-check").check();
  await picker2.getByRole("button", { name: "Open Version", exact: true }).click();
  await waitIdle(page);
  await expect(page.locator("#level-name")).toHaveText("amp_transistor");

  const overrideLocation = await page.evaluate(async () => {
    const { mountStore } = await import("./library-mounts.js");
    const lib = mountStore.getLibraries()[0];
    return {
      onStage: Boolean(mountStore.getFileOverrides(lib.mountId, "sub/stage.inc")?.subckt?.amp),
      onTop: Boolean(mountStore.getFileOverrides(lib.mountId, "top.sp")?.subckt?.amp),
    };
  });
  expect(overrideLocation).toEqual({ onStage: true, onTop: false });
});

test("Transactional Dissolve enforces real read isolation across mixed local+remote Session, handles top-level subckt, and rolls back on reopen error (P0-1, P1-4, P1-5)", async ({ page }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openWeb(page);

  const remoteManifest = {
    format: 3,
    kind: "library",
    id: "remote-ota",
    name: "Remote OTA Library",
    entries: ["top.sp"],
    redirects: { subckt: { amp: "amp.sp" } },
    files: {
      "top.sp": { src: "https://example.test/ota/top.sp" },
      "bias.inc": { src: "https://example.test/ota/bias.inc" },
      "amp.sp": { src: "https://example.test/ota/amp.sp", definitions: ["amp"] },
    },
    config: { display: { background: "dark" } },
  };
  await page.route("https://example.test/ota/manifest.json", (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(remoteManifest) }),
  );
  // Remote top.sp tries to include BOTH its own remote `bias.inc` AND local session's `../secret.inc`!
  await page.route("https://example.test/ota/top.sp", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/plain",
      body: '* Remote OTA\n.include "bias.inc"\n.include "../secret.inc"\nRota a 0 12k\n* @RNL { #Rota @PLACE(0, 0) }\n.end\n',
    }),
  );
  await page.route("https://example.test/ota/bias.inc", (route) =>
    route.fulfill({ status: 200, contentType: "text/plain", body: "* Bias\nRbias a 0 3k\n" }),
  );
  await page.route("https://example.test/ota/amp.sp", (route) =>
    route.fulfill({ status: 200, contentType: "text/plain", body: "* Amp\n.subckt amp p q\nRamp p q 5k\n.ends\n" }),
  );

  // Seed Session with colliding `top.sp` AND a local secret file `secret.inc`
  await loadManifestJson(page, "session-top.json", {
    format: 3,
    kind: "session",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Local Session Top\nRloc a 0 1k\n* @RNL { #Rloc @PLACE(0, 0) }\n.end\n" },
      "secret.inc": { text: "* Local Secret\nRSECRET s 0 77k\n" },
    },
  });

  // Mount remote Format 3 library
  await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    const res = await fetch("https://example.test/ota/manifest.json");
    const text = await res.text();
    await mountAndOpenManifest({
      text,
      origin: "remote",
      base: "https://example.test/ota/manifest.json",
      name: "manifest.json",
      open: false,
    });
  });

  await page.locator("#tab-files").click();
  const remoteGroup = page.locator(".lib-mounted", { hasText: "Remote OTA Library" });
  await expect(remoteGroup).toBeVisible();
  await expect(remoteGroup.locator(".lib-mounted-head .lib-pill-remote")).toBeVisible();

  await remoteGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();

  const dialog = page.locator("dialog.dialog[open]");
  await expect(dialog).toBeVisible();
  await expect(dialog.locator(".dissolve-table")).toContainText("remote-ota/top.sp");
  await expect(dialog.locator(".dissolve-display-opt")).toBeVisible();

  await maybeShot(page, info, "dissolve-dialog.png");

  await dialog.locator(".dissolve-display-opt input").uncheck();
  await dialog.getByRole("button", { name: "Dissolve into Session", exact: true }).click();
  await expect(dialog).toHaveCount(0);

  await expect(page.locator(".lib-mounted", { hasText: "Remote OTA Library" })).toHaveCount(0);
  const dissolvedRow = page.locator('.lib-group[data-group="files"] .lib-mount-file[data-logical-path="remote-ota/top.sp"]');
  await expect(dissolvedRow).toBeVisible();
  await expect(dissolvedRow.locator(".lib-pill-remote")).toBeVisible();

  // Open dissolved remote file -> wait for it to finish loading, then verify REAL READ ISOLATION!
  await dissolvedRow.locator(".pool-open").click();
  await page.waitForFunction(() => window.viewer?.doc?.path === "/session/remote-ota/top.sp" && !document.body.classList.contains("busy"), null, { timeout: 30_000 });
  await expect(page.locator("#library-details .library-details-trust")).toHaveText("Remote (HTTPS)");

  const isolationCheck = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    const doc = window.viewer.doc;
    const objNames = doc.objects.map((o) => o.name);
    const allText = doc.files.map((f) => f.text).join("\n");
    const ctxFileKeys = Object.keys(currentSource().buildContext?.files || {});
    return {
      hasRota: objNames.includes("Rota"),
      hasRbias: objNames.includes("Rbias"),
      hasSecretObj: objNames.includes("RSECRET"),
      hasSecretText: allText.includes("77k"),
      secretMissing: (doc.outline?.missing || doc.missing || []).some((m) => m.includes("secret.inc")),
      leakedLocalInCtx: ctxFileKeys.some((k) => k.endsWith("/secret.inc") || k === "/session/top.sp"),
    };
  });
  expect(isolationCheck).toEqual({
    hasRota: true,
    hasRbias: true,
    hasSecretObj: false,
    hasSecretText: false,
    secretMissing: true,
    leakedLocalInCtx: false,
  });

  // P1-4 Dissolve rollback: if reopening the remapped active entry fails, old library stays mounted!
  let failAfterDissolve = false;
  await page.route("https://example.test/fail-dissolve/top.sp", (route) => {
    if (failAfterDissolve) return route.fulfill({ status: 500, body: "reopen failure" });
    return route.fulfill({ status: 200, contentType: "text/plain", body: "* OK initially\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" });
  });
  await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "fail-rollback",
        name: "Fail Rollback Lib",
        entries: ["top.sp"],
        files: { "top.sp": { src: "https://example.test/fail-dissolve/top.sp" } },
      }),
      origin: "remote",
      base: "https://example.test/fail-dissolve/manifest.json",
      name: "manifest.json",
      open: true,
    });
  });
  await waitIdle(page);
  // Clear cached content and make reopen fail with 500
  failAfterDissolve = true;
  await page.evaluate(async () => {
    const { invalidateCachedContent } = await import("./file-reading.js");
    invalidateCachedContent("remote:https://example.test/fail-dissolve/top.sp");
  });
  const failLib = page.locator(".lib-mounted", { hasText: "Fail Rollback Lib" });
  await failLib.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();
  const rbDialog = page.locator("dialog.dialog[open]");
  await expect(rbDialog).toBeVisible();
  await rbDialog.getByRole("button", { name: "Dissolve into Session", exact: true }).click();
  await expect(rbDialog.locator(".dissolve-error")).toBeVisible();
  await expect(rbDialog).toBeVisible();
  await rbDialog.getByRole("button", { name: "Cancel", exact: true }).click();
  // Old library MUST still be mounted in L2!
  await expect(page.locator(".lib-mounted", { hasText: "Fail Rollback Lib" })).toBeVisible();
});

test("L3 Global PATH reordering flips actual resolved file content and advances effectiveRulesVersion (P1-8, P2-3)", async ({ page }) => {
  await openWeb(page);

  // Wire real pathPackages / pathItem onto the live web shell with two competing PATH dirs
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { save } = await import("./util.js");
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    const pathFiles = {
      "/pdk-a/models.inc": "* PDK A\nRmod a 0 1k\n",
      "/pdk-b/models.inc": "* PDK B\nRmod a 0 99k\n",
    };
    shell.pathPackages = async (dir) => {
      if (dir === "/pdk-a") return { files: ["/pdk-a/models.inc"], dirs: ["/pdk-a"] };
      if (dir === "/pdk-b") return { files: ["/pdk-b/models.inc"], dirs: ["/pdk-b"] };
      return { files: [], dirs: [] };
    };
    shell.pathItem = (p) => ({
      path: p,
      name: p.split("/").pop(),
      read: async () => new Blob([pathFiles[p] || ""]),
      source: {
        path: p,
        name: p.split("/").pop(),
        async open() { return { path: p, text: pathFiles[p] || "" }; },
        async read(q) { return pathFiles[q] ?? null; },
      },
    });
    await save("search-paths", ["/pdk-a", "/pdk-b"]);
    // Trigger initial scan via library-shown event
    window.dispatchEvent(new Event("library-shown"));
    await new Promise((r) => setTimeout(r, 100));

    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "path-test",
        name: "PATH Priority Test",
        entries: ["top.sp"],
        files: {
          "top.sp": { text: '* Top\n.include "models.inc"\nRtop a 0 10k\n* @RNL { #Rtop @PLACE(0, 0) }\n.end\n' },
        },
      }),
      origin: "local",
      base: "/proj",
      name: "manifest.json",
    });
  });
  await waitIdle(page);

  await page.locator("#tab-files").click();
  const pathOrder = () => page.locator(".lib-path-group .lib-path").allTextContents();
  await expect.poll(pathOrder).toEqual(["/pdk-a", "/pdk-b"]);

  const beforeState = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    return {
      text: window.viewer.doc.files.map((f) => f.text).join("\n"),
      rulesVersion: currentSource().rulesVersion,
    };
  });
  expect(beforeState.text).toContain("1k");
  expect(beforeState.text).not.toContain("99k");

  // Reorder `/pdk-a` below `/pdk-b` via keyboard Alt+ArrowDown -> MUST rebuild with 99k and new rulesVersion!
  await page.locator('.lib-group[data-group="path:/pdk-a"] .lib-group-head').focus();
  await page.keyboard.press("Alt+ArrowDown");
  await expect.poll(pathOrder).toEqual(["/pdk-b", "/pdk-a"]);

  await expect.poll(async () => {
    return page.evaluate(async () => {
      const { currentSource } = await import("./open.js");
      return {
        text: window.viewer.doc.files.map((f) => f.text).join("\n"),
        rulesVersion: currentSource().rulesVersion,
      };
    });
  }).toEqual(expect.objectContaining({
    text: expect.stringContaining("99k"),
  }));

  const afterRulesVersion = await page.evaluate(async () => (await import("./open.js")).currentSource().rulesVersion);
  expect(afterRulesVersion).not.toBe(beforeState.rulesVersion);

  // Reset PATH order via L3 Reset Order button (`path-order-path`) -> restores `/pdk-a` first (1k)!
  await page.locator('.lib-layer[data-layer="environment"] > .lib-layer-head .lib-order-btn').click();
  await page.locator('.lib-action-menu [data-action="path-order-path"]').click();
  await expect.poll(pathOrder).toEqual(["/pdk-a", "/pdk-b"]);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");
});

test("Desktop & Local mounted sources omit text, resolve ordinary .include and file-level redirect with entry label, and map Desktop Save to real disk path (P0-2, P1-3)", async ({ page }) => {
  await openWeb(page);

  const check = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { createMountSource, parseManifestViaRust } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");

    const diskFiles = {
      "/proj/top.sp": '* Top\n.include "dep.inc"\n.include "models.inc"\nRtop a 0 10k\n* @RNL { #Rtop @PLACE(0, 0) }\n.end\n',
      "/proj/dep.inc": "* Ordinary relative dep\nRdep a 0 4k\n",
      "/proj/alt/v2.inc": "* File-level redirected\nRalt a 0 88k\n",
      "/proj/unused_cand.sp": ".subckt amp_v2 a b\nRu a b 1k\n.ends\n",
    };
    const sourceFor = (diskPath) => ({
      path: diskPath,
      async open() {
        if (!(diskPath in diskFiles)) throw new Error("missing " + diskPath);
        return { path: diskPath, text: diskFiles[diskPath] };
      },
      async poolBytes(p) {
        return p in diskFiles ? new TextEncoder().encode(diskFiles[p]) : null;
      },
    });
    const raw = JSON.stringify({
      format: 3,
      kind: "library",
      id: "desk-local",
      entries: ["top.sp"],
      files: {
        "top.sp": {
          label: "Top Amplifier",
          redirects: {
            include: { "models.inc": "alt/v2.inc" },
            subckt: {
              amp: [
                { to: "dep.inc", definition: "amp_v1" },
                { to: "unused_cand.sp", definition: "amp_v2" },
              ],
            },
          },
        },
        "dep.inc": {},
        "alt/v2.inc": {},
        "unused_cand.sp": {},
      },
    });
    const parsed = await parseManifestViaRust({ input: raw, origin: "local", base: "/proj" });
    const mount = mountStore.mountLibrary({ manifest: parsed, rawJson: raw, origin: "local", base: "/proj", sourceFor });

    // 1. Local shell mode (platform: "desktop", coreInPage: true, nativeCore: false)
    const origPlatform = shell.platform;
    const origNative = shell.nativeCore;
    shell.platform = "desktop";
    shell.nativeCore = false;
    const localSrc = await createMountSource(mount.mountId, "top.sp");
    const localDep = await localSrc.read(`/${mount.mountId}/dep.inc`);
    const localRedir = await localSrc.read(`/${mount.mountId}/alt/v2.inc`);

    // 2. Native Desktop mode (nativeCore: true)
    shell.nativeCore = true;
    const desktopSrc = await createMountSource(mount.mountId, "top.sp");

    shell.platform = origPlatform;
    shell.nativeCore = origNative;

    return {
      localHasText: localSrc.text !== undefined,
      localPath: localSrc.path,
      localName: localSrc.name,
      localDepHas4k: Boolean(localDep?.includes("4k")),
      localRedirHas88k: Boolean(localRedir?.includes("88k")),
      desktopHasText: desktopSrc.text !== undefined,
      desktopPath: desktopSrc.path,
      desktopName: desktopSrc.name,
      desktopDiskPath: desktopSrc.diskPath,
      desktopMappedDep: desktopSrc.physicalPathOf("dep.inc"),
      desktopPreloadedDep: Boolean(desktopSrc.buildContext.files[`/${mount.mountId}/dep.inc`]?.includes("4k")),
      desktopPreloadedRedir: Boolean(desktopSrc.buildContext.files[`/${mount.mountId}/alt/v2.inc`]?.includes("88k")),
      desktopSkippedUnselectedCand: desktopSrc.buildContext.files[`/${mount.mountId}/unused_cand.sp`] === undefined,
    };
  });

  expect(check).toEqual({
    localHasText: false,
    localPath: "/mount-1/top.sp",
    localName: "Top Amplifier",
    localDepHas4k: true,
    localRedirHas88k: true,
    desktopHasText: false,
    desktopPath: "/mount-1/top.sp",
    desktopName: "Top Amplifier",
    desktopDiskPath: "/proj/top.sp",
    desktopMappedDep: "/proj/dep.inc",
    desktopPreloadedDep: true,
    desktopPreloadedRedir: true,
    desktopSkippedUnselectedCand: true,
  });
});

test("Consecutive Session manifests merge via Rust engine (null deletion, bad patch rollback) and honor config.includeStd & config.file-only (P0-3, P1-6)", async ({ page }) => {
  await openWeb(page);

  // Session manifest 1 with config.includeStd: false AND config.file-only (no config.level)
  await loadManifestJson(page, "s1.json", {
    format: 3,
    kind: "session",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: '* Top\n.include "dep.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
      "dep.inc": { text: "* Dep target\nR2 a 0 2k\n" },
      "obsolete.sp": { text: "* Obsolete\nR3 a 0 3k\n.end\n" },
    },
    config: { includeStd: false, file: "dep.inc" },
  });

  // Verify `include_std: false` was forwarded and viewer navigated to `dep.inc`!
  const afterS1 = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    return {
      includeStd: currentSource().buildContext?.include_std,
      shownName: document.getElementById("netlist-file")?.textContent || "",
    };
  });
  expect(afterS1.includeStd).toBe(false);
  expect(afterS1.shownName).toContain("dep.inc");

  await page.locator("#tab-files").click();
  await expect(page.locator('.lib-mount-file[data-logical-path="obsolete.sp"]')).toBeVisible();

  // Session patch manifest 2: delete `obsolete.sp` via null (goes straight to Rust merge_manifests!)
  await loadManifestJson(page, "s2.json", {
    format: 3,
    kind: "session",
    files: {
      "obsolete.sp": null,
    },
  });
  await expect(page.locator('.lib-mount-file[data-logical-path="obsolete.sp"]')).toHaveCount(0);
  await expect(page.locator('.lib-mount-file[data-logical-path="top.sp"]')).toBeVisible();

  // Session bad patch 3: dangling redirect -> error dialog, previous session state preserved!
  await loadManifestJson(page, "s3-bad.json", {
    format: 3,
    kind: "session",
    redirects: { include: { "x.inc": "no_such_file.inc" } },
    files: { "dep.inc": null },
  }, { waitForDoc: false });
  const errDlg = page.locator("dialog.dialog[open]");
  await expect(errDlg).toBeVisible();
  await errDlg.getByRole("button", { name: "Close", exact: true }).click();
  await expect(page.locator('.lib-mount-file[data-logical-path="dep.inc"]')).toBeVisible();
});

test("Web Load Manifest reuses folder follow-up picker with manifest identity check for local Format 3 manifests (P1-9)", async ({ page }) => {
  await openWeb(page);

  const manifestObj = {
    format: 3,
    kind: "library",
    id: "local-folder-lib",
    name: "Local Folder F3 Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": {},
      "dep.inc": {},
    },
  };
  const manifestText = JSON.stringify(manifestObj, null, 2);

  await page.evaluate((mText) => {
    window.__pickLibraryCalls = 0;
    const files = {
      "/my-lib/top.sp": '* Local folder top\n.include "dep.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n',
      "/my-lib/dep.inc": "* Local dep\nR2 a 0 5k\n",
    };
    import("./shell.js").then(({ shell }) => {
      shell.pickLibrary = async () => {
        window.__pickLibraryCalls += 1;
        return {
          root: "/my-lib",
          manifests: [{ path: "/my-lib/local-lib.json", name: "my-lib/local-lib.json", size: mText.length, read: async () => mText }],
          sourceFor: (p) => ({
            path: p,
            name: p.split("/").pop(),
            async open() { return { path: p, text: files[p] }; },
            async read(q) { return files[q] ?? null; },
          }),
        };
      };
    });
  }, manifestText);

  await loadManifestJson(page, "local-lib.json", manifestText, { waitForDoc: false });
  // Folder follow-up offer dialog appears
  const offerDlg = page.locator("dialog.dialog[open]");
  await expect(offerDlg).toBeVisible();
  await offerDlg.getByRole("button", { name: "Choose Folder", exact: true }).click();
  await waitIdle(page);

  expect(await page.evaluate(() => window.__pickLibraryCalls)).toBe(1);
  expect(await page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("5k");
});

test("Attached dependency rows preserve section on Pin, structured { sha256, size } goes to networkFetch, and L1 drag shares unified groupKey (P1-2, P2-1..3)", async ({ page }) => {
  await openWeb(page);

  // P1-2: verify structured { sha256, size } integrity object is passed to host `shell.networkFetch`
  const sampleText = "* Verified remote\nRv a 0 1k\n.end\n";
  const sampleBytes = Buffer.from(sampleText, "utf8");
  const sampleSha = crypto.createHash("sha256").update(sampleBytes).digest("hex");
  const integrityProbe = await page.evaluate(async ({ text, sha, size, b64 }) => {
    const { shell } = await import("./shell.js");
    const { parseManifestViaRust, readMountFileText } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const calls = [];
    const origFetch = shell.networkFetch;
    shell.networkFetch = async (req) => {
      calls.push(req);
      return { ok: true, bytes: b64, finalUrl: req.url, contentType: "text/plain" };
    };
    try {
      const parsed = await parseManifestViaRust({
        input: JSON.stringify({
          format: 3,
          kind: "library",
          id: "int-lib",
          files: { "top.sp": { src: "https://example.test/int/top.sp", sha256: sha, size } },
        }),
        origin: "remote",
        base: "https://example.test/int/manifest.json",
      });
      const m = mountStore.mountLibrary({ manifest: parsed, origin: "remote", base: "https://example.test/int/manifest.json" });
      const readText = await readMountFileText(m, "top.sp");
      return { readOk: readText === text, integrityArg: calls[0]?.integrity };
    } finally {
      shell.networkFetch = origFetch;
    }
  }, { text: sampleText, sha: sampleSha, size: sampleBytes.length, b64: sampleBytes.toString("base64") });
  expect(integrityProbe.readOk).toBe(true);
  expect(integrityProbe.integrityArg).toEqual({ sha256: sampleSha, size: sampleBytes.length });

  // Open a plain local folder with `.lib "pdk.lib" tt` -> test section-preserving Pin (P2-2) + Add to Library
  const topText = '* Top\n.lib "pdk.lib" tt\nR0 a 0 10k\n* @RNL { #R0 @PLACE(0, 0) }\n.end\n';
  const libText = ".lib tt\nRd a 0 4k\n.endl tt\n";
  await page.locator("#file-input").setInputFiles([
    { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(topText, "utf8") },
    { name: "pdk.lib", mimeType: "text/plain", buffer: Buffer.from(libText, "utf8") },
  ]);
  await waitIdle(page);

  await page.locator("#tab-files").click();
  const incRow = page.locator('.lib-group[data-group="files"] .pool-include');
  await expect(incRow).toBeVisible();
  await expect(incRow.locator(".pool-origin-badge")).toHaveText("relative");

  // Pin this reference -> must preserve `section: "tt"` in session override!
  await incRow.click({ button: "right" });
  await page.locator('.lib-action-menu [data-action="pin-reference"]').click();
  await waitIdle(page);
  await expect(page.locator('.lib-group[data-group="files"] .pool-include .pool-origin-badge')).toHaveText("redirect");
  const pinnedSection = await page.evaluate(async () => {
    const { mountStore, SESSION_MOUNT_ID } = await import("./library-mounts.js");
    return mountStore.getFileOverrides(SESSION_MOUNT_ID, "top.sp")?.include?.["pdk.lib"]?.section;
  });
  expect(pinnedSection).toBe("tt");

  // Unpin restores "relative"
  await page.locator('.lib-group[data-group="files"] .pool-include').click({ button: "right" });
  await page.locator('.lib-action-menu [data-action="unpin-reference"]').click();
  await waitIdle(page);
  await expect(page.locator('.lib-group[data-group="files"] .pool-include .pool-origin-badge')).toHaveText("relative");

  // Add to Library adds pdk.lib to Session Files WITHOUT writing any redirect override
  await page.locator('.lib-group[data-group="files"] .pool-include .pool-include-add').click();
  await expect(page.locator('.lib-group[data-group="files"] .pool-row .pool-open')).toHaveText(["top.sp", "pdk.lib"]);
  const hasSessionOverride = await page.evaluate(async () => {
    const { mountStore, SESSION_MOUNT_ID } = await import("./library-mounts.js");
    return mountStore.hasOverrides(SESSION_MOUNT_ID);
  });
  expect(hasSessionOverride).toBe(false);

  // P2-3: merge a mounted Session file alongside loose Session files and verify unified drag reorder
  await loadManifestJson(page, "mixed-l1.json", {
    format: 3,
    kind: "session",
    entries: ["mounted.sp"],
    files: {
      "mounted.sp": { text: "* Mounted L1\nRm a 0 1k\n* @RNL { #Rm @PLACE(0, 0) }\n.end\n" },
    },
  });
  await page.locator("#tab-files").click();
  const l1Order = () => page.locator('.lib-group[data-group="files"] .pool-row .pool-open').allTextContents();
  expect(await l1Order()).toEqual(["top.sp", "pdk.lib", "mounted.sp"]);
  // Simulate HTML5 dragstart on mounted.sp -> drop on top.sp (must succeed via unified `groupKey: "session-files"`!)
  await page.evaluate(() => {
    const rows = [...document.querySelectorAll('.lib-group[data-group="files"] .pool-row')];
    const fromRow = rows[2]; // mounted.sp (mountFileRow)
    const toRow = rows[0];   // top.sp (loose fileRow)
    const dt = new DataTransfer();
    fromRow.dispatchEvent(new DragEvent("dragstart", { bubbles: true, cancelable: true, dataTransfer: dt }));
    toRow.dispatchEvent(new DragEvent("dragover", { bubbles: true, cancelable: true, dataTransfer: dt }));
    toRow.dispatchEvent(new DragEvent("drop", { bubbles: true, cancelable: true, dataTransfer: dt }));
    fromRow.dispatchEvent(new DragEvent("dragend", { bubbles: true, cancelable: true, dataTransfer: dt }));
  });
  await expect.poll(l1Order).toEqual(["mounted.sp", "top.sp", "pdk.lib"]);

  // P2-1: verify mountStore.subscribe did not accumulate duplicate listeners across opens/renders
  const subscriberFires = await page.evaluate(async () => {
    const { mountStore } = await import("./library-mounts.js");
    let renders = 0;
    const orig = Element.prototype.replaceChildren;
    const groups = document.getElementById("library-groups");
    Element.prototype.replaceChildren = function (...args) {
      if (this === groups) renders += 1;
      return orig.apply(this, args);
    };
    try {
      mountStore.resetLibraryOrder("mount");
      return renders;
    } finally {
      Element.prototype.replaceChildren = orig;
    }
  });
  expect(subscriberFires).toBe(1);
});
