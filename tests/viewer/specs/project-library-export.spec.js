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

async function downloadProject(page, label) {
  const download = page.waitForEvent('download');
  await page.evaluate(() => { window.viewer.command('save-project'); });
  await page.locator('#write-display').waitFor();
  await page.getByRole('dialog').getByRole('button', { name: 'Download', exact: true }).click();
  const dialog = page.getByRole('dialog');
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
