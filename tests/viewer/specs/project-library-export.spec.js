// Regression tests for Download Project ZIP consistency when two same-named format-2
// libraries coexist in one browser session (A/B order, swapped B/A order, child-file views,
// unedited raw bytes, edited drafts, explicit Include preservation, and unresolvable conflicts).
import { test, expect } from '../viewer.js';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

test.skip(!process.env.RNL_WEB_URL, 'the web site is not built');

const placed = (...names) => names.map((n, k) => `* @RNL { #${n} @PLACE(${k * 20}, 0) }\n`).join('');

function writeTree(dir, files) {
  for (const [name, value] of Object.entries(files)) {
    const file = path.join(dir, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, value);
  }
}

/** Independent Python ZIP verification: CRC check + raw bytes (base64) of every member. */
function unzip(file) {
  const out = execFileSync('python', ['-c',
    'import sys,zipfile,json,base64; z=zipfile.ZipFile(sys.argv[1]); assert z.testzip() is None; print(json.dumps({n:base64.b64encode(z.read(n)).decode() for n in z.namelist()}))',
    file], { maxBuffer: 32 << 20 });
  return JSON.parse(out.toString());
}
const rawBytes = (files, name) => Buffer.from(files[name], 'base64');
const text = (files, name) => rawBytes(files, name).toString('utf8');

async function start(page) {
  await page.route('https://rich-netlist.github.io/rnl-packages/**', (route) => route.abort());
  await page.addInitScript(() => Object.defineProperty(window, 'showSaveFilePicker', { value: undefined, configurable: true, writable: true }));
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
}

async function idle(page) {
  await expect.poll(() => page.evaluate(async () => {
    const { isLoading } = await import('./open.js');
    const { isLibraryChanging } = await import('./pool.js');
    return Boolean(window.viewer?.doc) && !document.body.classList.contains('busy') && !isLoading() && !isLibraryChanging();
  }), { timeout: 30_000 }).toBe(true);
}

async function chooseLibraryFolder(page, folder, expectedEntryText) {
  await expect.poll(() => page.evaluate(async () => {
    const { isLoading } = await import('./open.js');
    const { isLibraryChanging } = await import('./pool.js');
    return !document.body.classList.contains('busy') && !isLoading() && !isLibraryChanging();
  }), { timeout: 15_000 }).toBe(true);
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  const chooser = page.waitForEvent('filechooser');
  await page.locator('[data-id="open-library"]').click();
  const setting = (await chooser).setFiles(folder).catch(() => {});
  await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? ''), { timeout: 20_000 }).toMatch(expectedEntryText);
  await idle(page);
}

async function enter(page, instanceName, expectedTextOrFile) {
  await page.evaluate(async (name) => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === 'instance' && x.name === name);
    if (o < 0) throw new Error(`Instance ${name} not found`);
    (await import('./selection.js')).select(o);
    window.viewer.command('descend');
  }, instanceName);
  if (expectedTextOrFile instanceof RegExp) {
    await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? ''), { timeout: 15_000 }).toMatch(expectedTextOrFile);
  } else if (typeof expectedTextOrFile === 'string') {
    await expect.poll(() => page.evaluate(() => window.viewer?.doc?.file ?? ''), { timeout: 15_000 }).toBe(expectedTextOrFile);
  }
  await idle(page);
}

async function openOtherManifestUnit(page, titleText, unitId, expectedEntryText) {
  await page.locator('#tab-files').click();
  const card = page.locator('[data-group="manifests"] .lib-manifest').filter({ hasText: titleText });
  const row = card.locator(`[data-unit="${unitId}"] .lib-unit-open`);
  if (!(await row.isVisible())) await card.locator('.lib-unit-toggle').click();
  await row.click();
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? ''), { timeout: 15_000 }).toMatch(expectedEntryText);
  await idle(page);
}

async function downloadProject(page, label, beforeDownload = null) {
  const download = page.waitForEvent('download');
  await page.evaluate(() => { window.viewer.command('save-project'); });
  await page.locator('#write-display').waitFor();
  if (beforeDownload) await beforeDownload(page);
  await page.getByRole('dialog').getByRole('button', { name: 'Download', exact: true }).click();
  // Validation keeps the original selection dialog open until the ZIP is ready.
  const dialog = page.getByRole('dialog').filter({ hasNot: page.locator('.project-files') })
    .or(page.locator('.project-conflict'));
  const result = await Promise.race([download, dialog.waitFor().then(async () => { throw new Error(await dialog.innerText()); })]);
  const saved = path.join(test.info().outputDir, `${label}-${result.suggestedFilename()}`);
  await result.saveAs(saved);
  const files = unzip(saved);
  return { saved, files, manifest: JSON.parse(text(files, 'rnl-project.json')) };
}

