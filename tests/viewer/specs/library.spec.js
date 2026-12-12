// A library read in place on the web (apps/viewer-ui/units.js, library-open.js): File > Open Library Folder, a folder
// whose manifest (format 2) describes units, each opened as an entry of its own, with the names it instantiates bound to
// definitions of other units. Two units define the same name; the breadcrumb says which unit a level is of.
import { test, expect } from '../viewer.js';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

test.skip(!process.env.RNL_WEB_URL, 'the web site is not built');

const placed = (...names) => names.map((n, k) => `* @RNL { #${n} @PLACE(${k * 20}, 0) }\n`).join('');
const FILES = {
  'library.json': JSON.stringify({
    format: 2, title: 'Comparators', entries: ['tb'], leaves: ['nch_lvt'],
    units: {
      tb: { dir: 'benches/tb', entry: 'tb.sp', uses: { dut_fast: 'cmp-a', dut_low_power: { unit: 'cmp-b', definition: 'strongarm_comp' } } },
      'cmp-a': { dir: 'units/cmp-a', entry: 'cmp.sp', definitions: ['strongarm_comp'], label: 'comparator, fast' },
      'cmp-b': { dir: 'units/cmp-b', entry: 'cmp.sp', definitions: ['strongarm_comp'], label: 'comparator, low power',
        uses: { dyn_latch: { unit: 'latch', definition: 'latch_v2' } } },
      latch: { dir: 'units/latch', entry: 'latch.sp', definitions: ['latch_v2'] },
    },
  }),
  'benches/tb/tb.sp': `* tb\nX1 a b c dut_fast\nX2 a b d dut_low_power\n${placed('X1', 'X2')}.end\n`,
  'units/cmp-a/cmp.sp': `* fast\n.subckt strongarm_comp inp inn out\nRA1 inp out 1k\nRA2 inn out 1k\n${placed('RA1', 'RA2')}.ends\n`,
  'units/cmp-b/cmp.sp': `* low power\n.subckt strongarm_comp inp inn out\nRB1 inp n1 10k\nXL n1 inn out dyn_latch\n${placed('RB1', 'XL')}.ends\n`,
  'units/latch/latch.sp': `* latch\n.subckt latch_v2 a b q\nRL a q 1k\nML q b 0 0 nch_lvt\n${placed('RL', 'ML')}.ends\n`,
  'notes.json': '{"not": "a library"}',
};

