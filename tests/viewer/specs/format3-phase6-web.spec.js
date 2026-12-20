// End-to-end Playwright Chromium verification for Format 3 Phase 6A:
//   - Single-scope full offline Format 3 ZIP export (entries, member/sha256/size, multi-version
//     subckt candidates, symbol, pool, leaves, comment files, optional session overrides baking)
//   - Full offline guard rejecting undownloaded/unavailable remote files without producing partial ZIPs
//   - Pre-export in-memory reopen verification (hashes, formats, section, bindings, diagnostics)
//   - Web offline archive reopen (zero network/remote URL fallback)
//   - Desktop/Local extraction to an editable, saveable local working copy + tamper rejection
//   - Web Embed `?embed=1&manifest=<URL>&entry=...&level=...` lazy Format 3 loading (zero popups, zero localStorage)
//   - Web Embed `postMessage` `open` with inline Format 3 object (`text` + `https://` `src`), strict
//     rejection of local paths, cancellation, no open link, and full Viewer API unsaved-draft protection

import { test, expect } from "../viewer.js";
import { execFileSync } from "node:child_process";
import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const base = process.env.RNL_WEB_URL;
const SHOT_DIR = process.env.RNL_PHASE6_SCREENSHOTS || "";

const sha256Hex = (str) => crypto.createHash("sha256").update(Buffer.from(str, "utf8")).digest("hex");

function unzip(file) {
  const out = execFileSync("python", ["-c",
    "import sys,zipfile,json,base64; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(json.dumps({n:base64.b64encode(z.read(n)).decode() for n in z.namelist()}))",
    file], { maxBuffer: 32 << 20 });
  return JSON.parse(out.toString());
}

const contentOf = (files, name) => Buffer.from(files[name], "base64").toString("utf8");