function makeDualLibraryFixture(root) {
  const manifestBase = {
    format: 2,
    entries: ['tb'],
    units: {
      tb: { dir: 'tb', entry: 'main.sp', uses: { fast: 'a', slow: 'b' } },
      a: { dir: 'a', entry: 'cell.sp', definitions: ['cell'] },
      b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'] },
    },
  };
  const rawMainA = Buffer.from(`* A-test\r\nX1 a 0 fast\r\nX2 b 0 slow\r\n${placed('X1', 'X2').replace(/\n/g, '\r\n')}.end\r\n`);
  const rawCellBA = Buffer.concat([
    Buffer.from([0xef, 0xbb, 0xbf]),
    Buffer.from(`* A-two\r\n.subckt cell a b\r\nRB a b 2k\r\n${placed('RB').replace(/\n/g, '\r\n')}.ends\r\n`),
  ]);
  const dirA = path.join(root, 'projA', 'library');
  const dirB = path.join(root, 'projB', 'library');
  writeTree(dirA, {
    'rnl-library.json': JSON.stringify({ ...manifestBase, title: 'Project A' }),
    'tb/main.sp': rawMainA,
    'a/cell.sp': `* A-one\n.subckt cell a b\nRA a b 1k\n${placed('RA')}.ends\n`,
    'b/cell.sp': rawCellBA,
    'only-a.inc': Buffer.from('* only A\r\n'),
  });
  writeTree(dirB, {
    'rnl-library.json': JSON.stringify({ ...manifestBase, title: 'Project B' }),
    'tb/main.sp': `* B-test\nX1 a 0 fast\nX2 b 0 slow\n${placed('X1', 'X2')}.end\n`,
    'a/cell.sp': `* B-one\n.subckt cell a b\nRA a b 11k\n${placed('RA')}.ends\n`,
    'b/cell.sp': `* B-two\n.subckt cell a b\nRB a b 99k\n${placed('RB')}.ends\n`,
    'only-b.inc': '* only B\n',
  });
  return { dirA, dirB, rawMainA, rawCellBA };
}

