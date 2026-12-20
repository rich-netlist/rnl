// Regression tests for P1-3 (cross-project same-named library folders and machine manifest reloads)
// and P2-2 (multi-unit shared-entry downstream bindings, recursive same-path bindings, direct open & return).
import { test, expect } from '../viewer.js';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

test.skip(!process.env.RNL_WEB_URL, 'the web site is not built');

const placed = (...names) => names.map((n, k) => `* @RNL { #${n} @PLACE(${k * 20}, 0) }\n`).join('');

function writeTree(dir, files) {
  for (const [name, text] of Object.entries(files)) {
    const file = path.join(dir, name);
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(file, text);
  }
}

async function chooseFolder(page, folder) {
  await page.getByRole('menuitem', { name: 'File', exact: true }).click();
  await page.locator('#menubar .menu-item.opens', { hasText: 'Open' }).hover();
  const chooser = page.waitForEvent('filechooser');
  await page.locator('[data-id="open-library"]').click();
  const setting = (await chooser).setFiles(folder).catch(() => {});
  await Promise.race([setting, new Promise((resolve) => setTimeout(resolve, 3000))]);
}

async function openLibrary(page, folder) {
  await page.route('https://rich-netlist.github.io/rnl-packages/**', (route) => route.abort());
  await page.goto(`${process.env.RNL_WEB_URL}/index.html`);
  await expect(page.locator('#menubar')).toBeVisible();
  await chooseFolder(page, folder);
  await page.waitForFunction(() => window.viewer?.doc && !document.body.classList.contains('busy'), null, { timeout: 30_000 });
}

const state = (page) => page.evaluate(async () => {
  const { currentSource, isLoading } = await import('./open.js');
  const { unitOf } = await import('./units.js');
  const src = currentSource();
  return {
    loading: isLoading(),
    path: src?.path ?? null,
    unit: unitOf(src)?.id ?? null,
    text: window.viewer?.doc?.files?.[0]?.text ?? '',
  };
});

async function expectUnit(page, expectedUnit, expectedTextPattern) {
  await expect.poll(async () => {
    const s = await state(page);
    return !s.loading && s.unit === expectedUnit;
  }, { timeout: 15_000 }).toBe(true);
  if (expectedTextPattern) {
    const s = await state(page);
    expect(s.text).toMatch(expectedTextPattern);
  }
}

async function enter(page, instanceName) {
  await page.evaluate(async (name) => {
    const o = window.viewer.doc.objects.findIndex((x) => x.kind === 'instance' && x.name === name);
    if (o < 0) throw new Error(`Instance ${name} not found`);
    (await import('./selection.js')).select(o);
    window.viewer.command('descend');
  }, instanceName);
}

