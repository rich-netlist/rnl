// The bar of comment files above the drawing (comment-bar.js), and File › Open Comment Files Directly: on a netlist, the
// comment files found about it, each opened by its button, and that more were not looked at; on a comment file, the
// netlist it is about. With the setting on, a netlist the user opens shows its comment file at once, and going back to
// the netlist from the bar stays there. The fake shell gives the names and the answers a test sets (comment-discovery).
import { expect, test } from "../viewer.js";

const bar = (page) => page.locator("#comment-bar");

/** The path the page names the netlist shown by, and its folder. */
const shown = async (page) => {
  const path = await page.evaluate(async () => {
    const { sourcePath } = await import("./source-path.js");
    return sourcePath(window.viewer.doc, window.viewer.doc.files[0]);
  });
  return { path, dir: path.slice(0, path.lastIndexOf("/")) };
};

/** Set what the fake shell lists and confirms, and the sources it opens by path; then read the netlist again. */
async function lookAgain(page, viewer, set) {
  await page.evaluate((set) => {
    Object.assign(window.fakeShell, set);
    window.lookedAgain = false;
    window.addEventListener("comment-files-changed", () => { window.lookedAgain = true; }, { once: true });
  }, set);
  await viewer.build(() => page.evaluate(() => window.viewer.command("reload")));
  await expect.poll(() => page.evaluate(() => window.lookedAgain)).toBe(true);
}

/** The sources the fake shell opens by path: the comment file and its netlist, as fixtures. */
const sources = (dir) => ({
  [`${dir}/04-hierarchy.sp.comment.rnl`]: { name: "04-hierarchy.sp.comment.rnl", fixture: "04-hierarchy-comments" },
  [`${dir}/04-hierarchy.sp`]: { name: "04-hierarchy.sp", fixture: "04-hierarchy" },
});

test("desktop: a netlist's comment file is said above the drawing and opened from there, and the comment file leads back", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await expect(bar(page)).toBeHidden();
  const { dir } = await shown(page);
  const comments = `${dir}/04-hierarchy.sp.comment.rnl`;
  await lookAgain(page, viewer, { commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [comments], fileSources: sources(dir) });
  await expect(bar(page)).toBeVisible();
  await expect(bar(page)).toContainText("04-hierarchy.sp.comment.rnl has comments on this file.");
  // the bar is a row of its own: the drawing is below it, not under it
  const [barBox, canvasBox] = await Promise.all([bar(page).boundingBox(), page.locator("#canvas").boundingBox()]);
  expect(canvasBox.y).toBeGreaterThanOrEqual(barBox.y + barBox.height - 1);
  await viewer.build(() => bar(page).getByRole("button", { name: "Open Comment File" }).click());
  expect((await viewer.calls("sourceForPath")).at(-1)).toEqual([comments]);
  await expect(bar(page)).toContainText("Comments on 04-hierarchy.sp.");
  await viewer.build(() => bar(page).getByRole("button", { name: "Open 04-hierarchy.sp" }).click());
  expect((await viewer.calls("sourceForPath")).at(-1)).toEqual([`${dir}/04-hierarchy.sp`]);
  await expect(bar(page)).toContainText("has comments on this file.");
});

test("desktop: several comment files are each a button, and more than were looked at is said", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const { dir } = await shown(page);
  const names = Array.from({ length: 40 }, (_, k) => `04-hierarchy.sp.l${String(k).padStart(2, "0")}.comment.rnl`);
  await lookAgain(page, viewer, {
    commentNamesGiven: ["04-hierarchy.sp.comment.rnl", ...names],
    confirmed: [`${dir}/04-hierarchy.sp.comment.rnl`, `${dir}/${names[0]}`],
  });
  await expect(bar(page)).toContainText("Comment files about this file:");
  await expect(bar(page).getByRole("button")).toHaveText(["04-hierarchy.sp.comment.rnl", names[0]]);
  await expect(bar(page)).toContainText("only the first 32 were looked at");
});

test("desktop: a netlist without comment files shows no bar", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  await lookAgain(page, viewer, { commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [] });
  await expect(bar(page)).toBeHidden();
});

test("File › Open Comment Files Directly opens a netlist's comment file at once, is kept, and going back stays on the netlist", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy-comments", { platform: "desktop" });
  expect(await page.evaluate(() => window.viewer.checked("toggle-open-comment-files"))).toBe(false);
  const { dir } = await shown(page);
  const comments = `${dir}/04-hierarchy.sp.comment.rnl`;
  await page.evaluate(() => window.viewer.command("toggle-open-comment-files"));
  expect(await page.evaluate(() => window.viewer.checked("toggle-open-comment-files"))).toBe(true);
  expect(await page.evaluate(async () => (await import("./util.js")).load("open-comment-files", false))).toBe(true);
  // a netlist opened: its comment file is shown in its place
  await page.evaluate((set) => Object.assign(window.fakeShell, set), {
    commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [comments], fileSources: sources(dir),
  });
  const calls = (await viewer.calls("sourceForPath")).length;
  await viewer.build(() => page.evaluate(async () => (await import("./open.js")).openChosen({ name: "04-hierarchy.sp", fixture: "04-hierarchy" })));
  await expect.poll(async () => (await viewer.calls("sourceForPath")).slice(calls)).toEqual([[comments]]);
  await expect(bar(page)).toContainText("Comments on 04-hierarchy.sp.");
  // back to the netlist from the bar: it stays, and reading it again does not switch either
  await viewer.build(() => bar(page).getByRole("button", { name: "Open 04-hierarchy.sp" }).click());
  await expect(bar(page)).toContainText("has comments on this file.");
  const after = (await viewer.calls("sourceForPath")).length;
  await lookAgain(page, viewer, {});
  expect((await viewer.calls("sourceForPath")).length).toBe(after);
  // turned off and on again while the netlist is shown: it switches at once
  await page.evaluate(() => window.viewer.command("toggle-open-comment-files"));
  await viewer.build(() => page.evaluate(() => window.viewer.command("toggle-open-comment-files")));
  await expect(bar(page)).toContainText("Comments on 04-hierarchy.sp.");
});