test('Download Project exports only the active library A or B with raw bytes and explicit Include dependencies (A then B)', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-zip-ab-'));
  const { dirA, dirB, rawMainA, rawCellBA } = makeDualLibraryFixture(root);
  try {
    await start(page);
    await chooseLibraryFolder(page, dirA, /\* A-test/);
    await enter(page, 'X2', /RB a b 2k/);

    // Explicitly include an extra non-conflicting dependency that must survive in both archives.
    await page.locator('#include-input').setInputFiles([{ name: 'ext-model.inc', mimeType: 'text/plain', buffer: Buffer.from('* explicit model\n') }]);
    await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/ext-model.inc')), { timeout: 10_000 }).toBe(true);
    await idle(page);

    await chooseLibraryFolder(page, dirB, /\* B-test/);
    await page.locator('#tab-files').click();
    await page.locator('.lib-manifest[aria-current="true"] [data-unit="b"] .lib-unit-open').click();
    await expect.poll(() => page.evaluate(() => window.viewer.doc.files[0].text), { timeout: 15_000 }).toMatch(/RB a b 99k/);
    await idle(page);

    const zipB = await downloadProject(page, 'order-ab-B');
    expect(zipB.manifest.entry).toBe('library/b/cell.sp');
    expect(zipB.manifest.level).toBe('cell');
    expect(text(zipB.files, 'library/b/cell.sp')).toMatch(/RB a b 99k/);
    expect(text(zipB.files, 'library/tb/main.sp')).toMatch(/\* B-test/);
    expect(Object.hasOwn(zipB.files, 'library/only-b.inc')).toBe(true);
    expect(Object.hasOwn(zipB.files, 'library/only-a.inc')).toBe(false);
    expect(text(zipB.files, 'ext-model.inc')).toBe('* explicit model\n');
    expect(zipB.manifest.pool).toContain('ext-model.inc');

    // Return to Project A's unit b (unedited) and export Project A.
    await openOtherManifestUnit(page, 'Project A', 'b', /RB a b 2k/);

    const zipA = await downloadProject(page, 'order-ab-A');
    expect(zipA.manifest.entry).toBe('library/b/cell.sp');
    expect(zipA.manifest.level).toBe('cell');
    expect(rawBytes(zipA.files, 'library/b/cell.sp')).toEqual(rawCellBA);
    expect(rawBytes(zipA.files, 'library/tb/main.sp')).toEqual(rawMainA);
    expect(text(zipA.files, 'library/only-a.inc')).toBe('* only A\r\n');
    expect(Object.hasOwn(zipA.files, 'library/only-b.inc')).toBe(false);
    expect(text(zipA.files, 'ext-model.inc')).toBe('* explicit model\n');
    expect(zipA.manifest.pool).toContain('ext-model.inc');
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('Download Project stays isolated in swapped order (open B first, then A, return to B, then back to A)', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-zip-ba-'));
  const { dirA, dirB, rawMainA, rawCellBA } = makeDualLibraryFixture(root);
  try {
    await start(page);
    await chooseLibraryFolder(page, dirB, /\* B-test/);
    await enter(page, 'X2', /RB a b 99k/);

    await chooseLibraryFolder(page, dirA, /\* A-test/);
    await enter(page, 'X2', /RB a b 2k/);

    // Switch back to B (the earlier-opened library) and verify B exports B, not A.
    await openOtherManifestUnit(page, 'Project B', 'b', /RB a b 99k/);
    const zipB = await downloadProject(page, 'order-ba-B');
    expect(zipB.manifest.entry).toBe('library/b/cell.sp');
    expect(text(zipB.files, 'library/b/cell.sp')).toMatch(/RB a b 99k/);
    expect(text(zipB.files, 'library/tb/main.sp')).toMatch(/\* B-test/);
    expect(Object.hasOwn(zipB.files, 'library/only-b.inc')).toBe(true);
    expect(Object.hasOwn(zipB.files, 'library/only-a.inc')).toBe(false);

    // Switch back to A and verify A exports A with raw BOM/CRLF bytes.
    await openOtherManifestUnit(page, 'Project A', 'b', /RB a b 2k/);
    const zipA = await downloadProject(page, 'order-ba-A');
    expect(zipA.manifest.entry).toBe('library/b/cell.sp');
    expect(rawBytes(zipA.files, 'library/b/cell.sp')).toEqual(rawCellBA);
    expect(rawBytes(zipA.files, 'library/tb/main.sp')).toEqual(rawMainA);
    expect(Object.hasOwn(zipA.files, 'library/only-a.inc')).toBe(true);
    expect(Object.hasOwn(zipA.files, 'library/only-b.inc')).toBe(false);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('Download Project on a child-file view in library A preserves unedited raw bytes, edited text, and Open Project round-trip', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-zip-child-'));
  const manifest = {
    format: 2,
    entries: ['tb'],
    units: {
      tb: { dir: 'tb', entry: 'main.sp', uses: { slow: 'b' } },
      b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'] },
    },
  };
  const rawSubA = Buffer.concat([
    Buffer.from([0xef, 0xbb, 0xbf]),
    Buffer.from(`* A-sub\r\n.subckt sub a b\r\nRS a b 5k\r\n${placed('RS').replace(/\n/g, '\r\n')}.ends\r\n`),
  ]);
  const rawMainA = Buffer.from(`* A-top\r\n.include "sub.inc"\r\nX1 a 0 sub\r\nX2 b 0 slow\r\n${placed('X1', 'X2').replace(/\n/g, '\r\n')}.end\r\n`);
  const rawCellBA = Buffer.from(`* A-cell\r\n.subckt cell a b\r\nRB a b 2k\r\n${placed('RB').replace(/\n/g, '\r\n')}.ends\r\n`);
  const dirA = path.join(root, 'projA', 'library');
  const dirB = path.join(root, 'projB', 'library');
  writeTree(dirA, {
    'rnl-library.json': JSON.stringify({ ...manifest, title: 'Project A' }),
    'tb/main.sp': rawMainA,
    'tb/sub.inc': rawSubA,
    'b/cell.sp': rawCellBA,
  });
  writeTree(dirB, {
    'rnl-library.json': JSON.stringify({ ...manifest, title: 'Project B' }),
    'tb/main.sp': `* B-top\n.include "sub.inc"\nX1 a 0 sub\nX2 b 0 slow\n${placed('X1', 'X2')}.end\n`,
    'tb/sub.inc': `* B-sub\n.subckt sub a b\nRS a b 88k\n${placed('RS')}.ends\n`,
    'b/cell.sp': `* B-cell\n.subckt cell a b\nRB a b 99k\n${placed('RB')}.ends\n`,
  });
  try {
    await start(page);
    await chooseLibraryFolder(page, dirA, /\* A-top/);
    await enter(page, 'X1', 'sub.inc');

    await chooseLibraryFolder(page, dirB, /\* B-top/);
    await enter(page, 'X1', 'sub.inc');
    await expect.poll(() => page.evaluate(() => window.viewer.doc.files.find((f) => f.path === 'sub.inc')?.text)).toMatch(/RS a b 88k/);

    // Switch back to A's tb, descend into child file sub.inc (unedited), and export full ZIP.
    await openOtherManifestUnit(page, 'Project A', 'tb', /\* A-top/);
    await enter(page, 'X1', 'sub.inc');
    await expect.poll(() => page.evaluate(() => window.viewer.doc.files.find((f) => f.path === 'sub.inc')?.text)).toMatch(/RS a b 5k/);

    const zipRaw = await downloadProject(page, 'child-raw');
    expect(zipRaw.manifest.entry).toBe('library/tb/main.sp');
    expect(zipRaw.manifest.file).toBe('library/tb/sub.inc');
    expect(zipRaw.manifest.level).toBe('sub');
    expect(rawBytes(zipRaw.files, 'library/tb/sub.inc')).toEqual(rawSubA);
    expect(rawBytes(zipRaw.files, 'library/tb/main.sp')).toEqual(rawMainA);
    expect(rawBytes(zipRaw.files, 'library/b/cell.sp')).toEqual(rawCellBA);

    // Edit the child file (pending unapplied draft) and export again: edited sub.inc + unedited raw main/cell.
    await page.locator('#tab-netlist').click();
    await page.keyboard.press('Control+q');
    const area = page.locator('#source textarea:visible');
    await area.fill(`* A-sub-edited\n.subckt sub a b\nRS a b 15k\n${placed('RS')}.ends\n`);
    const zipEdited = await downloadProject(page, 'child-edited');
    expect(zipEdited.manifest.entry).toBe('library/tb/main.sp');
    expect(zipEdited.manifest.file).toBe('library/tb/sub.inc');
    expect(text(zipEdited.files, 'library/tb/sub.inc')).toMatch(/\* A-sub-edited[\s\S]*RS a b 15k/);
    expect(rawBytes(zipEdited.files, 'library/tb/main.sp')).toEqual(rawMainA);
    expect(rawBytes(zipEdited.files, 'library/b/cell.sp')).toEqual(rawCellBA);

    // Open Project round-trip of the unedited child-view ZIP restores A's sub (5k).
    await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(page.locator('#menubar')).toBeVisible();
    const chooser = page.waitForEvent('filechooser');
    await page.getByRole('menuitem', { name: 'File', exact: true }).click();
    await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await page.locator('[data-id="open-project"]').click();
    await (await chooser).setFiles(zipRaw.saved);
    await idle(page);
    await expect.poll(() => page.evaluate(() => window.viewer.doc.file)).toBe('sub.inc');
    expect(await page.evaluate(() => window.viewer.doc.files.find((f) => f.path === 'sub.inc')?.text)).toMatch(/RS a b 5k/);
    expect(await page.evaluate(() => window.viewer.doc.files[0].text)).toMatch(/\* A-top/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('Download Project surfaces an error dialog instead of silently exporting conflicting document files', async ({ page }) => {
  await start(page);
  await page.locator('#file-input').setInputFiles([
    { name: 'top.sp', mimeType: 'text/plain', buffer: Buffer.from('* top\n.include "dup.inc"\nR1 a 0 1k\n.end\n') },
    { name: 'dup.inc', mimeType: 'text/plain', buffer: Buffer.from('* local dup\n') },
  ]);
  await idle(page);
  let downloads = 0;
  page.on('download', () => downloads++);
  await page.evaluate(() => {
    window.viewer.doc.files.push({ path: '<pool>/dup.inc', name: 'dup.inc', text: '* pooled conflicting dup\n' });
    window.viewer.command('save-project');
  });
  const dialog = page.getByRole('dialog', { name: 'Download Project', exact: true });
  await expect(dialog).toContainText('Could not save the project:');
  await expect(dialog).toContainText('Conflicting document files at /dup.inc.');
  expect(downloads).toBe(0);
});

for (const mode of ['rawFolder', 'autoFolder', 'rawPool', 'autoPool']) {
  test(`P1-A (${mode}): root entry ZIP preserves pooled dependency bytes, pool order, and reopens with descend`, async ({ page }) => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), `rnl-p1a-${mode}-`));
    const rawShared = Buffer.from('\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n');
    const isFolder = mode.endsWith('Folder');
    const isExplicit = mode.startsWith('raw');
    const mainText = `* Title\n${isExplicit ? '.include "shared.inc"\n' : ''}X1 a 0 leaf\n.end\n`;
    try {
      await start(page);
      if (isFolder) {
        const pkgDir = path.join(root, 'pkg');
        writeTree(pkgDir, { 'shared.inc': rawShared });
        const setting = page.locator('#folder-input').setInputFiles(pkgDir).catch(() => {});
        await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
        await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/pkg/shared.inc')), { timeout: 15_000 }).toBe(true);
      } else {
        await page.locator('#include-input').setInputFiles([
          { name: 'shared.inc', mimeType: 'text/plain', buffer: rawShared },
          { name: 'keep.inc', mimeType: 'text/plain', buffer: Buffer.from('* spare\n') },
        ]);
        await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/shared.inc')), { timeout: 15_000 }).toBe(true);
      }
      await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(mainText) }]);
      await idle(page);

      const expectedSharedPath = isFolder ? 'pkg/shared.inc' : 'shared.inc';
      const zip = await downloadProject(page, `p1a-${mode}`);
      expect(zip.manifest.entry).toBe('main.sp');
      expect(rawBytes(zip.files, expectedSharedPath)).toEqual(rawShared);
      expect(zip.manifest.pool).toContain(expectedSharedPath);
      expect(zip.manifest.pool.indexOf(expectedSharedPath)).toBeLessThan(zip.manifest.pool.indexOf('main.sp'));
      if (!isFolder) expect(zip.manifest.pool).toContain('keep.inc');

      // Reopen the downloaded ZIP on a brand-new page and descend into X1 -> leaf (13k).
      await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
      await expect(page.locator('#menubar')).toBeVisible();
      const chooser = page.waitForEvent('filechooser');
      await page.getByRole('menuitem', { name: 'File', exact: true }).click();
      await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
      await page.locator('[data-id="open-project"]').click();
      await (await chooser).setFiles(zip.saved);
      await idle(page);

      const errors = await page.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === 'error').map((d) => d.message));
      expect(errors).toEqual([]);
      await enter(page, 'X1');
      await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe('leaf');
      expect(await page.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes('R2 a b 13k')))).toBe(true);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });
}

