import { test } from 'node:test';
import assert from 'node:assert/strict';
import * as edits from '../viewer-ui/edits.js';
import { fileIdentity } from '../viewer-ui/source-path.js';

const original = '* original\r\nR1 a 0 1k\r\n.end\r\n';
const doc = text => ({files:[{path:'top.sp',name:'top.sp',text}]});
const snapshot = () => ({path:'top.sp',text:edits.fileText('top.sp')});

test('a file of mixed line ends is written with the end of each line: its own, the one it replaces, or the most', () => {
  const mixed = '* a\r\nR1 a 0 1k\nR2 a 0 1k\r\n.end\n';
  edits.resetBuffers(doc(mixed));
  assert.equal(edits.fileText('top.sp'), mixed);
  // a line changed keeps the end of the line it replaces
  edits.setText('top.sp', edits.textOf('top.sp').replace('R1 a 0 1k', 'R1 a 0 2k'));
  assert.equal(edits.fileText('top.sp'), mixed.replace('R1 a 0 1k', 'R1 a 0 2k'));
  // a line added after it has the end the file has most of (two CRLF, two LF: LF)
  edits.setText('top.sp', edits.textOf('top.sp').replace('R1 a 0 2k\n', 'R1 a 0 2k\nR3 a 0 1k\n'));
  assert.equal(edits.fileText('top.sp'), '* a\r\nR1 a 0 2k\nR3 a 0 1k\nR2 a 0 1k\r\n.end\n');
  // a line removed: the others keep theirs
  edits.setText('top.sp', '* a\nR2 a 0 1k\n.end\n');
  assert.equal(edits.fileText('top.sp'), '* a\r\nR2 a 0 1k\r\n.end\n');
  // once saved, the ends written are the file's
  edits.markSaved([{ path: 'top.sp', text: edits.fileText('top.sp') }], true);
  edits.setText('top.sp', '* b\nR2 a 0 1k\n.end\n');
  assert.equal(edits.fileText('top.sp'), '* b\r\nR2 a 0 1k\r\n.end\n');
});

test('a downloaded pending edit remains a build overlay after Save, Apply and repeated rebuilds', () => {
  edits.resetBuffers(doc(original));
  const changed = original.replace('1k','2k');
  edits.setText('top.sp',changed);
  edits.markSaved([snapshot()],false);
  assert.deepEqual(edits.dirtyPaths(),[]);
  assert.deepEqual(edits.unappliedPaths(),['top.sp']);
  assert.deepEqual(edits.changes(false),{'top.sp':changed});
  edits.adoptBuffers(doc(changed));
  assert.deepEqual(edits.unappliedPaths(),[]);
  assert.deepEqual(edits.changes(true),{'top.sp':changed});
});

test('a native save updates the disk baseline but keeps unapplied text out of applied-only rebuilds', () => {
  edits.resetBuffers(doc(original));
  const changed = original.replace('1k','2k');
  edits.setText('top.sp',changed);
  edits.markSaved([snapshot()],true);
  assert.deepEqual(edits.dirtyPaths(),[]);
  assert.deepEqual(edits.changes(false),{}); // the next disk read supplies the newly saved text
  assert.deepEqual(edits.changes(true),{'top.sp':original}); // Library/Solve keep the old applied view
  edits.adoptBuffers(doc(changed));
  assert.deepEqual(edits.unappliedPaths(),[]);
  assert.deepEqual(edits.changes(true),{});
});

test('saving records only its snapshot, preserving later typing as unsaved with original line endings', () => {
  for (const native of [false,true]) {
    edits.resetBuffers(doc(original));
    const saved = original.replace('1k','2k');
    edits.setText('top.sp',saved);
    const file = snapshot();
    edits.setText('top.sp',saved.replace('2k','3k'));
    edits.markSaved([file],native);
    assert.deepEqual(edits.dirtyPaths(),['top.sp']);
    assert.equal(edits.dirty()[0].read,saved.replace(/\r\n/g,'\n'));
    assert.equal(edits.dirty()[0].text,saved.replace('2k','3k'));
    assert.deepEqual(edits.changes(false),{'top.sp':saved.replace('2k','3k')});
  }
});

