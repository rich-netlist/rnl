// Format-2 library bound units visited and returned to top must survive Download Project
// preflight and reopen cleanly as plain format-1 projects, while genuine same-name wrong
// bindings (extra files defining the same subcircuit with different content) remain blocked.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const sharedLeaf = "\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n";
const boundCell = "* Cell\n.subckt cell a b\nRB a b 2k\n.ends\n";
const wrongCell = "* Wrong\n.subckt cell a b\nRB a b 99k\n.ends\n";
const manifestJson = JSON.stringify({
  format: 2,
  entries: ["tb"],
  units: {
    tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
    b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
  },
});

const choice = (page, name) => page.locator(".project-file").filter({ has: page.getByText(name, { exact: true }) }).locator("input");
const button = (page, name) => page.getByRole("dialog").getByRole("button", { name, exact: true });
const editor = (page) => page.locator("#source textarea:visible");

function writeTree(root, files) {
  for (const [rel, value] of Object.entries(files)) {
    const target = path.join(root, rel);
    fs.mkdirSync(path.dirname(target), { recursive: true });
    fs.writeFileSync(target, value);
  }
}

async function startPage(page) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", (route) => route.abort());
  await page.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined, configurable: true, writable: true }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator("#menubar")).toBeVisible();
}

async function idle(page) {
  await expect.poll(() => page.evaluate(async () => {
    const { isLoading } = await import("./open.js");
    const { isLibraryChanging } = await import("./pool.js");
    return Boolean(window.viewer?.doc) && !document.body.classList.contains("busy") && !isLoading() && !isLibraryChanging();
  }), { timeout: 20_000 }).toBe(true);
}

async function openLibraryFolder(page, dir, expectedText) {
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  const chooser = page.waitForEvent("filechooser");
  await page.locator('[data-id="open-library"]').click();
  const setting = (await chooser).setFiles(dir).catch(() => {});
  await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? ""), { timeout: 20_000 }).toMatch(expectedText);
  await idle(page);
}

async function descendInstance(page, instanceName) {
  await page.evaluate(async (name) => {
    const idx = window.viewer.doc.objects.findIndex((o) => o.kind === "instance" && o.name === name);
    if (idx < 0) throw new Error(`Instance ${name} not found`);
    (await import("./selection.js")).select(idx);
    window.viewer.command("descend");
  }, instanceName);
  await idle(page);
}

async function ascendLevel(page) {
  await page.evaluate(() => window.viewer.command("ascend"));
  await idle(page);
}

/** Independent Python verification: ZIP CRC, manifest size/SHA-256, and exact raw bytes (base64). */
function inspectArchive(zipPath) {
  return JSON.parse(execFileSync("python", ["-c", `
import base64, hashlib, json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    m = json.loads(z.read("rnl-project.json"))
    raw = {}
    for f in m["files"]:
        data = z.read(f.get("member", f["path"]))
        assert len(data) == f["size"] and hashlib.sha256(data).hexdigest() == f["sha256"]
        raw[f["path"]] = base64.b64encode(data).decode("ascii")
    assert len(raw) == len(m["files"]) == len(z.namelist()) - 1
    print(json.dumps({"manifest": m, "raw": raw}))
`, zipPath], { encoding: "utf8", maxBuffer: 32 << 20 }));
}

const rawBytes = (archive, name) => Buffer.from(archive.raw[name], "base64");
const textOf = (archive, name) => rawBytes(archive, name).toString("utf8");

async function openProjectInFreshPage(page, zipPath) {
  const next = await page.context().newPage();
  await startPage(next);
  const chooser = next.waitForEvent("filechooser");
  await next.getByRole("menuitem", { name: "File", exact: true }).click();
  await next.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await next.locator('[data-id="open-project"]').click();
  await (await chooser).setFiles(zipPath);
  await idle(next);
  return next;
}

