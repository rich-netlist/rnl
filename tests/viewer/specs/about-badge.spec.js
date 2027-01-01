import fs from "node:fs/promises";
import path from "node:path";
import { expect, test } from "../viewer.js";

function trackCrossOriginRequests(context, page) {
  const external = [];
  let origin = null;
  const onRequest = (req) => {
    let url;
    try { url = new URL(req.url()); } catch { return; }
    if (url.protocol !== "http:" && url.protocol !== "https:") return;
    if (!origin && req.isNavigationRequest() && req.frame() === page.mainFrame()) {
      origin = url.origin;
      return;
    }
    if (!origin && page.url().startsWith("http")) origin = new URL(page.url()).origin;
    if (origin && url.origin === origin) return;
    external.push(req.url());
  };
  context.on("request", onRequest);
  return { external, stop: () => context.off("request", onRequest) };
}

async function badgeMetrics(dialog) {
  return dialog.evaluate((el) => {
    const link = el.querySelector(".about-eco-badge");
    const light = el.querySelector(".about-eco-light");
    const dark = el.querySelector(".about-eco-dark");
    const info = (img) => img && ({
      src: img.getAttribute("src"),
      alt: img.getAttribute("alt"),
      widthAttr: img.getAttribute("width"),
      heightAttr: img.getAttribute("height"),
      display: getComputedStyle(img).display,
      complete: img.complete,
      naturalWidth: img.naturalWidth,
      naturalHeight: img.naturalHeight,
    });
    return {
      href: link?.getAttribute("href") ?? null,
      target: link?.getAttribute("target") ?? null,
      rel: link?.getAttribute("rel") ?? null,
      lineHeight: link ? getComputedStyle(link).lineHeight : null,
      light: info(light),
      dark: info(dark),
    };
  });
}

async function openAbout(page) {
  await page.evaluate(() => { void window.viewer.command("about"); });
  const dialog = page.locator("dialog.dialog");
  await expect(dialog).toBeVisible();
  await expect(dialog.locator(".about-eco-badge")).toBeVisible();
  return dialog;
}

