// Project dependencies must follow the text that goes into the ZIP, even before Apply.
import { test, expect, dialogGone } from "../viewer.js";
import { execFileSync } from "node:child_process";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");
const plain = "* entry\nR1 a 0 1k\n.end\n";
const leaf = "\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n";
const call = '* entry\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';
const auto = "* entry\nX1 a 0 leaf\n.end\n";
const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const editor = page => page.locator("#source textarea:visible");
const choice = (page, name) => page.locator(".project-file").filter({ has: page.getByText(name, { exact: true }) }).locator("input");
const ready = page => page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));

async function start(page, pool, entry = plain) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.addInitScript(text => {
    Object.defineProperty(window, "showSaveFilePicker", { value: undefined });
    Object.defineProperty(navigator, "clipboard", { value: { readText: async () => text } });
  }, plain);
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#include-input").setInputFiles([...pool, file("spare.inc", "* unrelated\n")]);
  await expect(page.getByRole("button", { name: "Open spare.inc", exact: true })).toBeVisible();
  if (entry === null) {
    await page.evaluate(() => { window.viewer.command("load-clipboard"); });
    await page.getByRole("button", { name: "Load", exact: true }).click();
  } else await page.locator("#file-input").setInputFiles(Array.isArray(entry) ? entry : file("main.sp", entry));
  await ready(page);
}

async function edit(page, text) {
  await page.locator("#tab-netlist").click();
  await page.keyboard.press("Control+q");
  await editor(page).fill(text);
}

async function review(page) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  await expect(page.locator(".project-files")).toBeVisible();
  await expect(choice(page, "spare.inc")).toBeEnabled();
}

async function save(page, cut = true) {
  if (cut) await page.locator(".extra input:checked").first().uncheck();
  const [download] = await Promise.all([
    page.waitForEvent("download"), page.getByRole("button", { name: "Download", exact: true }).click(),
  ]);
  await dialogGone(page);
  const zip = test.info().outputPath(cut ? "selected.zip" : "all.zip");
  await download.saveAs(zip);
  const files = JSON.parse(execFileSync("python", ["-c", `
import sys, zipfile, hashlib, json
with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    m = json.loads(z.read("rnl-project.json"))
    files = {}
    for f in m["files"]:
        data = z.read(f.get("member", f["path"]))
        assert hashlib.sha256(data).hexdigest() == f["sha256"]
        files[f["path"]] = data.decode("utf8")
    print(json.dumps({"manifest": m, "files": files}))
`, zip], { encoding: "utf8" }));
  expect(Object.hasOwn(files.files, "spare.inc")).toBe(!cut);
  return { zip, ...files };
}

async function reopen(page, zip) {
  const next = await page.context().newPage();
  try {
    await next.goto(process.env.RNL_WEB_URL + "/index.html");
    const chooser = next.waitForEvent("filechooser");
    await next.getByRole("menuitem", { name: "File", exact: true }).click();
    await next.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await next.locator('[data-id="open-project"]').click();
    await (await chooser).setFiles(zip);
    await ready(next);
    await next.evaluate(async () => {
      const index = window.viewer.doc.objects.findIndex(o => o.name === "X1");
      if (index < 0) throw new Error("Missing X1");
      await (await import("./subcircuits.js")).descend(index);
    });
    await expect(next.locator("#level-name")).toHaveText("leaf");
    expect(await next.evaluate(() => window.viewer.doc.files.some(f => f.text.includes("13k")))).toBe(true);
  } finally { await next.close(); }
}

for (const [label, draft] of [["explicit", call], ["automatic", auto]]) {
  test(`draft ZIP keeps an ${label} pool dependency after removing extras`, async ({ page }) => {
    await start(page, [file("shared.inc", leaf)]);
    await edit(page, draft);
    const before = await page.evaluate(() => window.viewer.edits);
    for (const cut of [false, true]) {
      await review(page);
      await expect(choice(page, "shared.inc")).toBeDisabled();
      const { zip, manifest, files } = await save(page, cut);
      expect(files["main.sp"]).toBe(draft);
      expect(files["shared.inc"]).toBe(leaf);
      expect(manifest.pool).toContain("shared.inc");
      await reopen(page, zip);
      await expect(editor(page)).toHaveValue(draft);
      expect(await page.evaluate(() => window.viewer.edits)).toEqual(before);
      expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(plain);
    }
  });
}

