import { test, expect } from "./fixtures.mjs";

const PAGES = [
  "index.html",
  "language.html",
  "packages.html",
  "gallery.html",
  "tools.html",
  "agents.html",
  "timeline.html",
  "translation.html",
  "glossary.html",
];

function stubSvg(width, label) {
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="40" viewBox="0 0 ${width} 40"><rect width="${width}" height="40" rx="8" fill="#eee"/><text x="12" y="25" font-size="12">${label}</text></svg>`;
}

async function stubPlainAnalogBadges(page) {
  await page.route("https://plain-analog.github.io/badges/v1/*.svg", (route) => {
    const url = route.request().url();
    const isZh = url.includes("-zh-");
    const body = stubSvg(isZh ? 227 : 236, isZh ? "PlainAnalog ZH" : "PlainAnalog EN");
    return route.fulfill({ status: 200, contentType: "image/svg+xml", body });
  });
}

for (const cfg of [
  { lang: "en", href: "https://plain-analog.github.io/", alt: "Included in PlainAnalog Design Flow", light: "card-included-light.svg", dark: "card-included-dark.svg", width: "236" },
  { lang: "zh", href: "https://plain-analog.github.io/zh/", alt: "PlainAnalog 已收录", light: "card-included-zh-light.svg", dark: "card-included-zh-dark.svg", width: "227" },
]) {
  test(`${cfg.lang}: PlainAnalog footer badge follows system and manual themes and fits 390px`, async ({ page }) => {
    const errors = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await stubPlainAnalogBadges(page);
    await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
    await page.emulateMedia({ colorScheme: "light" });
    await page.goto(`/${cfg.lang}/index.html`);

    const badge = page.locator("footer.foot .eco-badge");
    const light = badge.locator(".eco-badge-light");
    const dark = badge.locator(".eco-badge-dark");

    await badge.scrollIntoViewIfNeeded();
    await expect(badge).toHaveCount(1);
    await expect(badge).toHaveAttribute("href", cfg.href);
    await expect(badge).toHaveAttribute("rel", /\bnoopener\b/);
    await expect(page.locator("footer.foot .theme-logo")).toHaveCount(0);
    await expect(light).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.light}`);
    await expect(dark).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.dark}`);
    await expect(light).toHaveAttribute("width", cfg.width);
    await expect(light).toHaveAttribute("height", "40");
    await expect(light).toHaveAttribute("alt", cfg.alt);
    await expect(dark).toHaveAttribute("alt", cfg.alt);

    // 1. System light
    await expect(light).toBeVisible();
    await expect(dark).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

    // 2. System dark
    await page.emulateMedia({ colorScheme: "dark" });
    await expect(light).toBeHidden();
    await expect(dark).toBeVisible();

    // 3. Manual light override while system is dark
    await page.locator("#theme-btn").click();
    await expect(light).toBeVisible();
    await expect(dark).toBeHidden();

    // 4. Manual dark override while system is light, persisted across reload
    await page.emulateMedia({ colorScheme: "light" });
    await page.locator("#theme-btn").click();
    await expect(light).toBeHidden();
    await expect(dark).toBeVisible();
    await page.reload();
    await badge.scrollIntoViewIfNeeded();
    await expect(light).toBeHidden();
    await expect(dark).toBeVisible();

    // 5. Narrow 390px viewport fits without horizontal overflow
    await page.setViewportSize({ width: 390, height: 844 });
    await badge.scrollIntoViewIfNeeded();
    const fits390 = await badge.evaluate((el) => {
      const r = el.getBoundingClientRect();
      return r.left >= 0 && r.right <= innerWidth && r.width > 180 && r.height >= 36 &&
        document.documentElement.scrollWidth <= innerWidth;
    });
    expect(fits390).toBe(true);
    expect(errors).toEqual([]);
  });

  test(`${cfg.lang}: PlainAnalog footer badge appears on all 9 pages and standalone`, async ({ page }) => {
    await stubPlainAnalogBadges(page);
    await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
    await page.emulateMedia({ colorScheme: "light" });

    for (const file of [...PAGES, "rnl-intro-standalone.html"]) {
      await page.goto(`/${cfg.lang}/${file}`, { waitUntil: "domcontentloaded" });
      const badge = page.locator("footer.foot .eco-badge");
      await expect(badge, file).toHaveCount(1);
      await expect(badge, file).toHaveAttribute("href", cfg.href);
      await expect(badge.locator(".eco-badge-light"), file).toBeVisible();
      await expect(badge.locator(".eco-badge-dark"), file).toBeHidden();
    }
  });
}

test("PlainAnalog footer badge degrades gracefully when external badges are offline", async ({ page }) => {
  const errors = [];
  page.on("pageerror", (err) => errors.push(err.message));
  await page.route("https://plain-analog.github.io/**", (route) => route.abort());
  await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: "light" });

  for (const [lang, href] of [["en", "https://plain-analog.github.io/"], ["zh", "https://plain-analog.github.io/zh/"]]) {
    await page.goto(`/${lang}/index.html`);
    const badge = page.locator("footer.foot .eco-badge");
    await badge.scrollIntoViewIfNeeded();
    await expect(badge).toHaveCount(1);
    await expect(badge).toHaveAttribute("href", href);
    await expect(badge.locator(".eco-badge-light")).toBeVisible();
    await expect(badge.locator(".eco-badge-dark")).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  }
  expect(errors).toEqual([]);
});