test("About dialog shows local PlainAnalog badge by locale and theme without external requests", async ({ context, page, viewer }, info) => {
  const tracker = trackCrossOriginRequests(context, page);
  try {
    await viewer.open("04-hierarchy");
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      shell.buildInfo = async () => ({ viewer: "0.7.2", core: "0.7.1", corePage: true });
    });
    await page.evaluate(() => window.viewer.command("theme-light"));

    // English + Light
    let dialog = await openAbout(page);
    await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
    await expect.poll(async () => (await badgeMetrics(dialog)).light).toMatchObject({
      src: "badges/card-included-light.svg",
      alt: "Included in PlainAnalog Design Flow",
      widthAttr: "236",
      heightAttr: "40",
      display: "block",
      complete: true,
      naturalWidth: 236,
      naturalHeight: 40,
    });
    let state = await badgeMetrics(dialog);
    expect(state.href).toBe("https://plain-analog.github.io/");
    expect(state.target).toBe("_blank");
    expect(state.rel).toBe("noopener noreferrer");
    expect(state.lineHeight).not.toBe("0px");
    expect(state.dark.display).toBe("none");

    const reviewDir = info.project.name === "chromium" ? process.env.RNL_ABOUT_REVIEW_DIR : "";
    if (reviewDir) {
      await fs.mkdir(reviewDir, { recursive: true });
      await dialog.screenshot({ path: path.join(reviewDir, "en-light.png") });
    }

    // Live theme switch to Dark while dialog remains open
    await page.evaluate(() => window.viewer.command("theme-dark"));
    await expect.poll(async () => (await badgeMetrics(dialog)).dark).toMatchObject({
      src: "badges/card-included-dark.svg",
      alt: "Included in PlainAnalog Design Flow",
      widthAttr: "236",
      heightAttr: "40",
      display: "block",
      complete: true,
      naturalWidth: 236,
      naturalHeight: 40,
    });
    expect((await badgeMetrics(dialog)).light.display).toBe("none");
    if (reviewDir) {
      await dialog.screenshot({ path: path.join(reviewDir, "en-dark.png") });
    }

    // System theme (no data-theme) follows prefers-color-scheme live
    await page.evaluate(() => { delete document.documentElement.dataset.theme; });
    await page.emulateMedia({ colorScheme: "dark" });
    expect((await badgeMetrics(dialog)).dark.display).toBe("block");
    expect((await badgeMetrics(dialog)).light.display).toBe("none");
    await page.emulateMedia({ colorScheme: "light" });
    expect((await badgeMetrics(dialog)).light.display).toBe("block");
    expect((await badgeMetrics(dialog)).dark.display).toBe("none");

    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toHaveCount(0);

    // Simplified Chinese (zh-CN) + Light and live Dark
    await page.evaluate(() => window.viewer.command("language-zh"));
    await page.evaluate(() => window.viewer.command("theme-light"));
    dialog = await openAbout(page);
    await expect(dialog.locator(".dialog-buttons button")).toBeFocused();
    await expect.poll(async () => (await badgeMetrics(dialog)).light).toMatchObject({
      src: "badges/card-included-zh-light.svg",
      alt: "PlainAnalog 已收录",
      widthAttr: "227",
      heightAttr: "40",
      display: "block",
      complete: true,
      naturalWidth: 227,
      naturalHeight: 40,
    });
    state = await badgeMetrics(dialog);
    expect(state.href).toBe("https://plain-analog.github.io/zh/");
    expect(state.target).toBe("_blank");
    expect(state.rel).toBe("noopener noreferrer");
    expect(state.dark.display).toBe("none");
    if (reviewDir) {
      await dialog.screenshot({ path: path.join(reviewDir, "zh-light.png") });
    }

    await page.evaluate(() => window.viewer.command("theme-dark"));
    await expect.poll(async () => (await badgeMetrics(dialog)).dark).toMatchObject({
      src: "badges/card-included-zh-dark.svg",
      alt: "PlainAnalog 已收录",
      widthAttr: "227",
      heightAttr: "40",
      display: "block",
      complete: true,
      naturalWidth: 227,
      naturalHeight: 40,
    });
    expect((await badgeMetrics(dialog)).light.display).toBe("none");
    if (reviewDir) {
      await dialog.screenshot({ path: path.join(reviewDir, "zh-dark.png") });
    }
    await dialog.locator(".dialog-buttons button").click();
    await expect(dialog).toHaveCount(0);

    // Non-zh-CN locale (zh-Hant) uses the English badge and URL
    await page.evaluate(() => window.viewer.command("language-zh-hant"));
    await page.evaluate(() => window.viewer.command("theme-light"));
    dialog = await openAbout(page);
    await expect.poll(async () => (await badgeMetrics(dialog)).light).toMatchObject({
      src: "badges/card-included-light.svg",
      alt: "Included in PlainAnalog Design Flow",
      widthAttr: "236",
      heightAttr: "40",
      display: "block",
      complete: true,
      naturalWidth: 236,
      naturalHeight: 40,
    });
    expect((await badgeMetrics(dialog)).href).toBe("https://plain-analog.github.io/");
    await dialog.locator(".dialog-buttons button").click();
    await expect(dialog).toHaveCount(0);

    expect(tracker.external).toEqual([]);
  } finally {
    tracker.stop();
  }
});

test("Desktop About badge opens PlainAnalog URL via shell.browse once with defaultPrevented", async ({ context, page, viewer }) => {
  const tracker = trackCrossOriginRequests(context, page);
  try {
    await viewer.open("04-hierarchy", { platform: "desktop" });
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      shell.buildInfo = async () => ({ viewer: "0.7.2", core: "0.7.1" });
      window.__aboutClickEvents = [];
      document.addEventListener("click", (e) => {
        if (e.target?.closest?.(".about-eco-badge")) {
          window.__aboutClickEvents.push({ defaultPrevented: e.defaultPrevented });
        }
      });
    });

    let dialog = await openAbout(page);
    await expect(dialog.getByRole("button", { name: "Close" })).toBeFocused();
    await dialog.locator(".about-eco-badge").click();
    await expect.poll(() => viewer.calls("browse")).toEqual([["https://plain-analog.github.io/"]]);
    expect(await page.evaluate(() => window.__aboutClickEvents)).toEqual([{ defaultPrevented: true }]);
    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toHaveCount(0);

    await page.evaluate(() => window.viewer.command("language-zh"));
    dialog = await openAbout(page);
    await dialog.locator(".about-eco-badge").click();
    await expect.poll(() => viewer.calls("browse")).toEqual([
      ["https://plain-analog.github.io/"],
      ["https://plain-analog.github.io/zh/"],
    ]);
    expect(await page.evaluate(() => window.__aboutClickEvents)).toEqual([
      { defaultPrevented: true },
      { defaultPrevented: true },
    ]);
    await dialog.locator(".dialog-buttons button").click();
    await expect(dialog).toHaveCount(0);

    expect(tracker.external).toEqual([]);
  } finally {
    tracker.stop();
  }
});

