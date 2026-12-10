// The extension's tests inside VS Code (test/run.mjs starts it): each opens a file of the test's workspace in the viewer
// and waits for its page to tell what it shows (src/page.mjs `PROBE`). The first that fails fails the run.

const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vscode = require("vscode");

const workspace = process.env.RNL_TEST_WORKSPACE;
const file = (p) => vscode.Uri.file(path.join(workspace, p));

/** The extension's test API: what its pages tell. */
async function probes() {
  const extension = vscode.extensions.getExtension("rich-netlist.rnl-viewer");
  assert.ok(extension, "the extension is there");
  const api = await extension.activate();
  assert.ok(api?.probes, "the extension runs in test mode");
  return api.probes;
}

const drawn = (state) => state.doc !== null && state.drawn > 0 && !state.busy;

/**
 * The errors a page met, but the one it makes on purpose: the page's check for a browser too old for it makes a Worker of
 * a `data:` address, which the policy refuses, after the check has what it needs (index.html).
 */
const errors = (state) => state.errors.filter((e) => e !== "policy: worker-src data");

const tests = {
  async "a netlist opens in the viewer, which draws it with the files it includes, and meets no refusal"() {
    const top = file("proj/sim/top.sp");
    await vscode.commands.executeCommand("vscode.openWith", top, "rnl.viewer");
    const state = await (await probes()).until(top.fsPath, drawn);
    assert.ok(state.doc.levels >= 1, `a level is drawn: ${JSON.stringify(state)}`);
    assert.deepEqual(errors(state), [], "no error, no refusal of the page's policy");
  },

  async "a netlist that changes on disk is drawn again at once"() {
    const top = file("proj/sim/top.sp");
    const all = await probes();
    const before = await all.until(top.fsPath, drawn);
    const text = fs.readFileSync(top.fsPath, "utf8").replace("R2 b 0 1k", "R2 b 0 1k\nR3 b 0 2k");
    fs.writeFileSync(top.fsPath, text);
    const after = await all.until(top.fsPath, (s) => drawn(s) && s.doc.objects > before.doc.objects);
    assert.deepEqual(errors(after), []);
  },

  async "the solver starts in its Worker, from a blob, and gives Solve › Settings its table"() {
    const top = file("proj/sim/top.sp");
    const all = await probes();
    await all.until(top.fsPath, drawn);
    await all.command(top.fsPath, "solve-settings");
    const state = await all.until(top.fsPath, (s) => /spacing_x/.test(s.dialog) || /could not/.test(s.dialog), 120000);
    assert.doesNotMatch(state.dialog, /could not/);
    assert.deepEqual(errors(state), []);
  },

  async "Open in Viewer to the Side opens the file of the text editor shown"() {
    const extra = file("proj/sim/extra.inc");
    await vscode.window.showTextDocument(extra);
    await vscode.commands.executeCommand("rnl.openInViewerToSide");
    const state = await (await probes()).until(extra.fsPath, (s) => s.doc !== null && !s.busy);
    assert.deepEqual(errors(state), []);
  },
};

exports.run = async () => {
  for (const [name, test] of Object.entries(tests)) {
    const started = Date.now();
    try {
      await test();
      console.log(`  ok  ${name} (${Date.now() - started} ms)`);
    } catch (e) {
      console.error(`  FAILED  ${name}\n${e.stack ?? e}`);
      throw e;
    }
  }
};
