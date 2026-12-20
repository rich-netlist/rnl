// A review belongs to the netlist it was opened with, even when a third file is exported.
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const side = "main.sp.comment.rnl";
const a = "* Title\nR1 a 0 1k\n.end\n";
const b = a.replace("1k", "99k");
const memo = '* review\n.include "main.sp"\n* @RNL(type="comment", id="memo", text="A 1k only") {}\n';
const command = (page, id) => page.evaluate(id => { window.viewer.command(id); }, id);

async function start(page) {
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
}

async function ready(page, text) {
  await expect.poll(() => page.evaluate(async text => window.viewer?.doc?.files[0]?.text.includes(text)
    && !(await import("./open.js")).isLoading() && !(await import("./pool.js")).isLibraryChanging(), text)).toBe(true);
}

async function upload(page, files, include = false) {
  await page.locator(include ? "#include-input" : "#file-input").setInputFiles(
    Object.entries(files).map(([name, text]) => ({ name, mimeType: "text/plain", buffer: Buffer.from(text) })));
  if (include) await expect(page.locator('.pool-row[data-path="/main.sp.comment.rnl"]')).toHaveCount(1);
  else await ready(page, Object.values(files)[0]);
}

async function row(page, path) {
  await command(page, "panel-files");
  await page.locator('.pool-row[data-path="/' + path + '"] .pool-open').click();
}

async function post(page, text, first) {
  await command(page, "panel-hide");
  await command(page, "comment-selection");
  const box = page.locator("#comment-float .composer textarea").last();
  await box.fill(text);
  await box.press("Control+Enter");
  if (first) await page.getByRole("dialog", { name: "Where New Comments Go" }).getByRole("button", { name: "Choose" }).click();
  await ready(page, text);
  const [download] = await Promise.all([page.waitForEvent("download"), page.keyboard.press("Control+s")]);
  expect(download.suggestedFilename()).toBe(side);
  await expect.poll(() => page.evaluate(() => window.viewer.edits.unsaved)).toEqual([]);
  await expect(page.locator("body")).not.toHaveClass(/\bbusy\b/);
  return fs.readFileSync(await download.path(), "utf8");
}

async function establish(page, kind) {
  if (kind === "created") {
    await upload(page, { "main.sp": a });
    expect(await post(page, "A 1k only", true)).toContain("A 1k only");
    return;
  }
  await upload(page, kind === "paired" ? { "main.sp": a, [side]: memo } : { [side]: memo }, true);
  if (kind === "paired") await row(page, side);
  else {
    await upload(page, { "main.sp": a });
    await page.locator("#comment-bar button").first().click();
  }
  await ready(page, "A 1k only");
  expect(await page.evaluate(() => window.viewer.doc.files[1].text)).toBe(a);
  await page.locator("#comment-bar button").first().click();
  await ready(page, a);
}

async function archive(page, target, dependency, keepReview) {
  await command(page, "save-project");
  const dialog = page.locator("dialog[open] .project-files");
  const check = name => dialog.locator(".project-file").filter({ has: page.getByText(name, { exact: true }) }).locator("input");
  await expect(check("third.sp")).toBeDisabled();
  const main = check("main.sp");
  await expect(main).toBeChecked();
  if (dependency) await expect(main).toBeDisabled();
  else await expect(main).toBeEnabled();
  if (keepReview) {
    const review = check(side);
    await expect(review).toBeChecked();
    await main.uncheck();
    await expect(review).not.toBeChecked();
    await review.check();
    await expect(main).toBeChecked();
    await review.uncheck();
    await expect(main).toBeChecked();
    await review.check();
  } else expect.soft(await check(side).count()).toBe(0);
  const [download] = await Promise.all([page.waitForEvent("download"), page.locator("dialog[open] button.default").click()]);
  await download.saveAs(target);
  // Independently check the ZIP directory, manifest and every member's actual bytes.
  return JSON.parse(execFileSync("python", ["-c", `
import hashlib, json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    m = json.loads(z.read("rnl-project.json"))
    files = {}
    for f in m["files"]:
        raw = z.read(f.get("member", f["path"]))
        assert f["size"] == len(raw) and f["sha256"] == hashlib.sha256(raw).hexdigest()
        files[f["path"]] = raw.decode("utf-8-sig")
    assert len(files) == len(m["files"]) == len(z.namelist()) - 1
    print(json.dumps([m, files]))
`, target], { encoding: "utf8" }));
}

async function reopen(page, target, third, keepReview) {
  await start(page);
  const picker = page.waitForEvent("filechooser");
  await page.getByRole("menuitem", { name: "File", exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await picker).setFiles(target);
  await ready(page, third);
  await row(page, "review/main.sp");
  await ready(page, keepReview ? a : b);
  const found = await page.evaluate(async () => {
    const comments = await import("./comment-files.js");
    await comments.refreshCommentFiles();
    return comments.commentFiles().files.length;
  });
  expect.soft(found).toBe(keepReview ? 1 : 0);
  if (found) {
    await page.locator("#comment-bar button").first().click();
    await ready(page, "A 1k only");
  }
  const text = keepReview ? "second on 1k" : "second on 99k";
  const saved = await post(page, text, !found);
  expect(saved).toContain(text);
  expect(saved).toContain('.include "main.sp"');
  expect(saved.includes("A 1k only")).toBe(keepReview);
}

for (const kind of ["borrowed", "paired", "created"]) {
  for (const mode of ["dependency", "extra", "distinct"]) {
    test("third entry: " + kind + " sidecar, " + mode + " netlist", async ({ page, context }, info) => {
      await context.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
      await context.addInitScript(() => Object.defineProperty(window, "showSaveFilePicker", { value: undefined }));
      await start(page);
      await establish(page, kind);
      const keep = mode === "distinct";
      await upload(page, { [keep ? "other.sp" : "main.sp"]: b });
      if (kind === "created") {
        const popup = page.waitForEvent("popup");
        await command(page, "new-window");
        page = await popup;
        await ready(page, b);
      }
      const dependency = mode === "dependency";
      const third = dependency ? '* third\n.include "main.sp"\n.end\n' : "* third\nR3 b 0 3k\n.end\n";
      await upload(page, { "third.sp": third });
      if (dependency) expect(await page.evaluate(() => window.viewer.doc.files[1].text)).toBe(b);
      const target = info.outputPath("review.zip");
      const [manifest, files] = await archive(page, target, dependency, keep);
      expect(manifest.entry).toBe("third.sp");
      expect(files["third.sp"]).toBe(third);
      expect(files["main.sp"]).toBe(keep ? a : b);
      const names = keep ? ["main.sp", side, "other.sp", "third.sp"] : ["main.sp", "third.sp"];
      expect.soft(Object.keys(files).sort()).toEqual(names);
      expect.soft(manifest.pool.slice().sort()).toEqual(names);
      if (keep) {
        expect(files[side]).toContain("A 1k only");
        expect(files["other.sp"]).toBe(b);
      }
      await reopen(await context.newPage(), target, third, keep);
    });
  }
}
