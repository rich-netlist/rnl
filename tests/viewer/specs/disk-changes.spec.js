// A file of the document shown that changed on disk since it was read (disk-changes.js): the shell looks at the files
// the page gives it, and the page asks once a second what changed. The desktop's and the local program's shells do;
// the web reads no file of a disk. With File > Reload Changed Files Automatically, such a file is read again at once,
// keeping the level, the view and the selection, unless the document has changes not saved or not applied.
import { expect, test } from "../viewer.js";

const ID = "toggle-reload-changed";

/** The paths the page names the files of the document shown by, as it gives them to the shell to look at. */
const shownPaths = (page) => page.evaluate(async () => {
  const { sourcePath } = await import("./source-path.js");
  return window.viewer.doc.files.map((f) => sourcePath(window.viewer.doc, f));
});

test("desktop: a folder change discovers and removes a comment-file banner without reloading the netlist", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const [entry] = await shownPaths(page);
  const banner = page.locator("#comment-bar");
  const found = () => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());
  await expect.poll(found).toMatchObject({ role: "netlist", files: [] });
  await expect.poll(() => viewer.calls("watchCommentFolder")).toEqual([[entry]]);
  await expect(banner).toBeHidden();
  await page.evaluate((path) => {
    window.fakeShell.commentNamesGiven = ["04-hierarchy.sp.comment.rnl"];
    window.fakeShell.confirmed = [`${path}.comment.rnl`];
    window.fakeShell.changesOnDisk = { version: 1, changed: [], commentFilesChanged: true };
  }, entry);
  await expect(banner.getByRole("button", { name: "Open Comment File" })).toBeVisible();
  await page.evaluate(() => {
    window.fakeShell.commentNamesGiven = [];
    window.fakeShell.changesOnDisk = { version: 2, changed: [], commentFilesChanged: true };
  });
  await expect(banner).toBeHidden();
  expect(await viewer.calls("build")).toEqual([["04-hierarchy"]]);
});

test("desktop: the files of the document shown are looked at, and one that changed on disk is told of, with F5", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  // the shell is given the files of the document shown, by the paths the page names them by
  const shown = await page.evaluate(async () => {
    const { sourcePath } = await import("./source-path.js");
    return window.viewer.doc.files.map((f) => sourcePath(window.viewer.doc, f));
  });
  await expect.poll(() => page.evaluate(() => window.fakeShell.watched)).toEqual(shown);
  // a file that is not of the document shown is not told of
  await page.evaluate(() => { window.fakeShell.changesOnDisk = { version: 1, changed: ["/elsewhere/other.sp"] }; });
  await page.waitForTimeout(1500);
  await expect(page.locator("#note")).toBeHidden();
  // one of it is
  await page.evaluate((path) => { window.fakeShell.changesOnDisk = { version: 2, changed: [path] }; }, shown[0]);
  await expect(page.locator("#note")).toHaveText(`${shown[0].split("/").pop()} changed on disk. F5 reloads the netlist.`);
  // and, with the item off (as it is at start), it is not read again
  await page.waitForTimeout(1500);
  expect(await viewer.calls("build")).toEqual([["04-hierarchy"]]);
});

test("desktop: Reload Changed Files Automatically reads a file that changed on disk again at once, keeping the level, the view and the selection, and is kept", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop", settings: "1" });
  // off at start, and the shell is told so: a native menu's check item starts checked
  expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(false);
  expect(await viewer.calls("setCheck")).toEqual(expect.arrayContaining([[ID, false]]));
  await page.evaluate((id) => window.viewer.command(id), ID);
  expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(true);
  // kept in the settings, as a preference
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("fake-settings") || "{}")["reload-changed"])).toBe(true);

  await viewer.click("X2");
  await page.keyboard.press("Enter");
  await expect(page.locator("#level-name")).toHaveText("amp");
  await page.keyboard.press("Control+-");
  await viewer.click("M1");
  await viewer.selected("instance M1 in amp");
  const view = await viewer.viewBox();
  const shown = await shownPaths(page);
  await viewer.build(() => page.evaluate((path) => { window.fakeShell.changesOnDisk = { version: 1, changed: [path] }; }, shown[0]));
  await expect(page.locator("#level-name")).toHaveText("amp");
  expect(await viewer.viewBox()).toBe(view);
  await viewer.selected("instance M1 in amp");
  await expect(page.locator("#note")).toHaveText(`${shown[0].split("/").pop()} changed on disk, and was read again.`);
  // once for each change: the same answer again reads nothing
  await page.waitForTimeout(1500);
  expect(await viewer.calls("build")).toEqual([["04-hierarchy"], ["04-hierarchy"]]);

  // off again: a change is told of, and not read
  await page.evaluate((id) => window.viewer.command(id), ID);
  expect(await page.evaluate(() => JSON.parse(sessionStorage.getItem("fake-settings") || "{}")["reload-changed"])).toBe(false);
  await page.evaluate((path) => { window.fakeShell.changesOnDisk = { version: 2, changed: [path] }; }, shown[0]);
  await expect(page.locator("#note")).toHaveText(`${shown[0].split("/").pop()} changed on disk. F5 reloads the netlist.`);
  await page.waitForTimeout(1500);
  expect(await viewer.builds()).toBe(2);
});

test("desktop: Reload Changed Files Automatically does not read a file again over changes not applied, and says so", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await page.evaluate((id) => window.viewer.command(id), ID);
  await page.evaluate(() => window.viewer.command("toggle-edit"));
  const text = await page.locator("#source textarea:visible").inputValue();
  await page.locator("#source textarea:visible").fill(text + "\n* pending text\n");
  const shown = await shownPaths(page);
  await page.evaluate((path) => { window.fakeShell.changesOnDisk = { version: 1, changed: [path] }; }, shown[0]);
  await expect(page.locator("#note")).toHaveText(
    `${shown[0].split("/").pop()} changed on disk, and is not read again while there are changes not saved or not applied. F5 reloads the netlist.`,
  );
  await page.waitForTimeout(1500);
  expect(await viewer.builds()).toBe(1);
  await expect(page.locator("#source textarea:visible")).toHaveValue(text + "\n* pending text\n");
});

test.describe("kept on", () => {
  test.use({ keptSettings: { "reload-changed": true } });

  test("desktop: Reload Changed Files Automatically kept in the settings is on at the next start", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform: "desktop" });
    expect(await page.evaluate((id) => window.viewer.checked(id), ID)).toBe(true);
    expect(await viewer.calls("setCheck")).toEqual(expect.arrayContaining([[ID, true]]));
    const shown = await shownPaths(page);
    await viewer.build(() => page.evaluate((path) => { window.fakeShell.changesOnDisk = { version: 1, changed: [path] }; }, shown[0]));
    expect(await viewer.builds()).toBe(2);
  });
});

test("web: the page asks nothing of a disk", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  expect(await page.evaluate(async () => (await import("./shell.js")).shell.fileChanges)).toBeUndefined();
  // nor has it Reload Changed Files Automatically, which it could not do
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await expect(page.locator('[data-id="reload"]')).toHaveCount(1);
  await expect(page.locator(`[data-id="${ID}"]`)).toHaveCount(0);
});
