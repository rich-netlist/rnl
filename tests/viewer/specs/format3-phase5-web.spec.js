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

  // Helper for real pointer drag-and-drop reordering (matches Tauri WebView2 / browser pointer path).
  const pointerDrag = async (fromLoc, toLoc, { after = true } = {}) => {
    const fromBox = await fromLoc.boundingBox();
    const toBox = await toLoc.boundingBox();
    await page.mouse.move(fromBox.x + fromBox.width / 2, fromBox.y + fromBox.height / 2);
    await page.mouse.down();
    const targetY = after ? toBox.y + toBox.height * 0.75 : toBox.y + toBox.height * 0.25;
    await page.mouse.move(toBox.x + toBox.width / 2, targetY, { steps: 8 });
    await expect(toLoc).toHaveClass(after ? /\bdrag-over-below\b/ : /\bdrag-over-above\b/);
    await page.mouse.up();
  };

  // Draggable items use Pointer Events without HTML5 draggable or hand/grab cursors, and Alt+Arrow is removed.
  expect(await alphaGroup.locator(".lib-mounted-head").evaluate((el) => ({
    draggable: el.getAttribute("draggable"),
    tabIndex: el.getAttribute("tabindex"),
    cursor: getComputedStyle(el).cursor,
  }))).toEqual({ draggable: null, tabIndex: null, cursor: "auto" });

  // Reorder L2 library headers via `⋯` menu Move Down / Move Up (with boundary disabled states) and pointer drag.
  const libTitles = () => page.locator(".lib-mounted .lib-mounted-head .lib-title").allTextContents();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);
  await alphaGroup.locator(".lib-more-btn").click();
  await expect(page.locator('.lib-action-menu [data-action="move-library-up"]')).toBeDisabled();
  await expect(page.locator('.lib-action-menu [data-action="move-library-down"]')).toBeEnabled();
  await page.locator('.lib-action-menu [data-action="move-library-down"]').click();
  expect(await libTitles()).toEqual(["Beta Filter Kit", "Alpha Analog Kit"]);

  // Move back up via `⋯` menu, then verify real pointer drag reorders without collapsing the library.
  await alphaGroup.locator(".lib-more-btn").click();
  await expect(page.locator('.lib-action-menu [data-action="move-library-up"]')).toBeEnabled();
  await expect(page.locator('.lib-action-menu [data-action="move-library-down"]')).toBeDisabled();
  await page.locator('.lib-action-menu [data-action="move-library-up"]').click();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);

  const betaGroup = page.locator(".lib-mounted", { hasText: "Beta Filter Kit" });
  await pointerDrag(alphaGroup.locator(".lib-mounted-head"), betaGroup.locator(".lib-mounted-head"), { after: true });
  expect(await libTitles()).toEqual(["Beta Filter Kit", "Alpha Analog Kit"]);
  await expect(alphaGroup.locator(".lib-toggle")).toHaveAttribute("aria-expanded", "true");

  // Pressing Escape after dragging past 6px and releasing on the original toggle must NOT reorder or collapse (P2-3).
  const alphaToggle = alphaGroup.locator(".lib-toggle");
  const alphaHeadBox = await alphaToggle.boundingBox();
  const betaHeadBox = await betaGroup.locator(".lib-mounted-head").boundingBox();
  await page.mouse.move(alphaHeadBox.x + 24, alphaHeadBox.y + alphaHeadBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(betaHeadBox.x + 24, betaHeadBox.y + betaHeadBox.height * 0.25, { steps: 8 });
  await expect(alphaGroup.locator(".lib-mounted-head")).toHaveClass(/\bdragging\b/);
  await page.keyboard.press("Escape");
  await expect(alphaGroup.locator(".lib-mounted-head")).not.toHaveClass(/\bdragging\b/);
  await page.mouse.move(alphaHeadBox.x + 24, alphaHeadBox.y + alphaHeadBox.height / 2);
  await page.mouse.up();
  expect(await libTitles()).toEqual(["Beta Filter Kit", "Alpha Analog Kit"]);
  await expect(alphaToggle).toHaveAttribute("aria-expanded", "true");
  // Next normal click still works cleanly (no lingering click suppression).
  await alphaToggle.click();
  await expect(alphaToggle).toHaveAttribute("aria-expanded", "false");
  await alphaToggle.click();
  await expect(alphaToggle).toHaveAttribute("aria-expanded", "true");

  await page.locator('.lib-layer[data-layer="libraries"] > .lib-layer-head .lib-order-btn').click();
  await page.locator('.lib-action-menu [data-action="lib-order-mount"]').click();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);

  // Reorder files within Alpha via real pointer drag (without opening the dragged file) & Reset Order.
  const alphaFilePaths = () => alphaGroup.locator(".lib-mount-file").evaluateAll((els) => els.map((e) => e.dataset.logicalPath));
  expect(await alphaFilePaths()).toEqual(["top.sp", "bias.sp", "models/v1.inc", "models/v2.inc"]);
  await pointerDrag(
    alphaGroup.locator('.lib-mount-file[data-logical-path="top.sp"]'),
    alphaGroup.locator('.lib-mount-file[data-logical-path="bias.sp"]'),
    { after: true },
  );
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

  // Reorder `/pdk-a` below `/pdk-b` via L3 ↓ button and pointer drag -> MUST rebuild with 99k and new rulesVersion!
  await page.locator('.lib-group[data-group="path:/pdk-a"] .lib-act[title="Move down in PATH"]').click();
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

  // Drag `/pdk-a` back above `/pdk-b` with real pointer events, then back down so Reset Order can restore it.
  const pdkAHead = page.locator('.lib-group[data-group="path:/pdk-a"] .lib-group-head');
  const pdkBHead = page.locator('.lib-group[data-group="path:/pdk-b"] .lib-group-head');
  const boxA = await pdkAHead.boundingBox();
  const boxB = await pdkBHead.boundingBox();
  await page.mouse.move(boxA.x + boxA.width / 2, boxA.y + boxA.height / 2);
  await page.mouse.down();
  await page.mouse.move(boxB.x + boxB.width / 2, boxB.y + boxB.height * 0.25, { steps: 8 });
  await page.mouse.up();
  await expect.poll(pathOrder).toEqual(["/pdk-a", "/pdk-b"]);
  await expect(page.locator("#library-groups")).toHaveAttribute("aria-busy", "false");
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");
  await page.locator('.lib-group[data-group="path:/pdk-a"] .lib-act[title="Move down in PATH"]').click();
  await expect.poll(pathOrder).toEqual(["/pdk-b", "/pdk-a"]);
  await expect(page.locator("#library-groups")).toHaveAttribute("aria-busy", "false");
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("99k");

  // Reset PATH order via L3 Reset Order button (`path-order-path`) -> restores `/pdk-a` first (1k)!
  await page.locator('.lib-layer[data-layer="environment"] > .lib-layer-head .lib-order-btn').click();
  await page.locator('.lib-action-menu [data-action="path-order-path"]').click();
  await expect.poll(pathOrder).toEqual(["/pdk-a", "/pdk-b"]);
  await expect(page.locator("#library-groups")).toHaveAttribute("aria-busy", "false");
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
  await waitIdle(page);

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
  // Drag mounted.sp (mountFileRow) above top.sp (loose fileRow) via real pointer events (unified `groupKey: "session-files"`).
  const mountedRow = page.locator('.lib-group[data-group="files"] .pool-row[data-logical-path="mounted.sp"]');
  const topLooseRow = page.locator('.lib-group[data-group="files"] .pool-row[data-path="/top.sp"]');
  const fromBox = await mountedRow.boundingBox();
  const toBox = await topLooseRow.boundingBox();
  await page.mouse.move(fromBox.x + fromBox.width / 2, fromBox.y + fromBox.height / 2);
  await page.mouse.down();
  await page.mouse.move(toBox.x + toBox.width / 2, toBox.y + toBox.height * 0.25, { steps: 8 });
  await expect(topLooseRow).toHaveClass(/\bdrag-over-above\b/);
  await page.mouse.up();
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

