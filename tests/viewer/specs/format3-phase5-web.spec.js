// End-to-end Playwright verification for Format 3 Phase 5A Viewer GUI:
//   - Converged File menu (&Open + Add to Library submenus)
//   - Four-layer Library sidebar (Session, Libraries, Global PATH & Bundled Packages, Built-in)
//   - Attached dependency origin badges, Add to Library (no auto-redirect), and Pin this reference
//   - Drag-and-drop + keyboard reordering (L2 headers, L3 PATH priority, within-group files + Reset Order)
//   - Transactional Dissolve into Session (<id>/ collision remap, trust non-escalation, seamless view)
//   - Netlist right-click `.include` Redirect to… & Clear redirect
//   - Multi-version `subckt` descent picker (temporary alias parameter binding, Remember override, port mismatch warning)
//   - View / Edit Manifest JSON… modal (Rust validation rollback on error, atomic commit on success)
//
// When RNL_PHASE5_SCREENSHOTS is set (on Chromium), also captures the 5 UI review screenshots:
//   file-menu-open-add.png, sidebar-four-layers.png, dissolve-dialog.png,
//   subckt-version-picker.png, manifest-json-editor.png.

import { test, expect } from "../viewer.js";
import fs from "node:fs";
import path from "node:path";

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

async function loadManifestJson(page, name, jsonObj) {
  const text = typeof jsonObj === "string" ? jsonObj : JSON.stringify(jsonObj, null, 2);
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator("#menubar .menu-item.opens", { hasText: "Open" }).hover();
  await page.locator('[data-id="load-manifest"]').click();
  await (await chooser).setFiles({ name, mimeType: "application/json", buffer: Buffer.from(text, "utf8") });
  await waitIdle(page);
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

test("Four-layer sidebar, visual drag/keyboard reorder, Reset Order, details card, and JSON editor validation/commit", async ({ page }, info) => {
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
  });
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

  // Verify all 4 layers (L1 Session, L2 Libraries, L4 Built-in; L3 appears when PATH/bundled present)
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

  // Reorder L2 library headers via keyboard Alt+ArrowDown (visual only)
  const libTitles = () => page.locator(".lib-mounted .lib-mounted-head .lib-title").allTextContents();
  expect(await libTitles()).toEqual(["Alpha Analog Kit", "Beta Filter Kit"]);
  await alphaGroup.locator(".lib-mounted-head").focus();
  await page.keyboard.press("Alt+ArrowDown");
  expect(await libTitles()).toEqual(["Beta Filter Kit", "Alpha Analog Kit"]);

  // Reorder files within Alpha via keyboard Alt+ArrowDown & Reset Order: By Name
  const alphaFilePaths = () => alphaGroup.locator(".lib-mount-file").evaluateAll((els) => els.map((e) => e.dataset.logicalPath));
  expect(await alphaFilePaths()).toEqual(["top.sp", "bias.sp", "models/v1.inc", "models/v2.inc"]);
  await alphaGroup.locator('.lib-mount-file[data-logical-path="top.sp"]').focus();
  await page.keyboard.press("Alt+ArrowDown");
  expect(await alphaFilePaths()).toEqual(["bias.sp", "top.sp", "models/v1.inc", "models/v2.inc"]);

  // Reset Order via `⋯` menu
  await alphaGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="order-manifest"]').click();
  expect(await alphaFilePaths()).toEqual(["top.sp", "bias.sp", "models/v1.inc", "models/v2.inc"]);

  // Open `View / Edit Manifest JSON…` modal: verify Rust validation error rollback, then valid commit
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

  // Initial build resolves default `models.inc` (1k)
  expect(await page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");

  // Switch to Netlist pane and right-click line 2 (`.include "models.inc"`)
  await page.locator("#tab-netlist").click();
  const incLine = page.locator('#source .ln[data-line="2"]');
  await expect(incLine).toBeVisible();
  await incLine.click({ button: "right" });
  const redirectAction = page.locator('.include-context-menu [data-action="redirect-include"]');
  await expect(redirectAction).toBeVisible();
  await redirectAction.click();

  const dialog = page.locator("dialog.dialog[open]");
  await expect(dialog).toBeVisible();
  await dialog.locator(".redirect-target-select").selectOption("alt.inc");
  await dialog.getByRole("button", { name: "Apply Redirect", exact: true }).click();
  await waitIdle(page);

  // Rebuilt document now resolves `alt.inc` (99k) while manifest/netlist text remain unmodified!
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("99k");

  // Clear redirect via right-click restores `models.inc` (1k)
  await incLine.click({ button: "right" });
  await page.locator('.include-context-menu [data-action="clear-redirect"]').click();
  await waitIdle(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("1k");
});