test('a clipboard source rebased to applied text can subsequently be edited back to its first text', () => {
  edits.resetBuffers(doc(original));
  const changed = original.replace('1k','2k');
  edits.setText('top.sp',changed);
  edits.markSaved([snapshot()],false);
  edits.adoptBuffers(doc(changed));
  edits.rebaseSource('top.sp',changed);
  edits.setText('top.sp',original);
  assert.deepEqual(edits.changes(false),{'top.sp':original});
  assert.deepEqual(edits.dirtyPaths(),['top.sp']);
});

test('reloading a preview keeps applied changes and the original disk baseline across windows', () => {
  const applied = original.replace('1k', '7k');
  const external = original.replace('1k', '4k');
  edits.resetBuffers(doc(original));
  edits.setText('top.sp', applied);
  edits.adoptBuffers(doc(applied));
  const overlay = edits.changes(true);
  const baselines = edits.windowBaselines(overlay);
  edits.resetBuffers(doc(external));
  edits.restoreDraft('top.sp', overlay['top.sp'], baselines['top.sp']);
  edits.adoptBuffers(doc(applied));
  edits.refreshBuffers(doc(applied), overlay);
  assert.deepEqual(edits.changes(true), overlay);
  assert.equal(edits.dirty()[0].read, original.replaceAll('\r\n', '\n'));
  assert.equal(edits.fileText('top.sp'), applied);
});

test('refreshing reads the new disk text while keeping a draft and its conflict baseline', () => {
  edits.resetBuffers({files:[...doc(original).files, {path:'gone.inc',name:'gone.inc',text:'* removed\n'}]});
  const draft = original.replace('1k','2k');
  const disk = original.replaceAll('\r\n','\n') + '* saved comment\r\n';
  edits.setText('top.sp',draft);
  edits.refreshBuffers(doc(disk));
  assert.equal(edits.hasBuffer('gone.inc'),false);
  assert.equal(edits.dirty()[0].read,original.replaceAll('\r\n','\n'));
  assert.equal(edits.fileText('top.sp'),draft);
  assert.deepEqual(edits.changes(true),{});
  edits.discard('top.sp');
  assert.equal(edits.fileText('top.sp'),disk);
  assert.deepEqual(edits.dirtyPaths(),[]);
  assert.deepEqual(edits.unappliedPaths(),[]);
  assert.deepEqual(edits.changes(true),{});
});

test('fileIdentity normalizes slashes, drive case, dot segments, and pool prefixes without collapsing directories', () => {
  assert.equal(fileIdentity('/D:/Proj/Sim/extra.inc'), fileIdentity('/d:/proj/sim/./extra.inc'));
  assert.equal(fileIdentity('D:\\Proj\\Sim\\..\\Models\\m.inc'), fileIdentity('d:/proj/models/m.inc'));
  assert.equal(fileIdentity('/<pool>/D:/Proj/Lib/p.inc'), fileIdentity('<pool>/d:/proj/lib/p.inc'));
  assert.equal(fileIdentity('//server/share/dir/../a.sp'), '//server/share/a.sp');
  assert.equal(fileIdentity('<bundled>/0.4/rnl-std-all.rnl'), '<bundled>/0.4/rnl-std-all.rnl');
  assert.notEqual(fileIdentity('/work/dirA/extra.inc'), fileIdentity('/work/dirB/extra.inc'));
});