test('P1-3: two different projects with the same library folder name stay isolated in the Library pane', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-p13-'));
  const dirA = path.join(root, 'projA', 'library');
  const dirB = path.join(root, 'projB', 'library');
  const manifest = {
    format: 2,
    entries: ['tb'],
    units: {
      tb: { dir: 'tb', entry: 'main.sp', uses: { fast: 'a', slow: 'b' } },
      a: { dir: 'a', entry: 'cell.sp', definitions: ['cell'] },
      b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'] },
    },
  };
  const filesA = {
    'rnl-library.json': JSON.stringify({ ...manifest, title: 'Project A' }),
    'tb/main.sp': `* A-test\nX1 a 0 fast\nX2 b 0 slow\n${placed('X1', 'X2')}.end\n`,
    'a/cell.sp': `* A-one\n.subckt cell a b\nRA a b 1k\n${placed('RA')}.ends\n`,
    'b/cell.sp': `* A-two\n.subckt cell a b\nRB a b 2k\n${placed('RB')}.ends\n`,
  };
  const filesB = {
    'rnl-library.json': JSON.stringify({ ...manifest, title: 'Project B' }),
    'tb/main.sp': `* B-test\nX1 a 0 fast\nX2 b 0 slow\n${placed('X1', 'X2')}.end\n`,
    'a/cell.sp': `* B-one\n.subckt cell a b\nRA a b 11k\n${placed('RA')}.ends\n`,
    'b/cell.sp': `* B-two\n.subckt cell a b\nRB a b 99k\n${placed('RB')}.ends\n`,
  };
  writeTree(dirA, filesA);
  writeTree(dirB, filesB);
  try {
    await openLibrary(page, dirA);
    await expectUnit(page, 'tb', /\* A-test/);
    await enter(page, 'X2');
    await expectUnit(page, 'b', /RB a b 2k/);

    // Open second folder also named "library" (/library/rnl-library.json).
    await chooseFolder(page, dirB);
    await expectUnit(page, 'tb', /\* B-test/);
    await page.locator('#tab-files').click();

    const manifests = page.locator('[data-group="manifests"] .lib-manifest');
    await expect(manifests).toHaveCount(2);
    const current = page.locator('[data-group="manifests"] .lib-manifest[aria-current="true"]');
    await expect(current).toContainText('Project B');
    await expect(current.locator('[data-unit="b"]')).toContainText('On demand');

    // Clicking unit "b" in Project B must open Project B's 99k, never Project A's 2k.
    await current.locator('[data-unit="b"] .lib-unit-open').click();
    await expectUnit(page, 'b', /RB a b 99k/);

    // Project A's manifest stays independently reachable with its own 2k reader.
    const projA = manifests.filter({ hasText: 'Project A' });
    await projA.locator('.lib-unit-toggle').click();
    await projA.locator('[data-unit="b"] .lib-unit-open').click();
    await expectUnit(page, 'b', /RB a b 2k/);

    // Switching back to Project B's "b" restores 99k cleanly.
    const projB = manifests.filter({ hasText: 'Project B' });
    await projB.locator('.lib-unit-toggle').click();
    await projB.locator('[data-unit="b"] .lib-unit-open').click();
    await expectUnit(page, 'b', /RB a b 99k/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('P1-3: reopening the same disk manifest (no workspace) supersedes stale unit items', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-p13-disk-'));
  const dir = path.join(root, 'library');
  const manifestV1 = {
    format: 2,
    title: 'Disk Lib v1',
    entries: ['tb'],
    units: {
      tb: { dir: 'tb', entry: 'main.sp', uses: { slow: 'b' } },
      b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'], label: 'cell v1' },
    },
  };
  writeTree(dir, {
    'rnl-library.json': JSON.stringify(manifestV1),
    'tb/main.sp': `* top\nX1 a 0 slow\n${placed('X1')}.end\n`,
    'b/cell.sp': `* v1\n.subckt cell a b\nRB a b 2k\n${placed('RB')}.ends\n`,
  });
  try {
    await openLibrary(page, dir);
    await expectUnit(page, 'tb', /\* top/);

    // Simulate a machine host (workspaceId === null) opening a disk manifest twice after an on-disk update.
    await page.evaluate(async () => {
      const { openLibrary: openLib } = await import('./library-open.js');
      const { navigate } = await import('./navigation.js');
      const { unitSource } = await import('./units.js');
      const { currentSource } = await import('./open.js');
      const makeDiskSource = (texts) => (file) => ({
        path: file,
        name: file.slice(1),
        open: async () => ({ path: file, text: texts[file] }),
        read: async (p) => texts[p] ?? null,
      });
      const v1Texts = {
        '/disk/lib/tb/main.sp': '* disk v1\nX1 a 0 slow\n.end\n',
        '/disk/lib/b/cell.sp': '* disk cell v1\n.subckt cell a b\nRB a b 2k\n.ends\n',
      };
      const v1Json = {
        format: 2, title: 'Disk v1', entries: ['tb'],
        units: {
          tb: { dir: 'tb', entry: 'main.sp', uses: { slow: 'b' } },
          b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'], label: 'old b' },
        },
      };
      await openLib(v1Json, '/disk/lib', makeDiskSource(v1Texts), 'rnl-library.json');
      const lib1 = currentSource().unit.library;
      await navigate({ source: unitSource(lib1, 'b') });

      const v2Texts = {
        '/disk/lib/tb/main.sp': '* disk v2\nX1 a 0 slow\n.end\n',
        '/disk/lib/b/cell.sp': '* disk cell v2\n.subckt cell a b\nRB a b 77k\n.ends\n',
      };
      const v2Json = {
        format: 2, title: 'Disk v2', entries: ['tb'],
        units: {
          tb: { dir: 'tb', entry: 'main.sp', uses: { slow: 'b' } },
          b: { dir: 'b', entry: 'cell.sp', definitions: ['cell'], label: 'new b' },
        },
      };
      await openLib(v2Json, '/disk/lib', makeDiskSource(v2Texts), 'rnl-library.json');
    });

    await expectUnit(page, 'tb', /\* disk v2/);
    await page.locator('#tab-files').click();

    const diskManifests = page.locator('[data-group="manifests"] .lib-manifest').filter({ hasText: '/disk/lib/rnl-library.json' });
    await expect(diskManifests).toHaveCount(1);
    await expect(diskManifests).toContainText('Disk v2');
    await expect(diskManifests.locator('[data-unit="b"]')).toContainText('On demand');
    await diskManifests.locator('[data-unit="b"] .lib-unit-open').click();
    await expectUnit(page, 'b', /RB a b 77k/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('P2-2: units sharing an entry file preserve distinct downstream bindings on descend, return, and direct panel open', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-p22-shared-'));
  const dir = path.join(root, 'library');
  writeTree(dir, {
    'rnl-library.json': JSON.stringify({
      format: 2,
      title: 'Shared Entry Lib',
      entries: ['tb'],
      units: {
        tb: { dir: 'tb', entry: 'main.sp', uses: { fast: 'a', slow: 'b' } },
        a: { dir: 'a', entry: 'cell.sp', definitions: ['cell'], label: 'cell A', uses: { nested: 'nextA' } },
        b: { dir: 'a', entry: 'cell.sp', definitions: ['cell'], label: 'cell B', uses: { nested: 'nextB' } },
        nextA: { dir: 'leafA', entry: 'leaf.sp', definitions: ['leaf'] },
        nextB: { dir: 'leafB', entry: 'leaf.sp', definitions: ['leaf'] },
      },
    }),
    'tb/main.sp': `* tb\nX1 a 0 fast\nX2 b 0 slow\n${placed('X1', 'X2')}.end\n`,
    'a/cell.sp': `* shared\n.subckt cell a b\nX3 a b nested\n${placed('X3')}.ends\n`,
    'leafA/leaf.sp': `* intended A\n.subckt leaf a b\nRA a b 1k\n${placed('RA')}.ends\n`,
    'leafB/leaf.sp': `* intended B\n.subckt leaf a b\nRB a b 99k\n${placed('RB')}.ends\n`,
  });
  try {
    await openLibrary(page, dir);
    await expectUnit(page, 'tb', /\* tb/);

    // Descend X1 -> unit "a" -> X3 -> nextA (1k).
    await enter(page, 'X1');
    await expectUnit(page, 'a', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'nextA', /RA a b 1k/);

    // Ascend back to unit "a", then back to "tb".
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'a', /\* shared/);
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'tb', /\* tb/);

    // Descend X2 -> unit "b" -> X3 -> nextB (99k).
    await enter(page, 'X2');
    await expectUnit(page, 'b', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'nextB', /RB a b 99k/);
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'b', /\* shared/);

    // Library pane shows both "a" and "b" separately and direct open keeps each unit's own downstream binding.
    await page.locator('#tab-files').click();
    const current = page.locator('[data-group="manifests"] .lib-manifest[aria-current="true"]');
    await expect(current.locator('[data-unit="a"]')).toHaveCount(1);
    await expect(current.locator('[data-unit="b"]')).toHaveCount(1);
    await expect(current.locator('[data-unit="b"]')).toHaveAttribute('aria-current', 'true');
    await expect(current.locator('[data-unit="a"]')).not.toHaveAttribute('aria-current', 'true');

    await current.locator('[data-unit="a"] .lib-unit-open').click();
    await expectUnit(page, 'a', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'nextA', /RA a b 1k/);

    await page.locator('#tab-files').click();
    await current.locator('[data-unit="b"] .lib-unit-open').click();
    await expectUnit(page, 'b', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'nextB', /RB a b 99k/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});

test('P2-2: recursive same-path unit bindings (a -> b -> leafB) descend and return across identical file paths', async ({ page }) => {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'rnl-p22-rec-'));
  const dir = path.join(root, 'library');
  writeTree(dir, {
    'rnl-library.json': JSON.stringify({
      format: 2,
      title: 'Recursive Shared Entry',
      entries: ['tb'],
      units: {
        tb: { dir: 'tb', entry: 'main.sp', uses: { top: 'a' } },
        a: { dir: 'a', entry: 'cell.sp', definitions: ['cell'], label: 'outer A', uses: { nested: 'b' } },
        b: { dir: 'a', entry: 'cell.sp', definitions: ['cell'], label: 'inner B', uses: { nested: 'leafB' } },
        leafB: { dir: 'leafB', entry: 'leaf.sp', definitions: ['leaf'] },
      },
    }),
    'tb/main.sp': `* tb\nX1 a 0 top\n${placed('X1')}.end\n`,
    'a/cell.sp': `* shared\n.subckt cell a b\nX3 a b nested\n${placed('X3')}.ends\n`,
    'leafB/leaf.sp': `* leaf B\n.subckt leaf a b\nRB a b 99k\n${placed('RB')}.ends\n`,
  });
  try {
    await openLibrary(page, dir);
    await expectUnit(page, 'tb', /\* tb/);

    // tb -> a -> b -> leafB (a and b share /library/a/cell.sp).
    await enter(page, 'X1');
    await expectUnit(page, 'a', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'b', /\* shared/);
    await enter(page, 'X3');
    await expectUnit(page, 'leafB', /RB a b 99k/);

    // Ascend leafB -> b -> a -> tb; returning from b to a must restore unit "a" rather than staying stuck on "b".
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'b', /\* shared/);
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'a', /\* shared/);

    // Re-descending X3 from restored unit "a" must enter unit "b", not skip directly to leafB.
    await enter(page, 'X3');
    await expectUnit(page, 'b', /\* shared/);

    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'a', /\* shared/);
    await page.evaluate(() => window.viewer.command('ascend'));
    await expectUnit(page, 'tb', /\* tb/);
  } finally {
    fs.rmSync(root, { recursive: true, force: true });
  }
});