for (const mode of ['popFolder', 'popAuto', 'libPoolRaw', 'libPoolAuto']) {
  test(`P1-A (${mode}): New Window and cross-library pool dependencies stay in manifest.pool and descend after Open Project`, async ({ page }) => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), `rnl-p1a-${mode}-`));
    const rawShared = Buffer.from('\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n');
    const isLib = mode.startsWith('libPool');
    const isExplicit = mode === 'popFolder' || mode === 'libPoolRaw';
    const mainText = `* Title\n${isExplicit ? '.include "shared.inc"\n' : ''}X1 a 0 leaf\n.end\n`;
    try {
      await start(page);
      if (isLib) {
        const libDir = path.join(root, 'library');
        writeTree(libDir, {
          'rnl-library.json': JSON.stringify({ format: 2, entries: ['mod'], units: { mod: { dir: 'block', entry: 'shared.inc', definitions: ['leaf'] } } }),
          'block/shared.inc': rawShared,
        });
        await chooseLibraryFolder(page, libDir, /R2 a b 13k/);
      } else {
        const pkgDir = path.join(root, 'pkg');
        writeTree(pkgDir, { 'shared.inc': rawShared });
        const setting = page.locator('#folder-input').setInputFiles(pkgDir).catch(() => {});
        await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
        await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/pkg/shared.inc')), { timeout: 15_000 }).toBe(true);
      }
      await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(mainText) }]);
      await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/X1 a 0 leaf/);
      await idle(page);

      let activePage = page;
      if (!isLib) {
        const popupWait = page.waitForEvent('popup');
        await page.evaluate(() => window.viewer.command('new-window'));
        activePage = await popupWait;
        await expect(activePage.locator('#menubar')).toBeVisible();
        await activePage.evaluate(() => Object.defineProperty(window, 'showSaveFilePicker', { value: undefined, configurable: true, writable: true }));
        await idle(activePage);
      }

      const expectedSharedPath = isLib ? 'library/block/shared.inc' : 'pkg/shared.inc';
      const zip = await downloadProject(activePage, `p1a-${mode}`);
      expect(zip.manifest.entry).toBe('main.sp');
      expect(zip.manifest.pool).toContain(expectedSharedPath);
      expect(zip.manifest.pool.indexOf(expectedSharedPath)).toBeLessThan(zip.manifest.pool.indexOf('main.sp'));
      if (isLib) {
        expect(rawBytes(zip.files, expectedSharedPath)).toEqual(rawShared);
        expect(Object.hasOwn(zip.files, 'library/rnl-library.json')).toBe(false);
      }

      // Open the downloaded ZIP in a fresh page and verify 0 errors + descend into X1 -> leaf (13k).
      await activePage.goto(`${process.env.RNL_WEB_URL}/index.html`);
      await expect(activePage.locator('#menubar')).toBeVisible();
      const chooser = activePage.waitForEvent('filechooser');
      await activePage.getByRole('menuitem', { name: 'File', exact: true }).click();
      await activePage.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
      await activePage.locator('[data-id="open-project"]').click();
      await (await chooser).setFiles(zip.saved);
      await idle(activePage);

      const errors = await activePage.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === 'error').map((d) => d.message));
      expect(errors).toEqual([]);
      await enter(activePage, 'X1');
      await expect.poll(() => activePage.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe('leaf');
      expect(await activePage.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes('R2 a b 13k')))).toBe(true);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });
}