function fixtureFolder(files) {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-library-'));
  for (const [name, text] of Object.entries(files)) {
    const file = path.join(folder, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
  }
  return folder;
}

/** Choose File > Open Library Folder in the menu, as the user does, and `folder` in the chooser it shows. */
async function chooseFolder(page, folder) {
  const chooser = page.waitForEvent('filechooser');
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.locator('[data-id="open-library"]').click();
  // in WebKit the setting of a folder's files may never return, so it is not waited for long, as in project.spec.js
  const setting = (await chooser).setFiles(folder).catch(() => {});
  return Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
}

async function openLibrary(page, folder) {
  await page.route('https://rich-netlist.github.io/rnl-packages/**', (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  await chooseFolder(page, folder);
  await page.waitForFunction(() => window.viewer.doc && !document.body.classList.contains('busy'), null, { timeout: 30_000 });
}

/** The path of the entry shown, as the page's shell names it. */
const shown = (page) => page.evaluate(async () => window.viewer.doc && (await import('./open.js')).currentSource()?.path);
const crumbs = (page) => page.locator('#level-path .crumb').evaluateAll((all) => all.map((c) => c.textContent));
/** Select the instance named `name` and enter it, as E does. */
async function enter(page, name) {
  await page.evaluate(async (name) => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === 'instance' && x.name === name);
    (await import('./selection.js')).select(o);
    window.viewer.command('descend');
  }, name);
}
/** Wait until the page shows the entry at `entry` and has done loading it: a command given while it loads is not taken. */
async function shows(page, entry) {
  await expect.poll(() => shown(page)).toBe(entry);
  await expect.poll(() => page.evaluate(async () => (await import('./open.js')).isLoading())).toBe(false);
}

test('a library opens on its entry, its bound instances enter their units, and the unit of a shared name is told', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    await openLibrary(page, folder);
    const name = path.basename(folder);
    // the test bench, its two instances bound to the units' definitions of one name, with their ports
    await shows(page, `/${name}/benches/tb/tb.sp`);
    const bound = await page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.children).filter((c) => c.bound).map((c) => [c.instance, c.bound]));
    expect(bound).toEqual([
      ['X1', { entry: `/${name}/units/cmp-a/cmp.sp`, definition: 'strongarm_comp' }],
      ['X2', { entry: `/${name}/units/cmp-b/cmp.sp`, definition: 'strongarm_comp' }],
    ]);
    // no problem says a subcircuit is missing
    expect(await page.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === 'error').map((d) => d.message))).toEqual([]);

    // entering X1 opens the fast comparator, as an entry of its own, and the breadcrumb tells its unit
    await enter(page, 'X1');
    await shows(page, `/${name}/units/cmp-a/cmp.sp`);
    await expect.poll(async () => (await crumbs(page)).at(-1)).toContain('comparator, fast');
    expect(await page.evaluate(() => window.viewer.doc.levels[window.viewer.level].title)).toBe('strongarm_comp');

    // back, and into X2: the other unit's strongarm_comp, whose own instance is bound in turn, to a name it gives
    await page.evaluate(() => window.viewer.command('ascend'));
    await shows(page, `/${name}/benches/tb/tb.sp`);
    await enter(page, 'X2');
    await shows(page, `/${name}/units/cmp-b/cmp.sp`);
    await expect.poll(async () => (await crumbs(page)).at(-1)).toContain('comparator, low power');
    expect(await page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.children).filter((c) => c.bound).map((c) => c.bound.definition))).toEqual(['latch_v2']);

    // into the latch: a name only one unit defines has no unit beside it; its leaf is no missing subcircuit
    await enter(page, 'XL');
    await shows(page, `/${name}/units/latch/latch.sp`);
    await expect.poll(async () => (await crumbs(page)).at(-1)).toContain('latch_v2');
    expect((await crumbs(page)).at(-1)).not.toContain('comparator');
    expect(await page.evaluate(() => window.viewer.doc.diagnostics.filter((d) => /nch_lvt/.test(d.message)).map((d) => d.code))).toEqual([]);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('a comment on a subcircuit keeps its unit label and the alias it binds after downloading and reopening', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    await openLibrary(page, folder);
    const root = `/${path.basename(folder)}`;
    const entry = `${root}/units/cmp-b/cmp.sp`;
    await enter(page, 'X2');
    await shows(page, entry);
    await page.evaluate(async () => (await import('./comment-files.js')).writeComment({
      op: { op: 'add-comment', anchor: '#XL', text: 'Check this latch' },
    }));
    const check = async (file) => {
      await shows(page, file);
      expect((await crumbs(page)).at(-1)).toContain('comparator, low power');
      expect(await page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.children).filter((c) => c.bound).map((c) => c.bound.definition))).toEqual(['latch_v2']);
    };
    await check(entry + '.comment.rnl');
    const [download] = await Promise.all([page.waitForEvent('download'), page.keyboard.press('Control+s')]);
    expect(fs.readFileSync(await download.path(), 'utf8')).toContain('Check this latch');
    await page.locator('#comment-bar .comment-bar-open').click();
    await check(entry);
    await page.locator('#comment-bar .comment-bar-open').click();
    await check(entry + '.comment.rnl');
    await enter(page, 'XL');
    await shows(page, `${root}/units/latch/latch.sp`);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('New Window restores library aliases, labels and the route back to the parent', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    const root = `/${path.basename(folder)}`;
    await openLibrary(page, folder);
    await enter(page, 'X2');
    await shows(page, `${root}/units/cmp-b/cmp.sp`);
    const popup = page.waitForEvent('popup');
    await page.evaluate(() => { void window.viewer.command('new-window'); });
    const child = await popup;
    await child.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains('busy'));
    await expect.poll(async () => (await crumbs(child)).at(-1)).toContain('comparator, low power');
    await enter(child, 'XL');
    await shows(child, `${root}/units/latch/latch.sp`);
    await child.evaluate(() => window.viewer.command('ascend'));
    await shows(child, `${root}/units/cmp-b/cmp.sp`);
    await child.evaluate(() => window.viewer.command('ascend'));
    await shows(child, `${root}/benches/tb/tb.sp`);
    await enter(child, 'X1');
    await shows(child, `${root}/units/cmp-a/cmp.sp`);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('a folder without a library manifest says so, and opens nothing', async ({ page }) => {
  const folder = fixtureFolder({ 'top.sp': '* top\n.end\n', 'notes.json': '{"format": 1}' });
  try {
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(page.locator('#menubar')).toBeVisible();
    await chooseFolder(page, folder);
    await expect(page.getByRole('dialog')).toContainText('The folder has no library manifest');
    expect(await page.evaluate(() => window.viewer.doc)).toBeFalsy();
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});
