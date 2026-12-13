// Keep a review with its own netlist even when Files lists a newer upload at the same path.
import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const side = "main.sp.comment.rnl";
const input = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const main = (value) => input("main.sp", "* Title\nR1 a 0 " + value + "\n.end\n");
const review = input(side, '* Review\n.include "main.sp"\n');

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
});

async function ready(page, name) {
  await page.waitForFunction((name) => window.viewer?.doc?.files[0]?.name === name && !document.body.classList.contains("busy"), name);
}

async function open(page, value) {
  await page.locator("#file-input").setInputFiles(main(value));
  await ready(page, "main.sp");
}

async function openRow(page) {
  await page.evaluate(() => window.viewer.command("panel-files"));
  await page.locator('.pool-row[data-path="/main.sp.comment.rnl"] .pool-open').click();
  await ready(page, side);
}

async function back(page) {
  await page.locator("#comment-bar").getByRole("button", { name: "Open main.sp" }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].name)).toBe("main.sp");
  await ready(page, "main.sp");
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("R1 a 0 1k");
}

async function post(page, text, first = false) {
  await page.evaluate(() => { window.viewer.command("panel-hide"); window.viewer.command("comment-selection"); });
  const box = page.locator("#comment-float .composer textarea").last();
  await box.fill(text);
  await box.press("Control+Enter");
  if (first) await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text)).toContain(text);
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe(side);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  return fs.readFileSync(await download.path(), "utf8");
}

async function popup(page, name) {
  const pending = page.waitForEvent("popup");
  await page.evaluate(() => window.viewer.command("new-window"));
  const child = await pending;
  await ready(child, name);
  return child;
}

test("New Window keeps the noncurrent sidecar's netlist when Files now lists a different main.sp", async ({ page }) => {
  await open(page, "1k");
  expect(await post(page, "A original", true)).toContain("A original");
  await open(page, "99k");
  const child = await popup(page, "main.sp");
  try {
    expect(await child.evaluate(() => window.viewer.doc.files[0].text)).toContain("99k");
    await openRow(child);
    const circuit = await child.evaluate(() => window.viewer.doc.files[1]?.text);
    expect(circuit).toContain("R1 a 0 1k");
    const saved = await post(child, "second on 1k");
    expect(saved).toContain("A original");
    expect(saved).toContain("second on 1k");
    await back(child);
  } finally { await child.close(); }
});

test("a created sidecar keeps all three downloads through New Window and a round trip", async ({ page }) => {
  await open(page, "1k");
  expect(await post(page, "A-one", true)).toContain("A-one");
  const child = await popup(page, side);
  try {
    const second = await post(child, "A-two");
    expect(second).toContain("A-one");
    expect(second).toContain("A-two");
    await back(child);
    await child.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
    await ready(child, side);
    const third = await post(child, "A-three");
    for (const text of ["A-one", "A-two", "A-three"]) expect(third.split(text)).toHaveLength(2);
  } finally { await child.close(); }
});

for (const pair of [true, false]) {
  test("Open main.sp returns from a Files sidecar included " + (pair ? "with its netlist" : "before its netlist"), async ({ page }) => {
    await page.locator("#include-input").setInputFiles(pair ? [main("1k"), review] : review);
    await expect(page.locator('.pool-row[data-path="/main.sp.comment.rnl"]')).toHaveCount(1);
    if (!pair) {
      await open(page, "1k");
      await expect(page.locator("#comment-bar")).toContainText("has comments");
    }
    await openRow(page);
    await back(page);
  });
}

test("a lone uploaded review cannot silently bind to an unrelated main.sp after New Window", async ({ page }) => {
  await page.locator("#file-input").setInputFiles(review);
  await ready(page, side);
  await open(page, "99k");
  const child = await popup(page, "main.sp");
  try {
    await openRow(child);
    expect(await child.evaluate(() => window.viewer.doc.files.map((f) => f.text))).not.toContainEqual(expect.stringContaining("99k"));
    await expect(child.locator("#comment-bar").getByRole("button", { name: "Open main.sp" })).toHaveCount(0);
    // Selecting both files explicitly supplies the missing netlist.
    await child.locator("#file-input").setInputFiles([main("1k"), review]);
    await ready(child, "main.sp");
    await child.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
    await ready(child, side);
    await back(child);
  } finally { await child.close(); }
});

test("downloading an uploaded review in a new tab keeps its original upload baseline", async ({ page }) => {
  await page.locator("#file-input").setInputFiles([main("1k"), review]);
  await ready(page, "main.sp");
  await page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
  await ready(page, side);
  const child = await popup(page, side);
  try {
    expect(await post(child, "download only")).toContain("download only");
    await back(child);
    await child.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click();
    await ready(child, side);
    expect(await child.evaluate(() => window.viewer.doc.files[0].text)).toBe(review.buffer.toString());
  } finally { await child.close(); }
});

test("a transferred Include review can still be excluded in the child window", async ({ page }) => {
  await page.locator("#include-input").setInputFiles(review);
  await expect(page.locator('.pool-row[data-path="/main.sp.comment.rnl"]')).toHaveCount(1);
  await open(page, "1k");
  await expect(page.locator("#comment-bar")).toContainText("has comments");
  const child = await popup(page, "main.sp");
  try {
    await expect(child.locator("#comment-bar")).toContainText("has comments");
    await openRow(child);
    await back(child);
    await child.evaluate(() => window.viewer.command("panel-files"));
    await child.getByRole("button", { name: "Exclude " + side, exact: true }).click();
    await expect(child.locator("#comment-bar")).toBeHidden();
    await expect.poll(() => child.evaluate(async () => (await import("./comment-files.js")).commentTarget()?.exists)).toBe(false);
  } finally { await child.close(); }
});