async function downloadReviewedProject(page, targetPath, expectedRequired) {
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('[data-id="save-project"]').click();
  await page.locator("dialog[open] .project-files").waitFor();
  for (const name of expectedRequired) {
    const input = choice(page, name);
    await expect(input).toBeChecked();
    await expect(input).toBeDisabled();
  }
  const downloadPromise = page.waitForEvent("download");
  const alert = page.locator("dialog[open] .project-conflict");
  await button(page, "Download").click();
  const outcome = await Promise.race([
    downloadPromise.then((dl) => ({ kind: "download", dl })),
    alert.waitFor({ state: "visible" }).then(async () => ({ kind: "conflict", message: await alert.innerText() })),
  ]);
  if (outcome.kind === "conflict") {
    throw new Error(`Unexpected project export conflict: ${outcome.message}`);
  }
  await outcome.dl.saveAs(targetPath);
  await dialogGone(page);
  return inspectArchive(targetPath);
}

test("3-file format-2 library (X2 -> b -> return) exports cleanly and reopens to descend into cell (2k)", async ({ page }, info) => {
  const dir = info.outputPath("hierMiniVisit", "lib");
  const top = "* Top\nX2 b 0 cell\n.end\n";
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  await descendInstance(page, "X2");
  await expect(page.locator("#level-name")).toHaveText("cell");
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("RB a b 2k");
  await ascendLevel(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text)).toBe(top);

  const zipPath = info.outputPath("hierMiniVisit.zip");
  const archive = await downloadReviewedProject(page, zipPath, [
    "lib/rnl-library.json",
    "lib/tb/main.sp",
    "lib/b/cell.sp",
  ]);
  expect(archive.manifest.format).toBe(1);
  expect(archive.manifest.entry).toBe("lib/tb/main.sp");
  expect(archive.manifest.level).toBe("(top)");
  expect(archive.manifest.pool).toEqual(["lib/tb/main.sp", "lib/b/cell.sp"]);
  expect(textOf(archive, "lib/tb/main.sp")).toBe(top);
  expect(textOf(archive, "lib/b/cell.sp")).toBe(boundCell);

  const reopened = await openProjectInFreshPage(page, zipPath);
  try {
    expect(await reopened.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
    expect(await reopened.evaluate(() => window.viewer.doc.files[0].text)).toBe(top);
    await descendInstance(reopened, "X2");
    await expect(reopened.locator("#level-name")).toHaveText("cell");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("RB a b 2k")))).toBe(true);
  } finally {
    await reopened.close();
  }
});

test("format-2 library with relative include (X2 -> b -> return) preserves BOM/CRLF and reopens to descend both X1 and X2", async ({ page }, info) => {
  const dir = info.outputPath("hierVisit", "lib");
  const top = '* Top\n.include "shared.inc"\nX1 a 0 leaf\nX2 b 0 cell\n.end\n';
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "tb/shared.inc": Buffer.from(sharedLeaf, "utf8"),
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  await descendInstance(page, "X2");
  await expect(page.locator("#level-name")).toHaveText("cell");
  await ascendLevel(page);
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text)).toBe(top);

  const zipPath = info.outputPath("hierVisit.zip");
  const archive = await downloadReviewedProject(page, zipPath, [
    "lib/rnl-library.json",
    "lib/tb/main.sp",
    "lib/tb/shared.inc",
    "lib/b/cell.sp",
  ]);
  expect(archive.manifest.format).toBe(1);
  expect(archive.manifest.entry).toBe("lib/tb/main.sp");
  expect(archive.manifest.pool).toEqual(["lib/tb/main.sp", "lib/b/cell.sp"]);
  expect(rawBytes(archive, "lib/tb/shared.inc")).toEqual(Buffer.from(sharedLeaf, "utf8"));

  const reopened = await openProjectInFreshPage(page, zipPath);
  try {
    expect(await reopened.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
    await descendInstance(reopened, "X1");
    await expect(reopened.locator("#level-name")).toHaveText("leaf");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("R2 a b 13k")))).toBe(true);
    await ascendLevel(reopened);
    await descendInstance(reopened, "X2");
    await expect(reopened.locator("#level-name")).toHaveText("cell");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("RB a b 2k")))).toBe(true);
  } finally {
    await reopened.close();
  }
});

