import { test, expect, dialogGone } from "../viewer.js";
import { execFileSync } from "node:child_process";
import fs from "node:fs";
import path from "node:path";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

test.beforeEach(async ({ page }) => {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.addInitScript(() => {
    Object.defineProperty(window, "showSaveFilePicker", { value: undefined });
    Object.defineProperty(navigator, "clipboard", { value: { readText: async () => "* pasted\nR9 a 0 9k\n.end\n" } });
  });
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
});

async function open(page, name, text = "* example\nR1 a 0 1k\n.end\n") {
  await page.locator("#file-input").setInputFiles({ name, mimeType: "text/plain", buffer: Buffer.from(text) });
  await page.waitForFunction(name => window.viewer.doc?.name === name && !document.body.classList.contains("busy"), name);
}

async function review(page) {
  await page.evaluate(() => { window.viewer.command("save-project"); });
  const dialog = page.locator("dialog.dialog");
  await expect(dialog.locator(".project-files")).toBeVisible();
  return dialog;
}

async function download(page, dialog) {
  const members = await dialog.locator(".project-file:has(:checked) .project-member").allTextContents();
  const [file] = await Promise.all([page.waitForEvent("download"), dialog.locator("button.default").click()]);
  await dialogGone(page);
  // Check the bytes without the Viewer's ZIP reader, including every manifest digest.
  const data = JSON.parse(execFileSync("python", ["-c", `
import sys, zipfile, json, hashlib
with zipfile.ZipFile(sys.argv[1]) as z:
    assert z.testzip() is None
    m = json.loads(z.read('rnl-project.json'))
    paths = [f['path'] for f in m['files']]
    assert len(paths) == len(set(paths))
    assert set(m['pool']) <= set(paths)
    assert set(m.get('formats', {})) <= set(paths)
    for f in m['files']:
        raw = z.read(f.get('member', f['path']))
        assert len(raw) == f['size'] and hashlib.sha256(raw).hexdigest() == f['sha256']
    print(json.dumps([z.namelist(), m]))
`, await file.path()], { encoding: "utf8" }));
  expect(data[0].sort()).toEqual(["rnl-project.json", ...members].sort());
  return data[1];
}

async function picture(page, name) {
  if (process.env.RNL_REVIEW_DIR && test.info().project.name === "chromium") {
    await page.screenshot({ path: path.join(process.env.RNL_REVIEW_DIR, name + ".png") });
  }
}

test("project ZIP shows extra files and clipboard content, and resets exclusions on cancel and download", async ({ page }) => {
  await open(page, "gain%20.sp");
  await page.evaluate(() => window.viewer.command("load-clipboard"));
  await page.getByRole("button", { name: "Load", exact: true }).click();
  await page.waitForFunction(() => window.viewer.doc?.name === "clipboard.sp" && !document.body.classList.contains("busy"));
  let dialog = await review(page);
  await expect(dialog.locator(".clipboard .project-file input")).toBeDisabled();
  await page.keyboard.press("Escape");
  await dialogGone(page);
  await open(page, "main.sp");
  let downloads = 0;
  page.on("download", () => downloads++);
  dialog = await review(page);
  await expect(dialog.locator(".project-count")).toHaveText("3 of 3 selected");
  await expect(dialog.locator(".extra .project-member")).toHaveText("gain%2520.sp");
  await expect(dialog.locator(".clipboard .project-member")).toHaveText("temporary/clipboard.sp");
  await expect(dialog.locator(".required input")).toBeDisabled();
  await picture(page, "project-review");
  await dialog.locator(".clipboard input").focus();
  await page.keyboard.press("Space");
  await expect(dialog.locator(".project-count")).toHaveText("2 of 3 selected");
  await dialog.getByRole("button", { name: "Cancel" }).click();
  await dialogGone(page);
  expect(downloads).toBe(0);
  dialog = await review(page);
  await expect(dialog.locator(".clipboard input")).toBeChecked();
  await dialog.locator(".clipboard input").uncheck();
  await dialog.locator(".extra input").uncheck();
  await dialog.locator("#write-display").check();
  await picture(page, "project-excluded");
  const one = await download(page, dialog);
  expect(one.files.map(f => f.path)).toEqual(["main.sp"]);
  expect(one.entry).toBe("main.sp");
  expect(one.display).toBeTruthy();
  dialog = await review(page);
  await expect(dialog.locator(".project-count")).toHaveText("3 of 3 selected");
  const all = await download(page, dialog);
  expect(all.files.map(f => f.path).sort()).toEqual(["gain%20.sp", "main.sp", "temporary/clipboard.sp"]);
  expect(all.display).toBeUndefined();
});

