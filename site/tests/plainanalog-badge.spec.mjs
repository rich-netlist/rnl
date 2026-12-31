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

const PUBLISHED_LOCALES = ["en", "zh", "de", "es", "fr", "ja", "ko", "zh-hant"];

for (const cfg of [
  {
    lang: "en",
    href: "https://plain-analog.github.io/",
    cardAlt: "Included in PlainAnalog Design Flow",
    cardLight: "card-included-light.svg",
    cardDark: "card-included-dark.svg",
    cardWidth: "236",
    pillAlt: "PlainAnalog Included",
    pillLight: "included-light.svg",
    pillDark: "included-dark.svg",
    pillWidth: "170",
    dt: "Ecosystem",
  },
  {
    lang: "zh",
    href: "https://plain-analog.github.io/zh/",
    cardAlt: "PlainAnalog 已收录",
    cardLight: "card-included-zh-light.svg",
    cardDark: "card-included-zh-dark.svg",
    cardWidth: "227",
    pillAlt: "PlainAnalog 收录",
    pillLight: "included-zh-light.svg",
    pillDark: "included-zh-dark.svg",
    pillWidth: "146",
    dt: "生态",
  },
]) {
  test(`${cfg.lang}: PlainAnalog topbar pill, titleblock card and footer card follow themes and fit 390px`, async ({ page }) => {
    const errors = [];
    page.on("pageerror", (err) => errors.push(err.message));
    await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
    await page.emulateMedia({ colorScheme: "light" });
    await page.goto(`/${cfg.lang}/index.html`);

    const pill = page.locator(".topbar .eco-badge-pill");
    const tbRow = page.locator(".titleblock .tb-badge");
    const tbCard = tbRow.locator(".eco-badge");
    const footCard = page.locator("footer.foot .eco-badge");

    await expect(pill).toHaveCount(1);
    await expect(tbCard).toHaveCount(1);
    await expect(footCard).toHaveCount(1);
    await expect(tbRow.locator("dt")).toHaveText(cfg.dt);
    await expect(page.locator("footer.foot .theme-logo, .titleblock .theme-logo")).toHaveCount(0);

    for (const loc of [pill, tbCard, footCard]) {
      await expect(loc).toHaveAttribute("href", cfg.href);
      await expect(loc).toHaveAttribute("rel", /\bnoopener\b/);
    }
    await expect(pill.locator(".eco-badge-light")).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.pillLight}`);
    await expect(pill.locator(".eco-badge-dark")).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.pillDark}`);
    await expect(pill.locator(".eco-badge-light")).toHaveAttribute("width", cfg.pillWidth);
    await expect(pill.locator(".eco-badge-light")).toHaveAttribute("height", "24");
    await expect(pill.locator(".eco-badge-light")).toHaveAttribute("alt", cfg.pillAlt);

    for (const card of [tbCard, footCard]) {
      await expect(card.locator(".eco-badge-light")).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.cardLight}`);
      await expect(card.locator(".eco-badge-dark")).toHaveAttribute("src", `https://plain-analog.github.io/badges/v1/${cfg.cardDark}`);
      await expect(card.locator(".eco-badge-light")).toHaveAttribute("width", cfg.cardWidth);
      await expect(card.locator(".eco-badge-light")).toHaveAttribute("height", "40");
      await expect(card.locator(".eco-badge-light")).toHaveAttribute("alt", cfg.cardAlt);
    }

    async function expectTheme(theme) {
      for (const loc of [pill, tbCard, footCard]) {
        await expect(loc.locator(`.eco-badge-${theme}`)).toBeVisible();
        await expect(loc.locator(`.eco-badge-${theme === "light" ? "dark" : "light"}`)).toBeHidden();
      }
    }

    // 1. System light (1440px desktop), served via fixtures.mjs stub without external network
    await expectTheme("light");
    expect(await pill.locator(".eco-badge-light").evaluate((img) => img.complete && img.naturalWidth > 0)).toBe(true);
    expect(await tbCard.locator(".eco-badge-light").evaluate((img) => img.complete && img.naturalWidth > 0)).toBe(true);
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);

    // 2. System dark
    await page.emulateMedia({ colorScheme: "dark" });
    await expectTheme("dark");

    // 3. Manual light override while system is dark
    await page.locator("#theme-btn").click();
    await expectTheme("light");

    // 4. Manual dark override while system is light, persisted across reload
    await page.emulateMedia({ colorScheme: "light" });
    await page.locator("#theme-btn").click();
    await expectTheme("dark");
    await page.reload();
    await expectTheme("dark");

    // 5. Narrow 390px viewport hides topbar pill to keep nav clean, while titleblock and footer cards fit cleanly
    await page.setViewportSize({ width: 390, height: 844 });
    await expect(pill).toBeHidden();
    for (const loc of [tbCard, footCard]) {
      await loc.scrollIntoViewIfNeeded();
      const fits = await loc.evaluate((el) => {
        const r = el.getBoundingClientRect();
        return r.left >= 0 && r.right <= innerWidth && r.width > 180 && r.height >= 36 &&
          document.documentElement.scrollWidth <= innerWidth;
      });
      expect(fits).toBe(true);
    }
    expect(errors).toEqual([]);
  });

  test(`${cfg.lang}: PlainAnalog topbar pill and footer badge appear on all 9 pages and standalone`, async ({ page }) => {
    await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
    await page.emulateMedia({ colorScheme: "light" });

    for (const file of [...PAGES, "rnl-intro-standalone.html"]) {
      await page.goto(`/${cfg.lang}/${file}`, { waitUntil: "domcontentloaded" });
      for (const sel of [".topbar .eco-badge-pill", "footer.foot .eco-badge"]) {
        const badge = page.locator(sel);
        await expect(badge, `${file} ${sel}`).toHaveCount(1);
        await expect(badge, `${file} ${sel}`).toHaveAttribute("href", cfg.href);
        await expect(badge.locator(".eco-badge-light"), `${file} ${sel}`).toBeVisible();
        await expect(badge.locator(".eco-badge-dark"), `${file} ${sel}`).toBeHidden();
      }
    }
  });
}