test('staged window draft restore recovers multi-level newly added includes and conflict baselines', () => {
  const oneOriginal = '* top\r\nR1 x 0 1k\r\n.end\r\n';
  const aOriginal = '* a orig\r\n';
  const bOriginal = '* b orig\r\n';
  const oneDraft = '* top\r\n.include a.inc\r\nR1 x 0 1k\r\n.end\r\n';
  const aDraft = '* a draft\r\n.include b.inc\r\n';
  const bDraft = '* b draft\r\nR21 y 0 21k\r\n';
  const bExternal = '* b external\nR31 y 0 31k\n';

  // Source window: open one.sp, add a.inc -> add b.inc -> edit b.inc.
  const srcPath = '/D:/work/proj/sim/one.sp';
  edits.resetBuffers({ path: srcPath, files: [{ path: 'one.sp', name: 'one.sp', text: oneOriginal }] });
  edits.setText('one.sp', oneDraft);
  edits.adoptBuffers({ path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aOriginal },
  ] });
  edits.setText('a.inc', aDraft);
  edits.adoptBuffers({ path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aDraft },
    { path: 'b.inc', name: 'b.inc', text: bOriginal },
  ] });
  edits.setText('b.inc', bDraft);
  const srcDoc = { path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aDraft },
    { path: 'b.inc', name: 'b.inc', text: bDraft },
  ] };
  edits.adoptBuffers(srcDoc);
  const transferred = edits.changes(true);
  const session = {
    edits: transferred,
    baselines: edits.windowBaselines(transferred),
    editSources: edits.windowEditSources(srcDoc, transferred),
    editEntry: fileIdentity(srcDoc.path),
  };

  // Destination window: opens one.sp from disk (no includes yet), while b.inc changed externally on disk.
  const dstDoc0 = { path: srcPath, files: [{ path: 'one.sp', name: 'one.sp', text: oneOriginal }] };
  edits.resetBuffers(dstDoc0);
  const pending = edits.pendingWindowDrafts(session);

  // Pass 1: only one.sp exists; a.inc and b.inc remain pending.
  assert.deepEqual(edits.restoreReadyDrafts(dstDoc0, pending, session.editEntry), { restored: ['one.sp'], blocked: false });
  assert.deepEqual(pending.map((d) => d.path), ['a.inc', 'b.inc']);
  const dstDoc1 = { path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aOriginal },
  ] };
  edits.adoptBuffers(dstDoc1);

  // Pass 2: a.inc is now discovered and restored.
  assert.deepEqual(edits.restoreReadyDrafts(dstDoc1, pending, session.editEntry), { restored: ['a.inc'], blocked: false });
  assert.deepEqual(pending.map((d) => d.path), ['b.inc']);
  const dstDoc2 = { path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aDraft },
    { path: 'b.inc', name: 'b.inc', text: bExternal },
  ] };
  edits.adoptBuffers(dstDoc2);

  // Pass 3: b.inc is discovered with external disk text, yet restores draft + original CRLF baseline.
  assert.deepEqual(edits.restoreReadyDrafts(dstDoc2, pending, session.editEntry), { restored: ['b.inc'], blocked: false });
  assert.deepEqual(pending, []);
  const dstDoc3 = { path: srcPath, files: [
    { path: 'one.sp', name: 'one.sp', text: oneDraft },
    { path: 'a.inc', name: 'a.inc', text: aDraft },
    { path: 'b.inc', name: 'b.inc', text: bDraft },
  ] };
  edits.adoptBuffers(dstDoc3);

  assert.deepEqual(edits.dirtyPaths(), ['one.sp', 'a.inc', 'b.inc']);
  assert.deepEqual(edits.unappliedPaths(), []);
  const bDirty = edits.dirty().find((f) => f.path === 'b.inc');
  assert.equal(bDirty.read, bOriginal.replaceAll('\r\n', '\n'));
  assert.equal(bDirty.text, bDraft);
  assert.deepEqual(edits.changes(true), transferred);
});