test("format-2 library with relative include and unapplied entry draft exports edited entry and reopens cleanly", async ({ page }, info) => {
  const dir = info.outputPath("hierVisitDraft", "lib");
  const top = '* Top\n.include "shared.inc"\nX1 a 0 leaf\nX2 b 0 cell\n.end\n';
  const editedTop = top.replace("X2 b 0 cell", "X2 c 0 cell");
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "tb/shared.inc": Buffer.from(sharedLeaf, "utf8"),
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  await descendInstance(page, "X2");
  await ascendLevel(page);
  await page.locator("#tab-netlist").click();
  await page.keyboard.press("Control+q");
  await editor(page).fill(editedTop);
  await idle(page);
  const editsBefore = await page.evaluate(() => window.viewer.edits);
  expect(editsBefore).toMatchObject({ unsaved: ["main.sp"], unapplied: ["main.sp"] });

  const zipPath = info.outputPath("hierVisitDraft.zip");
  const archive = await downloadReviewedProject(page, zipPath, [
    "lib/rnl-library.json",
    "lib/tb/main.sp",
    "lib/tb/shared.inc",
    "lib/b/cell.sp",
  ]);
  expect(archive.manifest.entry).toBe("lib/tb/main.sp");
  expect(textOf(archive, "lib/tb/main.sp")).toBe(editedTop);
  expect(rawBytes(archive, "lib/tb/shared.inc")).toEqual(Buffer.from(sharedLeaf, "utf8"));
  // Pending editor state stays untouched after download.
  expect(await page.evaluate(() => window.viewer.edits)).toEqual(editsBefore);
  await expect(editor(page)).toHaveValue(editedTop);

  const reopened = await openProjectInFreshPage(page, zipPath);
  try {
    expect(await reopened.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
    expect(await reopened.evaluate(() => window.viewer.doc.files[0].text)).toBe(editedTop);
    await descendInstance(reopened, "X1");
    await expect(reopened.locator("#level-name")).toHaveText("leaf");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("R2 a b 13k")))).toBe(true);
    await ascendLevel(reopened);
    await descendInstance(reopened, "X2");
    await expect(reopened.locator("#level-name")).toHaveText("cell");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("RB a b 2k")))).toBe(true);
  } finally {
    await reopened.close();
  }
});

test("format-2 library with relative include and unapplied child draft exports child edit and reopens at leaf (15k) with X2 -> 2k", async ({ page }, info) => {
  const dir = info.outputPath("hierVisitChildDraft", "lib");
  const top = '* Top\n.include "shared.inc"\nX1 a 0 leaf\nX2 b 0 cell\n.end\n';
  const editedLeaf = sharedLeaf.slice(1).replace("13k", "15k");
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "tb/shared.inc": Buffer.from(sharedLeaf, "utf8"),
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  await descendInstance(page, "X2");
  await ascendLevel(page);
  await descendInstance(page, "X1");
  await expect(page.locator("#level-name")).toHaveText("leaf");
  await page.locator("#tab-netlist").click();
  await page.keyboard.press("Control+q");
  await editor(page).fill(editedLeaf);
  await idle(page);
  const editsBefore = await page.evaluate(() => window.viewer.edits);
  expect(editsBefore).toMatchObject({ unsaved: ["shared.inc"], unapplied: ["shared.inc"] });

  const zipPath = info.outputPath("hierVisitChildDraft.zip");
  const archive = await downloadReviewedProject(page, zipPath, [
    "lib/rnl-library.json",
    "lib/tb/main.sp",
    "lib/tb/shared.inc",
    "lib/b/cell.sp",
  ]);
  expect(archive.manifest.entry).toBe("lib/tb/main.sp");
  expect(archive.manifest.level).toBe("leaf");
  expect(archive.manifest.file).toBe("lib/tb/shared.inc");
  expect(textOf(archive, "lib/tb/shared.inc")).toContain("R2 a b 15k");
  expect(await page.evaluate(() => window.viewer.edits)).toEqual(editsBefore);

  const reopened = await openProjectInFreshPage(page, zipPath);
  try {
    expect(await reopened.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
    await expect(reopened.locator("#level-name")).toHaveText("leaf");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("R2 a b 15k")))).toBe(true);
    await ascendLevel(reopened);
    await descendInstance(reopened, "X2");
    await expect(reopened.locator("#level-name")).toHaveText("cell");
    expect(await reopened.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes("RB a b 2k")))).toBe(true);
  } finally {
    await reopened.close();
  }
});