test("project ZIP keeps the current include and wraps long archive paths on a narrow screen", async ({ page }) => {
  await open(page, "extra-" + "x".repeat(96) + ".sp");
  await page.locator("#file-input").setInputFiles([
    { name: "top.sp", mimeType: "text/plain", buffer: Buffer.from("* top\n.include cell.inc\nX1 a 0 cell\n.end\n") },
    { name: "cell.inc", mimeType: "text/plain", buffer: Buffer.from("* cell\n.subckt cell a b\nR1 a b 1k\n.ends\n") },
  ]);
  await page.waitForFunction(() => window.viewer.doc?.name === "top.sp" && !document.body.classList.contains("busy"));
  await page.setViewportSize({ width: 360, height: 640 });
  const dialog = await review(page);
  await expect(dialog.locator(".required .project-file input:disabled")).toHaveCount(2);
  await expect(dialog.locator(".required")).toContainText("cell.inc");
  expect(await dialog.evaluate(el => [el, el.querySelector(".project-files")].every(n => n.scrollWidth <= n.clientWidth))).toBe(true);
  await picture(page, "project-narrow");
  await dialog.locator(".extra input").uncheck();
  const saved = await download(page, dialog);
  expect(saved.files.map(f => f.path).sort()).toEqual(["cell.inc", "top.sp"]);
});

test("project ZIP can keep an optional netlist alone but never its sidecar alone", async ({ page }) => {
  const files = [
    ["amp.sp", "* amp\nR1 a 0 1k\n.end\n"],
    ["amp.sp.comment.rnl", '* review\n.include "amp.sp"\n.end\n'],
  ];
  await page.locator("#include-input").setInputFiles(files.map(([name, text]) => ({
    name, mimeType: "text/plain", buffer: Buffer.from(text),
  })));
  await expect(page.getByRole("button", { name: "Open amp.sp", exact: true })).toBeVisible();
  await open(page, "main.sp");
  const dialog = await review(page);
  const amp = dialog.getByRole("checkbox", { name: "amp.sp", exact: true });
  const sidecar = dialog.getByRole("checkbox", { name: "amp.sp.comment.rnl", exact: true });
  await amp.uncheck();
  await expect(sidecar).not.toBeChecked();
  await sidecar.check();
  await expect(amp).toBeChecked();
  await sidecar.uncheck();
  await expect(amp).toBeChecked();
  await picture(page, "project-sidecar");
  const saved = await download(page, dialog);
  expect(saved.files.map(f => f.path).sort()).toEqual(["amp.sp", "main.sp"]);
  expect(saved.pool).toContain("amp.sp");
});

test("project ZIP distinguishes a real temporary folder from the clipboard and scrolls long paths", async ({ page }) => {
  const dir = test.info().outputPath("temporary");
  const sub = "amplifier/measurements/process-corners/low-voltage/temperature";
  fs.mkdirSync(path.join(dir, sub), { recursive: true });
  for (let i = 1; i <= 24; i++) fs.writeFileSync(path.join(dir, sub, "stage-" + i + ".sp"), "* stage\n.end\n");
  const loaded = page.locator("#folder-input").setInputFiles(dir).catch(() => {});
  await expect(page.getByRole("button", { name: "Open temporary/" + sub + "/stage-24.sp", exact: true })).toBeVisible();
  await Promise.race([loaded, new Promise(resolve => setTimeout(resolve, 3000))]);
  await page.evaluate(() => { window.viewer.command("load-clipboard"); });
  await page.getByRole("button", { name: "Load", exact: true }).click();
  await page.waitForFunction(() => window.viewer.doc?.name === "clipboard.sp" && !document.body.classList.contains("busy"));
  await open(page, "main.sp");
  await page.evaluate(() => window.viewer.command("language-zh"));
  await page.setViewportSize({ width: 360, height: 740 });
  const dialog = await review(page);
  const list = dialog.locator(".project-files");
  await expect(dialog.locator(".clipboard .project-file")).toHaveCount(1);
  await expect(dialog.locator(".extra .project-file")).toHaveCount(24);
  await expect(dialog.locator(".project-count")).toHaveText(/26.*26/);
  expect(await list.evaluate(el => el.scrollHeight > el.clientHeight && el.scrollWidth <= el.clientWidth)).toBe(true);
  await picture(page, "project-many-zh");
  await list.press("End");
  await expect.poll(() => list.evaluate(el => el.scrollTop)).toBeGreaterThan(0);
  await dialog.locator(".extra legend input").uncheck();
  await dialog.locator(".clipboard input").uncheck();
  await expect(dialog.locator(".project-count")).toHaveText(/1\D+26/);
  await picture(page, "project-many-excluded-zh");
  expect((await download(page, dialog)).files.map(f => f.path)).toEqual(["main.sp"]);
});
