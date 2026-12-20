import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
const clip = "* Synthetic note\nR9 a 0 87k\n.end\n";
const real = "* Real upload\nR1 a 0 1k\n.end\n";

test.beforeEach(async ({ context, page }) => {
  await context.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await context.addInitScript((text) => {
    Object.defineProperty(navigator, "clipboard", { value: { readText: async () => text } });
    Object.defineProperty(window, "showSaveFilePicker", { value: undefined });
  }, clip);
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
});

async function idle(page) {
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
  await expect.poll(() => page.evaluate(async () => !(await import("./pool.js")).isLibraryChanging()
    && !(await import("./open.js")).isLoading())).toBe(true);
}

async function open(page, name, text) {
  await page.locator("#file-input").setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
  await page.waitForFunction(name => window.viewer.doc?.name === name, name);
  await idle(page);
}

async function duplicate(page) {
  const opened = page.waitForEvent("popup");
  await page.evaluate(() => { window.viewer.command("new-window"); });
  const next = await opened;
  await idle(next);
  return next;
}

async function archive(page, name, omit = false) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".project-files")).toBeVisible();
  if (omit) await dialog.locator(".clipboard input").uncheck();
  const pending = page.waitForEvent("download", { timeout: 7000 });
  await dialog.locator("button.default").click();
  const saved = test.info().outputPath(name + ".zip");
  await (await pending).saveAs(saved);
  await dialogGone(page);
  const data = execFileSync("python", ["-c", [
    "import sys,json,hashlib,zipfile",
    "z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None",
    "m=json.loads(z.read('rnl-project.json')); files={}",
    "for f in m['files']:",
    " raw=z.read(f.get('member',f['path']))",
    " assert len(raw)==f['size'] and hashlib.sha256(raw).hexdigest()==f['sha256']",
    " files[f['path']]=raw.decode('utf-8')",
    "print(json.dumps([m,files]))",
  ].join("\n"), saved], { encoding: "utf8" });
  const [manifest, files] = JSON.parse(data);
  return { manifest, files, saved };
}

async function reopen(page, saved) {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  const picked = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await picked).setFiles(saved);
  await idle(page);
}

for (const original of ["first.sp", "clipboard.sp"]) {
  test("New Window keeps clipboard text in one optional slot beside " + original, async ({ page }) => {
    await open(page, original, real);
    await page.evaluate(() => { window.viewer.command("load-clipboard"); });
    await page.getByRole("button", { name: "Load", exact: true }).click({ timeout: 5000 });
    await page.waitForFunction(() => window.viewer.doc?.files[0].text.includes("87k"));
    await idle(page);
    const child = await duplicate(page);
    try {
      const first = await archive(child, "current");
      expect.soft(first.files[first.manifest.entry]).toBe(clip);
      expect.soft(Object.values(first.files).filter(t => t === clip)).toHaveLength(1);
      expect.soft(first.files[original]).toBe(real);
      await open(child, "other.sp", "* Other\nR1 a 0 99k\n.end\n");
      const cut = await archive(child, "without-clipboard", true);
      expect(Object.values(cut.files)).not.toContain(clip);
      expect(cut.files[original]).toBe(real);
      const next = await archive(child, "all");
      expect(Object.values(next.files).filter(t => t === clip)).toHaveLength(1);
      expect(next.files[original]).toBe(real);
      await reopen(child, next.saved);
      expect(await child.evaluate(() => window.viewer.doc.files[0].text)).toContain("99k");
    } finally { await child.close(); }
  });
}

for (const automatic of [false, true]) {
  test("New Window preserves a folder pool dependency on reopen: " + (automatic ? "automatic" : "explicit"), async ({ page }) => {
    const dir = test.info().outputPath("pkg");
    fs.mkdirSync(dir, { recursive: true });
    fs.writeFileSync(path.join(dir, "shared.inc"), "\ufeff* part\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
    const picked = page.locator("#folder-input").setInputFiles(dir).catch(() => {});
    await expect(page.locator('.pool-row[data-path="/pkg/shared.inc"]')).toHaveCount(1);
    await Promise.race([picked, new Promise(resolve => setTimeout(resolve, 3000))]);
    await open(page, "main.sp", "* top\n" + (automatic ? "" : '.include "shared.inc"\n') + "X1 a 0 leaf\n.end\n");
    const child = await duplicate(page);
    try {
      const result = await archive(child, "pool");
      expect(result.files["pkg/shared.inc"]).toBe("\ufeff* part\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n");
      expect.soft(result.manifest.pool).toContain("pkg/shared.inc");
      expect.soft(await child.evaluate(async () => [...(await import("./open.js")).currentSource().files.keys()])).toEqual(["/main.sp"]);
      await reopen(child, result.saved);
      expect(await child.evaluate(() => window.viewer.doc.files.some(f => f.text.includes("13k")))).toBe(true);
      await child.evaluate(async () => {
        (await import("./selection.js")).select(window.viewer.doc.objects.findIndex(o => o.name === "X1"));
        window.viewer.command("descend");
      });
      await expect(child.locator("#level-name")).toHaveText("leaf");
    } finally { await child.close(); }
  });
}

test("the draft keeps the pool reader that supplied its outline even after the pool changes", async ({ page }) => {
  await open(page, "main.sp", real);
  const result = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { currentSource } = await import("./open.js");
    const path = "/library/block/shared.inc";
    const item = (id, value) => {
      const read = () => new File(["* Model\n.subckt leaf a b\nR2 a b " + value + "\n.ends\n"], "shared.inc");
      const source = { path, files: new Map([[path, read]]), unit: { id, library: { root: "/library", name: "rnl.lib.json" } } };
      return { path, read, source, name: "shared.inc" };
    };
    const a = item("a", "13k"), b = item("b", "99k");
    await shell.setPool([a]);
    const reader = await shell.reader(currentSource(), { "main.sp": '* Draft\n.include "shared.inc"\nX1 a 0 leaf\n.end\n' }, { background: true });
    const outline = await reader.outline();
    const doc = { ...outline, files: outline.files.map(f => ({ ...f })), outline };
    await shell.setPool([b]);
    await reader.texts(doc);
    reader.finish(null, false);
    return {
      text: doc.files.find(f => f.path.endsWith("shared.inc"))?.text,
      document: shell.poolSourceFor(doc, path) === a.source,
      outline: shell.poolSourceFor({ outline }, path) === a.source,
      unknown: shell.poolSourceFor({}, path),
    };
  });
  expect(result).toEqual({ text: expect.stringContaining("13k"), document: true, outline: true, unknown: null });
});

test("JSON and binary handoffs retain empty, Unicode, BOM and Latin-1 pool files", async ({ page }) => {
  const bytes = [[], [...Buffer.from("电路")], [...Buffer.from("\ufeffA\r\n")], [0x80, 0xff, 10]];
  for (const binary of [false, true]) {
    expect(await page.evaluate(async ({ bytes, binary }) => {
      const { packWindowSession, unpackWindowSession } = await import("./shells/web.js");
      const pool = bytes.map((data, i) => {
        const path = "/" + i + ".inc";
        const read = () => new File([new Uint8Array(data)], path);
        return { path, name: path.slice(1), read, source: { path, files: new Map([[path, read]]) } };
      });
      const packed = await packWindowSession({ entry: null, path: [], pool }, null, { binary });
      const session = unpackWindowSession(binary ? structuredClone(packed) : JSON.parse(JSON.stringify(packed)));
      return Promise.all(session.pool.map(async row => [...new Uint8Array(await (await row.read()).arrayBuffer())]));
    }, { bytes, binary })).toEqual(bytes);
  }
});
