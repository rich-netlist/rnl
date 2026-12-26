import { expect, test } from "../viewer.js";
import path from "node:path";

const minimal = (page) => page.evaluate(() => window.rnlViewer.state().minimal);

async function screenshot(page, name) {
  const dir = process.env.RNL_REVIEW_DIR;
  if (dir && test.info().project.name === "chromium") {
    await page.screenshot({ path: path.join(dir, `minimal-${name}.png`) });
  }
}

test("minimal mode opens from View or M and restores the panel that was shown", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy");
  await page.keyboard.press("3");
  await expect(page.locator("#pane-hierarchy")).toBeVisible();
  await page.getByRole("menuitem", { name: "View", exact: true }).click();
  await page.getByText("Minimal Mode", { exact: true }).click();
  await expect(page.locator("#app")).toHaveClass(/\bminimal\b/);
  await expect(page.locator("#menubar")).toBeHidden();
  await expect(page.locator("#sidebar")).toBeHidden();
  const tools = page.locator(".minimal-toolbar button");
  expect(await tools.evaluateAll((buttons) => buttons.map((button) => button.id))).toEqual([
    "minimal-fit",
    "minimal-zoom-in",
    "minimal-zoom-out",
    "minimal-grid",
    "minimal-background",
    "minimal-usages",
    "minimal-groups",
    "minimal-currents",
    "minimal-comments",
    "minimal-full",
  ]);
  await expect(page.locator(".minimal-toolbar .toolbar-sep")).toHaveCount(2);

  // Toggle grid, usages, groups, current directions, and comments directly from the minimal toolbar.
  for (const id of ["minimal-grid", "minimal-usages", "minimal-groups", "minimal-currents"]) {
    const btn = page.locator(`#${id}`);
    await expect(btn).toHaveAttribute("aria-pressed", "false");
    await btn.click();
    await expect(btn).toHaveAttribute("aria-pressed", "true");
    await btn.click();
    await expect(btn).toHaveAttribute("aria-pressed", "false");
  }
  const commentsBtn = page.locator("#minimal-comments");
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "true");
  await commentsBtn.click();
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "false");
  expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(false);
  await commentsBtn.click();
  await expect(commentsBtn).toHaveAttribute("aria-pressed", "true");
  expect(await page.evaluate(() => window.viewer.checked("toggle-comment-marks"))).toBe(true);
  const size = await page.locator("#canvas").boundingBox();
  expect(size).toMatchObject({ x: 0, y: 0, ...page.viewportSize() });
  expect(await page.evaluate(() => window.viewer.checked("toggle-minimal"))).toBe(true);
  await screenshot(page, "full-width");

  await page.keyboard.press("Escape");
  expect(await minimal(page)).toBe(true);
  await viewer.build(() => page.keyboard.press("F5"));
  expect(await minimal(page)).toBe(true);
  await page.keyboard.press("m");
  await expect(page.locator("#pane-hierarchy")).toBeVisible();
  await page.keyboard.press("m");
  await page.keyboard.press("p");
  await expect(page.locator(".comment-tool-hint")).toBeVisible();
  await page.getByRole("button", { name: "Full Viewer" }).click();
  await expect(page.locator("#pane-hierarchy")).toBeVisible();
  await expect(page.locator("#menubar")).toBeVisible();
  await expect(page.locator("#canvas .comment-draft")).toHaveCount(0);
});

test("the startup URL selects minimal mode for one page and the background preference still saves", async ({ page, viewer }) => {
  await viewer.open("04-hierarchy", { minimal: 1, platform: "desktop" });
  await expect(page.locator("#minimal-full")).toBeVisible();
  await expect(page.locator("#minimal-solve")).toBeVisible();
  await expect(page.locator(".minimal-toolbar .toolbar-sep")).toHaveCount(2);
  const background = page.locator("#minimal-background");
  await expect(background).toHaveAttribute("aria-pressed", "false");
  await background.click();
  await expect(background).toHaveAttribute("aria-pressed", "true");
  await viewer.open("04-hierarchy", { platform: "desktop" });
  expect(await minimal(page)).toBe(false);
  await expect(page.locator("body")).toHaveAttribute("data-background", "dark");
});

test("minimal mode shows Cancel only while the solver is running", async ({ page, viewer }) => {
  await viewer.open("T4-miller-conflicts", { minimal: 1, platform: "desktop" });
  const status = page.locator("#solve-status");
  const solve = page.locator("#minimal-solve");
  await page.evaluate(() => (window.fakeShell.hold = true));
  await solve.click();
  await expect.poll(() => viewer.calls("solve")).toHaveLength(1);
  await expect(status).toBeVisible();
  await page.locator("#solve-cancel").click();
  await expect(page.locator("#solve-step")).toContainText("The solve was canceled");
  await expect(status).toBeHidden();

  await page.evaluate(() => (window.fakeShell.hold = false));
  await solve.click();
  await expect(page.locator("body")).toHaveClass(/\bpreview\b/);
  await expect(status).toBeHidden();
});

test("an agent can use minimal mode while the narrow viewer is on the side panel", async ({ page, viewer }) => {
  await page.setViewportSize({ width: 380, height: 620 });
  await viewer.open("04-hierarchy");
  await page.locator("#page-panel").click();
  await expect(page.locator("#app")).toHaveAttribute("data-page", "panel");
  const answer = await page.evaluate(() => window.rnlViewer.run("toggle-minimal"));
  expect(answer.ok).toBe(true);
  await expect(page.locator("#note")).toHaveText("An agent ran Minimal Mode.");
  await expect(page.locator("#canvas")).toBeVisible();
  await expect(page.locator("#page-switch")).toBeHidden();
  await page.getByRole("button", { name: "Full Viewer" }).click();
  await expect(page.locator("#page-panel")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#sidebar")).toBeVisible();

  await page.keyboard.press("m");
  expect(await page.evaluate(() => window.rnlViewer.run("select", { name: "X1" }))).toMatchObject({ ok: true });
  expect(await page.evaluate(() => window.rnlViewer.run("descend"))).toMatchObject({ ok: true });
  await expect(page.locator("#minimal-path [aria-current=location]")).toHaveText("amp");
  await expect(page.locator("#show-in-netlist")).toBeHidden();
  await screenshot(page, "narrow");
  await page.keyboard.press("p");
  await page.locator("#minimal-path button").first().click();
  await expect(page.locator("#minimal-path [aria-current=location]")).toHaveText("04-hierarchy.sp");
});
