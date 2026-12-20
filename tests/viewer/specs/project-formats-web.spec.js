import { execFileSync } from "node:child_process";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const side = "main.sp.comment.rnl";
const upload = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const review = upload(side, '* Review\n.include "main.sp"\n');
const main = upload("main.sp", "* Title\nR1 a 0 1k\n.end\n");
const third = upload("third.sp", "* Third\nR3 b 0 3k\n.end\n");
const row = page => page.locator('.pool-row[data-path$="/' + side + '"]');
const command = (page, id) => page.evaluate(id => window.viewer.command(id), id);
const formats = page => page.evaluate(() => window.viewer.doc.files.map(f => f.format));

async function ready(page, name) {
  await page.waitForFunction(name => window.viewer?.doc?.files[0]?.name === name &&
    !document.body.classList.contains("busy"), name);
  await expect.poll(() => page.evaluate(async () =>
    !(await import("./open.js")).isLoading() && !(await import("./pool.js")).isLibraryChanging())).toBe(true);
}

async function choose(page, value) {
  await expect(page.locator(".pool-row .format-chip:disabled")).toHaveCount(0);
  await page.evaluate(() => { window.previous = window.viewer.doc; });
  await row(page).locator(".format-chip").click();
  await page.locator('.format-item[data-format="' + value + '"]').click();
  await page.waitForFunction(() => window.viewer.doc !== window.previous && !document.body.classList.contains("busy"));
}

async function openRow(page) {
  if (!await row(page).isVisible()) await command(page, "panel-files");
  await row(page).locator(".pool-open").click();
  await ready(page, side);
}

async function download(page, path, expected) {
  await page.evaluate(() => {
    Object.defineProperty(window, "showSaveFilePicker", { value: undefined, configurable: true });
    window.viewer.command("save-project");
  });
  const pending = page.waitForEvent("download");
  await page.getByRole("dialog").getByRole("button", { name: "Download", exact: true }).click();
  await (await pending).saveAs(path);
  const files = JSON.parse(execFileSync("python", ["-c",
    "import json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(json.dumps({p:z.read(p).decode() for p in z.namelist()}))",
    path], { encoding: "utf8" }));
  const manifest = JSON.parse(files["rnl-project.json"]);
  const member = Object.keys(files).find(name => name.split("/").pop() === side);
  expect(files[member]).toBe(review.buffer.toString());
  expect(manifest.formats ?? {}).toEqual(expected ? { [member]: expected } : {});
}

async function reopen(page, path, entry) {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  const pick = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await pick).setFiles(path);
  await ready(page, entry);
}

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  await page.locator("#include-input").setInputFiles(review);
  await expect(row(page)).toBeVisible();
  await page.locator("#file-input").setInputFiles(main);
  await ready(page, main.name);
  await expect(page.locator("#comment-bar button")).toBeVisible();
  await command(page, "panel-files");
  await choose(page, "spectre");
  await openRow(page);
  expect(await formats(page)).toEqual(["spectre", "spice"]);
  await page.locator("#comment-bar button").click();
  await ready(page, main.name);
});

test("an explicit review format survives two project downloads and can return to Automatic", async ({ page }, info) => {
  for (const name of ["first.zip", "second.zip"]) {
    const path = info.outputPath(name);
    await download(page, path, "spectre");
    await reopen(page, path, main.name);
    await page.locator("#comment-bar button").click();
    await ready(page, side);
    expect(await formats(page)).toEqual(["spectre", "spice"]);
    await expect(row(page).locator(".format-chip")).toHaveClass(/chosen/);
    await page.locator("#comment-bar button").click();
    await ready(page, main.name);
  }
  await openRow(page);
  await choose(page, "");
  expect(await formats(page)).toEqual(["spice", "spice"]);
  await download(page, info.outputPath("automatic.zip"), null);
});

for (const popup of [false, true]) {
  test("a third entry exports the extra review's own format" + (popup ? " in a new window" : ""), async ({ page }, info) => {
    await page.locator("#file-input").setInputFiles(third);
    await ready(page, third.name);
    if (popup) {
      const opened = page.waitForEvent("popup");
      await command(page, "new-window");
      page = await opened;
      await ready(page, third.name);
    }
    const path = info.outputPath("extra.zip");
    await download(page, path, "spectre");
    await reopen(page, path, third.name);
    await openRow(page);
    expect(await formats(page)).toEqual(["spectre", "spice"]);
    expect(await page.evaluate(() => window.viewer.doc.files[1].text)).toContain("1k");
  });
}

test("a frozen choice stays with its reader when Include replaces a namesake", async ({ page }, info) => {
  const first = await page.evaluate(async () => {
    const { projectSnapshot } = await import("./pool.js");
    const { items, chosenFormat } = projectSnapshot();
    const item = items.find(item => item.path === "/main.sp.comment.rnl");
    window.frozen = () => chosenFormat(item.path, null, item.source);
    return window.frozen();
  });
  expect(first).toBe("spectre");
  await page.evaluate(() => { window.previous = window.viewer.doc; });
  await page.locator("#include-input").setInputFiles(review);
  await page.waitForFunction(() => window.viewer.doc !== window.previous);
  await ready(page, main.name);
  await expect(row(page).locator(".format-chip")).not.toHaveClass(/chosen/);
  expect(await page.evaluate(() => window.frozen())).toBe("spectre");
  await openRow(page);
  expect(await formats(page)).toEqual(["spice", "spice"]);
  await download(page, info.outputPath("replacement.zip"), null);
});

test("the same path in two collections has separate local and pool formats", async ({ page }) => {
  const actual = await page.evaluate(async () => {
    const { chooseFormat, fileFormats, snapshotFormats } = await import("./formats.js");
    const path = "/other.inc";
    const local = { path: "/top.sp", files: new Map([[path, () => "local"]]) };
    const pool = { path, files: new Map([[path, () => "pool"]]) };
    await chooseFormat(path, "spice", { source: local });
    await chooseFormat(path, "spectre", { source: pool });
    const choice = snapshotFormats(local, [{ source: pool }]);
    const build = fileFormats(local, new Map([[path, pool]]), path => "/<pool>" + path);
    return [build[path], build["/<pool>" + path], choice(path, null, local), choice(path, null, pool)];
  });
  expect(actual).toEqual(["spice", "spectre", "spice", "spectre"]);
});