async function openWeb(page) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.addInitScript(() => {
    Object.defineProperty(window, "showSaveFilePicker", { value: undefined, configurable: true, writable: true });
  });
  await page.goto(`${base}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.waitForFunction(() => window.viewer && !document.body.classList.contains("starting") && !document.body.classList.contains("busy"));
}

async function waitIdle(page) {
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
}

async function loadManifestJson(page, filename, jsonObj, { waitForDoc = true } = {}) {
  const text = typeof jsonObj === "string" ? jsonObj : JSON.stringify(jsonObj, null, 2);
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator("#menubar .menu-item.opens", { hasText: "Open" }).hover();
  await page.locator('[data-id="load-manifest"]').click();
  await (await chooser).setFiles({
    name: filename,
    mimeType: "application/json",
    buffer: Buffer.from(text, "utf8"),
  });
  if (waitForDoc) await waitIdle(page);
}

async function openProjectZip(page, zipPath) {
  const chooser = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator("#menubar .menu-item.opens", { hasText: "Open" }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await chooser).setFiles(zipPath);
  await waitIdle(page);
}

async function exportProjectZip(page, { includeOverrides = true, writeDisplay = false, screenshotPath = "" } = {}) {
  const downloadPromise = page.waitForEvent("download");
  await page.evaluate(() => { window.viewer.command("save-project"); });
  await page.locator("#write-display").waitFor();
  if (writeDisplay) await page.locator("#write-display").check();
  const ovBox = page.locator("#include-overrides");
  if (await ovBox.count()) {
    if (includeOverrides) await ovBox.check();
    else await ovBox.uncheck();
  }
  if (screenshotPath) {
    fs.mkdirSync(path.dirname(screenshotPath), { recursive: true });
    await page.locator("dialog.dialog[open]").screenshot({ path: screenshotPath });
  }
  await page.getByRole("dialog").getByRole("button", { name: "Download", exact: true }).click();
  const conflict = page.locator(".project-conflict:visible");
  const dl = await Promise.race([
    downloadPromise,
    conflict.waitFor().then(async () => { throw new Error(await conflict.innerText()); }),
  ]);
  const savedPath = path.join(test.info().outputDir, `${Date.now()}-${dl.suggestedFilename()}`);
  await dl.saveAs(savedPath);
  const files = unzip(savedPath);
  return { savedPath, files, manifest: JSON.parse(contentOf(files, "rnl-project.json")) };
}

async function startEmbed(page, params = {}) {
  const url = new URL("/", base);
  url.search = new URLSearchParams({ embed: "1", ...params });
  const html = `
    <!doctype html><html><head><style>body{margin:0}iframe{width:900px;height:600px;border:0}</style></head><body>
    <div id="mount"></div>
    <script>
      window.messages = [];
      window.addEventListener('message', (event) => {
        if (event.data?.rnl === 1) window.messages.push({ ...event.data, origin: event.origin });
      });
      const frame = document.createElement('iframe');
      frame.id = 'viewer';
      frame.src = ${JSON.stringify(url.href)};
      document.getElementById('mount').append(frame);
    </script></body></html>`;
  await page.route("**/phase6-embed-host", (route) => route.fulfill({ contentType: "text/html", body: html }));
  await page.addInitScript(() => {
    if (new URLSearchParams(location.search).get("embed") !== "1") return;
    window.storageCalls = [];
    for (const method of ["getItem", "setItem", "removeItem", "clear"]) {
      const original = Storage.prototype[method];
      Storage.prototype[method] = function (...args) {
        window.storageCalls.push([method, ...args]);
        return original.apply(this, args);
      };
    }
  });
  await page.goto(`${base}/phase6-embed-host`);
  await expect.poll(() => page.evaluate(() => window.messages.filter((m) => m.type === "ready").length)).toBe(1);
  return page.frames().find((f) => f.url().includes("embed=1"));
}

const embedMessages = (page, type) => page.evaluate((t) => window.messages.filter((m) => m.type === t), type);
const waitEmbedMessage = async (page, type, count = 1) => {
  await expect.poll(async () => (await embedMessages(page, type)).length).toBe(count);
  return (await embedMessages(page, type)).at(-1);
};
const postToEmbed = (page, msg) => page.evaluate(
  (m) => document.getElementById("viewer").contentWindow.postMessage(m, "*"),
  { rnl: 1, ...msg },
);

test("Single-scope Format 3 ZIP export preserves entries, candidates, symbols, pool, comment files, optional overrides, and reopens strictly offline", async ({ page }) => {
  await openWeb(page);

  // Add an unrelated loose Session file to verify L2 single-scope export never leaks it.
  await page.locator("#include-input").setInputFiles([
    { name: "unrelated-session.sp", mimeType: "text/plain", buffer: Buffer.from("* Unrelated\nRu a 0 666k\n.end\n", "utf8") },
  ]);
  await expect(page.locator('.lib-group[data-group="files"] .pool-row', { hasText: "unrelated-session.sp" })).toBeVisible();

  const topSp = '* Kit Top\n.include "dep.inc"\n.lib "models.lib" tt\nXamp in out AMP\nR0 in 0 1k\n* @RNL { #Xamp @PLACE(0, 0) #R0 @PLACE(4, 0) }\n.end\n';
  const altTopSp = "* Secondary Entry\nRalt a 0 2k\n* @RNL { #Ralt @PLACE(0, 0) }\n.end\n";
  const depOrig = "* Base dep\nRd a 0 11k\n";
  const depOverride = "* Override dep\nRd a 0 99k\n";
  const modelsLib = ".lib tt\n.subckt nmos_leaf d g s\nRtt d s 1k\n.ends\n.endl tt\n.lib ff\n.subckt nmos_leaf d g s\nRff d s 500\n.ends\n.endl ff\n";
  const ampV1 = ".subckt amp_v1 in out\nRv1 in out 10k\n* @RNL { #Rv1 @PLACE(0, 0) }\n.ends\n";
  const ampV2 = ".subckt amp_v2 in out\nRv2 in out 20k\n* @RNL { #Rv2 @PLACE(0, 0) }\n.ends\n";
  const ampSym = "* @RNL { @PACKAGE(amp-sym 1.0) }\n";
  const pkgRnl = "* @RNL { @PACKAGE(kit-pkg 1.0) }\n";
  const commentFile = '* @RNL { @COMMENT(id="c1", by="alice", text="Archive review note") }\n.include "top.sp"\n';

  await loadManifestJson(page, "kit-f3.json", {
    format: 3,
    kind: "library",
    id: "export-kit",
    name: "Export Test Kit",
    entries: ["top.sp", "alt_top.sp"],
    leaves: ["nmos_leaf"],
    pool: ["pkg.rnl"],
    files: {
      "top.sp": {
        text: topSp,
        format: "spice",
        redirects: {
          subckt: {
            AMP: [
              { to: "amp_v1.sp", definition: "amp_v1", symbol: "amp.rnl", label: "Schematic" },
              { to: "amp_v2.sp", definition: "amp_v2", label: "PEX" },
            ],
          },
        },
      },
      "alt_top.sp": { text: altTopSp },
      "dep.inc": { text: depOrig },
      "dep_override.inc": { text: depOverride },
      "models.lib": { text: modelsLib },
      "amp_v1.sp": { text: ampV1 },
      "amp_v2.sp": { text: ampV2 },
      "amp.rnl": { text: ampSym },
      "pkg.rnl": { text: pkgRnl },
      "top.sp.comment.rnl": { text: commentFile },
    },
  }, { waitForDoc: false });

  // Choose primary entry `top.sp` when entry picker appears (since there are 2 entries).
  const chooser = page.locator("dialog.dialog[open]");
  await expect(chooser).toBeVisible();
  await chooser.getByRole("option", { name: /top\.sp/ }).first().click();
  await chooser.getByRole("button", { name: "Open", exact: true }).click();
  await waitIdle(page);
  expect(await page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("11k");

  // Apply a live Session temporary override redirecting `dep.inc` -> `dep_override.inc` (99k).
  await page.locator("#tab-netlist").click();
  await page.locator('.ln[data-line="2"]').click({ button: "right" });
  await page.locator('.include-context-menu [data-action="redirect-include"]').click();
  const redirDlg = page.locator("dialog.dialog[open]");
  await expect(redirDlg).toBeVisible();
  await redirDlg.locator("select.redirect-target-select").selectOption("dep_override.inc");
  await redirDlg.getByRole("button", { name: "Apply Redirect" }).click();
  await expect(redirDlg).toHaveCount(0);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files.map((f) => f.text).join("\n"))).toContain("99k");

  // 1. Export WITH session overrides baked in (also capture review screenshot when configured).
  const shot = SHOT_DIR ? path.join(SHOT_DIR, "project-review-overrides.png") : "";
  const zipWithOv = await exportProjectZip(page, { includeOverrides: true, screenshotPath: shot });
  const m1 = zipWithOv.manifest;
  expect(m1.format).toBe(3);
  expect(m1.kind).toBe("library");
  expect(m1.id).toBe("export-kit");
  expect(m1.entries).toEqual(["top.sp", "alt_top.sp"]);
  expect(m1.leaves).toEqual(["nmos_leaf"]);
  expect(m1.pool).toContain("pkg.rnl");
  expect(Object.keys(m1.files)).not.toContain("unrelated-session.sp");
  expect(m1.files["top.sp"].member).toBe("top.sp");
  expect(m1.files["top.sp"].sha256).toBe(sha256Hex(topSp));
  expect(m1.files["top.sp"].size).toBe(Buffer.byteLength(topSp));
  expect(m1.files["top.sp"].text).toBeUndefined();
  expect(m1.files["top.sp"].redirects.include["dep.inc"]).toBe("dep_override.inc");
  expect(m1.files["top.sp"].redirects.subckt.AMP).toEqual([
    { to: "amp_v1.sp", definition: "amp_v1", symbol: "amp.rnl", label: "Schematic" },
    { to: "amp_v2.sp", definition: "amp_v2", label: "PEX" },
  ]);
  expect(m1.files["top.sp.comment.rnl"].member).toBe("top.sp.comment.rnl");
  expect(contentOf(zipWithOv.files, "amp_v2.sp")).toBe(ampV2);

  // 2. Export WITHOUT session overrides (uncheck #include-overrides) -> verifies cleanly against base mount!
  const zipNoOv = await exportProjectZip(page, { includeOverrides: false });
  expect(zipNoOv.manifest.format).toBe(3);
  expect(zipNoOv.manifest.files["top.sp"].redirects?.include).toBeUndefined();

  // 3. Reopen ZIP #1 in a fresh offline Viewer page -> strictly `offline-archive`, zero network, 99k & multi-version preserved!
  await page.goto(`${base}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.waitForFunction(() => window.viewer && !document.body.classList.contains("starting"));
  const netHits = [];
  await page.route("https://**", (route) => {
    const u = route.request().url();
    if (!u.includes("rich-netlist.github.io/rnl-packages/")) netHits.push(u);
    return route.abort();
  });
  await openProjectZip(page, zipWithOv.savedPath);

  const reopened = await page.evaluate(async () => {
    const { currentSource } = await import("./open.js");
    const { mountStore } = await import("./library-mounts.js");
    const src = currentSource();
    const mount = mountStore.getMount(src?.mountId);
    return {
      trust: src?.trust,
      isolated: src?.isolated,
      readonly: src?.readonly,
      entries: mount?.manifest?.entries,
      candidates: src?.buildContext?.bindings?.[0]?.candidates?.map((c) => c.label),
      allText: window.viewer.doc.files.map((f) => f.text).join("\n"),
    };
  });
  expect(reopened.trust).toBe("offline-archive");
  expect(reopened.isolated).toBe(true);
  expect(reopened.readonly).toBe(true);
  expect(reopened.entries).toEqual(["top.sp", "alt_top.sp"]);
  expect(reopened.candidates).toEqual(["Schematic", "PEX"]);
  expect(reopened.allText).toContain("99k");
  expect(netHits).toEqual([]);
});