test("draft ZIP replaces a nested dependency without applying the child", async ({ page }) => {
  await start(page, [file("branch.inc", '* branch\n.include "old.inc"\n'), file("old.inc", "* old\n"),
    file("more.inc", '* another\n.include "shared.inc"\n'), file("shared.inc", leaf)],
    '* top\n.include "branch.inc"\n.end\n');
  const draft = '* branch\n.include "more.inc"\nX1 a 0 leaf\n';
  await page.evaluate(async text => {
    const f = window.viewer.doc.files.find(f => f.path.endsWith("branch.inc"));
    (await import("./edits.js")).setText(f.path, text);
  }, draft);
  await review(page);
  for (const name of ["branch.inc", "more.inc", "shared.inc"]) await expect(choice(page, name)).toBeDisabled();
  await expect(choice(page, "old.inc")).toBeEnabled();
  const { zip, files } = await save(page);
  expect(files["branch.inc"]).toBe(draft);
  expect(files["old.inc"]).toBeUndefined();
  await reopen(page, zip);
});

test("draft ZIP releases a removed dependency and respects Auto Include off", async ({ page }) => {
  await start(page, [file("shared.inc", leaf)], call);
  await page.evaluate(async () => { await (await import("./pool.js")).toggleAutoInclude(false); });
  await edit(page, auto);
  await review(page);
  await expect(choice(page, "shared.inc")).toBeEnabled();
  const { manifest, files } = await save(page);
  expect(manifest.settings.autoInclude).toBe(false);
  expect(files["shared.inc"]).toBeUndefined();
  await expect(editor(page)).toHaveValue(auto);
});

test("draft ZIP keeps a clipboard entry and its new dependency", async ({ page }) => {
  await start(page, [file("shared.inc", leaf)], null);
  await edit(page, call);
  await review(page);
  await expect(choice(page, "temporary/clipboard.sp")).toBeDisabled();
  await expect(choice(page, "shared.inc")).toBeDisabled();
  const { zip, manifest, files } = await save(page);
  expect(files[manifest.entry]).toBe(call);
  await reopen(page, zip);
});

test("draft ZIP follows the selected workspace when a pool file has the same name", async ({ page }) => {
  await start(page, [file("shared.inc", leaf.replace("13k", "99k"))],
    [file("main.sp", plain), file("shared.inc", leaf)]);
  await edit(page, call);
  await review(page);
  await expect(choice(page, "shared.inc")).toBeDisabled();
  const { zip, files } = await save(page);
  expect(files["shared.inc"]).toBe(leaf);
  await reopen(page, zip);
});

test("draft ZIP refuses a missing include without applying or discarding text", async ({ page }) => {
  await start(page, []);
  await edit(page, call);
  const edits = await page.evaluate(() => window.viewer.edits);
  let downloads = 0;
  page.on("download", () => downloads++);
  await page.evaluate(() => { window.viewer.command("save-project"); });
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("The project dependencies could not be verified.");
  await dialog.getByRole("button", { name: "Close" }).click();
  await dialogGone(page);
  expect(downloads).toBe(0);
  await expect(editor(page)).toHaveValue(call);
  expect(await page.evaluate(() => window.viewer.edits)).toEqual(edits);
});

test("draft ZIP freezes the text used for discovery before later typing", async ({ page }) => {
  await start(page, [file("shared.inc", leaf)]);
  await edit(page, call);
  await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const original = shell.reader;
    shell.reader = async (...args) => {
      const reader = await original.apply(shell, args);
      if (args[2]?.background) {
        shell.reader = original;
        await new Promise(resolve => { window.continueProject = resolve; });
      }
      return reader;
    };
    window.viewer.command("save-project");
  });
  await page.waitForFunction(() => !!window.continueProject);
  const later = plain.replace("1k", "7k");
  await editor(page).fill(later);
  await page.evaluate(() => window.continueProject());
  await expect(choice(page, "shared.inc")).toBeDisabled();
  const { files } = await save(page);
  expect(files["main.sp"]).toBe(call);
  expect(files["shared.inc"]).toBe(leaf);
  await expect(editor(page)).toHaveValue(later);
});