for (const mode of ['rowFull', 'rowAutoCut', 'rowDraftCut', 'rowPopAuto', 'rowNested']) {
  test(`fromPool (${mode}): entry opened via Files keeps unprefixed pool deps, raw BOM/CRLF bytes, pool order, and descends after Open Project`, async ({ page }) => {
    const root = fs.mkdtempSync(path.join(os.tmpdir(), `rnl-frompool-${mode}-`));
    const rawShared = Buffer.from('\ufeff* cell\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n');
    const rawMore = Buffer.from('\ufeff* mid\r\n.include "shared.inc"\r\n');
    const plain = '* Title\nR1 a 0 1k\n.end\n';
    const isAuto = mode === 'rowAutoCut' || mode === 'rowPopAuto';
    const isDraft = mode === 'rowDraftCut';
    const isNested = mode === 'rowNested';
    const finalEntry = isNested
      ? '* Title\n.include "more.inc"\nX1 a 0 leaf\n.end\n'
      : `* Title\n${isAuto ? '' : '.include "shared.inc"\n'}X1 a 0 leaf\n.end\n`;
    try {
      await start(page);
      const pkgDir = path.join(root, 'pkg');
      writeTree(pkgDir, { 'shared.inc': rawShared });
      const setting = page.locator('#folder-input').setInputFiles(pkgDir).catch(() => {});
      await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
      await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/pkg/shared.inc')), { timeout: 15_000 }).toBe(true);

      const includes = [
        ...(isNested ? [{ name: 'more.inc', mimeType: 'text/plain', buffer: rawMore }] : []),
        { name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(isDraft ? plain : finalEntry) },
        { name: 'keep.inc', mimeType: 'text/plain', buffer: Buffer.from('* spare\n') },
      ];
      await page.locator('#include-input').setInputFiles(includes);
      await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/keep.inc')), { timeout: 15_000 }).toBe(true);

      // Open main.sp from the Files row so source.fromPool is true and doc.files uses unprefixed paths.
      await page.locator('#tab-files').click();
      await page.locator('.pool-row[data-path="/main.sp"] .pool-open').click();
      await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/\* Title/);
      await idle(page);

      if (isDraft) {
        await page.locator('#tab-netlist').click();
        await page.keyboard.press('Control+q');
        await page.locator('#source textarea:visible').fill(finalEntry);
        await idle(page);
      } else {
        await enter(page, 'X1');
        await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe('leaf');
        await page.locator('#tab-files').click();
        await page.locator('.pool-row[data-path="/main.sp"] .pool-open').click();
        await idle(page);
      }

      let activePage = page;
      if (mode === 'rowPopAuto') {
        const popupWait = page.waitForEvent('popup');
        await page.evaluate(() => window.viewer.command('new-window'));
        activePage = await popupWait;
        await expect(activePage.locator('#menubar')).toBeVisible();
        await activePage.evaluate(() => Object.defineProperty(window, 'showSaveFilePicker', { value: undefined, configurable: true, writable: true }));
        await idle(activePage);
      }

      const cutExtras = mode !== 'rowFull'
        ? async (p) => {
            for (const box of await p.locator('.extra .project-file input').all()) await box.uncheck();
          }
        : null;
      const zip = await downloadProject(activePage, `frompool-${mode}`, cutExtras);
      expect(zip.manifest.entry).toBe('main.sp');
      expect(rawBytes(zip.files, 'pkg/shared.inc')).toEqual(rawShared);
      if (isNested) expect(rawBytes(zip.files, 'more.inc')).toEqual(rawMore);
      const expectedPool = isNested
        ? ['pkg/shared.inc', 'more.inc', 'main.sp']
        : mode === 'rowFull'
          ? ['pkg/shared.inc', 'main.sp', 'keep.inc']
          : ['pkg/shared.inc', 'main.sp'];
      expect(zip.manifest.pool).toEqual(expectedPool);

      // Fresh Open Project must resolve shared.inc / leaf cleanly with 0 errors and descend to 13k.
      await activePage.goto(`${process.env.RNL_WEB_URL}/index.html`);
      await expect(activePage.locator('#menubar')).toBeVisible();
      const chooser = activePage.waitForEvent('filechooser');
      await activePage.getByRole('menuitem', { name: 'File', exact: true }).click();
      await activePage.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
      await activePage.locator('[data-id="open-project"]').click();
      await (await chooser).setFiles(zip.saved);
      await idle(activePage);

      const errors = await activePage.evaluate(() => window.viewer.doc.diagnostics.filter((d) => d.severity === 'error').map((d) => d.message));
      expect(errors).toEqual([]);
      await enter(activePage, 'X1');
      await expect.poll(() => activePage.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe('leaf');
      expect(await activePage.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes('R2 a b 13k')))).toBe(true);
    } finally {
      fs.rmSync(root, { recursive: true, force: true });
    }
  });
}