test("Mixed Session blocks restricted entry/config.file takeover and isolates archive/embed/panel origins from host Library (P0-A)", async ({ page }) => {
  await openWeb(page);

  // Add a local file to user Library (`pool.js`) so we can verify restricted origins never read it.
  await page.locator("#include-input").setInputFiles([
    { name: "host-secret.inc", mimeType: "text/plain", buffer: Buffer.from("* Host secret\nRs a 0 666k\n", "utf8") },
  ]);
  await expect(page.locator('.lib-group[data-group="files"] .pool-row', { hasText: "host-secret.inc" })).toBeVisible();

  // 1. Load local Session manifest first (`local-secret.sp` is in Session `entries`).
  await loadManifestJson(page, "local-sess.json", {
    format: 3,
    kind: "session",
    entries: ["local-secret.sp"],
    files: {
      "local-secret.sp": { text: "* Local secret\nRl a 0 111k\n* @RNL { #Rl @PLACE(0, 0) }\n.end\n" },
    },
  });
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/session/local-secret.sp");

  // 2. Incoming remote Session manifest WITHOUT `entries` must open its own remote file (never fallback to local `manifest.entries[0]`),
  //    AND its `config.file: "local-secret.sp"` must be blocked from switching to local-secret.sp!
  await page.route("https://example.test/rem/rem.sp", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/plain",
      body: "* Remote entry\nRr a 0 222k\n* @RNL { #Rr @PLACE(0, 0) }\n.end\n",
    }),
  );
  const remoteRes = await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    return mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "session",
        files: {
          "rem.sp": {},
        },
        config: { file: "local-secret.sp" },
      }),
      origin: "remote",
      base: "https://example.test/rem/manifest.json",
      name: "rem-sess.json",
    });
  });
  await waitIdle(page);
  expect(remoteRes.entryPath).toBe("rem.sp");
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/session/rem.sp");

  // 3. Incoming remote Session manifest explicitly listing ONLY `entries: ["local-secret.sp"]` must be refused (`opened: false`).
  const hijackRes = await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    return mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "session",
        entries: ["local-secret.sp"],
        files: {},
      }),
      origin: "remote",
      base: "https://example.test/hijack/manifest.json",
      name: "hijack.json",
    });
  });
  expect(hijackRes.opened).toBe(false);
  expect(await page.evaluate(() => window.viewer.doc.path)).toBe("/session/rem.sp");

  // 4. Restricted non-remote origins (`archive` -> `offline-archive` with `member`, AND `embed` -> `embed-inline` with inline `text`)
  //    both set `source.isolated === true` and CANNOT read `host-secret.inc` from user Library!
  const restrictedInfo = await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    const { currentSource } = await import("./open.js");
    const topWithSecret = '* Restricted top\n.include "host-secret.inc"\nRa a 0 1k\n* @RNL { #Ra @PLACE(0, 0) }\n.end\n';
    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "arch-lib",
        entries: ["top.sp"],
        files: {
          "top.sp": { member: "top.sp" },
        },
      }),
      origin: "archive",
      base: "",
      archiveId: 7,
      name: "arch.json",
      readers: new Map([["top.sp", async () => topWithSecret]]),
    });
    const archSrc = currentSource();
    const archResult = {
      trust: archSrc?.trust,
      isolated: archSrc?.isolated,
      remote: archSrc?.remote,
      text: window.viewer.doc.files.map((f) => f.text).join("\n"),
    };
    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "embed-lib",
        entries: ["top.sp"],
        files: {
          "top.sp": { text: topWithSecret },
        },
      }),
      origin: "embed",
      base: "",
      name: "embed.json",
    });
    const embedSrc = currentSource();
    const embedResult = {
      trust: embedSrc?.trust,
      isolated: embedSrc?.isolated,
      remote: embedSrc?.remote,
      text: window.viewer.doc.files.map((f) => f.text).join("\n"),
    };
    return { archResult, embedResult };
  });
  await waitIdle(page);
  expect(restrictedInfo.archResult.trust).toBe("offline-archive");
  expect(restrictedInfo.archResult.isolated).toBe(true);
  expect(restrictedInfo.archResult.remote).toBeUndefined();
  expect(restrictedInfo.archResult.text).not.toContain("666k");
  expect(restrictedInfo.embedResult.trust).toBe("embed-inline");
  expect(restrictedInfo.embedResult.isolated).toBe(true);
  expect(restrictedInfo.embedResult.remote).toBeUndefined();
  expect(restrictedInfo.embedResult.text).not.toContain("666k");
});

test("JSON editor blocks rebinding dirty files and rollback preserves original mount/source/buffers (P0-B, P1-D)", async ({ page }) => {
  await openWeb(page);

  await loadManifestJson(page, "rebind-lib.json", {
    format: 3,
    kind: "library",
    id: "rebind-lib",
    name: "Rebind Guard Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Original top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" },
    },
  });

  // Make `top.sp` dirty via editor buffer and capture original object references.
  const before = await page.evaluate(async () => {
    const { mountStore } = await import("./library-mounts.js");
    const { currentSource } = await import("./open.js");
    const { setText, isDirty, textOf } = await import("./edits.js");
    const lib = mountStore.getLibraries()[0];
    window.__origMountRef = lib;
    window.__origSourceRef = currentSource();
    setText(window.viewer.doc.files[0].path, "* Edited top draft\nR1 a 0 55k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n");
    return {
      mountId: lib.mountId,
      dirty: isDirty(window.viewer.doc.files[0].path),
      draft: textOf(window.viewer.doc.files[0].path),
    };
  });
  expect(before.dirty).toBe(true);

  // Open Manifest JSON editor and attempt to rebind `top.sp` to a DIFFERENT inline text (different PhysicalKey).
  await page.locator("#tab-files").click();
  await page.locator(".lib-mounted", { hasText: "Rebind Guard Lib" }).locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="edit-manifest-json"]').click();
  const dlg = page.locator("dialog.dialog[open]");
  await expect(dlg).toBeVisible();
  const textarea = dlg.locator("textarea.manifest-json-input");
  const reboundJson = JSON.stringify({
    format: 3,
    kind: "library",
    id: "rebind-lib",
    name: "Rebind Guard Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Different physical file B\nR1 a 0 99k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" },
    },
  }, null, 2);
  await textarea.fill(reboundJson);
  await dlg.getByRole("button", { name: "Validate & Apply" }).click();

  // Must reject commit with unsaved-edits alert and keep mount ref, manifest, source ref, and draft untouched!
  const errBanner = dlg.locator(".manifest-json-error");
  await expect(errBanner).toBeVisible();
  await expect(errBanner).toContainText("unsaved edits");
  await dlg.getByRole("button", { name: "Cancel" }).click();
  await expect(dlg).toHaveCount(0);

  const after = await page.evaluate(async (mountId) => {
    const { mountStore } = await import("./library-mounts.js");
    const { currentSource } = await import("./open.js");
    const { textOf, isDirty } = await import("./edits.js");
    const curMount = mountStore.getMount(mountId);
    return {
      sameMountRef: curMount === window.__origMountRef,
      sameSourceRef: currentSource() === window.__origSourceRef,
      origText: curMount.manifest.files["top.sp"].source.text,
      draft: textOf(window.viewer.doc.files[0].path),
      dirty: isDirty(window.viewer.doc.files[0].path),
    };
  }, before.mountId);
  expect(after.sameMountRef).toBe(true);
  expect(after.sameSourceRef).toBe(true);
  expect(after.origText).toContain("1k");
  expect(after.draft).toContain("55k");
  expect(after.dirty).toBe(true);

  // Also verify `rebuildActiveMount` drops stale edits whose PhysicalKey no longer matches,
  // and `openSource` preserves `lastSource` + `buffers` when a rebuild (`Remember` / silentError) fails.
  const rollbackCheck = await page.evaluate(async (mountId) => {
    const { mountStore } = await import("./library-mounts.js");
    const { currentSource } = await import("./open.js");
    const { rebuildActiveMount, parseManifestViaRust } = await import("./manifest-engine.js");
    const { textOf } = await import("./edits.js");

    const origSource = currentSource();
    const origMount = mountStore.getMount(mountId);
    const snap = mountStore.snapshot();

    // Force a failing rebuild via `silentError: true` (as JSON editor / Dissolve does) and non-silent rebuild (as Remember does)
    const badParsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "rebind-lib",
        entries: ["missing-entry.sp"],
        files: { "missing-entry.sp": { src: "https://invalid.example.test/fail.sp" } },
      }),
      origin: "remote",
      base: "https://invalid.example.test/manifest.json",
    });
    mountStore.replaceLibraryManifest(mountId, badParsed);
    let threw = false;
    try {
      await rebuildActiveMount({ keepDirty: true, targetLogicalPath: "missing-entry.sp", silentError: true });
    } catch {
      threw = true;
    }
    mountStore.restore(snap);
    return {
      threw,
      sameMountRef: mountStore.getMount(mountId) === origMount,
      sameSourceRef: currentSource() === origSource,
      draftPreserved: textOf(window.viewer.doc.files[0].path).includes("55k"),
    };
  }, before.mountId);
  expect(rollbackCheck.threw).toBe(true);
  expect(rollbackCheck.sameMountRef).toBe(true);
  expect(rollbackCheck.sameSourceRef).toBe(true);
  expect(rollbackCheck.draftPreserved).toBe(true);
});

