// Exercise real uploads and downloads. The same path and even the same comment ID
// can refer to unrelated files in two selections.
import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const side = "main.sp.comment.rnl";
const path = "/" + side;
const upload = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const netlist = value => upload("main.sp", '* Title\nR1 a 0 ' + value + '\n.end\n');
const review = label => upload(side, '* Review\n.include "main.sp"\n* @RNL(type="comment", id="memo", text="' + label + ' only") {}\n');
const command = (page, id) => page.evaluate(id => window.viewer.command(id), id);
const target = page => page.evaluate(async () => (await import("./comment-files.js")).commentTarget());
const row = page => page.locator('.pool-row[data-path="/main.sp.comment.rnl"]');
const present = page => expect.poll(() => target(page)).toMatchObject({ exists: true, path });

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

const open = (page, ...files) => change(page, () => page.locator("#file-input").setInputFiles(files));
const include = (page, file) => change(page, () => page.locator("#include-input").setInputFiles(file));

async function post(page, text) {
  await command(page, "panel-hide");
  await command(page, "comment-selection");
  const card = page.locator("#comment-float");
  const words = card.locator(".composer textarea");
  await words.fill(text);
  await words.press("Control+Enter");
  const chooser = page.getByRole("dialog", { name: "Where New Comments Go" });
  await chooser.getByRole("button", { name: "Choose" }).click();
  await expect(card.locator(".comment-text").filter({ hasText: text })).toBeVisible();
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe(side);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  return fs.readFileSync(await download.path(), "utf8");
}

for (const order of ["early", "late", "replace"]) {
  test("a new Include supersedes the borrowed comment reader: " + order, async ({ page }) => {
    if (order === "early") {
      await page.locator("#include-input").setInputFiles(review("OLD"));
      await expect(row(page)).toBeVisible();
      await open(page, netlist("1k"));
    } else {
      await open(page, netlist("1k"));
      await include(page, review("OLD"));
    }
    await present(page);
    if (order !== "replace") {
      await command(page, "panel-files");
      await change(page, () => row(page).getByRole("button", { name: "Exclude " + side }).click());
      await expect(row(page)).toHaveCount(0);
      await expect.poll(() => target(page)).toMatchObject({ exists: false, path });
    }
    await include(page, review("SECOND"));
    await present(page);
    const result = await post(page, "For SECOND only");
    expect(result).toContain('text="SECOND only"');
    expect(result).toContain('text="For SECOND only"');
    expect(result).not.toContain("OLD only");
  });
}

test("changing the format of A's Files row cannot set the format for B's future sidecar", async ({ page }) => {
  await open(page, netlist("1k"));
  await post(page, "A-only");
  await open(page, netlist("99k"));
  await expect.poll(() => target(page)).toMatchObject({ exists: false, path });
  await command(page, "panel-files");
  await row(page).locator(".format-chip").click();
  await change(page, () => page.locator(".format-item[data-format=spectre]").click());
  await expect(row(page).locator(".format-chip")).toHaveAttribute("data-format", "spectre");
  const result = await post(page, "B-only");
  expect(result).toContain("B-only");
  expect(result).not.toContain("A-only");
  expect(await page.evaluate(() => window.viewer.doc.files.map(f => f.format))).toEqual(["spice", "spice"]);
});

test("a paired Include has an owner before the first open and loses it when excluded", async ({ page }) => {
  await page.locator("#include-input").setInputFiles([netlist("1k"), review("PAIR")]);
  await expect(row(page)).toBeVisible();
  const owner = () => page.evaluate(async () => {
    const { commentOwner } = await import("./shells/web.js");
    window.includedRow ??= (await import("./pool.js")).poolSnapshot().find(i => i.path === "/main.sp.comment.rnl").source;
    return commentOwner(window.includedRow)?.path ?? null;
  });
  expect(await owner()).toBe("/main.sp");
  await row(page).getByRole("button", { name: "Exclude " + side }).click();
  await expect(row(page)).toHaveCount(0);
  await expect.poll(owner).toBeNull();
});

test("excluding a borrowed sidecar closes it when open and detaches it from the netlist", async ({ page }) => {
  await open(page, netlist("1k"));
  await include(page, review("OLD"));
  await present(page);
  await change(page, () => page.locator("#comment-bar").getByRole("button", { name: "Open Comment File" }).click());
  await command(page, "panel-files");
  await row(page).getByRole("button", { name: "Exclude " + side }).click();
  await expect.poll(() => page.evaluate(() => window.viewer.doc)).toBeNull();
  await expect(row(page)).toHaveCount(0);
  await expect(page.locator("#empty")).toBeVisible();
  await expect(page.locator("#comment-bar")).toBeHidden();
  await change(page, () => page.locator('.pool-row[data-path="/main.sp"] .pool-open').click());
  await expect.poll(() => target(page)).toMatchObject({ exists: false, path });
});

test("an overlapping Include cannot evict the original selection's own sidecar", async ({ page }) => {
  await open(page, netlist("1k"), review("OWN"));
  await include(page, review("OTHER"));
  await present(page);
  await command(page, "panel-files");
  await change(page, () => row(page).getByRole("button", { name: "Exclude " + side }).click());
  await present(page);
  const saved = await post(page, "For OWN");
  expect(saved).toContain('text="OWN only"');
  expect(saved).not.toContain("OTHER only");
});

test("a restored Include retires both the borrowed reader and its transferred snapshot", async ({ page }) => {
  await open(page, netlist("1k"));
  await include(page, review("OLD"));
  await present(page);
  const restored = await page.evaluate(async path => {
    const { currentSource } = await import("./open.js");
    const { commentOwner, restoreCommentOwner } = await import("./shells/web.js");
    const owner = currentSource();
    const item = (await import("./pool.js")).poolSnapshot().find(i => i.path === path);
    owner.snapshot = { [path]: await owner.read(path) };
    const transfer = { ...item, read: () => new File([owner.snapshot[path]], item.name) };
    restoreCommentOwner(transfer, owner);
    return commentOwner(transfer.source) === owner && transfer.read === owner.files.get(path);
  }, path);
  expect(restored).toBe(true);
  await command(page, "panel-files");
  await change(page, () => row(page).getByRole("button", { name: "Exclude " + side }).click());
  await expect.poll(() => target(page)).toMatchObject({ exists: false, path });
  await include(page, review("SECOND"));
  await present(page);
  const result = await post(page, "New note");
  expect(result).toContain('text="SECOND only"');
  expect(result).not.toContain("OLD only");
});
