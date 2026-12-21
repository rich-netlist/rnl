// The page in a narrow window of a mouse, such as the browser panel of an agent's app beside its chat (380 to 700 pixels
// wide, of a usual height), with the page's own menu bar, as the local program shows it: the page never scrolls sideways,
// each menu opens within the window, the drawing keeps room beside the side panel, and the dialogs fit, their rows wrapping.
// (A phone and a tablet, by touch, are mobile-layout.spec.js.)

import { expect, test } from "../viewer.js";

const WIDTHS = [380, 480, 600, 700];
const HEIGHT = 800;
const DIALOGS = ["solve-settings", "shortcuts", "grid-settings", "netlist-colors", "memory-cache"];

/** What of the page goes past the window's sides, or past the box that scrolls or clips it: a line for each. */
const pastTheSides = (page) => page.evaluate(() => {
  const found = [];
  for (const e of document.querySelectorAll("body *")) {
    if (!e.getClientRects().length || getComputedStyle(e).visibility === "hidden") continue;
    const r = e.getBoundingClientRect();
    if (r.width === 0 || r.height === 0) continue;
    let left = 0, right = innerWidth;
    for (let a = e.parentElement; a && a !== document.body; a = a.parentElement) {
      if (/hidden|auto|scroll|clip/.test(getComputedStyle(a).overflowX)) {
        // (a box that scrolls sideways, such as the netlist's lines, holds what is wider than it)
        if (/auto|scroll/.test(getComputedStyle(a).overflowX) && a.scrollWidth > a.clientWidth) left = -Infinity, right = Infinity;
        else ({ left, right } = a.getBoundingClientRect());
        break;
      }
    }
    if (r.right > right + 1 || r.left < left - 1) found.push(`${e.tagName.toLowerCase()}.${[...e.classList].join(".")} "${e.textContent.trim().slice(0, 40)}"`);
  }
  return found;
});

for (const width of WIDTHS) {
  test.describe(`${width} pixels wide`, () => {
    test.use({ viewport: { width, height: HEIGHT } });

    test.beforeEach(async ({ page, viewer }) => {
      await viewer.open("04-hierarchy", { platform: "desktop" });
      await page.evaluate(() => window.viewer.menuBar(true));
    });

    test("the page does not scroll sideways, and each menu opens within the window", async ({ page }) => {
      expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width);
      expect(await pastTheSides(page)).toEqual([]);
      const titles = page.locator("#menubar .menu-title");
      // the menu bar is one row
      const tops = await titles.evaluateAll((els) => new Set(els.map((e) => Math.round(e.getBoundingClientRect().top))).size);
      expect(tops).toBe(1);
      for (const title of await titles.all()) {
        await title.click();
        const menu = page.locator("#menubar [role=menu]:visible").first();
        const box = await menu.boundingBox();
        expect(box.x).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width).toBeLessThanOrEqual(width);
        expect(box.y + box.height).toBeLessThanOrEqual(HEIGHT);
        await page.keyboard.press("Escape");
      }
    });

    test("the dialogs fit the window, with nothing past their sides", async ({ page, viewer }) => {
      for (const id of DIALOGS) {
        // (File › Memory Cache is of a shell that reads by file, as the local program's does: the fake shell is given a
        // `reader`, which nothing reads with, as in memory-cache.spec.js)
        if (id === "memory-cache") {
          await page.evaluate(async () => {
            const { shell } = await import("./shell.js");
            shell.reader = async () => { throw new Error("no reading in this test"); };
          });
        }
        // (a command that shows a dialog waits for it to close)
        await page.evaluate((id) => { void window.viewer.command(id); }, id);
        const dialog = page.locator("dialog.dialog[open]");
        await expect(dialog, id).toBeVisible();
        const box = await dialog.boundingBox();
        expect(box.x, id).toBeGreaterThanOrEqual(0);
        expect(box.x + box.width, id).toBeLessThanOrEqual(width);
        expect(box.y + box.height, id).toBeLessThanOrEqual(HEIGHT);
        expect(await pastTheSides(page), id).toEqual([]);
        await page.keyboard.press("Escape");
        await expect(dialog).toHaveCount(0);
      }
    });
  });
}

test.describe("380 pixels wide, Solve › Settings", () => {
  test.use({ viewport: { width: 380, height: HEIGHT } });

  test("a setting of several numbers wraps, each box with its name, and a name is never broken", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform: "desktop" });
    await page.evaluate(() => { void window.viewer.command("solve-settings"); });
    const row = page.locator('.setting[data-key="lines_weights"] .settings-label');
    await expect(row.locator(".settings-element")).toHaveText(["crossing", "bend"]);
    for (const pair of await row.locator(".settings-pair").all()) {
      // the name and its box on one line, side by side
      const [name, box] = [await pair.locator(".settings-element").boundingBox(), await pair.locator("input").boundingBox()];
      expect(Math.abs(name.y + name.height / 2 - (box.y + box.height / 2))).toBeLessThanOrEqual(2);
      expect(name.x + name.width).toBeLessThanOrEqual(box.x);
      // and the name on one line
      expect(await pair.locator(".settings-element").evaluate((e) => e.getClientRects().length)).toBe(1);
    }
    expect(await pastTheSides(page)).toEqual([]);
  });
});

test.describe("700 pixels wide, beside the drawing", () => {
  test.use({ viewport: { width: 700, height: HEIGHT } });

  test("the side panel starts at 45 % of the window, leaving the drawing the most of it", async ({ page, viewer }) => {
    await viewer.open("04-hierarchy", { platform: "desktop" });
    const sidebar = await page.locator("#sidebar").boundingBox();
    expect(sidebar.width).toBe(315);
    // 700 - 315 sidebar - 5 splitter - 18 collapsed right rail = 362 px for the drawing.
    expect((await page.locator("#canvas").boundingBox()).width).toBeGreaterThanOrEqual(360);
  });

  test.describe("with a width the user gave", () => {
    test.use({ keptSettings: { "sidebar-width": 380 } });

    test("the side panel keeps it", async ({ page, viewer }) => {
      await viewer.open("04-hierarchy", { platform: "desktop" });
      expect((await page.locator("#sidebar").boundingBox()).width).toBe(380);
      expect((await page.locator("#canvas").boundingBox()).width).toBeGreaterThanOrEqual(280);
    });
  });
});