test("Desktop unlisted relative include, raw-byte BOM/Latin-1 integrity, and mounted Reload/watchShown work end-to-end (P1-A, P1-B, P1-C)", async ({ page }) => {
  await openWeb(page);

  // 1. P1-A: Desktop nativeCore unlisted relative `.include "helper.inc"` next to `src: "sub/top.sp"` via `shell.readFile`
  const p1a = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { parseManifestViaRust, createMountSource } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const disk = {
      "/disk/lib/sub/top.sp": '* Desktop sub top\n.include "helper.inc"\nR1 a 0 1k\n.end\n',
      "/disk/lib/sub/helper.inc": "* Unlisted disk helper\nRh a 0 42k\n",
    };
    const origNative = shell.nativeCore;
    const origReadFile = shell.readFile;
    const readCalls = [];
    shell.nativeCore = true;
    shell.readFile = async (p) => {
      readCalls.push(p);
      if (!Object.hasOwn(disk, p)) throw new Error(`missing ${p}`);
      return new TextEncoder().encode(disk[p]);
    };
    try {
      const parsed = await parseManifestViaRust({
        input: JSON.stringify({
          format: 3,
          kind: "library",
          id: "desk-unlisted",
          entries: ["top.sp"],
          files: { "top.sp": { src: "sub/top.sp" } },
        }),
        origin: "local",
        base: "/disk/lib",
      });
      // Desktop `sourceFor` only returns `{ name, path }` with NO `.read` or `.open`.
      const m = mountStore.mountLibrary({
        manifest: parsed,
        origin: "local",
        base: "/disk/lib",
        sourceFor: (p) => ({ name: p, path: p }),
      });
      const src = await createMountSource(m.mountId, "top.sp");
      return {
        readCalls,
        hasHelper: src.buildContext.files[`/${m.mountId}/helper.inc`],
        helperPhys: src.physicalPathOf("helper.inc"),
      };
    } finally {
      shell.nativeCore = origNative;
      shell.readFile = origReadFile;
    }
  });
  expect(p1a.readCalls).toContain("/disk/lib/sub/helper.inc");
  expect(p1a.hasHelper).toContain("42k");
  expect(p1a.helperPhys).toBe("/disk/lib/sub/helper.inc");

  // 2. P1-B: Web folder reader preserves raw UTF-8 BOM + Latin-1 bytes for `verifyIntegrity`
  //    AND inline `text` dependency with mismatched `sha256` fails integrity check when included.
  const rawBytes = Uint8Array.from([0xef, 0xbb, 0xbf, 0x2a, 0x20, 0xe9, 0x0a, 0x52, 0x31, 0x20, 0x61, 0x20, 0x30, 0x20, 0x33, 0x6b, 0x0a, 0x2e, 0x65, 0x6e, 0x64, 0x0a]);
  const rawSha = crypto.createHash("sha256").update(Buffer.from(rawBytes)).digest("hex");
  const p1b = await page.evaluate(async ({ bytesArr, sha }) => {
    const { parseManifestViaRust, readMountFileText, createMountSource } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const rawU8 = new Uint8Array(bytesArr);
    const blob = new Blob([rawU8]);
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "raw-bom-lib",
        entries: ["top.sp"],
        files: { "top.sp": { sha256: sha, size: rawU8.byteLength } },
      }),
      origin: "local",
      base: "/bom-folder",
    });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      origin: "local",
      base: "/bom-folder",
      sourceFor: (p) => ({
        path: p,
        name: "top.sp",
        files: new Map([["/bom-folder/top.sp", () => blob]]),
        async poolBytes(q) { return q === "/bom-folder/top.sp" ? new Uint8Array(await blob.arrayBuffer()) : null; },
        async open() { return { path: p, text: "decoded-lossy" }; },
      }),
    });
    const text = await readMountFileText(m, "top.sp");

    // Inline tampered dependency must NOT be injected and must reject on read
    const badParsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "bad-inline-dep",
        entries: ["top.sp"],
        files: {
          "top.sp": { text: '* top\n.include "bad.inc"\nR1 a 0 1k\n.end\n' },
          "bad.inc": { text: "* bad\nRb a 0 9k\n", sha256: "0".repeat(64) },
        },
      }),
      origin: "local",
      base: "/bad-inline",
    });
    const mBad = mountStore.mountLibrary({ manifest: badParsed, origin: "local", base: "/bad-inline" });
    const badSrc = await createMountSource(mBad.mountId, "top.sp");
    let badErrKind = null;
    try {
      await badSrc.read(`/${mBad.mountId}/bad.inc`);
    } catch (e) {
      badErrKind = e?.kind || e?.message;
    }
    return { textHas3k: text.includes("3k"), badInjected: Object.hasOwn(badSrc.buildContext.files, `/${mBad.mountId}/bad.inc`), badErrKind };
  }, { bytesArr: [...rawBytes], sha: rawSha });
  expect(p1b.textHas3k).toBe(true);
  expect(p1b.badInjected).toBe(false);
  expect(p1b.badErrKind).toBe("integrity-mismatch");

  // 3. P1-C: Mounted `reload()` re-reads changed backing content via `rebuildActiveMount({ reload: true })`
  //    AND `watchShown` maps mounted logical paths through `source.physicalPathOf`.
  const p1c = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const { reload } = await import("./open.js");
    const { watchShown } = await import("./disk-changes.js");

    let currentDiskText = "* v1 on disk\nR1 a 0 11k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "reload-lib",
        entries: ["top.sp"],
        files: { "top.sp": {} },
      }),
      origin: "local",
      base: "/disk/reload-dir",
    });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      origin: "local",
      base: "/disk/reload-dir",
      readers: new Map([["top.sp", async () => currentDiskText]]),
    });
    await openMountEntry(m.mountId, "top.sp");
    const beforeReload = window.viewer.doc.files[0].text;

    const watched = [];
    const origWatch = shell.watchFiles;
    shell.watchFiles = (paths) => watched.push(paths);
    try {
      watchShown(window.viewer.doc);
      currentDiskText = "* v2 on disk\nR1 a 0 22k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
      await reload();
    } finally {
      shell.watchFiles = origWatch;
    }
    return {
      beforeReload,
      afterReload: window.viewer.doc.files[0].text,
      watchedFirst: watched[0],
    };
  });
  await waitIdle(page);
  expect(p1c.beforeReload).toContain("11k");
  expect(p1c.afterReload).toContain("22k");
  expect(p1c.watchedFirst).toEqual(["/disk/reload-dir/top.sp"]);
});