test("Multi-version subckt picker supports temporary alias parameter descent, port mismatch warning, and Remember override", async ({ page }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openWeb(page);

  await loadManifestJson(page, "multiver.json", {
    format: 3,
    kind: "library",
    id: "multi-ver",
    name: "Multi-Version Amp Library",
    entries: ["top.sp"],
    files: {
      "top.sp": {
        text: "* Top\nX1 inp out amp gain=42\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n",
        redirects: {
          subckt: {
            amp: [
              { to: "amp_ideal.sp", definition: "amp", label: "Ideal Behavioral (2-port)" },
              { to: "amp_real.sp", definition: "amp_transistor", label: "Transistor Level (3-port, alias)" },
            ],
          },
        },
      },
      "amp_ideal.sp": {
        definitions: ["amp"],
        text: "* Ideal amp\n.subckt amp inp out gain=10\nR1 inp out 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.ends\n",
      },
      "amp_real.sp": {
        definitions: ["amp_transistor"],
        text: "* Transistor amp\n.subckt amp_transistor inp out bias gain=10\nR1 inp out 5k\nR2 out bias 2k\n* @RNL { #R1 @PLACE(0, 0); #R2 @PLACE(8, 0) }\n.ends\n",
      },
    },
  });

  // Select instance X1 and trigger descend (`Edit > Open Subcircuit`)
  await page.evaluate(() => {
    const idx = window.viewer.doc.objects.findIndex((o) => o.kind === "instance" && o.name === "X1");
    if (idx < 0) throw new Error("X1 not found");
  });
  await page.locator('#source .ln[data-line="2"] [data-obj]').first().click();
  await page.keyboard.press("Enter");

  const picker = page.locator("dialog.dialog[open]");
  await expect(picker).toBeVisible();
  await expect(picker.locator(".subckt-picker-option")).toHaveCount(2);
  await expect(picker.locator(".subckt-port-warning")).toBeHidden();

  // Select the 3-port aliased implementation -> live non-blocking port mismatch warning appears!
  await picker.locator('.subckt-picker-option[data-index="1"] input[type="radio"]').check();
  await expect(picker.locator(".subckt-port-warning")).toBeVisible();
  await expect(picker.locator(".subckt-port-warning")).toContainText("Port mismatch warning");

  await maybeShot(page, info, "subckt-version-picker.png");

  // Temporary descent (Remember unchecked): opens `amp_transistor` AND binds `gain=42` via `definition`!
  await picker.getByRole("button", { name: "Open Version", exact: true }).click();
  await waitIdle(page);
  await expect(page.locator("#level-name")).toHaveText("amp_transistor");
  const boundParam = await page.evaluate(() => {
    const lv = window.viewer.doc.levels[window.viewer.level];
    return lv?.params?.find((p) => p.name.toLowerCase() === "gain")?.number ?? null;
  });
  expect(boundParam).toBe(42);

  // Ascend back to top, descend again with "Remember this choice" checked
  await page.keyboard.press("Backspace");
  await waitIdle(page);
  await expect(page.locator("#level-name")).toHaveText("top.sp");

  await page.keyboard.press("Enter");
  const picker2 = page.locator("dialog.dialog[open]");
  await expect(picker2).toBeVisible();
  await picker2.locator('.subckt-picker-option[data-index="1"] input[type="radio"]').check();
  await picker2.locator(".subckt-remember-check").check();
  await picker2.getByRole("button", { name: "Open Version", exact: true }).click();
  await waitIdle(page);
  await expect(page.locator("#level-name")).toHaveText("amp_transistor");

  // Verify sidebar shows active session override pill on top.sp
  await page.locator("#tab-files").click();
  await expect(page.locator('.lib-mount-file[data-logical-path="top.sp"] .lib-pill-override')).toBeVisible();
});

test("Transactional Dissolve into Session remaps collisions with <id>/ prefix and preserves remote trust", async ({ page }, info) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await openWeb(page);

  // Mock remote HTTPS files for a remote Format 3 library
  const remoteManifest = {
    format: 3,
    kind: "library",
    id: "remote-ota",
    name: "Remote OTA Library",
    entries: ["top.sp"],
    files: {
      "top.sp": { src: "https://example.test/ota/top.sp" },
      "bias.inc": { src: "https://example.test/ota/bias.inc" },
    },
    config: { display: { background: "dark" } },
  };
  await page.route("https://example.test/ota/manifest.json", (route) =>
    route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(remoteManifest) }),
  );
  await page.route("https://example.test/ota/top.sp", (route) =>
    route.fulfill({
      status: 200,
      contentType: "text/plain",
      body: '* Remote OTA\n.include "bias.inc"\nRota a 0 12k\n* @RNL { #Rota @PLACE(0, 0) }\n.end\n',
    }),
  );
  await page.route("https://example.test/ota/bias.inc", (route) =>
    route.fulfill({ status: 200, contentType: "text/plain", body: "* Bias\nRbias a 0 3k\n" }),
  );

  // Seed Session with colliding `top.sp`
  await loadManifestJson(page, "session-top.json", {
    format: 3,
    kind: "session",
    entries: ["top.sp"],
    files: {
      "top.sp": { text: "* Local Session Top\nRloc a 0 1k\n* @RNL { #Rloc @PLACE(0, 0) }\n.end\n" },
    },
  });

  // Mount remote Format 3 library directly via `?manifest=`-style remote origin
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

  // Open Dissolve dialog
  await remoteGroup.locator(".lib-more-btn").click();
  await page.locator('.lib-action-menu [data-action="dissolve-library"]').click();

  const dialog = page.locator("dialog.dialog[open]");
  await expect(dialog).toBeVisible();
  await expect(dialog.locator(".dissolve-table")).toContainText("remote-ota/top.sp");
  await expect(dialog.locator(".dissolve-display-opt")).toBeVisible();

  await maybeShot(page, info, "dissolve-dialog.png");

  // Uncheck one-time display apply so theme stays consistent, then confirm Dissolve
  await dialog.locator(".dissolve-display-opt input").uncheck();
  await dialog.getByRole("button", { name: "Dissolve into Session", exact: true }).click();
  await expect(dialog).toHaveCount(0);

  // Remote library unmounted from L2; dissolved files live in L1 Session with remote trust preserved!
  await expect(page.locator(".lib-mounted", { hasText: "Remote OTA Library" })).toHaveCount(0);
  const dissolvedRow = page.locator('.lib-group[data-group="files"] .lib-mount-file[data-logical-path="remote-ota/top.sp"]');
  await expect(dissolvedRow).toBeVisible();
  await expect(dissolvedRow.locator(".lib-pill-remote")).toBeVisible();

  // Open dissolved remote file -> details card confirms trust is STILL Remote (HTTPS)!
  await dissolvedRow.locator(".pool-open").click();
  await waitIdle(page);
  await expect(page.locator("#library-details .library-details-trust")).toHaveText("Remote (HTTPS)");
});

