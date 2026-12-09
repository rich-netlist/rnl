// Finding the comment files of the netlist shown (comment-files.js `commentFiles`): the names of its folder that may be
// about it, from the shell (`commentNames`), each a candidate until the shell says that the core, reading it alone,
// finds that it includes the netlist beside it (`confirmCommentFile`); at most 32 candidates, with more said. A comment
// file shown is about the netlist it includes beside it. A comment file found is read in its netlist's format, unless
// the user chose another. The fake shell gives the names and the answers a test sets.
import { expect, test } from "../viewer.js";

/** What the page found for the document shown. */
const found = (page) => page.evaluate(async () => (await import("./comment-files.js")).commentFiles());

/** The path the page names the netlist shown by, and its folder. */
const shown = async (page) => {
  const path = await page.evaluate(async () => {
    const { sourcePath } = await import("./source-path.js");
    return sourcePath(window.viewer.doc, window.viewer.doc.files[0]);
  });
  return { path, dir: path.slice(0, path.lastIndexOf("/")) };
};

/** Read the netlist shown again, as File › Reload does, after the fake shell's names were set, and wait for the look. */
async function lookAgain(page, viewer, set) {
  await page.evaluate((set) => {
    Object.assign(window.fakeShell, set);
    window.lookedAgain = false;
    window.addEventListener("comment-files-changed", () => { window.lookedAgain = true; }, { once: true });
  }, set);
  const builds = await viewer.builds();
  await page.evaluate(() => window.viewer.command("reload"));
  await expect.poll(() => viewer.builds()).toBe(builds + 1);
  await expect.poll(() => page.evaluate(() => window.lookedAgain)).toBe(true);
}

test("desktop: the comment files of the netlist shown are the candidates that include it; the one without a label first", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const { path, dir } = await shown(page);
  const names = ["04-hierarchy.sp.zed.comment.rnl", "04-hierarchy.sp.agent.comment.rnl", "04-hierarchy.sp.comment.rnl",
    "04-HIERARCHY.SP.comment.rnl", "other.sp.comment.rnl", "04-hierarchy.sp.x y.comment.rnl"];
  const confirmed = [`${dir}/04-hierarchy.sp.comment.rnl`, `${dir}/04-hierarchy.sp.agent.comment.rnl`, `${dir}/other.sp.comment.rnl`];
  await lookAgain(page, viewer, { commentNamesGiven: names, confirmed });
  expect(await found(page)).toEqual({
    role: "netlist", netlist: { path, name: "04-hierarchy.sp" }, more: false,
    files: [
      { path: `${dir}/04-hierarchy.sp.comment.rnl`, name: "04-hierarchy.sp.comment.rnl", label: null },
      { path: `${dir}/04-hierarchy.sp.agent.comment.rnl`, name: "04-hierarchy.sp.agent.comment.rnl", label: "agent" },
    ],
  });
  // the folder of the netlist was listed; only its candidates were asked about, read in the netlist's format; a name in
  // another case is none where the system compares names with their case
  expect((await viewer.calls("commentNames")).at(-1)).toEqual([path]);
  expect((await viewer.calls("confirmCommentFile")).map(([candidate, netlist, format]) => [candidate.slice(dir.length + 1), netlist, format])).toEqual([
    ["04-hierarchy.sp.comment.rnl", path, "spice"],
    ["04-hierarchy.sp.agent.comment.rnl", path, "spice"],
    ["04-hierarchy.sp.zed.comment.rnl", path, "spice"],
  ]);
});

test("desktop: where the system ignores case, the source part of a name compares without it", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const { dir } = await shown(page);
  await lookAgain(page, viewer, { commentNamesGiven: ["04-HIERARCHY.SP.comment.rnl"], caseless: true, confirmed: [`${dir}/04-HIERARCHY.SP.comment.rnl`] });
  expect((await found(page)).files.map((f) => f.name)).toEqual(["04-HIERARCHY.SP.comment.rnl"]);
});

test("desktop: at most 32 candidates are asked about, and more is said", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const names = Array.from({ length: 40 }, (_, k) => `04-hierarchy.sp.l${String(k).padStart(2, "0")}.comment.rnl`);
  await lookAgain(page, viewer, { commentNamesGiven: names, confirmed: [] });
  const result = await found(page);
  expect(result.files).toEqual([]);
  expect(result.more).toBe(true);
  expect((await viewer.calls("confirmCommentFile")).length).toBe(32);
});

test("desktop: a comment file found is read in its netlist's format, unless the user chose another", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { platform: "desktop" });
  const { dir } = await shown(page);
  const at = `${dir}/04-hierarchy.sp.comment.rnl`;
  await lookAgain(page, viewer, { commentNamesGiven: ["04-hierarchy.sp.comment.rnl"], confirmed: [at] });
  const formatOf = (path) => page.evaluate(async (path) => {
    const { fileFormats } = await import("./formats.js");
    const { shell } = await import("./shell.js");
    return fileFormats()[shell.formatKey?.(path) ?? path];
  }, path);
  expect(await formatOf(at)).toBe("spice");
  await page.evaluate(async (path) => (await import("./formats.js")).chooseFormat(path, "spectre"), at);
  expect(await formatOf(at)).toBe("spectre");
  // a candidate that does not include the netlist is not given one
  expect(await formatOf(`${dir}/04-hierarchy.sp.other.comment.rnl`)).toBeUndefined();
});

test("desktop: a comment file shown is about the netlist it includes beside it, and its folder is not listed", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy-comments", { platform: "desktop" });
  await expect.poll(async () => (await found(page)).role).toBe("comment-file");
  const { dir } = await shown(page);
  expect(await found(page)).toEqual({ role: "comment-file", netlist: { path: `${dir}/04-hierarchy.sp`, name: "04-hierarchy.sp" }, files: [], more: false });
  expect(await viewer.calls("commentNames")).toEqual([]);
  // and it reads in that netlist's format from now on
  expect(await page.evaluate(async (path) => (await import("./formats.js")).fileFormats()[path], `${dir}/04-hierarchy.sp.comment.rnl`)).toBe("spice");
});

test("a shell that lists nothing finds nothing", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  await lookAgain(page, viewer, { commentNamesGiven: [] });
  const result = await found(page);
  expect(result.role).toBe("netlist");
  expect(result.files).toEqual([]);
  expect(await viewer.calls("confirmCommentFile")).toEqual([]);
});