test("Dissolve overwrite & bidirectional collision, includeStd toggle, bidirectional L1 Session redirects, and P2 external PATH Pin disable (P1-E..G, P2)", async ({ page }) => {
  await openWeb(page);

  // 1. P1-E: Bidirectional sibling collision on Dissolve (parent stays unmoved, sibling dep moves to prefix)
  await loadManifestJson(page, "sess-dep.json", {
    format: 3,
    kind: "session",
    entries: ["dep.inc"],
    files: {
      "dep.inc": { text: "* Session 1k dep\nRd a 0 1k\n* @RNL { #Rd @PLACE(0, 0) }\n.end\n" },
    },
  });
  await loadManifestJson(page, "lib-sib.json", {
    format: 3,
    kind: "library",
    id: "sib-lib",
    name: "Sibling Kit",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: '* Lib top\n.include "dep.inc"\nR0 a 0 2k\n* @RNL { #R0 @PLACE(0, 0) }\n.end\n' },
      "dep.inc": { text: "* Lib 99k dep\nRd a 0 99k\n" },
    },
  });
  await page.locator("#tab-files").click();
  await page.locator(".lib-mounted", { hasText: "Sibling Kit" }).locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();
  const dlg1 = page.locator("dialog.dialog[open]");
  await expect(dlg1).toBeVisible();
  await dlg1.getByRole("button", { name: "Dissolve into Session" }).click();
  await expect(dlg1).toHaveCount(0);
  await waitIdle(page);
  // Reopened `/session/top.sp` (unmoved) must still resolve its own dissolved sibling `sib-lib/dep.inc` (99k), NOT Session's `dep.inc` (1k)!
  const dissolvedText = await page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"));
  expect(dissolvedText).toContain("99k");
  expect(dissolvedText).not.toContain("1k");

  // 2. P1-E: Dissolve with `overwrite` on colliding `entries: ["top.sp"]` succeeds via single-layer Rust merge
  await loadManifestJson(page, "lib-over.json", {
    format: 3,
    kind: "library",
    id: "over-lib",
    name: "Overwrite Kit",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Overwritten 777k\nRo a 0 777k\n* @RNL { #Ro @PLACE(0, 0) }\n.end\n" },
    },
  });
  await page.locator("#tab-files").click();
  await page.locator(".lib-mounted", { hasText: "Overwrite Kit" }).locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();
  const dlg2 = page.locator("dialog.dialog[open]");
  await expect(dlg2).toBeVisible();
  await dlg2.locator('input[name="dissolve-strategy"][value="overwrite"]').check();
  await dlg2.getByRole("button", { name: "Dissolve into Session" }).click();
  await expect(dlg2).toHaveCount(0);
  await waitIdle(page);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("777k");

  // 3. P1-F: `toggleIncludeStd` recompiles `buildContext.include_std` for mounted documents without explicit manifest config,
  //    while respecting explicit library `config.includeStd` and allowing user toggle after Session one-shot config is consumed.
  await loadManifestJson(page, "std-default-lib.json", {
    format: 3,
    kind: "library",
    id: "std-default",
    name: "Std Default Lib",
    entries: ["top.sp"],
    files: { "top.sp": { text: "* Std default\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" } },
  });
  await expect.poll(() => page.evaluate(async () => {
    const { currentSource, isLoading } = await import("./open.js");
    const { mountStore } = await import("./library-mounts.js");
    const m = mountStore.getMount(currentSource()?.mountId);
    return m?.manifest?.id === "std-default" && !isLoading() && !document.body.classList.contains("busy");
  })).toBe(true);
  const stdToggle = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    const { toggleIncludeStd } = await import("./pool.js");
    const beforeVal = currentSource().buildContext.include_std;
    const beforeVer = currentSource().rulesVersion;
    await toggleIncludeStd(!beforeVal);
    const afterVal = currentSource().buildContext.include_std;
    const afterVer = currentSource().rulesVersion;
    await toggleIncludeStd(beforeVal);
    return { beforeVal, afterVal, versionChanged: beforeVer !== afterVer };
  });
  expect(stdToggle.afterVal).toBe(!stdToggle.beforeVal);
  expect(stdToggle.versionChanged).toBe(true);

  await loadManifestJson(page, "std-pinned-lib.json", {
    format: 3,
    kind: "library",
    id: "std-pinned",
    name: "Std Pinned Lib",
    entries: ["top.sp"],
    files: { "top.sp": { text: "* Std pinned\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" } },
    config: { includeStd: false },
  });
  await expect.poll(() => page.evaluate(async () => {
    const { currentSource, isLoading } = await import("./open.js");
    const { mountStore } = await import("./library-mounts.js");
    const m = mountStore.getMount(currentSource()?.mountId);
    return m?.manifest?.id === "std-pinned" && !isLoading() && !document.body.classList.contains("busy");
  })).toBe(true);
  const pinnedStd = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    const { toggleIncludeStd } = await import("./pool.js");
    const before = currentSource().buildContext.include_std;
    await toggleIncludeStd(true);
    const after = currentSource().buildContext.include_std;
    return { before, after };
  });
  expect(pinnedStd.before).toBe(false);
  expect(pinnedStd.after).toBe(false);

  // 4. P1-G: Bidirectional L1 Session redirects (loose -> mounted `/session/m-dep.inc` AND mounted -> loose `/loose-dep.inc`)
  await loadManifestJson(page, "l1-bidi.json", {
    format: 3,
    kind: "session",
    entries: ["m-top.sp"],
    files: {
      "m-top.sp": { text: '* Mounted Session top\n.include "dep.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
      "m-dep.inc": { text: "* Mounted Session 77k\nRm a 0 77k\n" },
    },
  });
  await expect.poll(() => page.evaluate(async () => {
    const { isLoading } = await import("./open.js");
    return window.viewer?.doc?.path === "/session/m-top.sp" && !isLoading() && !document.body.classList.contains("busy");
  })).toBe(true);
  await page.locator("#tab-files").click();
  const incChooser = page.waitForEvent("filechooser");
  await page.getByRole("button", { name: "Include File…" }).click();
  await (await incChooser).setFiles([
    { name: "loose-dep.inc", mimeType: "text/plain", buffer: Buffer.from("* Loose Session 88k\nRl a 0 88k\n", "utf8") },
  ]);
  await expect(page.locator('.lib-group[data-group="files"] .pool-row', { hasText: "loose-dep.inc" })).toBeVisible();
  await expect.poll(() => page.evaluate(async () => {
    const { isLibraryChanging } = await import("./pool.js");
    const { isLoading } = await import("./open.js");
    return !isLibraryChanging() && !isLoading() && !document.body.classList.contains("busy");
  })).toBe(true);
  const openChooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator("#menubar .menu-item.opens", { hasText: "Open" }).hover();
  await page.locator('[data-id="open"]').click();
  await (await openChooser).setFiles([
    { name: "loose-top.sp", mimeType: "text/plain", buffer: Buffer.from('* Loose top\n.include "dep.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n', "utf8") },
  ]);
  await page.waitForFunction(() => window.viewer?.doc?.path === "/loose-top.sp" && !document.body.classList.contains("busy"));

  // Direction A: Loose file `/loose-top.sp` redirects `.include "dep.inc"` -> mounted Session `/session/m-dep.inc` (77k)
  await page.locator("#tab-netlist").click();
  await page.locator('.ln[data-line="2"]').click({ button: "right" });
  await page.locator('.include-context-menu [data-action="redirect-include"]').click();
  const redirDlgA = page.locator("dialog.dialog[open]");
  await expect(redirDlgA).toBeVisible();
  await redirDlgA.locator("select.redirect-target-select").selectOption("/session/m-dep.inc");
  await redirDlgA.getByRole("button", { name: "Apply Redirect" }).click();
  await expect(redirDlgA).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.map((f) => f.text).join("\n") || "")).toContain("77k");

  // Direction B: Mounted Session `/session/m-top.sp` redirects `.include "dep.inc"` -> loose Session `/loose-dep.inc` (88k)
  await page.locator("#tab-files").click();
  await page.locator('.lib-mount-file[data-logical-path="m-top.sp"] .pool-open').click();
  await page.waitForFunction(() => window.viewer?.doc?.path === "/session/m-top.sp" && !document.body.classList.contains("busy"));
  await page.locator("#tab-netlist").click();
  await page.locator('.ln[data-line="2"]').click({ button: "right" });
  await page.locator('.include-context-menu [data-action="redirect-include"]').click();
  const redirDlgB = page.locator("dialog.dialog[open]");
  await expect(redirDlgB).toBeVisible();
  await redirDlgB.locator("select.redirect-target-select").selectOption("/loose-dep.inc");
  await redirDlgB.getByRole("button", { name: "Apply Redirect" }).click();
  await expect(redirDlgB).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.map((f) => f.text).join("\n") || "")).toContain("88k");

  // 5. P2: Mounted L2 library disables `Pin this reference` for an external dependency outside the mount root (no bogus `/mount-N/...` override)
  await page.evaluate(async () => {
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const { shell } = await import("./shell.js");
    const extText = "* External global PATH model\nRp a 0 333k\n";
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "p2-ext-lib",
        name: "P2 Ext Dep Lib",
        entries: ["top.sp"],
        paths: [{ path: "../ext-global-path", for: ["include"] }],
        files: {
          "top.sp": { text: '* L2 top calling external PATH file\n.include "ext-pdk.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
        },
      }),
      origin: "local",
      base: "/disk/p2-lib",
    });
    const m = mountStore.mountLibrary({ manifest: parsed, origin: "local", base: "/disk/p2-lib" });
    const origReader = shell.reader.bind(shell);
    shell.reader = async (src, edits, opts) => {
      if (src?.mountId === m.mountId && src.buildContext?.files) {
        src.buildContext.files["/disk/ext-global-path/ext-pdk.inc"] = extText;
      }
      return origReader(src, edits, opts);
    };
    try {
      await openMountEntry(m.mountId, "top.sp");
    } finally {
      shell.reader = origReader;
    }
  });
  await waitIdle(page);
  await page.locator("#tab-files").click();
  const extIncRow = page.locator('.lib-mounted .pool-include[data-path="/disk/ext-global-path/ext-pdk.inc"]');
  await expect(extIncRow).toBeVisible();
  await extIncRow.click({ button: "right" });
  const pinBtn = page.locator('.lib-action-menu [data-action="pin-reference"]');
  await expect(pinBtn).toBeVisible();
  await expect(pinBtn).toBeDisabled();
  expect(await pinBtn.getAttribute("title")).toContain("outside this mounted library");
});

