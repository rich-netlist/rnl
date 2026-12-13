import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const input = (name, text) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
const review = input("main.sp.scs.comment.rnl", '* Review\n.include "main.sp"\n');
const wrong = input("main.sp.scs", "* Other\nR1 a 0 97k\n.end\n");
const right = input("main.sp", "* Target\nR2 a 0 13k\n.end\n");

test.beforeEach(async ({ page }) => {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
});

async function include(page, files) {
  await page.locator("#include-input").setInputFiles(files);
  await expect(page.locator('.pool-row[data-path="/main.sp.scs.comment.rnl"]')).toHaveCount(1);
  await expect.poll(() => page.evaluate(async () => (await import("./pool.js")).isLibraryChanging())).toBe(false);
}

for (const [order, batch] of [["longer first", [wrong, review, right]], ["shorter first", [right, review, wrong]], ["later", [wrong, review]]]) {
  test("a label matching an extension follows the direct include: " + order, async ({ page }) => {
    await include(page, batch);
    const owner = () => page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      const row = (await import("./pool.js")).poolSnapshot().find(item => item.path.endsWith(".comment.rnl"));
      return shell.commentOwner(row.source)?.path ?? null;
    });
    expect(await owner()).toBe(order === "later" ? null : "/main.sp");
    if (order === "later") await include(page, [right]);
    await page.evaluate(() => window.viewer.command("panel-files"));
    await page.locator('.pool-row[data-path="/main.sp"] .pool-open').click();
    await page.waitForFunction(() => window.viewer.doc?.name === "main.sp" && !document.body.classList.contains("busy"));
    await expect.poll(owner).toBe("/main.sp");
    await page.locator('.pool-row[data-path="/main.sp.scs.comment.rnl"] .pool-open').click();
    await expect.poll(() => page.evaluate(() => window.viewer.doc?.files.map(f => f.text))).toEqual([
      expect.stringContaining('.include "main.sp"'), expect.stringContaining("13k"),
    ]);
  });
}

test("archive outline uses only the selected files, formats and pool, leaving the open document intact", async ({ page }) => {
  await page.locator("#include-input").setInputFiles(input("foreign.inc", "* outside\n.subckt outside a b\n.ends\n"));
  await page.locator("#file-input").setInputFiles(right);
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
  const result = await page.evaluate(async () => {
    const { shell } = await import("./shell.js");
    const { loadManifest, writeManifest } = await import("./manifest.js");
    const { poolSnapshot } = await import("./pool.js");
    const initial = window.viewer.doc, rows = poolSnapshot();
    const outline = async (extra, autoInclude, explicit) => {
      const text = {
        "main.sp": "* test\n" + (explicit ? '.include "shared.inc"\n' : "") + "X1 a 0 leaf\nX2 a 0 outside\n.end\n",
        "pkg/shared.inc": "* part\n.subckt leaf a b\nR2 a b 13k\n.ends\n",
      };
      if (extra) text["shared.inc"] = text["pkg/shared.inc"].replace("13k", "97k");
      const files = Object.entries(text).map(([path, t]) => ({ path, bytes: new TextEncoder().encode(t) }));
      const manifest = await writeManifest({ archive: true, files, entry: "main.sp", pool: ["pkg/shared.inc"], settings: { autoInclude } });
      const read = await loadManifest(manifest, { root: "/project/", readFile: path => files.find(f => f.path === path).bytes });
      const built = await shell.projectOutline(read, { autoInclude, includeStd: false });
      return built.files.map(f => f.path);
    };
    return {
      direct: await outline(true, true, true),
      bare: await outline(false, true, true),
      auto: await outline(false, true, false),
      off: await outline(false, false, false),
      stable: window.viewer.doc === initial && rows.every((row, i) => row === poolSnapshot()[i]),
    };
  });
  expect(result.direct).toEqual(["main.sp", "shared.inc"]);
  expect(result.bare).toEqual(["main.sp", expect.stringContaining("pkg/shared.inc")]);
  expect(result.auto).toEqual(result.bare);
  expect(result.off).toEqual(["main.sp"]);
  expect(result.stable).toBe(true);
});
