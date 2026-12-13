import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const side = "main.sp.comment.rnl";
const file = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const main = file("main.sp", "* Title\nR1 a 0 1k\n.end\n");
const review = label => file(side, '* ' + label + '\n.include "main.sp"\n* @RNL(type="comment", id="memo", text="' + label + '") {}\n');
const row = page => page.locator('.pool-row[data-path="/main.sp.comment.rnl"]');
const command = (page, id) => page.evaluate(id => window.viewer.command(id), id);
const idle = page => page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains("busy"));
const formats = page => page.evaluate(() => window.viewer.doc.files.map(f => f.format));

test.beforeEach(async ({ page }) => {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
});

async function change(page, action) {
  await page.evaluate(() => { window.previous = window.viewer.doc; });
  await action();
  await page.waitForFunction(() => window.viewer.doc && window.viewer.doc !== window.previous && !document.body.classList.contains("busy"));
}

async function borrow(page) {
  await page.locator("#include-input").setInputFiles(review("First"));
  await expect(row(page)).toBeVisible();
  await change(page, () => page.locator("#file-input").setInputFiles(main));
  await expect(page.locator("#comment-bar button")).toBeVisible();
}

async function choose(page, format) {
  if (!await row(page).isVisible()) await command(page, "panel-files");
  await change(page, async () => {
    await row(page).locator(".format-chip").click();
    await page.locator('.format-item[data-format="' + format + '"]').click();
  });
}

async function fromFiles(page) {
  await command(page, "panel-files");
  await change(page, () => row(page).locator(".pool-open").click());
}

async function roundTrip(page) {
  const bar = page.locator("#comment-bar");
  await change(page, () => bar.getByRole("button", { name: "Open main.sp" }).click());
  expect(await formats(page)).toEqual(["spice"]);
  await change(page, () => bar.getByRole("button", { name: "Open Comment File" }).click());
}

for (const when of ["before", "after"]) {
  test("format chosen " + when + " opening a borrowed sidecar applies from Files and the comment bar", async ({ page }) => {
    await borrow(page);
    if (when === "after") await fromFiles(page);
    await choose(page, "spectre");
    await expect(row(page).locator(".format-chip")).toHaveAttribute("data-format", "spectre");
    if (when === "before") await fromFiles(page);
    expect(await formats(page)).toEqual(["spectre", "spice"]);
    await roundTrip(page);
    expect(await formats(page)).toEqual(["spectre", "spice"]);
    await choose(page, "");
    expect(await formats(page)).toEqual(["spice", "spice"]);
    await roundTrip(page);
    expect(await formats(page)).toEqual(["spice", "spice"]);
  });
}

test("a choice made before borrowing is shared, then expires with that reader", async ({ page }) => {
  await page.locator("#include-input").setInputFiles(review("First"));
  await row(page).locator(".format-chip").click();
  await page.locator(".format-item[data-format=spectre]").click();
  await expect(row(page).locator(".format-chip")).toHaveClass(/chosen/);
  await change(page, () => page.locator("#file-input").setInputFiles(main));
  await expect(page.locator("#comment-bar button")).toBeVisible();
  await fromFiles(page);
  expect(await formats(page)).toEqual(["spectre", "spice"]);
  await choose(page, "spice");
  expect(await formats(page)).toEqual(["spice", "spice"]);
  await choose(page, "spectre");
  await change(page, () => page.locator("#comment-bar button").click());
  await command(page, "panel-files");
  await change(page, () => row(page).getByRole("button", { name: "Exclude " + side }).click());
  await expect(page.locator("#comment-bar button")).toHaveCount(0);
  await change(page, () => page.locator("#include-input").setInputFiles(review("Second")));
  await expect(page.locator("#comment-bar button")).toBeVisible();
  await fromFiles(page);
  expect(await formats(page)).toEqual(["spice", "spice"]);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("Second");
  await expect(row(page).locator(".format-chip")).not.toHaveClass(/chosen/);
});

test("a paired Include can change format before and after the owner is visited", async ({ page }) => {
  await page.locator("#include-input").setInputFiles([main, review("Pair")]);
  // Let both automatic format detections render their rows before opening the menu.
  await expect(page.locator(".pool-row .format-chip:enabled")).toHaveCount(2);
  await fromFiles(page);
  await expect(page.locator("#comment-bar button")).toBeVisible();
  await choose(page, "spectre");
  expect(await formats(page)).toEqual(["spectre", "spice"]);
  await roundTrip(page);
  expect(await formats(page)).toEqual(["spectre", "spice"]);
  await choose(page, "spice");
  await fromFiles(page);
  expect(await formats(page)).toEqual(["spice", "spice"]);
});

test("a new window can change the restored loan without changing the original window", async ({ page }) => {
  await borrow(page);
  await choose(page, "spectre");
  const opened = page.waitForEvent("popup");
  await command(page, "new-window");
  const child = await opened;
  await idle(child);
  await fromFiles(child);
  expect(await formats(child)).toEqual(["spectre", "spice"]);
  await roundTrip(child);
  expect(await formats(child)).toEqual(["spectre", "spice"]);
  await choose(child, "spice");
  expect(await formats(child)).toEqual(["spice", "spice"]);
  await roundTrip(child);
  expect(await formats(child)).toEqual(["spice", "spice"]);
  await fromFiles(page);
  expect(await formats(page)).toEqual(["spectre", "spice"]);
});

test("replacing an Include with the same name starts with its own format", async ({ page }) => {
  await borrow(page);
  await choose(page, "spectre");
  await change(page, () => page.locator("#include-input").setInputFiles(review("Replacement")));
  await expect(page.locator("#comment-bar button")).toBeVisible();
  await fromFiles(page);
  expect(await formats(page)).toEqual(["spice", "spice"]);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("Replacement");
});

test("a same-name Include cannot set the format of a sidecar uploaded with its netlist", async ({ page }) => {
  await change(page, () => page.locator("#file-input").setInputFiles([main, review("Own")]));
  await change(page, () => page.locator("#include-input").setInputFiles(review("Other")));
  await choose(page, "spectre");
  await expect(row(page).locator(".format-chip")).toHaveAttribute("data-format", "spectre");
  await change(page, () => page.locator("#comment-bar button").click());
  expect(await formats(page)).toEqual(["spice", "spice"]);
  expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toContain("Own");
  await expect(row(page).locator(".format-chip")).toHaveAttribute("data-format", "spice");
});