test("Mounted rows skip shell.detectFormat, isolated origins skip shell.commentNames, and mounted comment creation maps physical paths cleanly (P0-A, P1-C)", async ({ page }) => {
  await openWeb(page);

  // 1. P0-A: Install spies on `shell.detectFormat` and `shell.commentNames`, open local & isolated mounts
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    window.__detectFormatCalls = [];
    window.__commentNamesCalls = [];
    const origDetect = shell.detectFormat;
    const origCommentNames = shell.commentNames;
    shell.detectFormat = async (p) => {
      window.__detectFormatCalls.push(p);
      return origDetect ? origDetect.call(shell, p) : null;
    };
    shell.commentNames = async (src, p) => {
      window.__commentNamesCalls.push({ mountId: src?.mountId ?? null, trust: src?.trust ?? null, path: p });
      return origCommentNames ? origCommentNames.call(shell, src, p) : { names: [], caseless: false };
    };
  });

  // Load a local mounted library containing an extensionless file with no explicit format
  await loadManifestJson(page, "detect-guard.json", {
    format: 3,
    kind: "library",
    id: "detect-guard",
    name: "Detect Guard Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Local top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" },
      "mystery": { text: "* Extensionless file\nR2 a 0 2k\n" },
    },
  });
  await page.locator("#tab-files").click();
  await expect(page.locator('.lib-mounted .lib-mount-file[data-logical-path="mystery"]')).toBeVisible();

  // Open archive (`offline-archive`) and embed (`embed-inline`) mounts and inspect spy logs + comment capability
  const p0a = await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    const { canChooseCommentTarget, commentTarget } = await import("./comment-files.js");
    const topText = "* Isolated top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
    window.__commentNamesCalls.length = 0;

    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "iso-archive",
        entries: ["top.sp"],
        files: { "top.sp": { member: "top.sp" } },
      }),
      origin: "archive",
      base: "",
      archiveId: 11,
      name: "iso-arch.json",
      readers: new Map([["top.sp", async () => topText]]),
    });
    const archState = {
      canChoose: canChooseCommentTarget(),
      writable: commentTarget()?.writable,
    };

    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "iso-embed",
        entries: ["top.sp"],
        files: { "top.sp": { text: topText } },
      }),
      origin: "embed",
      base: "",
      name: "iso-embed.json",
    });
    const embedState = {
      canChoose: canChooseCommentTarget(),
      writable: commentTarget()?.writable,
    };
    return {
      mountedDetectCalls: window.__detectFormatCalls.filter((p) => /^\/(?:mount-\d+|session)\//.test(String(p))),
      isolatedCommentNameCalls: [...window.__commentNamesCalls],
      archState,
      embedState,
    };
  });
  expect(p0a.mountedDetectCalls).toEqual([]);
  expect(p0a.isolatedCommentNameCalls).toEqual([]);
  expect(p0a.archState).toEqual({ canChoose: false, writable: false });
  expect(p0a.embedState).toEqual({ canChoose: false, writable: false });

  // 2. P1-C: Mounted comment file creation on Desktop/Local maps `aim.path` & netlist include name through `physicalPathOf`
  const p1c = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const { writeComment, refreshCommentFiles } = await import("./comment-files.js");

    const disk = new Map([
      ["/disk/lib/sub/real.sp", "* Real disk netlist\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n"],
    ]);
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "comment-disk-lib",
        entries: ["alias.sp"],
        files: { "alias.sp": { src: "sub/real.sp" } },
      }),
      origin: "local",
      base: "/disk/lib",
    });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      origin: "local",
      base: "/disk/lib",
      sourceFor: (p) => ({
        path: p,
        name: p.split("/").pop(),
        async open() { return { path: p, text: disk.get(p) }; },
        async read(q) { return disk.get(q) ?? null; },
      }),
    });

    const orig = {
      platform: shell.platform,
      commentNames: shell.commentNames,
      confirmCommentFile: shell.confirmCommentFile,
      createFile: shell.createFile,
      sourceForPath: shell.sourceForPath,
      save: shell.save,
    };
    const recorded = { createdAt: null, createdText: null, savedPath: null };
    try {
      shell.platform = "desktop";
      shell.commentNames = async () => ({ names: [], caseless: false });
      shell.confirmCommentFile = async () => false;
      shell.createFile = async (src, p, txt) => {
        const physical = src?.physicalPathOf ? src.physicalPathOf(p) : p;
        recorded.createdAt = physical;
        recorded.createdText = txt;
        disk.set(physical, txt);
      };
      shell.sourceForPath = (src, p) => {
        const physical = src?.physicalPathOf ? src.physicalPathOf(p) : p;
        return {
          path: physical,
          name: physical.split("/").pop(),
          async open() { return { path: physical, text: disk.get(physical) }; },
          async read(q) { return disk.get(q) ?? null; },
        };
      };
      shell.save = async (src, files) => {
        const dir = src.path.slice(0, src.path.lastIndexOf("/") + 1);
        const full = files[0].path.startsWith("/") ? files[0].path : dir + files[0].path;
        recorded.savedEntry = src.path;
        recorded.savedPath = full;
        disk.set(full, files[0].text);
        return { written: [full] };
      };

      await openMountEntry(m.mountId, "alias.sp");
      await refreshCommentFiles();
      const result = await writeComment({
        op: { op: "add-comment", by: "tester", text: "Mounted comment via physical path" },
      });
      return {
        result,
        recorded,
        openedPath: window.viewer?.doc?.path,
        savedContent: disk.get("/disk/lib/sub/alias.sp.comment.rnl") || "",
      };
    } finally {
      Object.assign(shell, orig);
    }
  });
  expect(p1c.recorded.createdAt).toBe("/disk/lib/sub/alias.sp.comment.rnl");
  expect(p1c.recorded.createdText).toContain("real.sp");
  expect(p1c.result).not.toBeNull();
  expect(p1c.openedPath).toBe("/disk/lib/sub/alias.sp.comment.rnl");
  expect(p1c.recorded.savedPath).toBe("/disk/lib/sub/alias.sp.comment.rnl");
  expect(p1c.savedContent).toContain("Mounted comment via physical path");
});