test('fromPool control: ordinary non-fromPool entry keeps its own same-named sibling over pool Include', async ({ page }) => {
  const poolShared = Buffer.from('\ufeff* pool 13k\r\n.subckt leaf a b\r\nR2 a b 13k\r\n.ends\r\n');
  const ownShared = Buffer.from('\ufeff* owned 23k\r\n.subckt leaf a b\r\nR2 a b 23k\r\n.ends\r\n');
  const mainText = '* Title\n.include "shared.inc"\nX1 a 0 leaf\n.end\n';

  await start(page);
  await page.locator('#include-input').setInputFiles([{ name: 'shared.inc', mimeType: 'text/plain', buffer: poolShared }]);
  await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/shared.inc'))).toBe(true);
  await page.locator('#file-input').setInputFiles([
    { name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(mainText) },
    { name: 'shared.inc', mimeType: 'text/plain', buffer: ownShared },
  ]);
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/X1 a 0 leaf/);
  await idle(page);

  const zip = await downloadProject(page, 'ordinary-own-sibling');
  expect(rawBytes(zip.files, 'shared.inc')).toEqual(ownShared);
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  const chooser = page.waitForEvent('filechooser');
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  await page.locator('[data-id="open-project"]').click();
  await (await chooser).setFiles(zip.saved);
  await idle(page);
  await enter(page, 'X1');
  await expect.poll(() => page.evaluate(() => window.viewer.doc.levels[window.viewer.level]?.title)).toBe('leaf');
  expect(await page.evaluate(() => window.viewer.doc.files.some((f) => f.text.includes('R2 a b 23k')))).toBe(true);
});