test("About dialog scrolls cleanly without button overlap on short and narrow viewports", async ({ context, page, viewer }) => {
  const tracker = trackCrossOriginRequests(context, page);
  try {
    await page.setViewportSize({ width: 480, height: 320 });
    await viewer.open("04-hierarchy");
    await page.evaluate(async () => {
      const { shell } = await import("./shell.js");
      shell.buildInfo = async () => ({ viewer: "0.7.2", core: "0.7.1", corePage: true });
    });

    const dialog = await openAbout(page);
    const layout = await dialog.evaluate((el) => {
      const body = el.querySelector(".dialog-body");
      const buttons = el.querySelector(".dialog-buttons");
      const br = body.getBoundingClientRect();
      const btnr = buttons.getBoundingClientRect();
      return {
        overflowY: getComputedStyle(body).overflowY,
        scrollHeight: body.scrollHeight,
        clientHeight: body.clientHeight,
        bodyBottom: br.bottom,
        buttonsTop: btnr.top,
        dialogBottom: el.getBoundingClientRect().bottom,
        viewportHeight: window.innerHeight,
      };
    });
    expect(layout.overflowY).toBe("auto");
    expect(layout.scrollHeight).toBeGreaterThan(layout.clientHeight);
    expect(layout.bodyBottom).toBeLessThanOrEqual(layout.buttonsTop + 0.5);
    expect(layout.dialogBottom).toBeLessThanOrEqual(layout.viewportHeight);

    // Scroll body to the bottom and confirm the full PlainAnalog badge fits inside the visible scroll box.
    const scrolled = await dialog.evaluate((el) => {
      const body = el.querySelector(".dialog-body");
      const badge = el.querySelector(".about-eco-badge");
      body.scrollTop = body.scrollHeight;
      const br = body.getBoundingClientRect();
      const ar = badge.getBoundingClientRect();
      return {
        badgeTop: ar.top,
        badgeBottom: ar.bottom,
        badgeLeft: ar.left,
        badgeRight: ar.right,
        bodyTop: br.top,
        bodyBottom: br.bottom,
        bodyLeft: br.left,
        bodyRight: br.right,
      };
    });
    expect(scrolled.badgeTop).toBeGreaterThanOrEqual(scrolled.bodyTop - 1);
    expect(scrolled.badgeBottom).toBeLessThanOrEqual(scrolled.bodyBottom + 1);
    expect(scrolled.badgeLeft).toBeGreaterThanOrEqual(scrolled.bodyLeft - 1);
    expect(scrolled.badgeRight).toBeLessThanOrEqual(scrolled.bodyRight + 1);

    // Narrow viewport (320x500): badge fits horizontally and body never overlaps the Close button row.
    await page.setViewportSize({ width: 320, height: 500 });
    const narrow = await dialog.evaluate((el) => {
      const body = el.querySelector(".dialog-body");
      const buttons = el.querySelector(".dialog-buttons");
      const badge = el.querySelector(".about-eco-badge");
      body.scrollTop = body.scrollHeight;
      const br = body.getBoundingClientRect();
      const btnr = buttons.getBoundingClientRect();
      const ar = badge.getBoundingClientRect();
      return {
        bodyBottom: br.bottom,
        buttonsTop: btnr.top,
        badgeLeft: ar.left,
        badgeRight: ar.right,
        bodyLeft: br.left,
        bodyRight: br.right,
      };
    });
    expect(narrow.bodyBottom).toBeLessThanOrEqual(narrow.buttonsTop + 0.5);
    expect(narrow.badgeLeft).toBeGreaterThanOrEqual(narrow.bodyLeft - 1);
    expect(narrow.badgeRight).toBeLessThanOrEqual(narrow.bodyRight + 1);

    await dialog.getByRole("button", { name: "Close" }).click();
    await expect(dialog).toHaveCount(0);
    expect(tracker.external).toEqual([]);
  } finally {
    tracker.stop();
  }
});