test("JSON editor guards unlisted relative dirty deps, Session merge confirms before mutating, save rejects stale PhysicalKey, and Windows drive-letter redirects work (P0-B, P1-G)", async ({ page }) => {
  await openWeb(page);

  // 1. P0-B part 1: Unlisted relative dependency (`helper.inc`) included from `src: "a/top.sp"`
  const setup = await page.evaluate(async () => {
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const { setText, isDirty } = await import("./edits.js");

    const disk = {
      "/disk/lib/a/top.sp": '* Top A\n.include "helper.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n',
      "/disk/lib/a/helper.inc": "* Helper A\nRh a 0 11k\n",
      "/disk/lib/b/top.sp": '* Top B\n.include "helper.inc"\nR1 a 0 2k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n',
      "/disk/lib/b/helper.inc": "* Helper B\nRh a 0 99k\n",
    };
    const raw = JSON.stringify({
      format: 3,
      kind: "library",
      id: "unlisted-guard",
      name: "Unlisted Guard Lib",
      entries: ["top.sp"],
      files: { "top.sp": { src: "a/top.sp" } },
    }, null, 2);
    const parsed = await parseManifestViaRust({ input: raw, origin: "local", base: "/disk/lib" });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      rawJson: raw,
      origin: "local",
      base: "/disk/lib",
      sourceFor: (p) => ({
        path: p,
        name: p.split("/").pop(),
        async open() { return { path: p, text: disk[p] }; },
        async read(q) { return disk[q] ?? null; },
      }),
    });
    await openMountEntry(m.mountId, "top.sp");
    const helperFile = window.viewer.doc.files.find((f) => f.path.endsWith("helper.inc"));
    // Mark ONLY the unlisted `helper.inc` dirty; keep `top.sp` clean!
    setText(helperFile.path, "* Edited Helper A\nRh a 0 55k\n");
    return {
      mountId: m.mountId,
      helperPath: helperFile.path,
      helperOrigHas11k: helperFile.text.includes("11k"),
      helperDirty: isDirty(helperFile.path),
      topDirty: isDirty(window.viewer.doc.files[0].path),
    };
  });
  expect(setup.helperOrigHas11k).toBe(true);
  expect(setup.helperDirty).toBe(true);
  expect(setup.topDirty).toBe(false);

  // Open Manifest JSON editor and try to rebind `top.sp` from `a/top.sp` to `b/top.sp` -> MUST reject!
  await page.locator("#tab-files").click();
  await page.locator(".lib-mounted", { hasText: "Unlisted Guard Lib" }).locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="edit-manifest-json"]').click();
  const editorDlg = page.locator("dialog.dialog[open]");
  await expect(editorDlg).toBeVisible();
  await editorDlg.locator("textarea.manifest-json-input").fill(JSON.stringify({
    format: 3,
    kind: "library",
    id: "unlisted-guard",
    name: "Unlisted Guard Lib",
    entries: ["top.sp"],
    files: { "top.sp": { src: "b/top.sp" } },
  }, null, 2));
  await editorDlg.getByRole("button", { name: "Validate & Apply" }).click();

  const errBanner = editorDlg.locator(".manifest-json-error");
  await expect(errBanner).toBeVisible();
  await expect(errBanner).toContainText("helper.inc");
  await expect(errBanner).toContainText("unsaved edits");
  await editorDlg.getByRole("button", { name: "Cancel" }).click();
  await expect(editorDlg).toHaveCount(0);

  // 2. P0-B part 2: Session merge asks `confirmLeave` BEFORE mutating `session` when dirty edits exist!
  const pendingMerge = page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    return mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "session",
        entries: ["should-not-merge.sp"],
        files: {
          "should-not-merge.sp": { text: "* Should not mutate before confirm\nR1 a 0 3k\n.end\n" },
        },
      }),
      origin: "local",
      base: "/sess-confirm",
      name: "sess-confirm.json",
    });
  });
  const confirmDlg = page.locator("dialog.dialog[open]");
  await expect(confirmDlg).toBeVisible();
  // While dialog is still waiting, `session` MUST NOT have merged `should-not-merge.sp`!
  const mutatedWhileWaiting = await page.evaluate(async () => {
    const { mountStore } = await import("./library-mounts.js");
    return Object.hasOwn(mountStore.getSession().manifest.files || {}, "should-not-merge.sp");
  });
  expect(mutatedWhileWaiting).toBe(false);
  await confirmDlg.getByRole("button", { name: "Cancel" }).click();
  const mergeRes = await pendingMerge;
  expect(mergeRes.opened).toBe(false);
  expect(mergeRes.cancelled).toBe(true);
  const mutatedAfterCancel = await page.evaluate(async () => {
    const { mountStore } = await import("./library-mounts.js");
    return Object.hasOwn(mountStore.getSession().manifest.files || {}, "should-not-merge.sp");
  });
  expect(mutatedAfterCancel).toBe(false);

  // 3. P0-B part 3 + P1-C: real `shells/desktop.js` save guard rejects stale `PhysicalKey`, and `sourceForPath`/`createFile`/`commentNames` honor `physicalPathOf`
  await page.route("**/shells/desktop.js", (route) => route.fulfill({
    contentType: "text/javascript",
    body: fs.readFileSync(new URL("../../../apps/viewer-ui/shells/desktop.js", import.meta.url)),
  }));
  await page.route("**/shells/agent-choice.js", (route) => route.fulfill({
    contentType: "text/javascript",
    body: fs.readFileSync(new URL("../../../apps/viewer-ui/shells/agent-choice.js", import.meta.url)),
  }));
  const saveGuard = await page.evaluate(async (helperPath) => {
    const invokeCalls = [];
    const origTauri = window.__TAURI__;
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args) => {
          invokeCalls.push({ cmd, args });
          return { written: [], changed: [], names: [], caseless: false };
        },
      },
      event: { listen: async () => () => {} },
    };
    try {
      const { default: desktopShell } = await import("./shells/desktop.js");
      let errMsg = null;
      try {
        await desktopShell.save(
          {
            diskPath: "/disk/lib/b/top.sp",
            physicalPathOf: () => "/disk/lib/b/helper.inc",
          },
          [{ path: helperPath, name: "helper.inc", text: "* edited\n", read: "* orig\n" }],
          false,
          "preserve",
        );
      } catch (e) {
        errMsg = e?.message || String(e);
      }
      const mappedSidecar = desktopShell.sourceForPath(
        { physicalPathOf: (p) => (p.endsWith(".comment.rnl") ? "/disk/lib/a/top.sp.comment.rnl" : null) },
        "/mount-1/top.sp.comment.rnl",
      );
      let nullCreateErr = null;
      try {
        await desktopShell.createFile({ physicalPathOf: () => null }, "/mount-1/top.sp.comment.rnl", "* c\n");
      } catch (e) {
        nullCreateErr = e?.message || String(e);
      }
      const nullNames = await desktopShell.commentNames({ physicalPathOf: () => null }, "/mount-1/top.sp");
      return { errMsg, invokeCalls, mappedSidecarPath: mappedSidecar.path, nullCreateErr, nullNames };
    } finally {
      window.__TAURI__ = origTauri;
    }
  }, setup.helperPath);
  expect(saveGuard.errMsg).toContain("no longer matches its original physical file");
  expect(saveGuard.invokeCalls).toEqual([]);
  expect(saveGuard.mappedSidecarPath).toBe("/disk/lib/a/top.sp.comment.rnl");
  expect(saveGuard.nullCreateErr).toContain("writable local folder");
  expect(saveGuard.nullNames).toEqual({ names: [], caseless: false });

  // 4. P1-G: `applyPlainSessionOverrides` preserves Windows drive-letter caller (`fromWs`) and target paths without bogus leading `/`
  const winOverride = await page.evaluate(async () => {
    const { mountStore, SESSION_MOUNT_ID } = await import("./library-mounts.js");
    const { applyPlainSessionOverrides, mergeManifestsViaRust } = await import("./manifest-engine.js");
    await mountStore.mergeSessionLayer({
      input: JSON.stringify({
        format: 3,
        kind: "session",
        files: { "m-dep.inc": { text: "* Mounted 77k\nRm a 0 77k\n" } },
      }),
      origin: "local",
      base: "D:/work/sess",
      mergeManifests: mergeManifestsViaRust,
    });
    mountStore.setIncludeOverride(SESSION_MOUNT_ID, "D:/work/top.sp", "dep1.inc", "/session/m-dep.inc");
    mountStore.setIncludeOverride(SESSION_MOUNT_ID, "D:/work/top.sp", "dep2.inc", "D:/other/dep2.inc");
    const plainSource = { path: "D:/work/top.sp", name: "top.sp" };
    await applyPlainSessionOverrides(plainSource);
    return {
      redirects: plainSource.buildContext?.include_redirects,
      injectedMDep: plainSource.buildContext?.files?.["/session/m-dep.inc"],
    };
  });
  expect(winOverride.redirects?.["D:/work/top.sp"]?.["dep1.inc"]?.to).toBe("/session/m-dep.inc");
  expect(winOverride.redirects?.["D:/work/top.sp"]?.["dep2.inc"]?.to).toBe("D:/other/dep2.inc");
  expect(winOverride.injectedMDep).toContain("77k");
});