test("L3 Global PATH keyboard/drag reordering changes search-paths order and rebuilds", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", pool: "1" });
  await page.evaluate(async () => {
    const { save } = await import("./util.js");
    window.fakeShell.packages = {
      "/pdk-a": ["/pdk-a/models.inc"],
      "/pdk-b": ["/pdk-b/models.inc"],
    };
    await save("search-paths", ["/pdk-a", "/pdk-b"]);
  });
  await page.locator("#tab-files").click();
  await expect(page.locator('.lib-layer[data-layer="environment"]')).toBeVisible();

  const pathOrder = () => page.locator('.lib-path-group .lib-path').allTextContents();
  await expect.poll(pathOrder).toEqual(["/pdk-a", "/pdk-b"]);

  const buildsBefore = await viewer.builds();
  await page.locator('.lib-group[data-group="path:/pdk-a"] .lib-group-head').focus();
  await page.keyboard.press("Alt+ArrowDown");

  await expect.poll(pathOrder).toEqual(["/pdk-b", "/pdk-a"]);
  await expect.poll(() => viewer.builds()).toBeGreaterThan(buildsBefore);
});

test("Attached dependency rows show origin badges, Add to Library avoids writing redirects, and right-click Pin sets session override", async ({ page }) => {
  await openWeb(page);

  // Open a plain local folder via file-input where top.sp includes dep.inc (relative)
  const topText = '* Top\n.include "dep.inc"\nR0 a 0 10k\n* @RNL { #R0 @PLACE(0, 0) }\n.end\n';
  const depText = "* Relative dep\nRd a 0 4k\n";
  await page.locator("#file-input").setInputFiles([
    { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from(topText, "utf8") },
    { name: "dep.inc", mimeType: "text/plain", buffer: Buffer.from(depText, "utf8") },
  ]);
  await waitIdle(page);

  await page.locator("#tab-files").click();
  const incRow = page.locator('.lib-group[data-group="files"] .pool-include');
  await expect(incRow).toBeVisible();
  await expect(incRow.locator(".pool-origin-badge")).toHaveText("relative");
  await expect(incRow.locator(".pool-origin-badge")).toHaveAttribute("data-origin", "relative");

  // Right-click attached dependency -> Pin this reference writes session override (badge flips to "redirect")
  await incRow.click({ button: "right" });
  const pinBtn = page.locator('.lib-action-menu [data-action="pin-reference"]');
  await expect(pinBtn).toBeVisible();
  await pinBtn.click();
  await waitIdle(page);
  await expect(page.locator('.lib-group[data-group="files"] .pool-include .pool-origin-badge')).toHaveText("redirect");

  // Unpin restores "relative"
  await page.locator('.lib-group[data-group="files"] .pool-include').click({ button: "right" });
  await page.locator('.lib-action-menu [data-action="unpin-reference"]').click();
  await waitIdle(page);
  await expect(page.locator('.lib-group[data-group="files"] .pool-include .pool-origin-badge')).toHaveText("relative");

  // Add to Library adds dep.inc to Session Files WITHOUT writing any redirect override
  await page.locator('.lib-group[data-group="files"] .pool-include .pool-include-add').click();
  await expect(page.locator('.lib-group[data-group="files"] .pool-row .pool-open')).toHaveText(["top.sp", "dep.inc"]);
  const hasSessionOverride = await page.evaluate(async () => {
    const { mountStore, SESSION_MOUNT_ID } = await import("./library-mounts.js");
    return mountStore.hasOverrides(SESSION_MOUNT_ID);
  });
  expect(hasSessionOverride).toBe(false);
});