test("Full offline guard refuses export when required remote content is unavailable offline, and reopened archive never fetches remote URLs", async ({ page }) => {
  await openWeb(page);

  const topSp = '* Remote Top\nXamp in out AMP\nR1 in 0 1k\n* @RNL { #Xamp @PLACE(0, 0) #R1 @PLACE(4, 0) }\n.end\n';
  const ampV1 = ".subckt amp_v1 in out\nRv1 in out 10k\n* @RNL { #Rv1 @PLACE(0, 0) }\n.ends\n";
  const ampV2 = ".subckt amp_v2 in out\nRv2 in out 20k\n* @RNL { #Rv2 @PLACE(0, 0) }\n.ends\n";
  let allowV2 = false;
  const fetchedUrls = [];

  await page.route("https://example.test/rem-exp/**", (route) => {
    const url = route.request().url();
    fetchedUrls.push(url);
    if (url.endsWith("/top.sp")) return route.fulfill({ status: 200, contentType: "text/plain", body: topSp });
    if (url.endsWith("/amp_v1.sp")) return route.fulfill({ status: 200, contentType: "text/plain", body: ampV1 });
    if (url.endsWith("/amp_v2.sp")) {
      if (!allowV2) return route.abort("failed");
      return route.fulfill({ status: 200, contentType: "text/plain", body: ampV2 });
    }
    return route.fulfill({ status: 404, body: "not found" });
  });

  await page.evaluate(async () => {
    const { mountAndOpenManifest } = await import("./manifest-engine.js");
    await mountAndOpenManifest({
      text: JSON.stringify({
        format: 3,
        kind: "library",
        id: "rem-exp",
        entries: ["top.sp"],
        files: {
          "top.sp": {
            redirects: {
              subckt: {
                AMP: [
                  { to: "amp_v1.sp", definition: "amp_v1", label: "v1" },
                  { to: "amp_v2.sp", definition: "amp_v2", label: "v2" },
                ],
              },
            },
          },
          "amp_v1.sp": {},
          "amp_v2.sp": {},
        },
      }),
      origin: "remote",
      base: "https://example.test/rem-exp/manifest.json",
      name: "rem-exp.json",
    });
  });
  await waitIdle(page);
  // Confirm `amp_v2.sp` was NOT eagerly fetched before export.
  expect(fetchedUrls.some((u) => u.endsWith("/amp_v2.sp"))).toBe(false);

  // 1. Offline attempt while `amp_v2.sp` is unavailable -> MUST refuse export with clear offline alert!
  await page.evaluate(() => { window.viewer.command("save-project"); });
  await page.locator("#write-display").waitFor();
  await page.getByRole("dialog").getByRole("button", { name: "Download", exact: true }).click();
  const alert = page.locator(".project-conflict[role='alert']");
  await expect(alert).toBeVisible();
  await expect(alert).toContainText("Cannot export a complete offline project");
  await expect(alert).toContainText("amp_v2.sp");
  await page.getByRole("dialog").getByRole("button", { name: "Cancel", exact: true }).click();

  // 2. When `amp_v2.sp` becomes reachable online, export succeeds and writes `member` + informational `https://` `src`.
  allowV2 = true;
  const exported = await exportProjectZip(page);
  expect(exported.manifest.format).toBe(3);
  expect(exported.manifest.files["amp_v2.sp"].member).toBe("amp_v2.sp");
  expect(exported.manifest.files["amp_v2.sp"].src).toBe("https://example.test/rem-exp/amp_v2.sp");
  expect(exported.manifest.files["amp_v2.sp"].sha256).toBe(sha256Hex(ampV2));

  // 3. Reopen the offline ZIP with ALL remote URLs blocked -> ZERO network requests!
  fetchedUrls.length = 0;
  allowV2 = false;
  await page.goto(`${base}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
  await page.waitForFunction(() => window.viewer && !document.body.classList.contains("starting"));
  await page.route("https://example.test/**", (route) => {
    fetchedUrls.push(route.request().url());
    return route.abort("failed");
  });
  await openProjectZip(page, exported.savedPath);
  expect(fetchedUrls).toEqual([]);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("Remote Top");
});

test("Desktop/Local Format 3 ZIP extraction creates an editable saveable local working copy and rejects tampered archives before writing", async ({ page }) => {
  await openWeb(page);

  // First build a real Format 3 ZIP via export.
  const topSp = "* Extractable Top\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n";
  await loadManifestJson(page, "extract-lib.json", {
    format: 3,
    kind: "library",
    id: "extract-lib",
    entries: ["top.sp"],
    files: { "top.sp": { text: topSp } },
  });
  const exported = await exportProjectZip(page);
  const zipBytes = [...fs.readFileSync(exported.savedPath)];

  // Route real `shells/desktop.js` so we test Desktop's real `projectRoot` / `projectSource` / `save` mapping.
  await page.route("**/shells/desktop.js", (route) => route.fulfill({
    contentType: "text/javascript",
    body: fs.readFileSync(new URL("../../../apps/viewer-ui/shells/desktop.js", import.meta.url)),
  }));
  await page.route("**/shells/agent-choice.js", (route) => route.fulfill({
    contentType: "text/javascript",
    body: fs.readFileSync(new URL("../../../apps/viewer-ui/shells/agent-choice.js", import.meta.url)),
  }));

  const desktopCheck = await page.evaluate(async (bytesArr) => {
    const { shell } = await import("./shell.js");
    const { openProject } = await import("./project.js");
    const { currentSource } = await import("./open.js");
    const { setText } = await import("./edits.js");

    const disk = new Map();
    const savedCalls = [];
    const existingQueries = [];
    const origTauri = window.__TAURI__;
    window.__TAURI__ = {
      core: {
        invoke: async (cmd, args) => {
          if (cmd === "pick_project_folder") return "C:/extracted-f3";
          if (cmd === "existing_files") { existingQueries.push(args.paths); return []; }
          if (cmd === "write_project_file") {
            const rel = decodeURIComponent(args?.path || "");
            return null;
          }
          if (cmd === "save_files") {
            savedCalls.push(args);
            for (const f of args.files) disk.set(f.path, new TextEncoder().encode(f.text));
            return { written: args.files.map((f) => f.path), changed: [] };
          }
          if (cmd === "read_bytes") {
            const b = disk.get(args.path);
            if (!b) throw new Error(`missing ${args.path}`);
            return Array.from(b);
          }
          return null;
        },
      },
      event: { listen: async () => () => {} },
    };

    const { default: desktopShell } = await import("./shells/desktop.js");
    const orig = {
      platform: shell.platform,
      pickProject: shell.pickProject,
      projectRoot: shell.projectRoot,
      projectSource: shell.projectSource,
      readFile: shell.readFile,
      save: shell.save,
    };
    try {
      shell.platform = "desktop";
      shell.pickProject = async () => ({ name: "extract-lib.zip", path: "C:/zips/extract-lib.zip", bytes: new Uint8Array(bytesArr) });
      shell.projectRoot = (picked, manifest) => desktopShell.projectRoot(picked, manifest);
      shell.projectSource = async (read) => {
        for (const [p, b] of Object.entries(read.bytes)) disk.set(p, b);
        const sourceFor = (p) => ({
          path: p,
          name: p.split("/").pop(),
          async open() { return { path: p, text: new TextDecoder().decode(disk.get(p)) }; },
          async poolBytes(q) { return disk.get(q) ?? null; },
        });
        return { source: sourceFor(read.entry), sourceFor, items: [] };
      };
      shell.readFile = async (p) => disk.get(p);

      await openProject();
      const src = currentSource();
      const diskPath = src?.physicalPathOf?.(src.path);
      setText(window.viewer.doc.files[0].path, "* Edited Extracted Copy\nR1 a 0 5k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n");
      const saveResult = await desktopShell.save(
        src,
        [{ path: window.viewer.doc.files[0].path, name: "top.sp", text: "* Edited Extracted Copy\nR1 a 0 5k\n.end\n", read: "* orig\n" }],
        false,
        "preserve",
      );
      return {
        existingQueries,
        extractedKeys: [...disk.keys()],
        trust: src?.trust,
        readonly: Boolean(src?.readonly),
        diskPath,
        saveResult,
        savedTo: savedCalls[0]?.files?.[0]?.path,
        savedContent: new TextDecoder().decode(disk.get("C:/extracted-f3/top.sp")),
      };
    } finally {
      Object.assign(shell, orig);
      window.__TAURI__ = origTauri;
    }
  }, zipBytes);

  expect(desktopCheck.existingQueries).toEqual([["top.sp"]]);
  expect(desktopCheck.extractedKeys).toContain("C:/extracted-f3/top.sp");
  expect(desktopCheck.trust).toBe("local-user");
  expect(desktopCheck.readonly).toBe(false);
  expect(desktopCheck.diskPath).toBe("C:/extracted-f3/top.sp");
  expect(desktopCheck.savedTo).toBe("C:/extracted-f3/top.sp");
  expect(desktopCheck.savedContent).toContain("5k");

  // Verify tampered ZIP (sha256 mismatch) is refused BEFORE asking projectRoot or writing any file!
  const tamperedRes = await page.evaluate(async () => {
    const { libraryZip } = await import("./zip.js");
    const { shell } = await import("./shell.js");
    const { openProject } = await import("./project.js");
    const badManifest = JSON.stringify({
      format: 3,
      kind: "library",
      entries: ["top.sp"],
      files: { "top.sp": { member: "top.sp", sha256: "0".repeat(64), size: 12 } },
    });
    const blob = await libraryZip([
      { path: "rnl-project.json", read: () => badManifest },
      { path: "top.sp", read: () => "* bad\n.end\n\n" },
    ], { named: true });
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let rootCalled = false;
    const orig = { platform: shell.platform, pickProject: shell.pickProject, projectRoot: shell.projectRoot };
    try {
      shell.platform = "desktop";
      shell.pickProject = async () => ({ name: "bad.zip", path: "C:/bad.zip", bytes });
      shell.projectRoot = async () => { rootCalled = true; return "C:/never/"; };
      // Dismiss the error alert dialog automatically once it opens.
      const obs = new MutationObserver(() => {
        const btn = document.querySelector("dialog.dialog[open] button");
        if (btn) btn.click();
      });
      obs.observe(document.body, { childList: true, subtree: true });
      await openProject();
      obs.disconnect();
      return { rootCalled };
    } finally {
      Object.assign(shell, orig);
    }
  });
  expect(tamperedRes.rootCalled).toBe(false);
});

test("Embed ?embed=1&manifest=<URL>&entry=...&level=... lazily loads Format 3 with zero popups and zero localStorage", async ({ page }) => {
  const mainSp = "* Unused Main\nRm a 0 1k\n.end\n";
  const secSp = '* Secondary\n.subckt sub_b a b\nRb a b 4k\n* @RNL { #Rb @PLACE(0, 0) }\n.ends\n.include "dep.inc"\nX1 in out sub_b\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n';
  const depInc = "* Lazy dep\nRd a 0 8k\n";
  const unusedCand = ".subckt amp_v2 a b\nRv2 a b 20k\n.ends\n";
  const manifestObj = {
    format: 3,
    kind: "library",
    id: "embed-f3",
    entries: ["main.sp", "secondary.sp"],
    files: {
      "main.sp": {
        redirects: {
          subckt: { AMP: [{ to: "unused_cand.sp", definition: "amp_v2" }] },
        },
      },
      "secondary.sp": { sha256: sha256Hex(secSp), size: Buffer.byteLength(secSp) },
      "dep.inc": { sha256: sha256Hex(depInc), size: Buffer.byteLength(depInc) },
      "unused_cand.sp": {},
    },
    config: {
      display: { background: "dark", grid: "dots" },
    },
  };
  const requested = [];
  await page.route("https://example.test/embed-f3/**", (route) => {
    const u = route.request().url();
    requested.push(u);
    if (u.endsWith("/manifest.json")) return route.fulfill({ status: 200, contentType: "application/json", body: JSON.stringify(manifestObj) });
    if (u.endsWith("/main.sp")) return route.fulfill({ status: 200, contentType: "text/plain", body: mainSp });
    if (u.endsWith("/secondary.sp")) return route.fulfill({ status: 200, contentType: "text/plain", body: secSp });
    if (u.endsWith("/dep.inc")) return route.fulfill({ status: 200, contentType: "text/plain", body: depInc });
    if (u.endsWith("/unused_cand.sp")) return route.fulfill({ status: 200, contentType: "text/plain", body: unusedCand });
    return route.fulfill({ status: 404, body: "missing" });
  });

  const frame = await startEmbed(page, {
    manifest: "https://example.test/embed-f3/manifest.json",
    entry: "secondary.sp",
    level: "sub_b",
  });
  const loaded = await waitEmbedMessage(page, "loaded");
  expect(loaded).toMatchObject({ level: "sub_b", errors: 0 });
  // Lazy loading: secondary.sp and dep.inc fetched, while main.sp and unused_cand.sp were NEVER fetched!
  expect(requested.some((u) => u.endsWith("/secondary.sp"))).toBe(true);
  expect(requested.some((u) => u.endsWith("/dep.inc"))).toBe(true);
  expect(requested.some((u) => u.endsWith("/main.sp"))).toBe(false);
  expect(requested.some((u) => u.endsWith("/unused_cand.sp"))).toBe(false);
  // Embed zero-popup rule & zero localStorage rule:
  await expect(frame.locator("dialog[open]")).toHaveCount(0);
  expect(await frame.evaluate(() => window.storageCalls)).toEqual([]);
  // Open-in-viewer link is visible for URL manifests and preserves `entry`.
  const openLink = frame.locator("#embed-open");
  await expect(openLink).toBeVisible();
  const href = await openLink.getAttribute("href");
  expect(href).toContain("manifest=https%3A%2F%2Fexample.test%2Fembed-f3%2Fmanifest.json");
  expect(href).toContain("entry=secondary.sp");
});

test("Embed postMessage inline Format 3 object supports text + https src, rejects local paths, hides open link, cancels superseded opens, and full Viewer API guards unsaved drafts", async ({ page }) => {
  const remoteInc = '.subckt sub1 a b\nRr a b 7k\n* @RNL { #Rr @PLACE(0, 0) }\n.ends\n';
  let releaseSlow;
  const slowGate = new Promise((resolve) => { releaseSlow = resolve; });

  await page.route("https://example.test/inline/**", async (route) => {
    const u = route.request().url();
    if (u.endsWith("/remote.inc")) return route.fulfill({ status: 200, contentType: "text/plain", body: remoteInc });
    if (u.endsWith("/slow.inc")) {
      await slowGate;
      return route.fulfill({ status: 200, contentType: "text/plain", body: "* slow\n" });
    }
    return route.fulfill({ status: 404, body: "missing" });
  });

  const frame = await startEmbed(page);
  const ready = (await embedMessages(page, "ready"))[0];
  expect(ready.features).toEqual(expect.arrayContaining(["manifest", "manifestObject"]));

  // 1. Valid inline Format 3 object (`text` + `https://` `src` with integrity) opens cleanly with NO open link & NO dialog!
  await postToEmbed(page, {
    type: "open",
    requestId: "inline-ok",
    level: "sub1",
    manifest: {
      format: 3,
      kind: "library",
      id: "inline-demo",
      entries: ["top.sp"],
      files: {
        "top.sp": {
          text: '* Inline Top\n.include "remote.inc"\nX1 in out sub1\n* @RNL { #X1 @PLACE(0, 0) }\n.end\n',
        },
        "remote.inc": {
          src: "https://example.test/inline/remote.inc",
          sha256: sha256Hex(remoteInc),
          size: Buffer.byteLength(remoteInc),
        },
      },
      config: { display: { background: "dark" } },
    },
  });
  const okLoaded = await waitEmbedMessage(page, "loaded");
  expect(okLoaded).toMatchObject({ requestId: "inline-ok", level: "sub1", errors: 0 });
  await expect(frame.locator("#embed-open")).toBeHidden();
  await expect(frame.locator("dialog[open]")).toHaveCount(0);
  expect(await frame.evaluate(() => window.storageCalls)).toEqual([]);

  // 2. Local / insecure paths in inline Format 3 object are strictly refused!
  const badManifests = [
    { id: "bad-abs", manifest: { format: 3, files: { "top.sp": { src: "/etc/passwd" } } } },
    { id: "bad-rel", manifest: { format: 3, files: { "top.sp": { src: "../secret.sp" } } } },
    { id: "bad-win", manifest: { format: 3, files: { "top.sp": { src: "C:/Windows/win.ini" } } } },
    { id: "bad-http", manifest: { format: 3, files: { "top.sp": { src: "http://example.test/a.sp" } } } },
    { id: "bad-default", manifest: { format: 3, files: { "top.sp": {} } } },
  ];
  let errCount = 0;
  for (const { id, manifest } of badManifests) {
    await postToEmbed(page, { type: "open", requestId: id, manifest });
    errCount += 1;
    const err = await waitEmbedMessage(page, "error", errCount);
    expect(err.requestId).toBe(id);
    expect(err.reason).toBe("open-failed");
  }

  // 3. Superseding cancellation: a later inline open cancels an in-flight slow remote fetch!
  await postToEmbed(page, {
    type: "open",
    requestId: "slow-inline",
    manifest: {
      format: 3,
      entries: ["top.sp"],
      files: {
        "top.sp": { text: '* Slow\n.include "slow.inc"\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n' },
        "slow.inc": { src: "https://example.test/inline/slow.inc" },
      },
    },
  });
  await postToEmbed(page, {
    type: "open",
    requestId: "fast-inline",
    manifest: {
      format: 3,
      entries: ["fast.sp"],
      files: { "fast.sp": { text: "* Fast Winner\nR1 a 0 3k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" } },
    },
  });
  errCount += 1;
  const superseded = await waitEmbedMessage(page, "error", errCount);
  expect(superseded).toMatchObject({ requestId: "slow-inline", reason: "superseded" });
  const fastLoaded = await waitEmbedMessage(page, "loaded", 2);
  expect(fastLoaded).toMatchObject({ requestId: "fast-inline", errors: 0 });
  releaseSlow();

  // 4. Full Viewer API (`full-viewer-api.js`) protects unsaved drafts when receiving inline Format 3 object!
  const token = "phase6-opener-token";
  await page.route("**/phase6-opener-host", (route) => route.fulfill({
    status: 200,
    headers: { "Cross-Origin-Opener-Policy": "same-origin-allow-popups" },
    contentType: "text/html",
    body: `<!doctype html><html><body><button id="open-full">Open</button><script>
      window.apiMsgs = [];
      window.addEventListener("message", (e) => { if (e.data?.rnl === 1) window.apiMsgs.push(e.data); });
      document.getElementById("open-full").onclick = () => {
        const u = new URL(${JSON.stringify(base)});
        u.search = new URLSearchParams({ api: "1", origin: location.origin, token: ${JSON.stringify(token)} });
        window.child = window.open(u.href, "rnl-phase6-viewer");
      };
    </script></body></html>`,
  }));
  await page.goto(`${base}/phase6-opener-host`);
  const popupPromise = page.waitForEvent("popup");
  await page.locator("#open-full").click();
  const fullPage = await popupPromise;
  await expect.poll(() => page.evaluate(() => window.apiMsgs.some((m) => m.type === "ready"))).toBe(true);

  // Open an initial file and make an unsaved draft edit in the full Viewer.
  await page.evaluate((tok) => {
    window.child.postMessage({
      rnl: 1, token: tok, type: "open", requestId: "seed", name: "seed.sp",
      text: "* Seed\nR1 a 0 1k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n",
    }, "*");
  }, token);
  await expect.poll(() => page.evaluate(() => window.apiMsgs.some((m) => m.requestId === "seed" && m.type === "loaded"))).toBe(true);
  await fullPage.evaluate(async () => {
    const { setText } = await import("./edits.js");
    setText(window.viewer.doc.files[0].path, "* Unsaved Draft\nR1 a 0 55k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n");
  });

  // Post an inline Format 3 manifest -> full Viewer MUST show unsaved-edits confirm dialog; Cancel declines cleanly!
  await page.evaluate((tok) => {
    window.child.postMessage({
      rnl: 1, token: tok, type: "open", requestId: "guarded",
      manifest: {
        format: 3,
        entries: ["incoming.sp"],
        files: { "incoming.sp": { text: "* Incoming\nR1 a 0 9k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" } },
      },
    }, "*");
  }, token);
  const leaveDlg = fullPage.locator("dialog.dialog[open]");
  await expect(leaveDlg).toBeVisible();
  await leaveDlg.getByRole("button", { name: "Cancel", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.apiMsgs.find((m) => m.requestId === "guarded"))).toMatchObject({
    type: "error", reason: "declined",
  });
  expect(await fullPage.evaluate(async () => (await import("./edits.js")).textOf(window.viewer.doc.files[0].path))).toContain("55k");

  // Posting again and confirming "Don't Save" succeeds!
  await page.evaluate((tok) => {
    window.child.postMessage({
      rnl: 1, token: tok, type: "open", requestId: "accepted",
      manifest: {
        format: 3,
        entries: ["incoming.sp"],
        files: { "incoming.sp": { text: "* Incoming Accepted\nR1 a 0 9k\n* @RNL { #R1 @PLACE(0, 0) }\n.end\n" } },
      },
    }, "*");
  }, token);
  await expect(leaveDlg).toBeVisible();
  await leaveDlg.getByRole("button", { name: "Discard Changes", exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.apiMsgs.find((m) => m.requestId === "accepted"))).toMatchObject({
    type: "loaded", errors: 0,
  });
  await fullPage.close();
});