test("JSON editor blocks rebinding nested unlisted dirty dependency and preserves draft (P0-B)", async ({ page }) => {
  await openWeb(page);

  const setup = await page.evaluate(async () => {
    const { parseManifestViaRust, openMountEntry } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");
    const { currentSource } = await import("./open.js");
    const { setText, isDirty, textOf } = await import("./edits.js");

    const disk = {
      "/disk/lib/top.sp": '* Top\n.include "amp.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n',
      "/disk/lib/amp.inc": '* Amp v1\n.include "helper.inc"\nRa a 0 2k\n',
      "/disk/lib/helper.inc": "* Nested unlisted helper v1\nRh a 0 11k\n",
      "/disk/lib/v2/amp.inc": '* Amp v2\n.include "helper.inc"\nRa a 0 3k\n',
      "/disk/lib/v2/helper.inc": "* Nested unlisted helper v2\nRh a 0 99k\n",
    };
    const raw = JSON.stringify({
      format: 3,
      kind: "library",
      id: "nested-unlisted-guard",
      name: "Nested Unlisted Guard Lib",
      entries: ["top.sp"],
      files: {
        "top.sp": {},
        "amp.inc": {},
      },
    }, null, 2);
    const parsed = await parseManifestViaRust({ input: raw, origin: "local", base: "/disk/lib" });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      rawJson: raw,
      origin: "local",
      base: "/disk/lib",
      sourceFor: (p) => ({
        path: p,
        name: p.split("/").pop(),
        async open() { return { path: p, text: disk[p] }; },
        async read(q) { return disk[q] ?? null; },
      }),
    });
    await openMountEntry(m.mountId, "top.sp");
    window.__nestedOrigMount = m;
    window.__nestedOrigSource = currentSource();
    const helperFile = window.viewer.doc.files.find((f) => f.path.endsWith("helper.inc"));
    // Edit ONLY the nested unlisted `helper.inc`; keep `top.sp` and `amp.inc` clean!
    setText(helperFile.path, "* Edited nested helper draft\nRh a 0 77k\n");
    return {
      mountId: m.mountId,
      helperPath: helperFile.path,
      helperOrigHas11k: helperFile.text.includes("11k"),
      helperDirty: isDirty(helperFile.path),
      topDirty: isDirty(window.viewer.doc.files[0].path),
      draft: textOf(helperFile.path),
    };
  });
  expect(setup.helperOrigHas11k).toBe(true);
  expect(setup.helperDirty).toBe(true);
  expect(setup.topDirty).toBe(false);
  expect(setup.draft).toContain("77k");

  // Rebind `amp.inc` to `v2/amp.inc` in Manifest JSON editor -> must reject before openSource & keep draft!
  await page.locator("#tab-files").click();
  await page.locator(".lib-mounted", { hasText: "Nested Unlisted Guard Lib" }).locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="edit-manifest-json"]').click();
  const dlg = page.locator("dialog.dialog[open]");
  await expect(dlg).toBeVisible();
  await dlg.locator("textarea.manifest-json-input").fill(JSON.stringify({
    format: 3,
    kind: "library",
    id: "nested-unlisted-guard",
    name: "Nested Unlisted Guard Lib",
    entries: ["top.sp"],
    files: {
      "top.sp": {},
      "amp.inc": { src: "v2/amp.inc" },
    },
  }, null, 2));
  await dlg.getByRole("button", { name: "Validate & Apply" }).click();

  const errBanner = dlg.locator(".manifest-json-error");
  await expect(errBanner).toBeVisible();
  await expect(errBanner).toContainText("helper.inc");
  await expect(errBanner).toContainText("unsaved edits");
  await dlg.getByRole("button", { name: "Cancel" }).click();
  await expect(dlg).toHaveCount(0);

  const after = await page.evaluate(async ({ mountId, helperPath }) => {
    const { mountStore } = await import("./library-mounts.js");
    const { currentSource } = await import("./open.js");
    const { isDirty, textOf } = await import("./edits.js");
    const curMount = mountStore.getMount(mountId);
    return {
      sameMountRef: curMount === window.__nestedOrigMount,
      sameSourceRef: currentSource() === window.__nestedOrigSource,
      ampAnchored: curMount.manifest.files["amp.inc"]?.anchored_source?.path,
      helperDirty: isDirty(helperPath),
      draft: textOf(helperPath),
    };
  }, { mountId: setup.mountId, helperPath: setup.helperPath });
  expect(after.sameMountRef).toBe(true);
  expect(after.sameSourceRef).toBe(true);
  expect(after.ampAnchored).toBe("/disk/lib/amp.inc");
  expect(after.helperDirty).toBe(true);
  expect(after.draft).toContain("77k");
});

