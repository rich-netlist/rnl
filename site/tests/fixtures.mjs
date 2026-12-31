// What every page test of the site starts from: Playwright's test and expect, with the pages' analytics (BEACON of
// site/build.py) and external PlainAnalog ecosystem badges answered in the browser. The tests load the pages from a
// local address, where the beacon would report a visit of the test, or be refused across origins, which WebKit reports
// as an error of the page: its script is answered with an empty module, so that it loads and sends nothing, and a
// report, should one still be sent, with 204. The external PlainAnalog badges are answered with sized in-memory SVGs
// so tests do not depend on external network latency or availability.
import { test as base, expect } from "../../tests/viewer/node_modules/@playwright/test/index.mjs";

export const BEACON_SCRIPT = "https://static.cloudflareinsights.com/beacon.min.js";
const REPORT = /^https:\/\/([^/]+\.)?cloudflareinsights\.com\/cdn-cgi\/rum/;
export const PLAIN_ANALOG_BADGES = "https://plain-analog.github.io/badges/v1/**";

function stubPlainAnalogBadgeSvg(url) {
  const isZh = url.includes("-zh-");
  const isCard = url.includes("card-included");
  const width = isCard ? (isZh ? 227 : 236) : (isZh ? 146 : 170);
  const height = isCard ? 40 : 24;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}"><rect width="${width}" height="${height}" rx="6" fill="#eee"/></svg>`;
}

/** Answer the analytics in `context`, a browser context: its script empty, its reports with nothing. */
export async function quietAnalytics(context) {
  await context.route(BEACON_SCRIPT, (route) => route.fulfill({ status: 200, contentType: "application/javascript", body: "" }));
  await context.route(REPORT, (route) => route.fulfill({ status: 204, body: "" }));
}

/** Answer external PlainAnalog ecosystem badges in `context` with sized in-memory SVGs. */
export async function quietExternalBadges(context) {
  await context.route(PLAIN_ANALOG_BADGES, (route) => route.fulfill({
    status: 200,
    contentType: "image/svg+xml",
    body: stubPlainAnalogBadgeSvg(route.request().url()),
  }));
}

export const test = base.extend({
  context: async ({ context }, use) => {
    await quietAnalytics(context);
    await quietExternalBadges(context);
    await use(context);
  },
});

export { expect };
