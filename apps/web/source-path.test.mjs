import { test } from 'node:test';
import assert from 'node:assert/strict';
import { includeTrail, restorePreviewTexts, sourceFileLabel, stepIncludeTrail } from '../viewer-ui/source-path.js';

test('restorePreviewTexts refills stripped non-active per-file preview texts by exact path without touching active or whole-document previews', () => {
  const preview = {
    path: '/D:/work/proj/sim/one.sp',
    file: 'one.sp',
    files: [
      { path: 'one.sp', name: 'one.sp', text: '* solved one\n' },
      { path: 'extra.inc', name: 'extra.inc', text: '' },
      { path: '../models/extra.inc', name: 'extra.inc', text: '' },
      { path: '<pool>/extra.inc', name: 'extra.inc', text: '' },
      { path: 'empty.inc', name: 'empty.inc', text: '' },
      { path: '<built-in>/std.rnl', name: 'std.rnl', text: '' },
    ],
  };
  const before = {
    path: '/D:/work/proj/sim/one.sp',
    file: 'one.sp',
    files: [
      { path: 'one.sp', name: 'one.sp', text: '* pre one\n' },
      { path: 'extra.inc', name: 'extra.inc', text: 'Rsim_old y 0 1k\n' },
      { path: '../models/extra.inc', name: 'extra.inc', text: 'Rmod_before y 0 2k\n' },
      { path: '<pool>/extra.inc', name: 'extra.inc', text: 'Rpool_before y 0 3k\n' },
      { path: 'empty.inc', name: 'empty.inc', text: 'stale text that must not win\n' },
      { path: '<built-in>/std.rnl', name: 'std.rnl', text: '@RNL { /* std */ }\n' },
    ],
  };
  const written = {
    'D:\\work\\proj\\sim\\extra.inc': 'Rsim_written y 0 9k\n',
  };
  const readFiles = {
    '/D:/work/proj/sim/one.sp': '* pre one\n',
    '/D:/work/proj/sim/extra.inc': 'Rsim_read y 0 4k\n',
    '/D:/work/proj/models/extra.inc': 'Rmod_read y 0 5k\n',
    '/<pool>/extra.inc': 'Rpool_read y 0 6k\n',
    '/D:/work/proj/sim/empty.inc': '',
  };

  restorePreviewTexts(preview, before, written, readFiles);

  // Active file keeps solved text untouched.
  assert.equal(preview.files[0].text, '* solved one\n');
  // Written takes precedence over readFiles and before, matching Windows backslash/drive case.
  assert.equal(preview.files[1].text, 'Rsim_written y 0 9k\n');
  // Same-name sibling folder and <pool> file stay strictly isolated by exact key.
  assert.equal(preview.files[2].text, 'Rmod_read y 0 5k\n');
  assert.equal(preview.files[3].text, 'Rpool_read y 0 6k\n');
  // Genuinely empty file in readFiles wins as "" instead of falling through to stale before text.
  assert.equal(preview.files[4].text, '');
  // Built-in file not present in written/readFiles falls back to before.
  assert.equal(preview.files[5].text, '@RNL { /* std */ }\n');
});

test('restorePreviewTexts does not touch whole-document previews where preview.file is absent', () => {
  const whole = {
    path: '/proj/one.sp',
    files: [
      { path: 'one.sp', name: 'one.sp', text: '* whole\n' },
      { path: 'empty.inc', name: 'empty.inc', text: '' },
    ],
  };
  restorePreviewTexts(whole, null, null, { '/proj/empty.inc': 'should not overwrite' });
  assert.equal(whole.files[1].text, '');
});

test('includeTrail and stepIncludeTrail track multi-level chains, backtracks, cycles, and unreachable fallbacks', () => {
  const files = [
    { path: 'one.sp', includes: [{ line: 2, file: 1 }, { line: 3, file: 3 }] },
    { path: 'a.inc', includes: [{ line: 2, file: 2 }, { line: 3, file: 0 }] },
    { path: 'b.inc', includes: [{ line: 2, file: 1 }] },
    { path: 'c.inc', includes: [] },
    { path: '<pool>/auto.inc', includes: [] },
  ];

  assert.deepEqual(includeTrail(files, 0, 0), [0]);
  assert.deepEqual(includeTrail(files, 0, 2), [0, 1, 2]);
  assert.deepEqual(includeTrail(files, 0, 4), [0, 4]);

  let trail = stepIncludeTrail([], 0, 1, files);
  assert.deepEqual(trail, [0, 1]);
  trail = stepIncludeTrail(trail, 0, 2, files);
  assert.deepEqual(trail, [0, 1, 2]);
  // Backtracking to an ancestor trims the trail cleanly.
  trail = stepIncludeTrail(trail, 0, 1, files);
  assert.deepEqual(trail, [0, 1]);
  // Jumping sideways to a non-child recomputes from anchor.
  trail = stepIncludeTrail(trail, 0, 3, files);
  assert.deepEqual(trail, [0, 3]);
  // Returning to anchor collapses to [anchor].
  trail = stepIncludeTrail(trail, 0, 0, files);
  assert.deepEqual(trail, [0]);
});

test('sourceFileLabel uses bare names when unique and minimal parent folders when basenames collide', () => {
  const doc = {
    path: '/D:/work/proj/sim/one.sp',
    files: [
      { path: 'one.sp', name: 'one.sp' },
      { path: 'extra.inc', name: 'extra.inc' },
      { path: '/D:/work/proj/models/extra.inc', name: 'extra.inc' },
      { path: '<pool>/extra.inc', name: 'extra.inc' },
      { path: 'a/deep/dup.inc', name: 'dup.inc' },
      { path: 'b/deep/dup.inc', name: 'dup.inc' },
    ],
  };

  assert.equal(sourceFileLabel(doc, 0), 'one.sp');
  assert.equal(sourceFileLabel(doc, 1), 'sim/extra.inc');
  assert.equal(sourceFileLabel(doc, 2), 'models/extra.inc');
  assert.equal(sourceFileLabel(doc, 3), '<pool>/extra.inc');
  assert.equal(sourceFileLabel(doc, 4), 'a/deep/dup.inc');
  assert.equal(sourceFileLabel(doc, 5), 'b/deep/dup.inc');
});