test("all 8 published locales fit the topbar pill at 1241px and hide it at 1240px", async ({ page }) => {
  await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
  await page.emulateMedia({ colorScheme: "light" });

  for (const lang of PUBLISHED_LOCALES) {
    await page.setViewportSize({ width: 1241, height: 900 });
    await page.goto(`/${lang}/index.html`);
    const pill = page.locator(".topbar .eco-badge-pill");
    await expect(pill, `${lang} at 1241px`).toBeVisible();
    const fits1241 = await page.locator(".topbar-in").evaluate((el) => {
      const visible = [...el.children].filter((child) => getComputedStyle(child).display !== "none");
      const pillRect = el.querySelector(".eco-badge-pill").getBoundingClientRect();
      const pagesRect = el.querySelector("nav.pages").getBoundingClientRect();
      return document.documentElement.scrollWidth <= innerWidth &&
        el.scrollWidth <= el.clientWidth + 0.5 &&
        visible.every((child) => child.getBoundingClientRect().right <= innerWidth) &&
        pillRect.right < pagesRect.left;
    });
    expect(fits1241, `${lang} topbar should fit at 1241px without overflow or overlap`).toBe(true);

    await page.setViewportSize({ width: 1240, height: 900 });
    await expect(pill, `${lang} at 1240px`).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), `${lang} at 1240px`).toBe(true);
  }
});

test("PlainAnalog badges degrade gracefully when external badges are offline", async ({ page }) => {
  const errors = [];
  const aborted = [];
  page.on("pageerror", (err) => errors.push(err.message));
  await page.route("https://plain-analog.github.io/**", (route) => {
    aborted.push(route.request().url());
    return route.abort();
  });
  await page.route("https://rich-netlist.github.io/**", (route) => route.abort());
  await page.emulateMedia({ colorScheme: "light" });

  for (const [lang, href] of [["en", "https://plain-analog.github.io/"], ["zh", "https://plain-analog.github.io/zh/"]]) {
    const before = aborted.length;
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.goto(`/${lang}/index.html`);

    // Verify page.route() overrode fixtures.mjs context.route() and actually aborted the external badge fetch.
    expect(aborted.length, `${lang} should hit page-level abort`).toBeGreaterThan(before);

    for (const sel of [".topbar .eco-badge-pill", ".titleblock .tb-badge .eco-badge", "footer.foot .eco-badge"]) {
      const badge = page.locator(sel);
      await badge.scrollIntoViewIfNeeded();
      await expect(badge, `${lang} ${sel}`).toHaveCount(1);
      await expect(badge, `${lang} ${sel}`).toHaveAttribute("href", href);
      const light = badge.locator(".eco-badge-light");
      await expect(light, `${lang} ${sel}`).toBeVisible();
      await expect(badge.locator(".eco-badge-dark"), `${lang} ${sel}`).toBeHidden();
      // Wait for lazy footer images to finish failing, and verify broken-image fallback does not clip alt text.
      await expect.poll(() => light.evaluate((img) => img.complete), `${lang} ${sel}`).toBe(true);
      const fallback = await light.evaluate((img) => ({
        naturalWidth: img.naturalWidth,
        lineHeight: getComputedStyle(img).lineHeight,
        height: img.getBoundingClientRect().height,
      }));
      expect(fallback.naturalWidth, `${lang} ${sel}`).toBe(0);
      expect(fallback.lineHeight, `${lang} ${sel}`).not.toBe("0px");
      expect(fallback.height, `${lang} ${sel}`).toBeGreaterThan(0);
    }

    await page.setViewportSize({ width: 390, height: 844 });
    await expect(page.locator(".topbar .eco-badge-pill")).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth)).toBe(true);
  }
  expect(errors).toEqual([]);
});
