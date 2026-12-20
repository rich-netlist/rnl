import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const upload = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const main = upload("main.sp", "* A\nR1 a 0 1k\n.end\n");
const third = upload("third.sp", "* Third\nR3 c 0 3k\n.end\n");
const review = name => upload(name, '* A review\n.include "main.sp"\n* @RNL(type="comment", id="memo", text="A only") {}\n');
const decoy = label => upload("main.sp." + label, "* Other\nR2 b 0 99k\n.end\n");

async function ready(page, name) {
  await page.waitForFunction(name => window.viewer?.doc?.files[0]?.name === name && !document.body.classList.contains("busy"), name);
}

async function open(page, file) {
  await page.locator("#file-input").setInputFiles(file);
  await ready(page, file.name);
}

async function download(page, path, entry, side, other, exclude) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  const checked = name => page.locator(".project-file").filter({
    has: page.getByText(name, { exact: true }),
  }).locator("input");
  for (const name of [main.name, side, other]) await expect(checked(name)).toBeChecked();
  await expect(checked(other)).toBeEnabled();
  if (exclude) {
    await checked(other).uncheck();
    await expect(checked(side)).toBeChecked();
    if (entry === third.name) {
      await checked(main.name).uncheck();
      await expect(checked(side)).not.toBeChecked();
      await checked(side).check();
      await expect(checked(main.name)).toBeChecked();
      await expect(checked(other)).not.toBeChecked();
    }
  }
  const pending = page.waitForEvent("download");
  await page.getByRole("dialog").getByRole("button", { name: "Download", exact: true }).click();
  await (await pending).saveAs(path);
  const files = JSON.parse(execFileSync("python", ["-c",
    "import json,sys,zipfile; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(json.dumps({p:z.read(p).decode() for p in z.namelist()}))",
    path], { encoding: "utf8" }));
  expect(JSON.parse(files["rnl-project.json"]).entry).toBe(entry);
  expect(files[side]).toBe(review(side).buffer.toString());
  expect(files[main.name]).toBe(main.buffer.toString());
  expect(files[other]).toBe(exclude ? undefined : decoy(other.split(".").pop()).buffer.toString());
}

async function reopenAndPost(page, path, entry, side) {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  const pick = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await pick).setFiles(path);
  await ready(page, entry);
  if (entry === third.name) {
    await page.locator('.pool-row[data-path$="/main.sp"] .pool-open').click();
    await ready(page, main.name);
  }
  if (entry !== side) {
    await page.locator("#comment-bar button").click();
    await ready(page, side);
  }
  expect(await page.evaluate(() => window.viewer.doc.files[1].text)).toContain("1k");
  await page.evaluate(() => { window.viewer.command("panel-hide"); window.viewer.command("comment-selection"); });
  const box = page.locator("#comment-float .composer textarea").last();
  await box.fill("Another on A");
  await box.press("Control+Enter");
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text)).toContain("Another on A");
  const pending = page.waitForEvent("download");
  await page.keyboard.press("Control+s");
  const saved = await pending;
  expect(saved.suggestedFilename()).toBe(side);
  const text = fs.readFileSync(await saved.path(), "utf8");
  expect(text).toContain("A only");
  expect(text).toContain("Another on A");
}

for (const start of ["review", "netlist", "third"]) {
  test("a label matching another file extension keeps only its real dependency from " + start, async ({ page }, info) => {
    await page.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined, configurable: true }));
    await page.goto(process.env.RNL_WEB_URL + "/index.html");
    await expect(page.locator("#menubar")).toBeVisible();
    const other = decoy(start === "third" ? "analog" : "scs");
    const side = other.name + ".comment.rnl";
    await page.locator("#include-input").setInputFiles(review(side));
    await expect(page.locator('.pool-row[data-path="/' + side + '"]')).toHaveCount(1);
    if (start !== "third") await open(page, other);
    await open(page, main);
    await page.locator("#comment-bar button").click();
    await ready(page, side);
    if (start !== "review") {
      await page.locator("#comment-bar button").click();
      await ready(page, main.name);
    }
    if (start === "third") {
      await open(page, other);
      await open(page, third);
    }
    const entry = start === "review" ? side : start === "netlist" ? main.name : third.name;
    await download(page, info.outputPath("all.zip"), entry, side, other.name, false);
    const cut = info.outputPath("cut.zip");
    await download(page, cut, entry, side, other.name, true);
    await reopenAndPost(page, cut, entry, side);
  });
}

for (const order of ["other first", "subject first", "subject later"]) {
  test("Include resolves the label by content with the " + order, async ({ page }, info) => {
    await page.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined, configurable: true }));
    await page.goto(process.env.RNL_WEB_URL + "/index.html");
    await expect(page.locator("#menubar")).toBeVisible();
    const other = decoy("scs");
    const side = other.name + ".comment.rnl";
    const batch = order === "subject later" ? [other] : order === "other first" ? [other, main] : [main, other];
    await page.locator("#include-input").setInputFiles([...batch, review(side)]);
    await expect(page.locator('.pool-row[data-path="/' + side + '"]')).toHaveCount(1);
    if (order === "subject later") {
      await open(page, main);
      await expect(page.locator("#comment-bar")).toContainText(side);
    }
    await open(page, third);
    const path = info.outputPath("include.zip");
    await download(page, path, third.name, side, other.name, true);
    await reopenAndPost(page, path, third.name, side);
  });
}
