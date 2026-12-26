// File > Export Image (apps/viewer-ui/export-image.js) on the web: the core's SVG of the whole level
// shown, with the usages and current directions the page shows, and a PNG the page makes of it.
import { test, expect } from '../viewer.js';
import fs from 'node:fs';
import path from 'node:path';
import { zhMenu } from '../zh.js';

test.skip(!process.env.RNL_WEB_URL, 'the web site is not built');

const fixture = path.join(import.meta.dirname, '..', 'inputs', 'usage-current.sp');

async function open(page) {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  await page.locator('#file-input').setInputFiles({ name: 'usage-current.sp', mimeType: 'text/plain', buffer: fs.readFileSync(fixture) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'));
}
/** Run File > Export Image > `command` and give the file downloaded: its name and bytes. */
async function exported(page, command) {
  const download = page.waitForEvent('download');
  await page.evaluate((c) => { window.viewer.command(c); }, command);
  const dialog = page.getByRole('dialog');
  const result = await Promise.race([download, dialog.waitFor().then(async () => { throw new Error(await dialog.innerText()); })]);
  return { name: result.suggestedFilename(), bytes: fs.readFileSync(await result.path()) };
}
const count = (text, pattern) => (text.match(pattern) || []).length;

test('an exported image has none of the flylines until View > Show Flylines is on', async ({ page }) => {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  const flylines = path.join(import.meta.dirname, '..', 'inputs', 'flylines.sp');
  await page.locator('#file-input').setInputFiles({ name: 'flylines.sp', mimeType: 'text/plain', buffer: fs.readFileSync(flylines) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'));
  await expect(page.locator('#canvas g.flyline').first()).toBeAttached();
  let text = (await exported(page, 'export-svg')).bytes.toString();
  expect(text.startsWith('<?xml')).toBe(true);
  expect(text).not.toContain('flyline');
  // the page's own flylines are hidden, not gone
  await expect(page.locator('#canvas g.flyline').first()).toBeAttached();
  await page.evaluate(() => { window.viewer.command('toggle-flylines'); });
  text = (await exported(page, 'export-svg')).bytes.toString();
  expect(count(text, /class="flyline"/g)).toBeGreaterThan(0);
});

test('an exported image has the net names when View > Show Net Names is on, and none until then', async ({ page }) => {
  await open(page);
  let text = (await exported(page, 'export-svg')).bytes.toString();
  expect(text).not.toContain('net-labels');
  await page.evaluate(() => { window.viewer.command('toggle-net-labels'); });
  const names = await page.evaluate(() => {
    const { doc, level } = window.viewer;
    return doc.levels[level].net_labels.map((l) => doc.objects[l.net]?.name).filter(Boolean);
  });
  expect(names.length).toBeGreaterThan(0);
  text = (await exported(page, 'export-svg')).bytes.toString();
  expect(text.startsWith('<?xml')).toBe(true);
  expect(text).toContain('class="net-labels"');
  const written = [...text.matchAll(/<text[^>]*paint-order="stroke"[^>]*>([^<]*)<\/text>/g)].map((match) => match[1]);
  expect(written).toEqual(names);
  // the page's own names are there still
  await expect(page.locator('#canvas .net-labels text').first()).toBeAttached();
});

test('the registration points of View > Show Registration Points are not in an exported image', async ({ page }) => {
  await open(page);
  await page.evaluate(() => { window.viewer.command('toggle-origins'); });
  await expect(page.locator('#canvas .origin-marks .origin-mark').first()).toBeAttached();
  const svg = await exported(page, 'export-svg');
  const text = svg.bytes.toString();
  expect(text.startsWith('<?xml')).toBe(true);
  expect(text).not.toContain('origin-mark');
  expect(text).not.toContain('origin-marks');
  // the page's own marks are there still
  await expect(page.locator('#canvas .origin-marks .origin-mark').first()).toBeAttached();
});

test('Export SVG draws the whole level with the usages and current directions the page shows, on or off', async ({ page }) => {
  await page.addInitScript(() => localStorage.setItem('usages-shown', 'true')); // kept on: the usage frames are off to begin with
  await open(page);
  const shown = await page.evaluate(async () => {
    const { overlayChoices } = await import('./usages.js');
    const c = overlayChoices();
    return { usages: c.usages, currents: c.currents, visible: [...c.each.values()].filter((u) => u.visible).length, all: c.each.size };
  });
  expect(shown).toMatchObject({ usages: true, currents: false });
  expect(shown.visible).toBeGreaterThan(0);
  expect(shown.visible).toBeLessThan(shown.all);

  // usages on, as shown: the visible ones only; currents off
  let svg = await exported(page, 'export-svg');
  expect(svg.name).toBe('usage-current.svg');
  let text = svg.bytes.toString();
  expect(text.startsWith('<?xml')).toBe(true);
  expect(count(text, /class="usage-frame"/g)).toBe(shown.visible);
  expect(text).not.toContain('class="current-arrow"');
  // the paper is opaque
  expect(text).toMatch(/<rect class="backdrop"[^>]*fill="#ffffff"/);

  // usages off, currents on
  await page.evaluate(() => { window.viewer.command('toggle-usages'); window.viewer.command('toggle-currents'); });
  svg = await exported(page, 'export-svg');
  text = svg.bytes.toString();
  expect(text).not.toContain('class="usage-frame"');
  const arrows = await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].currents.length);
  expect(count(text, /class="current-arrow"/g)).toBe(arrows);

  // a subcircuit's level is named after the file and the level; a dark page exports a dark paper
  const cell = await page.evaluate(() => window.viewer.doc.levels.findIndex((l) => l.title === 'cell'));
  await page.evaluate(async (level) => (await import('./subcircuits.js')).enterRoot(level, { here: true }), cell);
  await page.evaluate(() => window.viewer.command('background-dark'));
  svg = await exported(page, 'export-svg');
  expect(svg.name).toBe('usage-current-cell.svg');
  const paper = await page.evaluate(() => getComputedStyle(document.body).getPropertyValue('--drawing-background').trim());
  expect(svg.bytes.toString()).toMatch(new RegExp(`<rect class="backdrop"[^>]*fill="${paper}"`));
});

test('Export SVG sets nested frames out as the page does: each frame outside the ones in it, no two titles on one another, all in the image', async ({ page }) => {
  // kept on: the frames of the usages and of the groups are off to begin with
  await page.addInitScript(() => { localStorage.setItem('usages-shown', 'true'); localStorage.setItem('groups-shown', 'true'); });
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  await page.locator('#file-input').setInputFiles({ name: 'ota-groups.sp', mimeType: 'text/plain', buffer: fs.readFileSync(path.join(import.meta.dirname, '..', 'inputs', 'ota-groups.sp')) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'));
  const svg = await exported(page, 'export-svg');
  const result = await page.evaluate(([text]) => {
    const doc = new DOMParser().parseFromString(text, 'image/svg+xml');
    const n = (el, a) => Number(el.getAttribute(a));
    const usages = window.viewer.doc.levels[window.viewer.level].usages;
    const frame = (id) => {
      const object = usages.find((u) => u.id === id).object;
      const r = doc.querySelector(`g.usage-frame[data-usage="${object}"] > rect`);
      return [n(r, 'x'), n(r, 'y'), n(r, 'x') + n(r, 'width'), n(r, 'y') + n(r, 'height')];
    };
    const boxes = [...doc.querySelectorAll('g.usage-title')].map((g) => {
      const r = g.querySelector('rect');
      const [dx, dy] = (g.getAttribute('transform') || 'translate(0 0)').match(/-?[\d.]+/g).map(Number);
      return [n(r, 'x') + dx, n(r, 'y') + dy, n(r, 'x') + dx + n(r, 'width'), n(r, 'y') + dy + n(r, 'height')];
    });
    const rects = [...doc.querySelectorAll('g.usage-frame > rect')].map((r) => [n(r, 'x'), n(r, 'y'), n(r, 'x') + n(r, 'width'), n(r, 'y') + n(r, 'height')]);
    const [vx, vy, vw, vh] = doc.documentElement.getAttribute('viewBox').split(/\s+/).map(Number);
    const backdrop = doc.querySelector('rect.backdrop');
    return { core: frame('%core'), amp: frame('%amp'), inp: frame('%inp'), boxes, rects, view: [vx, vy, vx + vw, vy + vh],
      backdrop: [n(backdrop, 'x'), n(backdrop, 'y'), n(backdrop, 'x') + n(backdrop, 'width'), n(backdrop, 'y') + n(backdrop, 'height')],
      width: n(doc.documentElement, 'width') };
  }, [svg.bytes.toString()]);
  // %inp is within %amp within %core: each outside the one within it by a step (the page's, 18) at least
  for (const [outer, inner] of [[result.core, result.amp], [result.amp, result.inp]]) {
    expect(inner[0] - outer[0]).toBeGreaterThanOrEqual(17);
    expect(inner[1] - outer[1]).toBeGreaterThanOrEqual(17);
    expect(outer[2] - inner[2]).toBeGreaterThanOrEqual(17);
    expect(outer[3] - inner[3]).toBeGreaterThanOrEqual(17);
  }
  // no two titles lie on one another
  expect(result.boxes.length).toBeGreaterThan(5);
  for (const [i, a] of result.boxes.entries()) for (const b of result.boxes.slice(i + 1)) {
    expect(a[0] < b[2] - 1 && b[0] < a[2] - 1 && a[1] < b[3] - 1 && b[1] < a[3] - 1, `titles ${i}`).toBe(false);
  }
  // the image holds every frame and title, and the paper is as large as the image
  for (const r of [...result.rects, ...result.boxes]) {
    expect(r[0]).toBeGreaterThanOrEqual(result.view[0] - 0.01);
    expect(r[1]).toBeGreaterThanOrEqual(result.view[1] - 0.01);
    expect(r[2]).toBeLessThanOrEqual(result.view[2] + 0.01);
    expect(r[3]).toBeLessThanOrEqual(result.view[3] + 0.01);
  }
  for (let k = 0; k < 4; k++) expect(result.backdrop[k]).toBeCloseTo(result.view[k], 3);
  expect(Math.abs(result.width - (result.view[2] - result.view[0]))).toBeLessThan(1);
});

test('Export PNG draws the SVG at twice its size, not empty', async ({ page }) => {
  await open(page);
  await page.evaluate(() => window.viewer.command('toggle-currents'));
  const svg = (await exported(page, 'export-svg')).bytes.toString();
  const width = Number(/<svg[^>]* width="([\d.]+)"/.exec(svg)[1]), height = Number(/<svg[^>]* height="([\d.]+)"/.exec(svg)[1]);
  const png = await exported(page, 'export-png');
  expect(png.name).toBe('usage-current.png');
  expect(png.bytes.subarray(1, 4).toString()).toBe('PNG');
  // IHDR: width and height, big-endian, after the signature and the chunk's length and type
  expect(png.bytes.readUInt32BE(16)).toBe(Math.round(width * 2));
  expect(png.bytes.readUInt32BE(20)).toBe(Math.round(height * 2));
  // the drawing's ink and the current arrows' colour are in it, on white
  const pixels = await page.evaluate(async (data) => {
    const bitmap = await createImageBitmap(new Blob([Uint8Array.from(atob(data), (c) => c.charCodeAt(0))], { type: 'image/png' }));
    const canvas = Object.assign(document.createElement('canvas'), { width: bitmap.width, height: bitmap.height });
    const context = canvas.getContext('2d');
    context.drawImage(bitmap, 0, 0);
    const { data: rgba } = context.getImageData(0, 0, bitmap.width, bitmap.height);
    let ink = 0, arrow = 0, white = 0;
    for (let k = 0; k < rgba.length; k += 4) {
      const [r, g, b] = [rgba[k], rgba[k + 1], rgba[k + 2]];
      if (r > 245 && g > 245 && b > 245) white++;
      else if (r < 80 && g < 80 && b < 80) ink++;
      else if (r > 180 && g > 50 && g < 110 && b < 60) arrow++;
    }
    return { ink, arrow, white };
  }, png.bytes.toString('base64'));
  expect(pixels.white).toBeGreaterThan(0);
  expect(pixels.ink).toBeGreaterThan(100);
  expect(pixels.arrow).toBeGreaterThan(10);
});

test('the File menu has Export Image with Export SVG and Export PNG, in both languages', async ({ page }) => {
  await open(page);
  for (const [file, image, svg, png, shot] of [
    ['File', 'Export Image', 'Export SVG...', 'Export PNG...', 'export-menu-en.png'],
    [zhMenu('&File'), zhMenu('Export Ima&ge'), zhMenu('Export &SVG...'), zhMenu('Export &PNG...'), 'export-menu-zh.png'],
  ]) {
    if (file !== 'File') await page.evaluate(() => window.viewer.command('language-zh'));
    await page.getByRole('menuitem', { name: file, exact: true }).click();
    const entry = page.locator('#menubar .menu-item.opens', { hasText: image });
    await expect(entry).toBeVisible();
    await entry.hover();
    await expect(page.locator('[data-id="export-svg"]')).toHaveText(svg);
    await expect(page.locator('[data-id="export-png"]')).toHaveText(png);
    if (process.env.RNL_REVIEW_DIR && test.info().project.name === 'chromium') {
      await page.screenshot({ path: path.join(process.env.RNL_REVIEW_DIR, shot) });
    }
    await page.keyboard.press('Escape');
    await page.keyboard.press('Escape');
  }
});

test('the preview of a solve in the browser is exported as it is drawn, from the files the solve wrote', async ({ page }) => {
  test.setTimeout(120000);
  await page.goto(`${process.env.RNL_WEB_URL}/?url=samples/cases/01-rc-lowpass.sp`);
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'));
  await page.keyboard.press('F9');
  await page.waitForFunction(() => document.body.classList.contains('preview') && !document.body.classList.contains('solving'), null, { timeout: 90000 });
  const drawn = await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].svg);
  const text = (await exported(page, 'export-svg')).bytes.toString();
  expect(text.startsWith('<?xml')).toBe(true);
  // the solved drawing: the positions of the preview shown, not those of the file as read
  const positions = (svg) => [...svg.matchAll(/transform="translate\(([^)]*)\)"/g)].map((t) => t[1]).sort();
  expect(positions(text)).toEqual(positions(drawn));
});

test('default exported image follows Show comments (included when on, excluded when toggled off) and orders net labels under comments', async ({ page }) => {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  const commented = path.join(import.meta.dirname, '..', 'inputs', 'comments-04.sp');
  await page.locator('#file-input').setInputFiles({ name: 'comments-04.sp', mimeType: 'text/plain', buffer: fs.readFileSync(commented) });
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'));
  await expect(page.locator('#canvas g.comment-marks > g.comment')).toHaveCount(3);
  await expect(page.locator('#viewer-comments')).toHaveAttribute('aria-pressed', 'true');

  const countViolet = (bytes) => page.evaluate(async (data) => {
    const image = await createImageBitmap(await (await fetch(`data:image/png;base64,${data}`)).blob());
    const canvas = document.createElement('canvas');
    canvas.width = image.width;
    canvas.height = image.height;
    const context = canvas.getContext('2d');
    context.drawImage(image, 0, 0);
    const pixels = context.getImageData(0, 0, image.width, image.height).data;
    let n = 0;
    for (let i = 0; i < pixels.length; i += 4) {
      const [r, g, b] = [pixels[i], pixels[i + 1], pixels[i + 2]];
      if (b > 180 && r > 80 && r < 160 && g < 110) n++;
    }
    return n;
  }, bytes.toString('base64'));

  // 1. Comments ON (default) + net names ON: exported SVG/PNG include unified core comment marks & badges above net labels.
  await page.evaluate(() => { window.viewer.command('toggle-net-labels'); });
  for (const command of ['export-svg', 'export-png']) {
    const { bytes } = await exported(page, command);
    if (command === 'export-svg') {
      const text = bytes.toString();
      expect(text.startsWith('<?xml')).toBe(true);
      expect(text).toContain('class="comment-marks"');
      expect(text).toContain('class="comment-badge"');
      expect(text).toContain('>tap<');
      const netIdx = text.indexOf('class="net-labels"');
      const commentIdx = text.indexOf('class="comment-marks"');
      expect(netIdx).toBeGreaterThan(-1);
      expect(commentIdx).toBeGreaterThan(netIdx);
    } else {
      expect(bytes.subarray(1, 4).toString()).toBe('PNG');
      expect(await countViolet(bytes)).toBeGreaterThan(20);
    }
  }

  // 2. Toggle comments OFF via the floating toolbar button: exported SVG/PNG exclude all comments.
  await page.locator('#viewer-comments').click();
  await expect(page.locator('#viewer-comments')).toHaveAttribute('aria-pressed', 'false');
  await expect(page.locator('#canvas g.comment-marks')).toHaveCount(0);
  for (const command of ['export-svg', 'export-png']) {
    const { bytes } = await exported(page, command);
    if (command === 'export-svg') {
      const text = bytes.toString();
      expect(text.startsWith('<?xml')).toBe(true);
      expect(text).not.toContain('comment-marks');
      expect(text).not.toContain('comment-badge');
      expect(text).not.toContain('>tap<');
    } else {
      expect(bytes.subarray(1, 4).toString()).toBe('PNG');
      expect(await countViolet(bytes)).toBe(0);
    }
  }

  // 3. Toggle back ON and verify interactive menu errors show an inform dialog even while comments are enabled.
  await page.locator('#viewer-comments').click();
  await expect(page.locator('#canvas g.comment-marks > g.comment')).toHaveCount(3);
  await page.evaluate(async () => {
    const { shell } = await import('./shell.js');
    shell.exportSvg = async () => { throw new Error('simulated export failure'); };
    window.viewer.command('export-svg');
  });
  const dialog = page.getByRole('dialog');
  await expect(dialog).toBeVisible();
  await expect(dialog).toContainText('simulated export failure');
  await dialog.getByRole('button', { name: 'Close' }).click();
});
