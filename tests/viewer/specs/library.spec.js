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
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await selectFolder(page, page.locator('[data-id="open-library"]'), folder);
}

async function selectFolder(page, button, folder) {
  const chooser = page.waitForEvent('filechooser');
  await button.click();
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

test('the Library identifies manifests and their units without adding any unopened files', async ({ page }) => {
  const first = fixtureFolder(FILES);
  const second = fixtureFolder({ ...FILES, 'library.json': JSON.stringify({
    ...JSON.parse(FILES['library.json']), title: { en: 'Second library' }, entries: ['tb', 'cmp-b'],
  }) });
  try {
    await openLibrary(page, first);
    const root = '/' + path.basename(first);
    const entry = `${root}/benches/tb/tb.sp`;
    await shows(page, entry);
    const manifests = page.locator('[data-group="manifests"]');
    const current = manifests.locator('.lib-manifest[aria-current="true"]');
    const files = page.locator('#pool-list .pool-row');
    const units = current.locator('.lib-unit');
    await page.locator('#tab-files').click();
    await expect(current).toContainText('Comparators');
    await expect(current.locator('.lib-manifest-path')).toHaveText(`${root}/library.json`);
    await expect(current).toContainText('Current unit: tb');
    await expect(files).toHaveCount(0);
    await expect(units).toHaveCount(4);
    await expect(units.first()).toContainText('Current');
    await expect(current.locator('.format-chip')).toHaveCount(1);
    // Even the single-entry library can be reopened. Cancelling leaves it in place.
    await current.locator('.lib-manifest-pick').press('Enter');
    await expect(page.getByRole('option')).toHaveCount(1);
    await page.keyboard.press('Escape');
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await shows(page, entry);
    const toggle = current.locator('.lib-unit-toggle');
    await toggle.press('Space');
    await expect(units.first()).toBeHidden();
    await toggle.press('Enter');
    await expect(units.first()).toBeVisible();
    expect(await page.evaluate(async () => (await import('./pool.js')).librarySnapshot().items.filter(i => !i.builtin).length)).toBe(1);
    // Same filename in two different units. Opening one directly must retain its alias to the latch.
    const cmp = current.locator('[data-unit="cmp-b"]');
    await expect(cmp).toContainText('On demand');
    await cmp.locator('.pool-open').press('Enter');
    await shows(page, `${root}/units/cmp-b/cmp.sp`);
    await page.locator('#tab-files').click();
    await expect(current.locator('.lib-current-unit')).toContainText('comparator, low power');
    await expect(current.locator('[data-unit="tb"]')).toContainText('Opened');
    await expect(current.locator('.format-chip')).toHaveCount(2);
    await expect(files).toHaveCount(0);
    await enter(page, 'XL');
    await shows(page, `${root}/units/latch/latch.sp`);
    await page.evaluate(() => window.viewer.command('ascend'));
    await shows(page, `${root}/units/cmp-b/cmp.sp`);

    await chooseFolder(page, second);
    await page.getByRole('option', { name: 'tb', exact: true }).dblclick();
    const next = '/' + path.basename(second);
    await shows(page, `${next}/benches/tb/tb.sp`);
    await page.locator('#tab-files').click();
    await expect(manifests.locator('.lib-manifest')).toHaveCount(2);
    await expect(current).toContainText('Second library');
    await expect(current.locator('.lib-manifest-path')).toHaveText(`${next}/library.json`);
    await current.locator('.lib-manifest-pick').click();
    await page.getByRole('option', { name: 'comparator, low power' }).dblclick();
    await shows(page, `${next}/units/cmp-b/cmp.sp`);
    await page.locator('#tab-files').click();
    await expect(cmp).toHaveAttribute('aria-current', 'true');
    await expect(files).toHaveCount(0);
    const other = manifests.locator('.lib-manifest').filter({ hasText: 'Comparators' });
    await expect(other.locator('.lib-unit-toggle')).toHaveAttribute('aria-expanded', 'true');
    await other.locator('[data-unit="tb"] .pool-open').click();
    await shows(page, entry);
    await page.locator('#tab-files').click();
    const inactive = manifests.locator('.lib-manifest').filter({ hasText: 'Second library' });
    await inactive.locator('.lib-unit-toggle').click();
    for (const count of [1, 0]) {
      await inactive.getByRole('button', { name: /^Exclude/ }).first().click();
      await expect(inactive.locator('.format-chip')).toHaveCount(count);
      await shows(page, entry);
    }
    await expect(manifests.locator('.lib-manifest')).toHaveCount(1);
    await expect(current).toContainText('Comparators');
  } finally {
    for (const folder of [first, second]) fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('a directly opened manifest identifies the library, a plain file in its folder does not', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    await openLibrary(page, folder);
    const root = '/' + path.basename(folder);
    await shows(page, `${root}/benches/tb/tb.sp`);
    // Supply the manifest and file reader a native shell returns, using the real web folder's files.
    await page.evaluate(async () => {
      const { currentSource, openChosen } = await import('./open.js');
      const { library } = (await import('./units.js')).unitOf(currentSource());
      const { shell } = await import('./shell.js');
      const path = library.root + '/custom.json';
      shell.libraryManifest = async file => file === path
        ? { text: JSON.stringify({ ...library.json, title: undefined }), sourceFor: library.sourceFor } : null;
      await openChosen({ path, name: 'custom.json' });
    });
    await page.locator('#tab-files').click();
    await expect(page.locator('.lib-manifest-path')).toHaveText([`${root}/custom.json`, `${root}/library.json`]);
    await expect(page.locator('.lib-current-unit')).toHaveText('Current unit: tb');
    await page.evaluate(async () => {
      const { currentSource, openChosen } = await import('./open.js');
      const { library } = (await import('./units.js')).unitOf(currentSource());
      await openChosen(library.sourceFor(library.entryPath('tb')));
    });
    await shows(page, `${root}/benches/tb/tb.sp`);
    await expect(page.locator('.lib-current-unit')).toHaveCount(0);
    await expect(page.locator('#pool-list .pool-row.current')).toHaveCount(1);
    await expect(page.locator('.lib-manifest')).toHaveCount(2);
    expect(await page.evaluate(async () => (await import('./pool.js')).librarySnapshot().items.filter(i => !i.builtin).length)).toBe(1);
    await page.locator('#tab-files').click();
    const custom = page.locator('.lib-manifest').filter({ hasText: 'custom.json' });
    await custom.locator('.lib-unit-toggle').click();
    await custom.locator('[data-unit="tb"] .pool-open').click();
    await expect(custom.locator('.lib-current-unit')).toHaveText('Current unit: tb');
    await expect(page.locator('#pool-list .pool-row')).toHaveCount(1);
    await expect(page.locator('#pool-list .pool-row.current')).toHaveCount(0);
    await expect(page.locator('.lib-unit.current')).toHaveCount(1);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('cancelling a change of unit keeps the unsaved editor and entry', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    await openLibrary(page, folder);
    const entry = `/${path.basename(folder)}/benches/tb/tb.sp`;
    await shows(page, entry);
    await page.locator('#tab-netlist').click();
    await page.keyboard.press('Control+q');
    const editor = page.locator('#source textarea:visible');
    await editor.fill(FILES['benches/tb/tb.sp'] + '* pending\n');
    await page.locator('#tab-files').click();
    await page.locator('.lib-manifest-pick').click();
    await page.getByRole('option', { name: 'tb', exact: true }).dblclick();
    await page.getByRole('dialog', { name: 'Changes Not Saved' }).getByText('Cancel').click();
    await page.locator('[data-unit="cmp-a"] .pool-open').click();
    await page.getByRole('dialog', { name: 'Changes Not Saved' }).getByText('Cancel').click();
    await shows(page, entry);
    await expect(page.locator('[data-unit="cmp-a"]')).toContainText('On demand');
    await page.locator('#tab-netlist').click();
    await expect(editor).toHaveValue(/pending/);
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

for (const name of ['rnl.lib.json', 'devices.rnl.lib.json', 'rnl-library.json']) {
  test(`Open File recognizes ${name} and opens only that library from the chosen folder`, async ({ page }) => {
    const folder = fixtureFolder({ ...FILES, [name]: FILES['library.json'] });
    try {
      await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
      const chooser = page.waitForEvent('filechooser');
      await page.getByRole('menuitem', { name: 'File', exact: true }).click();
      await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
      await page.locator('[data-id="open"]').click();
      const files = await chooser;
      expect(files.isMultiple()).toBe(true);
      const accepted = await page.locator('#file-input').evaluate((el) => el.accept.split(','));
      expect(accepted).toEqual(expect.arrayContaining(['.sp', '.scs', '.rnl', '.inc', '.rnl.lib.json', '.rnl.json']));
      expect(accepted.filter((type) => type.endsWith('json'))).toEqual(['.rnl.lib.json', '.rnl.json']);
      await files.setFiles(path.join(folder, name));
      await expect(page.getByRole('dialog')).toContainText(name);
      await selectFolder(page, page.getByRole('button', { name: 'Choose Folder' }), folder);
      await shows(page, `/${path.basename(folder)}/benches/tb/tb.sp`);
      expect(await page.evaluate(() => window.viewer.doc.levels.flatMap((l) => l.children).filter((c) => c.bound).length)).toBe(2);
    } finally {
      fs.rmSync(folder, { recursive: true, force: true });
    }
  });
}

test('Open File already advertises netlist and library suffixes before the WebAssembly core finishes loading', async ({ page }) => {
  let releaseWasm;
  const wasmBlocked = new Promise((resolve) => { releaseWasm = resolve; });
  await page.route('**/core/rnl_runtime_wasm.wasm', async (route) => {
    await wasmBlocked;
    await route.continue().catch(() => {});
  });
  try {
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`, { waitUntil: 'domcontentloaded' });
    await expect(page.locator('#menubar')).toBeVisible();
    const chooser = page.waitForEvent('filechooser');
    await page.getByRole('menuitem', { name: 'File', exact: true }).click();
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await page.locator('[data-id="open"]').click();
    const files = await chooser;
    expect(files.isMultiple()).toBe(true);
    const accepted = await page.locator('#file-input').evaluate((el) => el.accept.split(','));
    expect(accepted).toEqual(expect.arrayContaining(['.sp', '.scs', '.rnl', '.inc', '.rnl.lib.json', '.rnl.json']));
    expect(accepted.filter((type) => type.endsWith('json'))).toEqual(['.rnl.lib.json', '.rnl.json']);
  } finally {
    releaseWasm();
    await page.unrouteAll({ behavior: 'ignoreErrors' });
  }
});

test('dropping a manifest rejects a different library with the same file name', async ({ page }) => {
  const folder = fixtureFolder(FILES);
  try {
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(page.locator('#menubar')).toBeVisible();
    const dataTransfer = await page.evaluateHandle((text) => {
      const transfer = new DataTransfer();
      transfer.items.add(new File([text], 'library.json'));
      return transfer;
    }, FILES['library.json'].replace('Comparators', 'Other units'));
    await page.dispatchEvent('#app', 'drop', { dataTransfer });
    await selectFolder(page, page.getByRole('button', { name: 'Choose Folder' }), folder);
    await expect(page.getByRole('dialog')).toContainText('does not contain the same library.json');
    expect(await page.evaluate(() => window.viewer.doc)).toBeFalsy();
  } finally {
    fs.rmSync(folder, { recursive: true, force: true });
  }
});

test('Open File leaves unrelated JSON alone and validates units before requesting a folder', async ({ page }) => {
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  const input = page.locator('#file-input');
  const open = (text) => input.setInputFiles({ name: 'rnl-library.json', mimeType: 'application/json', buffer: Buffer.from(text) });
  await open(FILES['notes.json']);
  await shows(page, '/rnl-library.json');
  await open('{"format":2,"units":{}}');
  await expect(page.getByRole('dialog')).toContainText('The manifest has no units');
  expect(await shown(page)).toBe('/rnl-library.json');
});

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
    await expect(child.locator('#pool-list .pool-row')).toHaveCount(0);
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