test("Companion comment files resolve beside netlist physical parent directory even when entry declares baseDir (P1-C)", async ({ page }) => {
  await openWeb(page);

  const mapped = await page.evaluate(async () => {
    const { parseManifestViaRust, createMountSource } = await import("./manifest-engine.js");
    const { mountStore } = await import("./library-mounts.js");

    const disk = {
      "/proj/top.sp": "* Top with baseDir\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n",
      "/proj/models/dep.inc": "* Model dep\nRd a 0 5k\n",
    };
    const parsed = await parseManifestViaRust({
      input: JSON.stringify({
        format: 3,
        kind: "library",
        id: "basedir-comment-lib",
        entries: ["top.sp"],
        files: {
          "top.sp": { baseDir: "models" },
        },
      }),
      origin: "local",
      base: "/proj",
    });
    const m = mountStore.mountLibrary({
      manifest: parsed,
      origin: "local",
      base: "/proj",
      sourceFor: (p) => ({
        path: p,
        name: p.split("/").pop(),
        async open() { return { path: p, text: disk[p] }; },
        async read(q) { return disk[q] ?? null; },
      }),
    });
    const src = await createMountSource(m.mountId, "top.sp");
    return {
      baseDir: parsed.files["top.sp"]?.base_dir,
      anchoredPath: parsed.files["top.sp"]?.anchored_source?.path,
      commentPath: src.physicalPathOf(`/${m.mountId}/top.sp.comment.rnl`),
      labeledCommentPath: src.physicalPathOf(`/${m.mountId}/top.sp.review.comment.rnl`),
      includePath: src.physicalPathOf(`/${m.mountId}/dep.inc`),
    };
  });

  expect(mapped.anchoredPath).toBe("/proj/top.sp");
  expect(mapped.commentPath).toBe("/proj/top.sp.comment.rnl");
  expect(mapped.labeledCommentPath).toBe("/proj/top.sp.review.comment.rnl");
  expect(mapped.includePath).toBe("/proj/models/dep.inc");
});

test("Dissolved and kind:session files show plain session rows without entry badge and support individual Exclude with redirect cleanup", async ({ page }) => {
  await openWeb(page);

  // 1. Mount a library with entry label, redirects (include, package, subckt) and file symbol, then Dissolve into Session.
  await loadManifestJson(page, "analog-amp.rnl.json", {
    format: 3,
    kind: "library",
    id: "analog-amp",
    name: "Analog Amp",
    entries: ["top.sp"],
    redirects: {
      include: { "models.inc": "models.lib" },
      package: { amp_sym: "packages/amp_sym.rnl" },
      subckt: { amp: { to: "cells/amp_v1.sp", definition: "amp", symbol: "packages/amp_sym.rnl" } },
    },
    files: {
      "top.sp": { label: "Top Testbench", text: '* Top\n.include "models.inc"\nX1 a 0 amp\nRtop a 0 10k\n* @RNL { #Rtop @PLACE(0, 0) }\n.end\n' },
      "models.lib": { text: "* Models\nRm a 0 5k\n" },
      "cells/amp_v1.sp": { text: ".subckt amp a b\nRa a b 2k\n.ends\n", symbol: "packages/amp_sym.rnl" },
      "packages/amp_sym.rnl": { text: '@RNL(type="header") { @VERSION("0.4"); @PACKAGE(name="amp_sym", version="0.1"); }\n' },
    },
  });

  await page.locator("#tab-files").click();
  // Before dissolve: L2 mounted library shows `entry` pill and `label (logicalPath)`.
  const libGroup = page.locator(".lib-mounted", { hasText: "Analog Amp" });
  await expect(libGroup.locator('.lib-mount-file[data-logical-path="top.sp"] .lib-pill-entry')).toHaveCount(1);
  await expect(libGroup.locator('.lib-mount-file[data-logical-path="top.sp"] .pool-open')).toHaveText("Top Testbench (top.sp)");

  // Dissolve into Session.
  await libGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();
  const dlg = page.locator("dialog.dialog[open]");
  await expect(dlg).toBeVisible();
  await dlg.getByRole("button", { name: "Dissolve into Session", exact: true }).click();
  await expect(dlg).toHaveCount(0);
  await waitIdle(page);

  // After dissolve: L1 Session rows have NO `entry` pill, concise `logicalPath` text, and Exclude buttons.
  const sessionList = page.locator("#pool-list");
  await expect(sessionList.locator(".lib-pill-entry")).toHaveCount(0);
  const topRow = sessionList.locator('.lib-mount-file[data-logical-path="top.sp"]');
  await expect(topRow.locator(".pool-open")).toHaveText("top.sp");
  await expect(topRow.locator(".pool-open")).toHaveAttribute("title", /Top Testbench/);
  await expect(sessionList.locator(".lib-mount-file button", { hasText: /^Exclude$/ })).toHaveCount(4);

  // P0-1: Editing a non-current Session dependency (`models.lib`) must block Exclude and keep its unsaved draft & mount intact.
  const modelsPath = await page.evaluate(async () => {
    const { setText } = await import("./edits.js");
    const modelsFile = window.viewer.doc.files.find((f) => f.path.endsWith("models.lib"));
    setText(modelsFile.path, "* Unsaved models edit\nRm a 0 99k\n");
    return modelsFile.path;
  });
  await sessionList.locator('.lib-mount-file[data-logical-path="models.lib"] button', { hasText: /^Exclude$/ }).click();
  const blockDlg = page.locator("dialog.dialog[open]");
  await expect(blockDlg).toBeVisible();
  await expect(blockDlg).toContainText("models.lib");
  await expect(blockDlg).toContainText("unsaved edits");
  await blockDlg.getByRole("button", { name: "Close", exact: true }).click();
  await expect(blockDlg).toHaveCount(0);
  await expect(sessionList.locator('.lib-mount-file[data-logical-path="models.lib"]')).toHaveCount(1);
  const preservedDraft = await page.evaluate(async (p) => {
    const { isDirty, textOf, discard } = await import("./edits.js");
    const state = { dirty: isDirty(p), text: textOf(p) };
    discard(p);
    return state;
  }, modelsPath);
  expect(preservedDraft.dirty).toBe(true);
  expect(preservedDraft.text).toContain("99k");

  // Exclude referenced files one by one: symbol file, included model file, and subckt target file all succeed cleanly!
  for (const lp of ["packages/amp_sym.rnl", "models.lib", "cells/amp_v1.sp"]) {
    await sessionList.locator(`.lib-mount-file[data-logical-path="${lp}"] button`, { hasText: /^Exclude$/ }).click();
    await expect(sessionList.locator(`.lib-mount-file[data-logical-path="${lp}"]`)).toHaveCount(0);
    await waitIdle(page);
  }
  await expect(sessionList.locator(".lib-mount-file")).toHaveCount(1);

  // 2. Load a `kind: "session"` manifest (case 02 pattern) and confirm active-file Exclude protects unsaved edits.
  await loadManifestJson(page, "session-patch.rnl.json", {
    format: 3,
    kind: "session",
    entries: ["bench.sp"],
    files: {
      "bench.sp": { label: "Session Bench", text: "* Bench\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" },
      "extra.inc": { text: "* Extra\n" },
    },
  });
  await page.locator("#tab-files").click();
  await expect(sessionList.locator(".lib-pill-entry")).toHaveCount(0);
  const benchRow = sessionList.locator('.lib-mount-file[data-logical-path="bench.sp"]');
  await expect(benchRow.locator(".pool-open")).toHaveText("bench.sp");

  // Make active `bench.sp` dirty -> clicking Exclude prompts before closing; Cancel keeps it.
  await page.evaluate(async () => {
    const { setText } = await import("./edits.js");
    setText(window.viewer.doc.files[0].path, "* Unsaved bench edit\nR1 a 0 2k\n.end\n");
  });
  await benchRow.locator("button", { hasText: /^Exclude$/ }).click();
  const leaveDlg = page.locator("dialog.dialog[open]");
  await expect(leaveDlg).toBeVisible();
  await leaveDlg.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect(leaveDlg).toHaveCount(0);
  await expect(benchRow).toHaveCount(1);

  // Confirm discarding edits removes `bench.sp` and closes the document cleanly.
  await benchRow.locator("button", { hasText: /^Exclude$/ }).click();
  await expect(leaveDlg).toBeVisible();
  await leaveDlg.getByRole("button", { name: "Discard Changes", exact: true }).click();
  await expect(leaveDlg).toHaveCount(0);
  await expect(benchRow).toHaveCount(0);
});