for (const mode of ['zipBorrow', 'zipPair', 'zipCreated', 'zipPopup', 'zipMissing']) {
  test(`P1-B (${mode}): B's exported ZIP never carries A's review sidecar after fresh Open Project`, async ({ page }) => {
    const plainA = '* Title\nR1 a 0 1k\n.end\n';
    const plainB = '* Title\nR1 a 0 99k\n.end\n';
    const sideName = 'main.sp.comment.rnl';
    const sideReview = '* A 1k REVIEW\n.include "main.sp"\n* @RNL(type="comment", id="memo", text="A 1k only") {}\n';

    await start(page);
    if (mode === 'zipBorrow') {
      await page.locator('#include-input').setInputFiles([{ name: sideName, mimeType: 'text/plain', buffer: Buffer.from(sideReview) }]);
      await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/main.sp.comment.rnl'))).toBe(true);
      await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainA) }]);
      await idle(page);
      await expect(page.locator('#comment-bar button').first()).toBeVisible();
      await page.locator('#comment-bar button').first().click();
      await idle(page);
      await page.locator('#comment-bar button').first().click();
      await idle(page);
    } else if (mode === 'zipPair') {
      await page.locator('#include-input').setInputFiles([
        { name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainA) },
        { name: sideName, mimeType: 'text/plain', buffer: Buffer.from(sideReview) },
      ]);
      await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/main.sp.comment.rnl'))).toBe(true);
      await page.locator('#tab-files').click();
      await page.locator('.pool-row[data-path="/main.sp.comment.rnl"] .pool-open').click();
      await idle(page);
      await expect(page.locator('#comment-bar button').first()).toBeVisible();
      await page.locator('#comment-bar button').first().click();
      await idle(page);
    } else if (mode === 'zipMissing') {
      await page.locator('#file-input').setInputFiles([{ name: sideName, mimeType: 'text/plain', buffer: Buffer.from(sideReview) }]);
      await idle(page);
    } else {
      await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainA) }]);
      await idle(page);
      await page.evaluate(() => window.viewer.command('comment-selection'));
      const box = page.locator('#comment-float');
      if (await box.getByText('Skip', { exact: true }).isVisible()) await box.getByText('Skip', { exact: true }).click();
      await box.locator('textarea').fill('A 1k only');
      await box.locator('textarea').press('Control+Enter');
      await page.locator('dialog[open]').getByRole('button', { name: 'Choose', exact: true }).click();
      await idle(page);
      const savedSide = page.waitForEvent('download');
      await page.keyboard.press('Control+s');
      await savedSide;
      await idle(page);
    }

    // Open B (99k, same filename main.sp, no sidecar).
    await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainB) }]);
    await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/R1 a 0 99k/);
    await idle(page);

    let activePage = page;
    if (mode === 'zipPopup') {
      const popupWait = page.waitForEvent('popup');
      await page.evaluate(() => window.viewer.command('new-window'));
      activePage = await popupWait;
      await expect(activePage.locator('#menubar')).toBeVisible();
      await activePage.evaluate(() => Object.defineProperty(window, 'showSaveFilePicker', { value: undefined, configurable: true, writable: true }));
      await idle(activePage);
    }

    const zipB = await downloadProject(activePage, `p1b-${mode}-B`);
    expect(zipB.manifest.entry).toBe('main.sp');
    expect(text(zipB.files, 'main.sp')).toMatch(/R1 a 0 99k/);
    expect(Object.hasOwn(zipB.files, sideName)).toBe(false);

    // Reopen B's ZIP in a fresh page: B must have no comment bar and no A sidecar.
    await activePage.goto(`${process.env.RNL_WEB_URL}/index.html`);
    await expect(activePage.locator('#menubar')).toBeVisible();
    const chooser = activePage.waitForEvent('filechooser');
    await activePage.getByRole('menuitem', { name: 'File', exact: true }).click();
    await activePage.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
    await activePage.locator('[data-id="open-project"]').click();
    await (await chooser).setFiles(zipB.saved);
    await idle(activePage);
    expect(await activePage.evaluate(() => window.viewer.doc.files[0].text)).toMatch(/R1 a 0 99k/);
    await expect(activePage.locator('#comment-bar button')).toHaveCount(0);

    // For zipPair, also verify exporting while directly viewing A's paired sidecar keeps A's 1k + sidecar intact.
    if (mode === 'zipPair') {
      await start(page);
      await page.locator('#include-input').setInputFiles([
        { name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainA) },
        { name: sideName, mimeType: 'text/plain', buffer: Buffer.from(sideReview) },
      ]);
      await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/main.sp.comment.rnl'))).toBe(true);
      await page.locator('#file-input').setInputFiles([{ name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from(plainB) }]);
      await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/R1 a 0 99k/);
      await idle(page);
      await page.locator('#tab-files').click();
      await page.locator('.pool-row[data-path="/main.sp.comment.rnl"] .pool-open').click();
      await idle(page);
      const zipA = await downloadProject(page, 'p1b-zipPair-A');
      expect(text(zipA.files, 'main.sp')).toMatch(/R1 a 0 1k/);
      expect(text(zipA.files, sideName)).toMatch(/A 1k only/);
    }
  });
}

