import fs from "node:fs";
import { expect, test } from "../viewer.js";

test.skip(!process.env.RNL_WEB_URL, "the web site is not built");

const sample = fs.readFileSync(new URL("../inputs/comment-anchors.sp", import.meta.url));
const command = (page, id) => page.evaluate(id => window.viewer.command(id), id);
const idle = page => page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains("busy"));
const reply = (page, id) => page.locator(`.comment-float[data-thread="${id}"] .comment-reply-box textarea`);
const badge = (page, id) => page.locator(`.comment-badge[data-thread="${id}"]`);

async function open(page) {
  await page.locator("#file-input").setInputFiles({ name: "main.sp", mimeType: "text/plain", buffer: sample });
  await idle(page);
  await command(page, "panel-hide");
  await command(page, "fit");
}

test.beforeEach(async ({ page }) => {
  await page.route("https://rich-netlist.github.io/rnl-packages/**", route => route.abort());
  await page.goto(process.env.RNL_WEB_URL + "/index.html");
  await expect(page.locator("#menubar")).toBeVisible();
  await open(page);
});

async function postHere(page, words) {
  await words.press("Control+Enter");
  const choose = page.getByRole("dialog", { name: "Where New Comments Go" });
  await choose.getByRole("option", { name: "This netlist, main.sp" }).click();
  await choose.getByRole("button", { name: "Choose" }).click();
  await idle(page);
}

test("a level draft and a panel draft about R1 keep their own text and destination", async ({ page }) => {
  await command(page, "comment-selection");
  const floating = page.locator(".comment-float .composer textarea");
  await page.locator(".comment-float").getByRole("button", { name: "Skip" }).click();
  await floating.fill("My level notes");
  await command(page, "panel-comments");
  await page.evaluate(async () => {
    const index = window.viewer.doc.objects.findIndex(o => o.name === "R1");
    (await import("./selection.js")).select(index);
  });
  await page.locator("#comments-new").click();
  const panel = page.locator("#comments-list .composer");
  await expect(panel.locator(".comment-anchor")).toHaveText("#R1");
  await panel.locator("textarea").fill("R1 specifics");
  await expect(floating).toHaveValue("My level notes");
  await postHere(page, floating);
  const comments = () => page.evaluate(() => window.viewer.doc.levels[window.viewer.level].comments);
  await expect.poll(comments).toContainEqual(expect.objectContaining({ anchor: null, text: "My level notes" }));
  await expect(panel.locator("textarea")).toHaveValue("R1 specifics");
  await panel.locator("textarea").press("Control+Enter");
  await expect.poll(comments).toContainEqual(expect.objectContaining({ anchor: "#R1", text: "R1 specifics" }));
});

async function solve(page) {
  test.setTimeout(90000);
  await page.keyboard.press("F9");
  await page.waitForFunction(() => document.body.classList.contains("preview") && !document.body.classList.contains("solving"));
}

test("a preview reply stays visible on Apply, a second solve and Close Preview", async ({ page }) => {
  await solve(page);
  await badge(page, "part").click();
  const words = reply(page, "part");
  await words.fill("Preview reply");
  await page.locator("#preview-apply").click();
  await page.waitForFunction(() => !document.body.classList.contains("preview"));
  await idle(page);
  await expect(words).toHaveValue("Preview reply");
  await words.fill("Applied reply");
  await words.press("Escape");
  await solve(page);
  await expect(words).toHaveValue("Applied reply");
  await page.locator("#preview-close").click();
  await idle(page);
  await expect(words).toHaveValue("Applied reply");
});

test("two open replies survive F9 in both directions but stay out of another upload of the same name", async ({ page }) => {
  for (const id of ["part", "point"]) {
    await badge(page, id).click();
    await reply(page, id).fill(id + " draft");
  }
  await reply(page, "point").press("Escape");
  await solve(page);
  await expect(page.locator(".comment-float")).toHaveCount(2);
  await page.locator("#preview-close").click();
  await page.waitForFunction(() => !document.body.classList.contains("preview"));
  await idle(page);
  for (const id of ["part", "point"]) await expect(reply(page, id)).toHaveValue(id + " draft");
  await open(page);
  await expect(page.locator(".comment-float")).toHaveCount(0);
  await badge(page, "part").click();
  await expect(reply(page, "part")).toHaveValue("");
});

test("two point drafts on the same level post the mark each was drawn with", async ({ page }) => {
  const point = async (x, y) => {
    await command(page, "comment-point");
    await page.locator("#canvas").click({ position: { x, y } });
    return page.evaluate(async () => (await import("./comment-tools.js")).drawnMark().mark.points);
  };
  const first = await point(60, 85);
  const floating = page.locator(".comment-float .composer textarea");
  await page.locator(".comment-float").getByRole("button", { name: "Skip" }).click();
  await floating.fill("First point");
  await command(page, "panel-comments");
  const second = await point(80, 590);
  expect(second).not.toEqual(first);
  const panel = page.locator("#comments-list .composer textarea");
  await expect(panel).toHaveValue("");
  await panel.fill("Second point");
  await postHere(page, floating);
  const marks = text => page.evaluate(text => window.viewer.doc.levels[window.viewer.level].comments
    .find(c => c.text === text)?.marks[0]?.points, text);
  await expect.poll(() => marks("First point")).toEqual(first);
  await expect(panel).toHaveValue("Second point");
  await panel.press("Control+Enter");
  await expect.poll(() => marks("Second point")).toEqual(second);
});

test("the panel and floating card share a reply without changing a second thread", async ({ page }) => {
  await badge(page, "point").click();
  await reply(page, "point").fill("Other reply");
  await badge(page, "part").click();
  await reply(page, "part").fill("From the canvas");
  await command(page, "panel-comments");
  const panel = page.locator('#comments-list [data-thread="part"] .comment-reply-box textarea');
  await expect(panel).toHaveValue("From the canvas");
  await panel.fill("From the panel");
  await expect(reply(page, "part")).toHaveValue("From the panel");
  await expect(reply(page, "point")).toHaveValue("Other reply");
  await reply(page, "part").fill("Back on the canvas");
  await expect(panel).toHaveValue("Back on the canvas");
});

test("switching anchors in the panel preserves displaced words and closes only the current draft", async ({ page }) => {
  await command(page, "panel-comments");
  const words = page.locator("#comments-list .composer textarea");
  async function start(name) {
    await page.evaluate(async name => {
      const index = window.viewer.doc.objects.findIndex(o => o.name === name);
      (await import("./selection.js")).select(index);
    }, name);
    await page.locator("#comments-new").click();
    await expect(words).toBeFocused();
  }
  await start("R1");
  await words.fill("Keep R1");
  await start("R2");
  await expect(words).toHaveValue("");
  await words.fill("Cancel R2");
  await words.press("Escape");
  await expect(words).toHaveCount(0);
  await start("R1");
  await expect(words).toHaveValue("Keep R1");
  await start("R2");
  await expect(words).toHaveValue("");
});