test('window draft restore isolates entries and refuses bare-filename matches in different folders', () => {
  const docA = { path: '/work/dirA/top.sp', files: [
    { path: 'top.sp', name: 'top.sp', text: '* A\n.include part.inc\n.end\n' },
    { path: '/work/pb/part.inc', name: 'part.inc', text: '* pb\n' },
  ] };
  edits.resetBuffers(docA);
  edits.setText('/work/pb/part.inc', '* pb draft\n');
  edits.adoptBuffers({ ...docA, files: [docA.files[0], { path: '/work/pb/part.inc', name: 'part.inc', text: '* pb draft\n' }] });
  const transferred = edits.changes(true);
  const session = {
    edits: transferred,
    baselines: edits.windowBaselines(transferred),
    editSources: edits.windowEditSources(docA, transferred),
    editEntry: fileIdentity(docA.path),
  };

  // Different directory same entry filename: blocked completely.
  const docB = { path: '/work/dirB/top.sp', files: [
    { path: 'top.sp', name: 'top.sp', text: '* B\n' },
    { path: '/work/pb/part.inc', name: 'part.inc', text: '* pb\n' },
  ] };
  edits.resetBuffers(docB);
  const pendingB = edits.pendingWindowDrafts(session);
  assert.deepEqual(edits.restoreReadyDrafts(docB, pendingB, session.editEntry), { restored: [], blocked: true });
  assert.deepEqual(edits.dirtyPaths(), []);

  // Same entry, but include now resolved to a different PATH folder (pa/part.inc instead of pb/part.inc): never applied.
  const docShadowed = { path: '/work/dirA/top.sp', files: [
    { path: 'top.sp', name: 'top.sp', text: '* A\n.include part.inc\n.end\n' },
    { path: '/work/pa/part.inc', name: 'part.inc', text: '* pa\n' },
  ] };
  edits.resetBuffers(docShadowed);
  const pendingShadowed = edits.pendingWindowDrafts(session);
  assert.deepEqual(edits.restoreReadyDrafts(docShadowed, pendingShadowed, session.editEntry), { restored: [], blocked: false });
  assert.deepEqual(pendingShadowed.map((d) => d.path), ['/work/pb/part.inc']);
  assert.deepEqual(edits.dirtyPaths(), []);

  // Even without editEntry, a relative buffer key ("extra.inc") must still match its actual source directory.
  const simDoc = { path: '/work/proj/sim/one.sp', files: [
    { path: 'one.sp', name: 'one.sp', text: '* sim\n' },
    { path: 'extra.inc', name: 'extra.inc', text: '* sim extra\n' },
  ] };
  edits.resetBuffers(simDoc);
  edits.setText('extra.inc', '* sim extra draft\n');
  edits.adoptBuffers({ ...simDoc, files: [simDoc.files[0], { path: 'extra.inc', name: 'extra.inc', text: '* sim extra draft\n' }] });
  const simEdits = edits.changes(true);
  const simSession = {
    edits: simEdits,
    baselines: edits.windowBaselines(simEdits),
    editSources: edits.windowEditSources(simDoc, simEdits),
  };
  const modelsDoc = { path: '/work/proj/models/one.sp', files: [
    { path: 'one.sp', name: 'one.sp', text: '* models\n' },
    { path: 'extra.inc', name: 'extra.inc', text: '* models extra\n' },
  ] };
  edits.resetBuffers(modelsDoc);
  const pendingModels = edits.pendingWindowDrafts(simSession);
  assert.deepEqual(edits.restoreReadyDrafts(modelsDoc, pendingModels, null), { restored: [], blocked: false });
  assert.deepEqual(pendingModels.map((d) => d.path), ['extra.inc']);
  assert.deepEqual(edits.dirtyPaths(), []);

  // Legacy session without editSources still restores by exact buffer path.
  const legacyPending = edits.pendingWindowDrafts({ edits: { 'one.sp': '* legacy\n' }, baselines: { 'one.sp': '* models\n' } });
  assert.deepEqual(edits.restoreReadyDrafts(modelsDoc, legacyPending, null), { restored: ['one.sp'], blocked: false });
  assert.deepEqual(edits.dirtyPaths(), ['one.sp']);
});