test("negative control: same-name extra file defining cell (99k) blocks export until excluded, then reopens to bound cell (2k)", async ({ page }, info) => {
  const dir = info.outputPath("hierWrongBinding", "lib");
  const top = "* Top\nX2 b 0 cell\n.end\n";
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  // Preload an unrelated pool file defining the same subcircuit `cell` with a different resistor (99k).
  await page.locator("#include-input").setInputFiles([
    { name: "wrong.inc", mimeType: "text/plain", buffer: Buffer.from(wrongCell) },
  ]);
  await expect.poll(() => page.evaluate(async () => (await import("./pool.js")).poolSnapshot().some((i) => i.path === "/wrong.inc"))).toBe(true);

  await openLibraryFolder(page, dir, /X2 b 0 cell/);
  // Inside the format-2 library, X2 explicitly binds to lib/b/cell.sp (2k), not wrong.inc (99k).
  await descendInstance(page, "X2");
  await expect(page.locator("#level-name")).toHaveText("cell");
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("RB a b 2k");
  await ascendLevel(page);

  let downloads = 0;
  page.on("download", () => downloads++);
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('[data-id="save-project"]').click();
  await page.locator("dialog[open] .project-files").waitFor();

  await expect(choice(page, "wrong.inc")).toBeChecked();
  await expect(choice(page, "wrong.inc")).toBeEnabled();
  await expect(choice(page, "lib/b/cell.sp")).toBeDisabled();

  // With wrong.inc (99k) included, reopening cannot resolve X2 to lib/b/cell.sp (2k) and MUST be blocked.
  await button(page, "Download").click();
  const alert = page.locator("dialog[open] .project-conflict[role='alert']");
  await expect(alert).toBeVisible();
  await expect(alert).toContainText(/\blib\/b\/cell\.sp\b/);
  expect(downloads).toBe(0);
  await expect(choice(page, "wrong.inc")).toBeChecked();
  await expect(choice(page, "wrong.inc")).toBeEnabled();
  await expect(choice(page, "lib/b/cell.sp")).toBeChecked();
  await expect(choice(page, "lib/b/cell.sp")).toBeDisabled();

  // Excluding wrong.inc clears the conflict and downloads a clean archive reopening to 2k (never 99k).
  await choice(page, "wrong.inc").uncheck();
  await expect(alert).toBeHidden();
  const zipPath = info.outputPath("hierWrongBindingClean.zip");
  const [download] = await Promise.all([page.waitForEvent("download"), button(page, "Download").click()]);
  await download.saveAs(zipPath);
  await dialogGone(page);
  expect(downloads).toBe(1);

  const archive = inspectArchive(zipPath);
  expect(Object.hasOwn(archive.raw, "wrong.inc")).toBe(false);
  expect(archive.manifest.pool).toEqual(["lib/tb/main.sp", "lib/b/cell.sp"]);

  const reopened = await openProjectInFreshPage(page, zipPath);
  try {
    expect(await reopened.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === "error").map((d) => d.message))).toEqual([]);
    await descendInstance(reopened, "X2");
    await expect(reopened.locator("#level-name")).toHaveText("cell");
    const texts = await reopened.evaluate(() => window.viewer.doc.files.map((f) => f.text));
    expect(texts.some((t) => t.includes("RB a b 2k"))).toBe(true);
    expect(texts.join("")).not.toContain("99k");
  } finally {
    await reopened.close();
  }
});