test('projectContents exposes final-name requires, required flags, and <temporary>/ clipboard path', async ({ page }) => {
  await start(page);
  await page.locator('#include-input').setInputFiles([
    { name: 'used.inc', mimeType: 'text/plain', buffer: Buffer.from('* used\n.subckt leaf a b\nR2 a b 13k\n.ends\n') },
    { name: 'unused.inc', mimeType: 'text/plain', buffer: Buffer.from('* unused\n') },
  ]);
  await expect.poll(() => page.evaluate(async () => (await import('./pool.js')).poolSnapshot().some((i) => i.path === '/unused.inc'))).toBe(true);
  await page.locator('#file-input').setInputFiles([
    { name: 'other.sp', mimeType: 'text/plain', buffer: Buffer.from('* other\nR9 x 0 5k\n.end\n') },
    { name: 'other.sp.comment.rnl', mimeType: 'text/plain', buffer: Buffer.from('* notes\n.include "other.sp"\n') },
  ]);
  await idle(page);
  await page.evaluate(async () => {
    const { openSource } = await import('./open.js');
    await openSource({ name: 'clipboard.sp', text: '* clip\nR8 a 0 3k\n.end\n', temporary: true }, false, undefined, false, null, null, true);
  });
  await idle(page);
  await page.locator('#file-input').setInputFiles([
    { name: 'main.sp', mimeType: 'text/plain', buffer: Buffer.from('* top\n.include "used.inc"\nX1 a 0 leaf\n.end\n') },
    { name: 'extra.sp', mimeType: 'text/plain', buffer: Buffer.from('* sibling unused\n') },
  ]);
  const picker = page.locator('dialog[open]');
  await picker.getByRole('option', { name: 'main.sp', exact: true }).click();
  await picker.getByRole('button', { name: 'Open', exact: true }).click();
  await expect.poll(() => page.evaluate(() => window.viewer?.doc?.files?.[0]?.text ?? '')).toMatch(/X1 a 0 leaf/);
  await idle(page);

  const summary = await page.evaluate(async () => {
    const { projectContents } = await import('./project.js');
    const c = projectContents();
    return {
      entry: c.entry,
      entries: c.entries.map((e) => ({ name: e.name, path: e.path, required: e.required, requires: e.requires ?? null })),
    };
  });
  const byName = Object.fromEntries(summary.entries.map((e) => [e.name, e]));
  expect(summary.entry).toBe('main.sp');
  expect(byName['main.sp']).toEqual({ name: 'main.sp', path: '/main.sp', required: true, requires: ['used.inc'] });
  expect(byName['used.inc']).toEqual({ name: 'used.inc', path: '/used.inc', required: true, requires: null });
  expect(byName['extra.sp']).toEqual({ name: 'extra.sp', path: '/extra.sp', required: false, requires: null });
  expect(byName['unused.inc']).toEqual({ name: 'unused.inc', path: '/unused.inc', required: false, requires: null });
  expect(byName['other.sp']).toEqual({ name: 'other.sp', path: '/other.sp', required: false, requires: null });
  expect(byName['other.sp.comment.rnl']).toEqual({ name: 'other.sp.comment.rnl', path: '/other.sp.comment.rnl', required: false, requires: ['other.sp'] });
  expect(byName['temporary/clipboard.sp']).toEqual({ name: 'temporary/clipboard.sp', path: '<temporary>/clipboard.sp', required: false, requires: null });
});
