// A relative include can start resolving to a different file when independent
// uploads share one project folder. Check the actual download in a fresh page.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";
import { dialogGone, expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const leaf = "\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n";
const entry = '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';
const plain = "* Title\nR1 a 0 1k\n.end\n";
const other = "* unrelated\nR9 a 0 3k\n.end\n";
const branch = '* branch\n.include "shared.inc"\n';
const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const choice = (page, name) => page.locator(".project-file").filter({ has: page.getByText(name, { exact: true }) }).locator("input");
const button = (page, name) => page.getByRole("dialog").getByRole("button", { name, exact: true });
const editor = page => page.locator("#source textarea:visible");

async function ready(page, text) {
  await expect.poll(() => page.evaluate(async text => window.viewer?.doc?.files[0]?.text === text
    && !(await import("./open.js")).isLoading() && !(await import("./pool.js")).isLibraryChanging(), text)).toBe(true);
}

async function start(page, info, { draft, nested, identical }) {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined }));
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  const folder = info.outputPath("pkg");
  fs.mkdirSync(folder, { recursive: true });
  fs.writeFileSync(path.join(folder, "shared.inc"), leaf);
  await page.locator("#folder-input").setInputFiles(folder);
  await expect(page.locator('.pool-row[data-path="/pkg/shared.inc"]')).toHaveCount(1);

  const input = page.locator("#file-input");
  await input.setInputFiles([file("other.sp", other), file("shared.inc", identical ? leaf : leaf.replace("13k", "97k"))]);
  await ready(page, other);
  const main = nested ? entry.replace("shared.inc", "branch.inc") : entry;
  await input.setInputFiles([file("main.sp", draft ? plain : main), ...(nested ? [file("branch.inc", branch)] : [])]);
  await ready(page, draft ? plain : main);
  if (draft) {
    await page.locator("#tab-netlist").click();
    await page.keyboard.press("Control+q");
    await editor(page).fill(main);
  } else {
    expect(await page.evaluate(() => window.viewer.doc.files.map(f => f.text))).toContain(leaf.slice(1));
  }
  return main;
}

async function review(page, nested) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  const required = ["main.sp", "pkg/shared.inc"];
  if (nested) required.push("branch.inc");
  for (const name of [...required, "other.sp", "shared.inc"]) {
    const input = choice(page, name);
    await expect(input).toBeChecked();
    await expect(input).toBeEnabled({ enabled: !required.includes(name) });
  }
}

async function verifyArchive(page, target, expected) {
  const [download] = await Promise.all([page.waitForEvent("download"), button(page, "Download").click()]);
  await download.saveAs(target);
  await dialogGone(page);
  const { manifest, texts } = JSON.parse(execFileSync("python", ["-c", `
import hashlib, json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    m = json.loads(z.read("rnl-project.json"))
    texts = {}
    for f in m["files"]:
        data = z.read(f.get("member", f["path"]))
        assert len(data) == f["size"] and hashlib.sha256(data).hexdigest() == f["sha256"]
        texts[f["path"]] = data.decode("utf8")
    assert len(texts) == len(m["files"]) == len(z.namelist()) - 1
    print(json.dumps({"manifest": m, "texts": texts}))
`, target], { encoding: "utf8" }));
  expect(manifest.entry).toBe("main.sp");
  expect(manifest.pool).toEqual(["pkg/shared.inc", "other.sp", "main.sp"]);
  expect(texts).toEqual(expected);

  const next = await page.context().newPage();
  try {
    await next.goto(process.env.RNL_WEB_URL + "/index.html");
    const chooser = next.waitForEvent("filechooser");
    await next.getByRole("menuitem", { name: "File", exact: true }).click();
    await next.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await next.locator('[data-id="open-project"]').click();
    await (await chooser).setFiles(target);
    await ready(next, expected["main.sp"]);
    await next.evaluate(async () => {
      const index = window.viewer.doc.objects.findIndex(o => o.kind === "instance" && o.name === "X1");
      if (index < 0) throw new Error("Missing X1");
      await (await import("./subcircuits.js")).descend(index);
    });
    await expect(next.locator("#level-name")).toHaveText("leaf");
    const sources = await next.evaluate(() => window.viewer.doc.files.map(f => f.text));
    expect(sources).toContain(leaf.slice(1));
    expect(sources.join("")).not.toContain("97k");
  } finally { await next.close(); }
}

for (const [scenario, options] of [
  ["shadowFull", {}],
  ["shadowDraft", { draft: true }],
  ["shadowCut", { cut: true }],
  ["shadowDraftCut", { draft: true, cut: true }],
  ["transitive include", { nested: true }],
  ["identical names and contents", { identical: true }],
]) {
  test("project reopens with the selected pool definition: " + scenario, async ({ page }, info) => {
    const main = await start(page, info, options);
    const edits = await page.evaluate(() => window.viewer.edits);
    if (options.draft) expect(edits).toMatchObject({ unsaved: ["main.sp"], unapplied: ["main.sp"] });
    const unchanged = async () => {
      if (options.draft) await expect(editor(page)).toHaveValue(main);
      expect(await page.evaluate(() => window.viewer.edits)).toEqual(edits);
      expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toBe(options.draft ? plain : main);
    };
    let downloads = 0;
    page.on("download", () => downloads++);
    await review(page, options.nested);
    if (!options.cut && !options.identical) {
      const conflict = async () => {
        await button(page, "Download").click();
        const alert = page.getByRole("dialog").getByRole("alert");
        await expect(alert).toBeVisible();
        await expect(alert).toContainText(/\bshared\.inc\b[\s\S]*pkg\/shared\.inc/);
        await expect(choice(page, "shared.inc")).toBeChecked();
        await expect(choice(page, "pkg/shared.inc")).toBeDisabled();
        expect(downloads).toBe(0);
      };
      await conflict();
      await button(page, "Cancel").click();
      await dialogGone(page);
      await unchanged();
      expect(downloads).toBe(0);
      await review(page, options.nested);
      await choice(page, "other.sp").uncheck();
      await conflict();
      await expect(choice(page, "other.sp")).not.toBeChecked();
      await choice(page, "other.sp").check();
    }
    if (!options.identical) await choice(page, "shared.inc").uncheck();
    await expect(choice(page, "other.sp")).toBeChecked();
    expect(downloads).toBe(0);
    const expected = { "main.sp": main, "pkg/shared.inc": leaf, "other.sp": other };
    if (options.nested) expected["branch.inc"] = branch;
    if (options.identical) expected["shared.inc"] = leaf;
    await verifyArchive(page, info.outputPath("project.zip"), expected);
    expect(downloads).toBe(1);
    await unchanged();
  });
}