test("negative control: direct wrong-binding redirect from external pool file (wrong.inc -> lib/b/cell.sp) is blocked", async ({ page }, info) => {
  const dir = info.outputPath("hierWrongRedirectPool", "lib");
  const top = "* Top\nX2 b 0 cell\n.end\n";
  writeTree(dir, {
    "rnl-library.json": manifestJson,
    "tb/main.sp": top,
    "b/cell.sp": boundCell,
  });

  await startPage(page);
  await page.locator("#include-input").setInputFiles([
    { name: "wrong.inc", mimeType: "text/plain", buffer: Buffer.from(wrongCell) },
  ]);
  await expect.poll(() => page.evaluate(async () => (await import("./pool.js")).poolSnapshot().some((i) => i.path === "/wrong.inc"))).toBe(true);

  // Open the format-2 library without visiting unit b: lib/b/cell.sp is bound (2k) but not in pool,
  // whereas wrong.inc (99k) IS in pool, so plain reopen would silently redirect X2 to wrong.inc.
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  let downloads = 0;
  page.on("download", () => downloads++);
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('[data-id="save-project"]').click();
  await page.locator("dialog[open] .project-files").waitFor();

  await expect(choice(page, "wrong.inc")).toBeChecked();
  await expect(choice(page, "wrong.inc")).toBeEnabled();
  await expect(choice(page, "lib/b/cell.sp")).toBeDisabled();
  await button(page, "Download").click();

  const alert = page.locator("dialog[open] .project-conflict[role='alert']");
  await expect(alert).toBeVisible();
  await expect(alert).toContainText(/\bwrong\.inc\b[\s\S]*\blib\/b\/cell\.sp\b/);
  expect(downloads).toBe(0);
  await expect(choice(page, "wrong.inc")).toBeChecked();

  await button(page, "Cancel").click();
  await dialogGone(page);
  expect(downloads).toBe(0);
});

test("negative control: direct wrong-binding redirect from sibling library unit (lib/c/cell.sp -> lib/b/cell.sp) is blocked", async ({ page }, info) => {
  const dir = info.outputPath("hierWrongRedirectUnit", "lib");
  const top = "* Top\nX2 b 0 cell\n.end\n";
  const twoUnitManifest = JSON.stringify({
    format: 2,
    entries: ["tb"],
    units: {
      tb: { dir: "tb", entry: "main.sp", uses: { cell: "b" } },
      b: { dir: "b", entry: "cell.sp", definitions: ["cell"] },
      c: { dir: "c", entry: "cell.sp", definitions: ["cell"] },
    },
  });
  writeTree(dir, {
    "rnl-library.json": twoUnitManifest,
    "tb/main.sp": top,
    "b/cell.sp": boundCell,
    "c/cell.sp": wrongCell,
  });

  await startPage(page);
  await openLibraryFolder(page, dir, /X2 b 0 cell/);

  // Visit sibling unit c (99k) via the Library panel and return to tb without visiting bound unit b (2k):
  // lib/c/cell.sp enters pool while lib/b/cell.sp does not, so plain reopen would redirect X2 to lib/c/cell.sp.
  await page.locator("#tab-files").click();
  const card = page.locator('[data-group="manifests"] .lib-manifest').first();
  const openC = card.locator('[data-unit="c"] .lib-unit-open');
  if (!(await openC.isVisible())) await card.locator(".lib-unit-toggle").click();
  await openC.click();
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? "")).toContain("RB a b 99k");
  await idle(page);

  await card.locator('[data-unit="tb"] .lib-unit-open').click();
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? "")).toBe(top);
  await idle(page);

  let downloads = 0;
  page.on("download", () => downloads++);
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('[data-id="save-project"]').click();
  await page.locator("dialog[open] .project-files").waitFor();

  await expect(choice(page, "lib/c/cell.sp")).toBeChecked();
  await expect(choice(page, "lib/c/cell.sp")).toBeEnabled();
  await expect(choice(page, "lib/b/cell.sp")).toBeDisabled();
  await button(page, "Download").click();

  const alert = page.locator("dialog[open] .project-conflict[role='alert']");
  await expect(alert).toBeVisible();
  await expect(alert).toContainText(/\blib\/c\/cell\.sp\b[\s\S]*\blib\/b\/cell\.sp\b/);
  expect(downloads).toBe(0);
  await expect(choice(page, "lib/c/cell.sp")).toBeChecked();

  await button(page, "Cancel").click();
  await dialogGone(page);
  expect(downloads).toBe(0);
});
